//! Receiving: a phone picked this Mac in its Quick Share sheet.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail, ensure};

use super::conn::{self, Event};
use super::proto::sharing::nearby::{self as sh, connection_response_frame::Status, v1_frame::FrameType};
use super::wire;
use super::{Inner, Request};
use crate::server::{self, Direction, ReceivedFile, Transfer, lock};

/// How long the person has to answer before we tell the phone it timed out.
const ANSWER_TIME: Duration = Duration::from_secs(120);

pub fn handle(inner: &Arc<Inner>, stream: TcpStream) {
    if let Err(e) = run(inner, stream) {
        inner.notify(format!("Receiving failed: {}", conn::friendly(&e)));
    }
}

/// A file being written. Deleted on drop unless it was finished.
struct Incoming {
    name: String,
    size: u64,
    part: PathBuf,
    out: Option<BufWriter<File>>,
    done: u64,
    transfer_id: u64,
}

struct Cleanup<'a> {
    inner: &'a Inner,
    files: HashMap<i64, Incoming>,
}

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        let mut transfers = lock(&self.inner.app.transfers);
        for f in self.files.values_mut() {
            f.out = None;
            let _ = fs::remove_file(&f.part);
            transfers.remove(&f.transfer_id);
        }
        drop(transfers);
        self.inner.repaint();
    }
}

