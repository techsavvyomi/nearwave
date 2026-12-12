//! Framing on the TCP socket, the mDNS name and "endpoint info" formats, and
//! builders for the protocol frames.

use std::io::{self, Read, Write};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::crypto::random_bytes;
use super::proto::location::nearby::connections as nc;
use super::proto::sharing::nearby as sh;

/// The mDNS service type: the first 6 bytes of SHA-256("NearbySharing").
pub const SERVICE_TYPE: &str = "_FC9F5ED42C8A._tcp.local.";
const SERVICE_ID_HASH: [u8; 3] = [0xFC, 0x9F, 0x5E];
const PCP: u8 = 0x23;
/// Largest frame we accept. Android's file chunks are well under this.
const MAX_FRAME: usize = 8 * 1024 * 1024;

// ---------------------------------------------------------------------------
// TCP framing: 4-byte big-endian length, then the message

pub fn read_frame(stream: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    stream.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("frame too large: {len} bytes")));
    }
    let mut data = vec![0u8; len];
    stream.read_exact(&mut data)?;
    Ok(data)
}

pub fn write_frame(stream: &mut impl Write, data: &[u8]) -> io::Result<()> {
    let mut out = Vec::with_capacity(data.len() + 4);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
    stream.write_all(&out)
}

// ---------------------------------------------------------------------------
// Device identity

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    Unknown,
    Phone,
    Tablet,
    Laptop,
}

impl DeviceKind {
    fn from_bits(bits: u8) -> Self {
        match bits {
            1 | 5 => Self::Phone, // 5 = foldable
            2 => Self::Tablet,
            3 => Self::Laptop,
            _ => Self::Unknown,
        }
    }
}

/// 4 random letters/digits that identify us on the network.
pub fn new_endpoint_id() -> [u8; 4] {
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let r = random_bytes(4);
    [0, 1, 2, 3].map(|i| ALPHABET[r[i] as usize % ALPHABET.len()])
}

