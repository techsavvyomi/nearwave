//! Cryptography for Quick Share: the UKEY2 key exchange, the encrypted
//! "SecureMessage" envelope, the 4-digit PIN, and the Quick Share QR code key.

use std::fs::File;
use std::io::Read;

use aes::Aes256;
use aes_gcm::{Aes128Gcm, KeyInit as _, aead::{Aead, Payload}};
use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};
use prost::Message;
use sha2::{Digest, Sha256};

use super::proto::{securegcm, securemessage};

type HmacSha256 = Hmac<Sha256>;

/// SHA-256("D2D")
const D2D_SALT: [u8; 32] = [
    0x82, 0xAA, 0x55, 0xA0, 0xD3, 0x97, 0xF8, 0x83, 0x46, 0xCA, 0x1C, 0xEE, 0x8D, 0x39, 0x09, 0xB9,
    0x5F, 0x13, 0xFA, 0x7D, 0xEB, 0x1D, 0x4A, 0xB3, 0x83, 0x76, 0xB8, 0x25, 0x6D, 0xA8, 0x55, 0x10,
];

// ---------------------------------------------------------------------------
// Randomness

pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut out = vec![0u8; n];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut out))
        .expect("the system random source is unavailable");
    out
}

pub fn random_i64() -> i64 {
    i64::from_le_bytes(random_bytes(8).try_into().unwrap())
}

// ---------------------------------------------------------------------------
// Keys

fn hkdf(salt: &[u8], ikm: &[u8], info: &[u8], len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    Hkdf::<Sha256>::new(Some(salt), ikm)
        .expand(info, &mut out)
        .expect("HKDF output length is valid");
    out
}

fn new_secret_key() -> SecretKey {
    loop {
        if let Ok(key) = SecretKey::from_slice(&random_bytes(32)) {
            return key;
        }
    }
}

/// Big-endian bytes as Java's `BigInteger.toByteArray()` writes them: a leading
/// zero is added when the top bit is set, or Android would read a negative number.
fn signed_be(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(33);
    if bytes.first().is_some_and(|b| b & 0x80 != 0) {
        out.push(0);
    }
    out.extend_from_slice(bytes);
    out
}

/// The reverse of [`signed_be`]: exactly 32 bytes.
fn unsigned_32(bytes: &[u8]) -> Result<[u8; 32]> {
    let trimmed: &[u8] = {
        let start = bytes.iter().position(|b| *b != 0).unwrap_or(bytes.len());
        &bytes[start..]
    };
    ensure!(trimmed.len() <= 32, "public key coordinate too long");
    let mut out = [0u8; 32];
    out[32 - trimmed.len()..].copy_from_slice(trimmed);
    Ok(out)
}

/// An ephemeral P-256 key pair for one connection.
pub struct KeyPair {
    secret: SecretKey,
}

impl KeyPair {
    pub fn generate() -> Self {
        Self { secret: new_secret_key() }
    }

    /// Our public key in the protobuf form the other side expects.
    pub fn public_key_proto(&self) -> Vec<u8> {
        let point = self.secret.public_key().to_sec1_point(false);
        let key = securemessage::GenericPublicKey {
            r#type: securemessage::PublicKeyType::EcP256 as i32,
            ec_p256_public_key: Some(securemessage::EcP256PublicKey {
                x: signed_be(point.x().expect("uncompressed point")),
                y: signed_be(point.y().expect("uncompressed point")),
            }),
            ..Default::default()
        };
        key.encode_to_vec()
    }

