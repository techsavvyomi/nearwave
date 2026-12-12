//! One Quick Share connection: the plaintext handshake (UKEY2) in either role,
//! then an encrypted channel. A reader thread answers keep-alives and turns
//! incoming frames into [`Event`]s.

use std::collections::HashMap;
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use prost::Message;

use super::crypto::{self, KeyPair, Opener, Sealer, random_i64};
use super::proto::location::nearby::connections as nc;
use super::proto::securegcm;
use super::proto::sharing::nearby as sh;
use super::wire::{self, EndpointInfo, PayloadKind};
use crate::server::lock;

const NEXT_PROTOCOL: &str = "AES_256_CBC-HMAC_SHA256";
/// Bytes payloads only carry small protocol messages (and shared text).
const MAX_BYTES_PAYLOAD: i64 = 5 * 1024 * 1024;

/// Something that happened on a connection, or a choice made in the window.
pub enum Event {
    /// A protocol message from the peer.
    Sharing(sh::Frame),
    /// A finished bytes payload that is not a protocol message (shared text).
    Bytes { id: i64, data: Vec<u8> },
    FileChunk { id: i64, offset: i64, last: bool, body: Vec<u8> },
    /// The peer said goodbye.
    Disconnected,
    /// The socket closed or broke.
    Closed(String),
    /// The person accepted or declined in the window.
    Decision(bool),
    /// The person cancelled in the window.
    Cancel,
}

/// Sends frames; shared between the flow and the reader thread (for keep-alives).
pub struct Writer {
    stream: TcpStream,
    sealer: Option<Sealer>,
}

impl Writer {
    pub fn send(&mut self, frame: &nc::OfflineFrame) -> Result<()> {
        let bytes = frame.encode_to_vec();
        let data = match &mut self.sealer {
            Some(sealer) => sealer.seal(&bytes),
            None => bytes,
        };
        wire::write_frame(&mut self.stream, &data).context("connection lost")
    }

    /// Sends a protocol message the way Android does: the whole message, then an
    /// empty "last chunk" frame.
    pub fn send_sharing(&mut self, frame: &sh::Frame) -> Result<()> {
        self.send_bytes(random_i64(), frame.encode_to_vec())
    }

    pub fn send_bytes(&mut self, id: i64, data: Vec<u8>) -> Result<()> {
        let total = data.len() as i64;
        self.send(&wire::payload_chunk(id, PayloadKind::Bytes, total, 0, false, data))?;
        self.send(&wire::payload_chunk(id, PayloadKind::Bytes, total, total, true, Vec::new()))
    }

    /// Says goodbye and closes the socket (which also stops the reader thread).
    pub fn close(&mut self) {
        let _ = self.send(&wire::disconnection());
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

pub type SharedWriter = Arc<Mutex<Writer>>;

/// A connection after the handshake.
pub struct Secured {
    pub writer: SharedWriter,
    pub events: Receiver<Event>,
    /// For the window to send [`Event::Decision`] / [`Event::Cancel`].
    pub events_tx: Sender<Event>,
    pub pin: String,
    pub auth: Vec<u8>,
}

impl Secured {
    pub fn send_sharing(&self, frame: &sh::Frame) -> Result<()> {
        lock(&self.writer).send_sharing(frame)
    }

    pub fn close(&self) {
        lock(&self.writer).close();
    }

    /// Waits for the next event, decoding bytes payloads as protocol messages
    /// unless their ID is in `text_ids`.
    pub fn next(&self, timeout: Duration, text_ids: &[i64]) -> Result<Event> {
        match self.events.recv_timeout(timeout) {
            Ok(Event::Bytes { id, data }) if !text_ids.contains(&id) => {
                let frame = sh::Frame::decode(data.as_slice()).context("bad message from the other device")?;
                Ok(Event::Sharing(frame))
            }
            Ok(event) => Ok(event),
            Err(RecvTimeoutError::Timeout) => bail!("the other device stopped responding"),
            Err(RecvTimeoutError::Disconnected) => bail!("connection lost"),
        }
    }

    /// Waits for a protocol message of one type. Fails on cancel, goodbye, or timeout.
    pub fn expect(&self, kind: sh::v1_frame::FrameType, timeout: Duration) -> Result<sh::Frame> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.next(left.max(Duration::from_millis(1)), &[])? {
                Event::Sharing(frame) => match wire::sharing_type(&frame) {
                    Some(t) if t == kind => return Ok(frame),
                    Some(sh::v1_frame::FrameType::Cancel) => bail!("cancelled on the other device"),
                    _ => continue,
                },
                Event::Disconnected => bail!("the other device disconnected"),
                Event::Closed(why) => bail!("{why}"),
                Event::Cancel => bail!("cancelled"),
                _ => continue,
            }
        }
    }
}

fn plain_offline(stream: &mut TcpStream) -> Result<nc::OfflineFrame> {
    let data = wire::read_frame(stream).context("connection lost during setup")?;
    nc::OfflineFrame::decode(data.as_slice()).context("bad setup message")
}

