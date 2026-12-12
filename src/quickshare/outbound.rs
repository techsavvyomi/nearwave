//! Sending: we connect to a phone and offer it files.

use std::fs::File;
use std::io::Read;
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};

use super::conn::{self, Event, Secured};
use super::crypto::{QrKey, random_i64};
use super::proto::sharing::nearby::{self as sh, connection_response_frame::Status, v1_frame::FrameType};
use super::wire::{self, DeviceKind, PayloadKind};
use super::{Inner, NearbyDevice, SendState};
use crate::server::lock;

const CHUNK: usize = 512 * 1024;
/// Android gives the person about a minute to accept; allow a bit more.
const ANSWER_TIME: Duration = Duration::from_secs(150);

pub fn run(inner: &Arc<Inner>, id: u64, device: NearbyDevice, files: Vec<PathBuf>, qr: Option<Arc<QrKey>>, cancelled: Arc<AtomicBool>) {
    let state = match send(inner, id, &device, &files, qr.as_deref(), &cancelled) {
        Ok(()) => {
            let s = if files.len() == 1 { "" } else { "s" };
            inner.notify(format!("Sent {} file{s} to {}", files.len(), device.name));
            SendState::Done
        }
        Err(_) if cancelled.load(Ordering::Relaxed) => SendState::Cancelled,
        Err(e) => match e.downcast_ref::<Declined>() {
            Some(_) => SendState::Declined,
            None => SendState::Failed(conn::friendly(&e)),
        },
    };
    inner.update_send(id, |s| {
        s.state = state;
        s.wake = None;
    });
}

#[derive(Debug)]
struct Declined;
impl std::fmt::Display for Declined {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("declined")
    }
}
impl std::error::Error for Declined {}

struct Outgoing {
    path: PathBuf,
    payload_id: i64,
    size: u64,
}

fn send(inner: &Arc<Inner>, id: u64, device: &NearbyDevice, files: &[PathBuf], qr: Option<&QrKey>, cancelled: &AtomicBool) -> Result<()> {
    // Describe the files first, so a missing file fails before we bother the phone.
    let mut outgoing = Vec::new();
    let mut metadata = Vec::new();
    for path in files {
        let size = std::fs::metadata(path).with_context(|| format!("can't read {}", path.display()))?.len();
        let name = wire::clean_outgoing_name(&path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into()));
        let (mime, kind) = wire::file_type(&name);
        let payload_id = random_i64();
        metadata.push(sh::FileMetadata {
            name: Some(name),
            r#type: Some(kind as i32),
            payload_id: Some(payload_id),
            size: Some(size as i64),
            mime_type: Some(mime.into()),
            id: Some(random_i64()),
            ..Default::default()
        });
        outgoing.push(Outgoing { path: path.clone(), payload_id, size });
    }
    let total: u64 = outgoing.iter().map(|f| f.size).sum();
    inner.update_send(id, |s| s.total = total);

    let stream = device
        .addrs
        .iter()
        .find_map(|addr| TcpStream::connect_timeout(addr, Duration::from_secs(6)).ok())
        .ok_or_else(|| anyhow!("can't reach {}. Is it on the same Wi-Fi?", device.name))?;
    check(cancelled)?;
    let info = wire::endpoint_info(&inner.name, DeviceKind::Laptop);
    let conn = conn::connect(stream, &inner.endpoint_id, &inner.name, info)?;
    let result = transfer(inner, id, &conn, metadata, &outgoing, qr, cancelled);
    if result.is_err() && cancelled.load(Ordering::Relaxed) {
        let _ = conn.send_sharing(&wire::cancel());
    }
    conn.close();
    result
}

fn transfer(
    inner: &Arc<Inner>,
    id: u64,
    conn: &Secured,
    metadata: Vec<sh::FileMetadata>,
    files: &[Outgoing],
    qr: Option<&QrKey>,
    cancelled: &AtomicBool,
) -> Result<()> {
    let pin = conn.pin.clone();
    let wake = conn.events_tx.clone();
    inner.update_send(id, |s| {
        s.state = SendState::Waiting(pin);
        s.wake = Some(wake);
    });

    // Signing the session key with the QR code's key lets the phone skip its prompt.
    conn.send_sharing(&wire::paired_key_encryption(qr.map(|k| k.sign(&conn.auth))))?;
    conn.expect(FrameType::PairedKeyEncryption, Duration::from_secs(30))?;
    conn.send_sharing(&wire::paired_key_result())?;
    conn.expect(FrameType::PairedKeyResult, Duration::from_secs(30))?;
    conn.send_sharing(&wire::introduction(metadata))?;

    let answer = conn.expect(FrameType::Response, ANSWER_TIME)?;
    let status = answer.v1.and_then(|v1| v1.connection_response).and_then(|r| r.status);
    match status.and_then(|s| Status::try_from(s).ok()) {
        Some(Status::Accept) => {}
        Some(Status::NotEnoughSpace) => bail!("not enough space on the phone"),
        Some(Status::UnsupportedAttachmentType) => bail!("the phone can't receive this kind of file"),
        Some(Status::TimedOut) => bail!("no answer on the phone"),
        _ => return Err(Declined.into()),
    }

    inner.update_send(id, |s| {
        s.state = SendState::Sending;
        s.started = Instant::now();
    });
    let mut sent = 0u64;
    let mut last_update = Instant::now();
    let mut buf = vec![0u8; CHUNK];
    for f in files {
        let mut file = File::open(&f.path).with_context(|| format!("can't read {}", f.path.display()))?;
        let mut offset = 0u64;
        loop {
            check(cancelled)?;
            check_events(conn)?;
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            let n = n.min((f.size - offset) as usize); // the file grew: send what we announced
            if n == 0 {
                break;
            }
            let frame = wire::payload_chunk(f.payload_id, PayloadKind::File, f.size as i64, offset as i64, false, buf[..n].to_vec());
            lock(&conn.writer).send(&frame)?;
            offset += n as u64;
            sent += n as u64;
            if last_update.elapsed() > Duration::from_millis(100) {
                inner.update_send(id, |s| s.done = sent);
                last_update = Instant::now();
            }
        }
        if offset != f.size {
            bail!("{} changed while sending", f.path.display());
        }
        let end = wire::payload_chunk(f.payload_id, PayloadKind::File, f.size as i64, offset as i64, true, Vec::new());
        lock(&conn.writer).send(&end)?;
    }
    inner.update_send(id, |s| s.done = sent);

    // Give the phone a moment to confirm it has everything before we hang up.
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        match conn.events.recv_timeout(Duration::from_millis(200)) {
            Ok(Event::Disconnected | Event::Closed(_)) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            _ => {}
        }
    }
    Ok(())
}

fn check(cancelled: &AtomicBool) -> Result<()> {
    if cancelled.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    Ok(())
}

/// Notices a cancel or a dropped connection while we're busy sending.
fn check_events(conn: &Secured) -> Result<()> {
    loop {
        match conn.events.try_recv() {
            Ok(Event::Cancel) => bail!("cancelled"),
            Ok(Event::Closed(why)) => bail!("{why}"),
            Ok(Event::Disconnected) => bail!("the phone stopped the transfer"),
            Ok(Event::Bytes { data, .. }) => {
                if let Ok(frame) = <sh::Frame as prost::Message>::decode(data.as_slice()) {
                    if wire::sharing_type(&frame) == Some(FrameType::Cancel) {
                        bail!("cancelled on the phone");
                    }
                }
            }
            Ok(_) => {}
            Err(TryRecvError::Empty) => return Ok(()),
            Err(TryRecvError::Disconnected) => bail!("connection lost"),
        }
    }
}