    /// ECDH with the peer's public key (protobuf form), returning SHA-256 of the shared X.
    pub fn shared_secret(&self, peer_key_proto: &[u8]) -> Result<[u8; 32]> {
        let key = securemessage::GenericPublicKey::decode(peer_key_proto).context("bad public key")?;
        let ec = key.ec_p256_public_key.context("public key is not P-256")?;
        let mut sec1 = Vec::with_capacity(65);
        sec1.push(0x04);
        sec1.extend_from_slice(&unsigned_32(&ec.x)?);
        sec1.extend_from_slice(&unsigned_32(&ec.y)?);
        let peer = PublicKey::from_sec1_bytes(&sec1).map_err(|_| anyhow!("public key is not on the curve"))?;
        let shared = p256::elliptic_curve::ecdh::diffie_hellman(self.secret.to_nonzero_scalar(), peer.as_affine());
        Ok(Sha256::digest(shared.raw_secret_bytes()).into())
    }
}

/// Keys for one direction of the encrypted channel.
#[derive(Clone)]
pub struct DirectionKeys {
    enc: [u8; 32],
    mac: [u8; 32],
}

/// Everything the UKEY2 exchange produces.
pub struct SessionKeys {
    /// Signed for QR code transfers, and turned into the PIN.
    pub auth: Vec<u8>,
    pub pin: String,
    pub send: DirectionKeys,
    pub receive: DirectionKeys,
}

/// UKEY2 key derivation. `client_init` and `server_init` are the raw serialized
/// UKEY2 messages (without the length prefix).
pub fn derive_keys(dh: &[u8; 32], client_init: &[u8], server_init: &[u8], we_are_server: bool) -> SessionKeys {
    let info = [client_init, server_init].concat();
    let auth = hkdf(b"UKEY2 v1 auth", dh, &info, 32);
    let next = hkdf(b"UKEY2 v1 next", dh, &info, 32);

    let d2d_client = hkdf(&D2D_SALT, &next, b"client", 32);
    let d2d_server = hkdf(&D2D_SALT, &next, b"server", 32);
    let sm_salt = Sha256::digest(b"SecureMessage");
    let keys_for = |d2d: &[u8]| DirectionKeys {
        enc: hkdf(&sm_salt, d2d, b"ENC:2", 32).try_into().unwrap(),
        mac: hkdf(&sm_salt, d2d, b"SIG:1", 32).try_into().unwrap(),
    };
    let (client, server) = (keys_for(&d2d_client), keys_for(&d2d_server));
    let (send, receive) = if we_are_server { (server, client) } else { (client, server) };
    SessionKeys { pin: pin_code(&auth), auth, send, receive }
}

/// The 4-digit code both screens show, so people can check they're talking to each other.
pub fn pin_code(auth: &[u8]) -> String {
    let mut hash: i64 = 0;
    let mut multiplier: i64 = 1;
    for &byte in auth {
        hash = (hash + (byte as i8) as i64 * multiplier) % 9973;
        multiplier = (multiplier * 31) % 9973;
    }
    format!("{:04}", hash.abs())
}

pub fn sha512(data: &[u8]) -> Vec<u8> {
    sha2::Sha512::digest(data).to_vec()
}

// ---------------------------------------------------------------------------
// SecureMessage: AES-256-CBC + HMAC-SHA256 around each frame

/// Encrypts outgoing frames.
pub struct Sealer {
    keys: DirectionKeys,
    sequence: i32,
}

impl Sealer {
    pub fn new(keys: DirectionKeys) -> Self {
        Self { keys, sequence: 0 }
    }