fn run(inner: &Arc<Inner>, stream: TcpStream) -> Result<()> {
    let (conn, peer) = conn::accept(stream)?;
    let from = peer.name.clone().unwrap_or_else(|| "A nearby device".into());

    conn.send_sharing(&wire::paired_key_encryption(None))?;
    conn.expect(FrameType::PairedKeyEncryption, Duration::from_secs(30))?;
    conn.send_sharing(&wire::paired_key_result())?;
    conn.expect(FrameType::PairedKeyResult, Duration::from_secs(30))?;
    let intro = conn
        .expect(FrameType::Introduction, Duration::from_secs(60))?
        .v1
        .and_then(|v1| v1.introduction)
        .context("empty introduction")?;

    let files: Vec<sh::FileMetadata> = intro.file_metadata;
    let texts: Vec<sh::TextMetadata> = intro.text_metadata;
    if files.is_empty() && texts.is_empty() {
        // Wi-Fi passwords, apps and the like.
        conn.send_sharing(&wire::response(Status::UnsupportedAttachmentType))?;
        conn.close();
        bail!("{from} tried to share something Nearwave can't receive yet");
    }

    // Ask the person.
    let request_id = inner.app.next_id();
    lock(&inner.ui.requests).push(Request {
        id: request_id,
        from: from.clone(),
        kind: peer.kind,
        pin: conn.pin.clone(),
        files: files
            .iter()
            .map(|f| (f.name.clone().unwrap_or_default(), f.size.unwrap_or(0).max(0) as u64))
            .collect(),
        texts: texts.iter().map(|t| t.text_title.clone().unwrap_or_else(|| "Text".into())).collect(),
        respond: conn.events_tx.clone(),
    });
    inner.repaint();

    let deadline = Instant::now() + ANSWER_TIME;
    let accepted = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let event = match conn.next(left.max(Duration::from_millis(1)), &[]) {
            Ok(event) => event,
            Err(_) if Instant::now() >= deadline => {
                remove_request(inner, request_id);
                conn.send_sharing(&wire::response(Status::TimedOut))?;
                conn.close();
                return Ok(());
            }
            Err(e) => {
                remove_request(inner, request_id);
                return Err(e);
            }
        };
        match event {
            Event::Decision(yes) => break yes,
            Event::Sharing(f) if wire::sharing_type(&f) == Some(FrameType::Cancel) => {
                remove_request(inner, request_id);
                inner.notify(format!("{from} cancelled"));
                conn.close();
                return Ok(());
            }
            Event::Disconnected | Event::Closed(_) => {
                remove_request(inner, request_id);
                inner.notify(format!("{from} cancelled"));
                return Ok(());
            }
            _ => {}
        }
    };

    if !accepted {
        conn.send_sharing(&wire::response(Status::Reject))?;
        conn.close();
        return Ok(());
    }

    // Accepted: open a temporary file for each incoming file.
    let save_dir = inner.app.save_dir();
    fs::create_dir_all(&save_dir).context("can't create the save folder")?;
    let mut cleanup = Cleanup { inner, files: HashMap::new() };
    for f in &files {
        let id = f.payload_id.context("file without payload id")?;
        let name = server::clean_name(f.name.as_deref().unwrap_or("file"));
        let size = f.size.unwrap_or(0).max(0) as u64;
        let transfer_id = inner.app.next_id();
        let part = save_dir.join(format!(".nearwave-{transfer_id}.part"));
        let out = BufWriter::with_capacity(1 << 20, File::create(&part).context("can't write to the save folder")?);
        lock(&inner.app.transfers).insert(
            transfer_id,
            Transfer {
                name: name.clone(),
                direction: Direction::ToMac,
                file_id: None,
                done: 0,
                total: size,
                started: Instant::now(),
            },
        );
        cleanup.files.insert(id, Incoming { name, size, part, out: Some(out), done: 0, transfer_id });
    }
    let text_ids: Vec<i64> = texts.iter().filter_map(|t| t.payload_id).collect();
    conn.send_sharing(&wire::response(Status::Accept))?;
    inner.repaint();

    let mut remaining = files.len() + texts.len();
    let mut received = 0usize;
    let mut last_update = Instant::now();
    while remaining > 0 {
        match conn.next(Duration::from_secs(60), &text_ids)? {
            Event::FileChunk { id, offset, last, body } => {
                let f = cleanup.files.get_mut(&id).context("the phone sent an unknown file")?;
                ensure!(offset as u64 == f.done, "file data arrived out of order");
                ensure!(f.done + body.len() as u64 <= f.size, "the phone sent more data than announced");
                if !body.is_empty() {
                    f.out.as_mut().context("file already finished")?.write_all(&body).context("can't write the file")?;
                    f.done += body.len() as u64;
                }
                if last_update.elapsed() > Duration::from_millis(100) || last {
                    if let Some(t) = lock(&inner.app.transfers).get_mut(&f.transfer_id) {
                        t.done = f.done;
                    }
                    inner.repaint();
                    last_update = Instant::now();
                }
                if last {
                    let mut f = cleanup.files.remove(&id).expect("present");
                    f.out.take().expect("open").flush().context("can't write the file")?;
                    finish_file(inner, &save_dir, &f, &from)?;
                    remaining -= 1;
                    received += 1;
                }
            }
            Event::Bytes { id, data } => {
                let meta = texts.iter().find(|t| t.payload_id == Some(id));
                let text = String::from_utf8_lossy(&data).into_owned();
                let title = meta.and_then(|t| t.text_title.clone()).unwrap_or_else(|| "Text".into());
                lock(&inner.app.inbox).push(ReceivedFile {
                    name: title,
                    path: PathBuf::new(),
                    size: data.len() as u64,
                    from: from.clone(),
                    at: SystemTime::now(),
                    text: Some(text),
                });
                remaining -= 1;
                received += 1;
                inner.repaint();
            }
            Event::Sharing(f) if wire::sharing_type(&f) == Some(FrameType::Cancel) => {
                bail!("{from} cancelled the transfer");
            }
            Event::Disconnected => bail!("{from} disconnected before finishing"),
            Event::Closed(why) => bail!("{why}"),
            _ => {}
        }
    }
    conn.close();
    let s = if received == 1 { "" } else { "s" };
    inner.notify(format!("Received {received} item{s} from {from}"));
    Ok(())
}

/// Moves a finished file to its final name (picking "name (1).ext" if taken).
fn finish_file(inner: &Inner, dir: &std::path::Path, f: &Incoming, from: &str) -> Result<()> {
    let mut inbox = lock(&inner.app.inbox);
    let target = server::unique_path(dir, &f.name);
    fs::rename(&f.part, &target).context("can't save the file")?;
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    inbox.push(ReceivedFile {
        name,
        path: target,
        size: f.done,
        from: from.into(),
        at: SystemTime::now(),
        text: None,
    });
    drop(inbox);
    lock(&inner.app.transfers).remove(&f.transfer_id);
    inner.repaint();
    Ok(())
}

fn remove_request(inner: &Inner, id: u64) {
    lock(&inner.ui.requests).retain(|r| r.id != id);
    inner.repaint();
}