/// The mDNS instance name: base64url of PCP, endpoint ID, service ID hash, two zero bytes.
pub fn service_instance_name(endpoint_id: &[u8; 4]) -> String {
    let mut bytes = vec![PCP];
    bytes.extend_from_slice(endpoint_id);
    bytes.extend_from_slice(&SERVICE_ID_HASH);
    bytes.extend_from_slice(&[0, 0]);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Reads the endpoint ID back out of an mDNS instance name, if it is a Quick Share one.
pub fn parse_instance_name(name: &str) -> Option<String> {
    let bytes = URL_SAFE_NO_PAD.decode(name.trim_end_matches('=')).ok()?;
    if bytes.len() < 10 || bytes[0] != PCP || bytes[5..8] != SERVICE_ID_HASH {
        return None;
    }
    String::from_utf8(bytes[1..5].to_vec()).ok()
}

/// "Endpoint info": who we are, shown on the phone (device type and name).
pub fn endpoint_info(name: &str, kind: DeviceKind) -> Vec<u8> {
    let bits: u8 = match kind {
        DeviceKind::Unknown => 0,
        DeviceKind::Phone => 1,
        DeviceKind::Tablet => 2,
        DeviceKind::Laptop => 3,
    };
    let mut out = vec![bits << 1];
    out.extend_from_slice(&random_bytes(16));
    let mut name = name.as_bytes().to_vec();
    name.truncate(255);
    out.push(name.len() as u8);
    out.extend_from_slice(&name);
    out
}

pub struct EndpointInfo {
    pub kind: DeviceKind,
    /// Missing when the phone hides its name (it may be inside the QR record instead).
    pub name: Option<String>,
    /// TLV type 1: present when the phone was woken up by a QR code.
    pub qr_record: Option<Vec<u8>>,
}

pub fn parse_endpoint_info(data: &[u8]) -> Option<EndpointInfo> {
    if data.len() < 17 {
        return None;
    }
    let visible = data[0] & 0x10 == 0;
    let kind = DeviceKind::from_bits((data[0] >> 1) & 0x07);
    let mut offset = 17;
    let mut name = None;
    if visible {
        let len = *data.get(17)? as usize;
        let bytes = data.get(18..18 + len)?;
        name = Some(String::from_utf8_lossy(bytes).into_owned());
        offset = 18 + len;
    }
    let mut qr_record = None;
    while data.len() >= offset + 2 {
        let (kind, len) = (data[offset], data[offset + 1] as usize);
        offset += 2;
        let Some(value) = data.get(offset..offset + len) else { break };
        if kind == 1 {
            qr_record = Some(value.to_vec());
        }
        offset += len;
    }
    Some(EndpointInfo { kind, name, qr_record })
}

pub fn encode_txt(info: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(info)
}

pub fn decode_txt(value: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(value.trim_end_matches('=')).ok()
}

// ---------------------------------------------------------------------------
// Connection-layer ("offline") frames

fn offline(kind: nc::v1_frame::FrameType, fill: impl FnOnce(&mut nc::V1Frame)) -> nc::OfflineFrame {
    let mut v1 = nc::V1Frame { r#type: Some(kind as i32), ..Default::default() };
    fill(&mut v1);
    nc::OfflineFrame { version: Some(nc::offline_frame::Version::V1 as i32), v1: Some(v1) }
}

pub fn frame_type(frame: &nc::OfflineFrame) -> Option<nc::v1_frame::FrameType> {
    frame.v1.as_ref()?.r#type.and_then(|t| nc::v1_frame::FrameType::try_from(t).ok())
}

pub fn connection_request(endpoint_id: &[u8; 4], name: &str, info: Vec<u8>) -> nc::OfflineFrame {
    offline(nc::v1_frame::FrameType::ConnectionRequest, |v1| {
        v1.connection_request = Some(nc::ConnectionRequestFrame {
            endpoint_id: Some(String::from_utf8_lossy(endpoint_id).into_owned()),
            endpoint_name: Some(name.to_owned()),
            endpoint_info: Some(info),
            mediums: vec![nc::connection_request_frame::Medium::WifiLan as i32],
            ..Default::default()
        });
    })
}

#[allow(deprecated)] // `status` is deprecated but Android still reads it
pub fn connection_response_accept() -> nc::OfflineFrame {
    offline(nc::v1_frame::FrameType::ConnectionResponse, |v1| {
        v1.connection_response = Some(nc::ConnectionResponseFrame {
            status: Some(0),
            response: Some(nc::connection_response_frame::ResponseStatus::Accept as i32),
            os_info: Some(nc::OsInfo { r#type: Some(nc::os_info::OsType::Apple as i32) }),
            ..Default::default()
        });
    })
}

pub fn keep_alive(ack: bool) -> nc::OfflineFrame {
    offline(nc::v1_frame::FrameType::KeepAlive, |v1| {
        v1.keep_alive = Some(nc::KeepAliveFrame { ack: Some(ack), ..Default::default() });
    })
}

pub fn disconnection() -> nc::OfflineFrame {
    offline(nc::v1_frame::FrameType::Disconnection, |v1| {
        v1.disconnection = Some(Default::default());
    })
}

#[derive(Clone, Copy)]
pub enum PayloadKind {
    Bytes,
    File,
}

pub fn payload_chunk(id: i64, kind: PayloadKind, total: i64, offset: i64, last: bool, body: Vec<u8>) -> nc::OfflineFrame {
    use nc::payload_transfer_frame as pt;
    let kind = match kind {
        PayloadKind::Bytes => pt::payload_header::PayloadType::Bytes,
        PayloadKind::File => pt::payload_header::PayloadType::File,
    };
    offline(nc::v1_frame::FrameType::PayloadTransfer, |v1| {
        v1.payload_transfer = Some(nc::PayloadTransferFrame {
            packet_type: Some(pt::PacketType::Data as i32),
            payload_header: Some(pt::PayloadHeader {
                id: Some(id),
                r#type: Some(kind as i32),
                total_size: Some(total),
                is_sensitive: Some(false),
                ..Default::default()
            }),
            payload_chunk: Some(pt::PayloadChunk {
                flags: Some(if last { 1 } else { 0 }),
                offset: Some(offset),
                body: if body.is_empty() { None } else { Some(body) },
                ..Default::default()
            }),
            ..Default::default()
        });
    })
}

// ---------------------------------------------------------------------------
// Sharing frames (carried inside bytes payloads)

fn sharing(kind: sh::v1_frame::FrameType, fill: impl FnOnce(&mut sh::V1Frame)) -> sh::Frame {
    let mut v1 = sh::V1Frame { r#type: Some(kind as i32), ..Default::default() };
    fill(&mut v1);
    sh::Frame { version: Some(sh::frame::Version::V1 as i32), v1: Some(v1) }
}

pub fn sharing_type(frame: &sh::Frame) -> Option<sh::v1_frame::FrameType> {
    frame.v1.as_ref()?.r#type.and_then(|t| sh::v1_frame::FrameType::try_from(t).ok())
}

pub fn paired_key_encryption(qr_signature: Option<Vec<u8>>) -> sh::Frame {
    sharing(sh::v1_frame::FrameType::PairedKeyEncryption, |v1| {
        v1.paired_key_encryption = Some(sh::PairedKeyEncryptionFrame {
            // Only meaningful with Google accounts; random values are accepted.
            secret_id_hash: Some(random_bytes(6)),
            signed_data: Some(random_bytes(72)),
            qr_code_handshake_data: qr_signature,
            ..Default::default()
        });
    })
}

pub fn paired_key_result() -> sh::Frame {
    sharing(sh::v1_frame::FrameType::PairedKeyResult, |v1| {
        v1.paired_key_result = Some(sh::PairedKeyResultFrame {
            status: Some(sh::paired_key_result_frame::Status::Unable as i32),
            ..Default::default()
        });
    })
}

pub fn response(status: sh::connection_response_frame::Status) -> sh::Frame {
    sharing(sh::v1_frame::FrameType::Response, |v1| {
        v1.connection_response = Some(sh::ConnectionResponseFrame { status: Some(status as i32), ..Default::default() });
    })
}

pub fn cancel() -> sh::Frame {
    sharing(sh::v1_frame::FrameType::Cancel, |_| {})
}

pub fn introduction(files: Vec<sh::FileMetadata>) -> sh::Frame {
    sharing(sh::v1_frame::FrameType::Introduction, |v1| {
        v1.introduction = Some(sh::IntroductionFrame { file_metadata: files, ..Default::default() });
    })
}

/// MIME type and Quick Share file category for a file name.
pub fn file_type(name: &str) -> (&'static str, sh::file_metadata::Type) {
    use sh::file_metadata::Type;
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" => ("image/jpeg", Type::Image),
        "png" => ("image/png", Type::Image),
        "gif" => ("image/gif", Type::Image),
        "webp" => ("image/webp", Type::Image),
        "heic" => ("image/heic", Type::Image),
        "mp4" | "m4v" => ("video/mp4", Type::Video),
        "mov" => ("video/quicktime", Type::Video),
        "mkv" => ("video/x-matroska", Type::Video),
        "mp3" => ("audio/mpeg", Type::Audio),
        "m4a" => ("audio/mp4", Type::Audio),
        "wav" => ("audio/wav", Type::Audio),
        "pdf" => ("application/pdf", Type::Document),
        "txt" => ("text/plain", Type::Document),
        "doc" => ("application/msword", Type::Document),
        "docx" => ("application/vnd.openxmlformats-officedocument.wordprocessingml.document", Type::Document),
        "xls" => ("application/vnd.ms-excel", Type::Document),
        "xlsx" => ("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", Type::Document),
        "ppt" => ("application/vnd.ms-powerpoint", Type::Document),
        "pptx" => ("application/vnd.openxmlformats-officedocument.presentationml.presentation", Type::Document),
        "zip" => ("application/zip", Type::Unknown),
        "apk" => ("application/vnd.android.package-archive", Type::AndroidApp),
        "vcf" => ("text/vcard", Type::ContactCard),
        _ => ("application/octet-stream", Type::Unknown),
    }
}

/// Makes a name safe to show on Android (no path separators or reserved characters).
pub fn clean_outgoing_name(name: &str) -> String {
    name.chars()
        .map(|c| if "/\\?%*:|\"<>=".contains(c) { '_' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_info_round_trip() {
        let id = *b"a1Z9";
        let name = service_instance_name(&id);
        assert_eq!(name.len(), 14);
        assert_eq!(parse_instance_name(&name).as_deref(), Some("a1Z9"));
        assert_eq!(parse_instance_name("hello"), None);

        let info = endpoint_info("Alex’s MacBook Air", DeviceKind::Laptop);
        let parsed = parse_endpoint_info(&decode_txt(&encode_txt(&info)).unwrap()).unwrap();
        assert_eq!(parsed.kind, DeviceKind::Laptop);
        assert_eq!(parsed.name.as_deref(), Some("Alex’s MacBook Air"));
        assert!(parsed.qr_record.is_none());

        // A hidden phone with a QR record: visibility bit set, no name, TLV type 1.
        let mut hidden = vec![0x10 | (1 << 1)];
        hidden.extend_from_slice(&[9; 16]);
        hidden.extend_from_slice(&[1, 3, 7, 8, 9]);
        let parsed = parse_endpoint_info(&hidden).unwrap();
        assert_eq!(parsed.kind, DeviceKind::Phone);
        assert!(parsed.name.is_none());
        assert_eq!(parsed.qr_record.as_deref(), Some(&[7, 8, 9][..]));
    }
}