    /// Wraps a serialized offline frame into a serialized SecureMessage.
    pub fn seal(&mut self, frame: &[u8]) -> Vec<u8> {
        self.sequence += 1;
        let d2d = securegcm::DeviceToDeviceMessage {
            message: Some(frame.to_vec()),
            sequence_number: Some(self.sequence),
        }
        .encode_to_vec();

        let iv = random_bytes(16);
        let body = cbc::Encryptor::<Aes256>::new_from_slices(&self.keys.enc, &iv)
            .expect("key and IV sizes are fixed")
            .encrypt_padded_vec::<Pkcs7>(&d2d);
        let metadata = securegcm::GcmMetadata {
            r#type: securegcm::Type::DeviceToDeviceMessage as i32,
            version: Some(1),
        };
        let header_and_body = securemessage::HeaderAndBody {
            header: securemessage::Header {
                signature_scheme: securemessage::SigScheme::HmacSha256 as i32,
                encryption_scheme: securemessage::EncScheme::Aes256Cbc as i32,
                iv: Some(iv),
                public_metadata: Some(metadata.encode_to_vec()),
                ..Default::default()
            },
            body,
        }
        .encode_to_vec();

        let mut mac = HmacSha256::new_from_slice(&self.keys.mac).expect("any key size works");
        mac.update(&header_and_body);
        securemessage::SecureMessage {
            header_and_body,
            signature: mac.finalize().into_bytes().to_vec(),
        }
        .encode_to_vec()
    }
}

/// Checks and decrypts incoming frames.
pub struct Opener {
    keys: DirectionKeys,
    sequence: i32,
}

impl Opener {
    pub fn new(keys: DirectionKeys) -> Self {
        Self { keys, sequence: 0 }
    }

    /// Unwraps a serialized SecureMessage into a serialized offline frame.
    pub fn open(&mut self, message: &[u8]) -> Result<Vec<u8>> {
        let message = securemessage::SecureMessage::decode(message).context("not a secure message")?;
        let mut mac = HmacSha256::new_from_slice(&self.keys.mac).expect("any key size works");
        mac.update(&message.header_and_body);
        mac.verify_slice(&message.signature).map_err(|_| anyhow!("message signature does not match"))?;

        let hb = securemessage::HeaderAndBody::decode(message.header_and_body.as_slice())?;
        let iv = hb.header.iv.context("message has no IV")?;
        let plain = cbc::Decryptor::<Aes256>::new_from_slices(&self.keys.enc, &iv)
            .map_err(|_| anyhow!("bad IV length"))?
            .decrypt_padded_vec::<Pkcs7>(&hb.body)
            .map_err(|_| anyhow!("message could not be decrypted"))?;
        let d2d = securegcm::DeviceToDeviceMessage::decode(plain.as_slice())?;

        self.sequence += 1;
        let got = d2d.sequence_number.context("message has no sequence number")?;
        if got != self.sequence {
            bail!("message out of order: expected {}, got {got}", self.sequence);
        }
        d2d.message.context("empty message")
    }
}

// ---------------------------------------------------------------------------
// Quick Share QR code
//
// Scanning `https://quickshare.google/qrcode#key=...` makes an Android phone advertise
// itself with a token derived from the key, so the Mac can find it without Bluetooth.
// Signing the session's auth key with the QR key lets the phone skip its accept prompt.

pub struct QrKey {
    signing: SigningKey,
    pub url: String,
    pub advertising_token: Vec<u8>,
    name_key: Vec<u8>,
}

impl QrKey {
    pub fn generate() -> Self {
        let secret = new_secret_key();
        // Version bytes 0, 0, then the compressed point (0x02/0x03 tag + X).
        let mut key = vec![0u8, 0];
        key.extend_from_slice(secret.public_key().to_sec1_point(true).as_bytes());
        let advertising_token = hkdf(&[], &key, b"advertisingContext", 16);
        let name_key = hkdf(&[], &key, b"encryptionKey", 16);
        Self {
            signing: SigningKey::from(&secret),
            url: format!("https://quickshare.google/qrcode#key={}", URL_SAFE_NO_PAD.encode(&key)),
            advertising_token,
            name_key,
        }
    }

    /// The `qr_code_handshake_data` for this session: an ECDSA signature (r || s) of the auth key.
    pub fn sign(&self, auth: &[u8]) -> Vec<u8> {
        let signature: Signature = self.signing.sign(auth);
        signature.to_bytes().to_vec()
    }