/// Waits for the peer's plaintext connection response, skipping anything else.
fn read_connection_response(stream: &mut TcpStream) -> Result<nc::ConnectionResponseFrame> {
    for _ in 0..10 {
        let frame = plain_offline(stream)?;
        if wire::frame_type(&frame) == Some(nc::v1_frame::FrameType::ConnectionResponse) {
            return frame.v1.and_then(|v1| v1.connection_response).context("empty connection response");
        }
    }
    bail!("the other device never confirmed the connection")
}

fn ukey2(kind: securegcm::ukey2_message::Type, data: Vec<u8>) -> Vec<u8> {
    securegcm::Ukey2Message { message_type: Some(kind as i32), message_data: Some(data) }.encode_to_vec()
}

fn read_ukey2(stream: &mut TcpStream, kind: securegcm::ukey2_message::Type) -> Result<(Vec<u8>, Vec<u8>)> {
    let raw = wire::read_frame(stream).context("connection lost during key exchange")?;
    let msg = securegcm::Ukey2Message::decode(raw.as_slice()).context("bad key exchange message")?;
    if msg.message_type != Some(kind as i32) {
        bail!("unexpected key exchange message (type {:?})", msg.message_type);
    }
    let data = msg.message_data.context("empty key exchange message")?;
    Ok((raw, data))
}

/// We are receiving: the phone connected to us.
/// Returns the secured connection and who the phone says it is.
pub fn accept(mut stream: TcpStream) -> Result<(Secured, EndpointInfo)> {
    use securegcm::ukey2_message::Type;
    stream.set_nodelay(true).ok();
    stream.set_read_timeout(Some(Duration::from_secs(20))).ok();

    // 1. Connection request, with the phone's name and type.
    let request = plain_offline(&mut stream)?;
    ensure!(
        wire::frame_type(&request) == Some(nc::v1_frame::FrameType::ConnectionRequest),
        "expected a connection request"
    );
    let info = request
        .v1
        .and_then(|v1| v1.connection_request)
        .and_then(|r| r.endpoint_info)
        .and_then(|i| wire::parse_endpoint_info(&i))
        .context("the phone did not say who it is")?;

    // 2. UKEY2: client init -> server init -> client finish.
    let (client_init_raw, data) = read_ukey2(&mut stream, Type::ClientInit)?;
    let init = securegcm::Ukey2ClientInit::decode(data.as_slice())?;
    ensure!(init.version == Some(1), "unsupported key exchange version");
    ensure!(init.random.as_ref().is_some_and(|r| r.len() == 32), "bad key exchange random");
    ensure!(init.next_protocol.as_deref() == Some(NEXT_PROTOCOL), "unsupported encryption");
    let commitment = init
        .cipher_commitments
        .iter()
        .find(|c| c.handshake_cipher == Some(securegcm::Ukey2HandshakeCipher::P256Sha512 as i32))
        .and_then(|c| c.commitment.clone())
        .context("the phone does not offer P-256 key exchange")?;

    let keys = KeyPair::generate();
    let server_init = securegcm::Ukey2ServerInit {
        version: Some(1),
        random: Some(crypto::random_bytes(32)),
        handshake_cipher: Some(securegcm::Ukey2HandshakeCipher::P256Sha512 as i32),
        public_key: Some(keys.public_key_proto()),
    };
    let server_init_raw = ukey2(Type::ServerInit, server_init.encode_to_vec());
    wire::write_frame(&mut stream, &server_init_raw)?;

    let (finish_raw, data) = read_ukey2(&mut stream, Type::ClientFinish)?;
    ensure!(crypto::sha512(&finish_raw) == commitment, "key exchange commitment does not match");
    let finish = securegcm::Ukey2ClientFinished::decode(data.as_slice())?;
    let dh = keys.shared_secret(&finish.public_key.context("no public key from the phone")?)?;
    let session = crypto::derive_keys(&dh, &client_init_raw, &server_init_raw, true);

    // 3. Both sides confirm in plaintext; everything after is encrypted.
    read_connection_response(&mut stream)?;
    wire::write_frame(&mut stream, &wire::connection_response_accept().encode_to_vec())?;

    Ok((start_secure(stream, session)?, info))
}

/// We are sending: we connected to the phone.
pub fn connect(mut stream: TcpStream, endpoint_id: &[u8; 4], name: &str, info: Vec<u8>) -> Result<Secured> {
    use securegcm::ukey2_message::Type;
    stream.set_nodelay(true).ok();
    stream.set_read_timeout(Some(Duration::from_secs(20))).ok();

    wire::write_frame(&mut stream, &wire::connection_request(endpoint_id, name, info).encode_to_vec())?;

    // UKEY2: we commit to our "client finish" message up front.
    let keys = KeyPair::generate();
    let finish_raw = ukey2(
        Type::ClientFinish,
        securegcm::Ukey2ClientFinished { public_key: Some(keys.public_key_proto()) }.encode_to_vec(),
    );
    let init = securegcm::Ukey2ClientInit {
        version: Some(1),
        random: Some(crypto::random_bytes(32)),
        cipher_commitments: vec![securegcm::ukey2_client_init::CipherCommitment {
            handshake_cipher: Some(securegcm::Ukey2HandshakeCipher::P256Sha512 as i32),
            commitment: Some(crypto::sha512(&finish_raw)),
        }],
        next_protocol: Some(NEXT_PROTOCOL.into()),
    };
    let client_init_raw = ukey2(Type::ClientInit, init.encode_to_vec());
    wire::write_frame(&mut stream, &client_init_raw)?;

    let (server_init_raw, data) = read_ukey2(&mut stream, Type::ServerInit)?;
    let server_init = securegcm::Ukey2ServerInit::decode(data.as_slice())?;
    ensure!(server_init.version == Some(1), "unsupported key exchange version");
    ensure!(
        server_init.handshake_cipher == Some(securegcm::Ukey2HandshakeCipher::P256Sha512 as i32),
        "unsupported key exchange"
    );
    let dh = keys.shared_secret(&server_init.public_key.context("no public key from the phone")?)?;
    let session = crypto::derive_keys(&dh, &client_init_raw, &server_init_raw, false);

    wire::write_frame(&mut stream, &finish_raw)?;
    wire::write_frame(&mut stream, &wire::connection_response_accept().encode_to_vec())?;
    let response = read_connection_response(&mut stream)?;
    if response.response != Some(nc::connection_response_frame::ResponseStatus::Accept as i32) {
        bail!("the other device refused the connection");
    }
    start_secure(stream, session)
}

fn start_secure(stream: TcpStream, session: crypto::SessionKeys) -> Result<Secured> {
    // Transfers can sit idle while someone decides; keep-alives arrive every ~10 s.
    stream.set_read_timeout(Some(Duration::from_secs(60))).ok();
    let read_half = stream.try_clone()?;
    let writer = Arc::new(Mutex::new(Writer { stream, sealer: Some(Sealer::new(session.send)) }));
    let (tx, rx) = mpsc::channel();
    let opener = Opener::new(session.receive);
    let (w, t) = (writer.clone(), tx.clone());
    thread::Builder::new()
        .name("quickshare-read".into())
        .spawn(move || read_loop(read_half, opener, w, t))?;
    Ok(Secured { writer, events: rx, events_tx: tx, pin: session.pin, auth: session.auth })
}

fn read_loop(mut stream: TcpStream, mut opener: Opener, writer: SharedWriter, tx: Sender<Event>) {
    let mut buffers: HashMap<i64, Vec<u8>> = HashMap::new();
    let result = (|| -> Result<()> {
        loop {
            let raw = wire::read_frame(&mut stream)?;
            let frame = nc::OfflineFrame::decode(opener.open(&raw)?.as_slice())?;
            match wire::frame_type(&frame) {
                Some(nc::v1_frame::FrameType::KeepAlive) => {
                    lock(&writer).send(&wire::keep_alive(true))?;
                }
                Some(nc::v1_frame::FrameType::Disconnection) => {
                    let _ = tx.send(Event::Disconnected);
                    return Ok(());
                }
                Some(nc::v1_frame::FrameType::PayloadTransfer) => {
                    let transfer = frame.v1.and_then(|v| v.payload_transfer).context("empty payload")?;
                    let header = transfer.payload_header.context("payload without header")?;
                    let Some(chunk) = transfer.payload_chunk else { continue }; // control messages
                    let id = header.id.context("payload without id")?;
                    let last = chunk.flags.unwrap_or(0) & 1 == 1;
                    let offset = chunk.offset.unwrap_or(0);
                    let body = chunk.body.unwrap_or_default();
                    use nc::payload_transfer_frame::payload_header::PayloadType;
                    match header.r#type.and_then(|t| PayloadType::try_from(t).ok()) {
                        Some(PayloadType::Bytes) => {
                            if header.total_size.unwrap_or(0) > MAX_BYTES_PAYLOAD {
                                bail!("message too large");
                            }
                            let buffer = buffers.entry(id).or_default();
                            if offset as usize != buffer.len() {
                                bail!("message arrived out of order");
                            }
                            buffer.extend_from_slice(&body);
                            if last {
                                let data = buffers.remove(&id).unwrap_or_default();
                                if tx.send(Event::Bytes { id, data }).is_err() {
                                    return Ok(());
                                }
                            }
                        }
                        Some(PayloadType::File) => {
                            if tx.send(Event::FileChunk { id, offset, last, body }).is_err() {
                                return Ok(());
                            }
                        }
                        _ => {}
                    }
                }
                _ => {} // bandwidth upgrades and the like: not supported, ignored
            }
        }
    })();
    if let Err(e) = result {
        let _ = tx.send(Event::Closed(friendly(&e)));
    }
}

/// Turns low-level errors into something a person can read.
pub fn friendly(e: &anyhow::Error) -> String {
    if let Some(io) = e.downcast_ref::<std::io::Error>() {
        return match io.kind() {
            std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset => "connection closed".into(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => "the other device stopped responding".into(),
            _ => format!("network error: {io}"),
        };
    }
    format!("{e:#}")
}