    /// Checks a phone's QR record. `None` if it was not made from this code,
    /// `Some(name)` if it was; the name is only there when the phone hides it.
    pub fn check(&self, record: &[u8]) -> Option<Option<String>> {
        if record == self.advertising_token.as_slice() {
            return Some(None);
        }
        if record.len() <= 28 {
            return None;
        }
        // Hidden phones send their name encrypted: 12-byte nonce, ciphertext, 16-byte tag.
        let (nonce, sealed) = record.split_at(12);
        let cipher = Aes128Gcm::new_from_slice(&self.name_key).ok()?;
        let nonce = aes_gcm::Nonce::try_from(nonce).ok()?;
        let name = cipher
            .decrypt(&nonce, Payload { msg: sealed, aad: &self.advertising_token })
            .ok()?;
        Some(Some(String::from_utf8(name).ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{VerifyingKey, signature::Verifier};

    #[test]
    fn both_sides_derive_the_same_keys() {
        let (client, server) = (KeyPair::generate(), KeyPair::generate());
        let a = client.shared_secret(&server.public_key_proto()).unwrap();
        let b = server.shared_secret(&client.public_key_proto()).unwrap();
        assert_eq!(a, b);
        let c = derive_keys(&a, b"init", b"server", false);
        let s = derive_keys(&b, b"init", b"server", true);
        assert_eq!(c.pin, s.pin);
        assert_eq!(c.pin.len(), 4);

        let mut sealer = Sealer::new(c.send.clone());
        let mut opener = Opener::new(s.receive.clone());
        for msg in [&b"hello"[..], &[0u8; 5000][..], b""] {
            assert_eq!(opener.open(&sealer.seal(msg)).unwrap(), msg);
        }
        // Wrong direction keys must fail.
        let mut wrong = Opener::new(c.send.clone());
        let mut s2 = Sealer::new(s.send.clone());
        assert!(wrong.open(&s2.seal(b"x")).is_err());
    }

    #[test]
    fn pin_matches_reference_algorithm() {
        // All-zero key gives 0000; a byte of 0xFF counts as -1.
        assert_eq!(pin_code(&[0u8; 32]), "0000");
        assert_eq!(pin_code(&[0xFF]), "0001");
        assert_eq!(pin_code(&[5, 1]), "0036");
    }

    #[test]
    fn coordinates_round_trip_like_java() {
        assert_eq!(signed_be(&[0x80, 1]), vec![0, 0x80, 1]);
        assert_eq!(signed_be(&[0x7F, 1]), vec![0x7F, 1]);
        let mut short = [0u8; 32];
        short[31] = 9;
        assert_eq!(unsigned_32(&[0, 9]).unwrap(), short);
    }

    #[test]
    fn qr_code_key_works() {
        let qr = QrKey::generate();
        assert!(qr.url.starts_with("https://quickshare.google/qrcode#key="));
        let key = URL_SAFE_NO_PAD.decode(qr.url.split("key=").nth(1).unwrap()).unwrap();
        assert_eq!(key.len(), 35);
        assert!(matches!(key[2], 2 | 3));
        assert_eq!(qr.check(&qr.advertising_token), Some(None));
        assert_eq!(qr.check(&[1; 16]), None);

        // A hidden phone encrypts its name with the key from the code.
        let cipher = Aes128Gcm::new_from_slice(&qr.name_key).unwrap();
        let nonce = [7u8; 12];
        let sealed = cipher
            .encrypt(&aes_gcm::Nonce::try_from(&nonce[..]).unwrap(), Payload { msg: b"Pixel", aad: &qr.advertising_token })
            .unwrap();
        let record = [&nonce[..], &sealed].concat();
        assert_eq!(qr.check(&record), Some(Some("Pixel".into())));

        // The phone checks our signature against the public key in the code.
        let verifying = VerifyingKey::from_sec1_bytes(&key[2..]).unwrap();
        let signature = Signature::from_slice(&qr.sign(b"auth")).unwrap();
        assert!(verifying.verify(b"auth", &signature).is_ok());
    }
}
