//! Device key handling, done entirely in Rust so the private key never reaches the webview.
//!
//! - `generate_device_key` creates the P-256 key used for the relay E2EE and for sealed
//!   Inbox alerts. The private JWK goes straight to the keychain; only the raw public key
//!   (base64url, 65 bytes uncompressed) is sent to Cloud or the relay.
//! - `open_alert` is the Rust port of `openAlert` in `protocol/src/alerts.ts`:
//!   ephemeral ECDH P-256 -> HKDF-SHA-256 -> AES-256-GCM,
//!   blob = base64url(65-byte ephemeral public key | 12-byte IV | ciphertext + tag).

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hkdf::Hkdf;
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use rand_core::OsRng;
use sha2::Sha256;

const PUB_BYTES: usize = 65;
const IV_BYTES: usize = 12;
const TAG_BYTES: usize = 16;

pub struct DeviceKey {
    /// Raw uncompressed public key, base64url without padding.
    pub public_key: String,
    /// Private key as a JWK string (`kty`, `crv`, `x`, `y`, `d`), for the keychain only.
    pub private_jwk: String,
}

pub fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).ok()
}

fn jwk_for(secret: &SecretKey) -> String {
    let point = secret.public_key().to_encoded_point(false);
    let bytes = point.as_bytes();
    serde_json::json!({
        "kty": "EC",
        "crv": "P-256",
        "x": b64url(&bytes[1..33]),
        "y": b64url(&bytes[33..65]),
        "d": b64url(&secret.to_bytes()),
        "ext": true,
        "key_ops": ["deriveBits"],
    })
    .to_string()
}

pub fn generate_device_key() -> DeviceKey {
    let secret = SecretKey::random(&mut OsRng);
    let public = secret.public_key().to_encoded_point(false);
    DeviceKey {
        public_key: b64url(public.as_bytes()),
        private_jwk: jwk_for(&secret),
    }
}

/// Reads the `d` member of a P-256 private JWK (as stored by this app or by older
/// WebCrypto-based versions).
pub fn secret_from_jwk(jwk: &str) -> Result<SecretKey, String> {
    let value: serde_json::Value =
        serde_json::from_str(jwk).map_err(|_| "invalid private key".to_string())?;
    if value.get("crv").and_then(|v| v.as_str()) != Some("P-256") {
        return Err("invalid private key".to_string());
    }
    let d = value
        .get("d")
        .and_then(|v| v.as_str())
        .and_then(b64url_decode)
        .ok_or_else(|| "invalid private key".to_string())?;
    SecretKey::from_slice(&d).map_err(|_| "invalid private key".to_string())
}

fn derive_aes_key(shared: &[u8], device_id: &str, session_id: &str) -> [u8; 32] {
    let hk = Hkdf::<Sha256>::new(Some(session_id.as_bytes()), shared);
    let mut okm = [0u8; 32];
    let info = format!("unstuck/notify/1|{device_id}");
    // 32 bytes is always a valid HKDF-SHA-256 output length.
    hk.expand(info.as_bytes(), &mut okm).expect("hkdf length");
    okm
}

fn aad(session_id: &str, device_id: &str) -> String {
    format!("unstuck/notify/1|{session_id}|{device_id}")
}

/// The decrypted alert payload, or `None` when the blob was not sealed to this key,
/// device and session (or is malformed).
pub fn open_alert(
    secret: &SecretKey,
    device_id: &str,
    session_id: &str,
    blob: &str,
) -> Option<serde_json::Value> {
    let raw = b64url_decode(blob)?;
    if raw.len() < PUB_BYTES + IV_BYTES + TAG_BYTES {
        return None;
    }
    let eph = PublicKey::from_sec1_bytes(&raw[..PUB_BYTES]).ok()?;
    let shared = p256::ecdh::diffie_hellman(secret.to_nonzero_scalar(), eph.as_affine());
    let key = derive_aes_key(&shared.raw_secret_bytes()[..], device_id, session_id);
    let cipher = Aes256Gcm::new_from_slice(&key).ok()?;
    let aad = aad(session_id, device_id);
    let iv: [u8; IV_BYTES] = raw[PUB_BYTES..PUB_BYTES + IV_BYTES].try_into().ok()?;
    let pt = cipher
        .decrypt(
            &Nonce::from(iv),
            Payload {
                msg: &raw[PUB_BYTES + IV_BYTES..],
                aad: aad.as_bytes(),
            },
        )
        .ok()?;
    let value: serde_json::Value = serde_json::from_slice(&pt).ok()?;
    value.is_object().then_some(value)
}

#[cfg(test)]
pub fn seal_alert(
    public: &PublicKey,
    device_id: &str,
    session_id: &str,
    payload: &serde_json::Value,
) -> String {
    let eph = SecretKey::random(&mut OsRng);
    let shared = p256::ecdh::diffie_hellman(eph.to_nonzero_scalar(), public.as_affine());
    let key = derive_aes_key(&shared.raw_secret_bytes()[..], device_id, session_id);
    let cipher = Aes256Gcm::new_from_slice(&key).unwrap();
    let iv = [7u8; IV_BYTES];
    let aad = aad(session_id, device_id);
    let ct = cipher
        .encrypt(
            &Nonce::from(iv),
            Payload {
                msg: payload.to_string().as_bytes(),
                aad: aad.as_bytes(),
            },
        )
        .unwrap();
    let mut out = eph.public_key().to_encoded_point(false).as_bytes().to_vec();
    out.extend_from_slice(&iv);
    out.extend_from_slice(&ct);
    b64url(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_key_round_trips_through_jwk() {
        let key = generate_device_key();
        let raw = b64url_decode(&key.public_key).unwrap();
        assert_eq!(raw.len(), 65);
        assert_eq!(raw[0], 4);
        let secret = secret_from_jwk(&key.private_jwk).unwrap();
        assert_eq!(
            secret.public_key().to_encoded_point(false).as_bytes(),
            raw.as_slice()
        );
        let jwk: serde_json::Value = serde_json::from_str(&key.private_jwk).unwrap();
        assert_eq!(jwk["kty"], "EC");
        assert_eq!(jwk["crv"], "P-256");
    }

    #[test]
    fn secret_from_jwk_rejects_bad_input() {
        assert!(secret_from_jwk("not json").is_err());
        assert!(secret_from_jwk(r#"{"crv":"P-384","d":"AA"}"#).is_err());
        assert!(secret_from_jwk(r#"{"crv":"P-256"}"#).is_err());
        assert!(secret_from_jwk(r#"{"crv":"P-256","d":"AA"}"#).is_err());
    }

    #[test]
    fn open_alert_round_trip_and_binding() {
        let secret = SecretKey::random(&mut OsRng);
        let payload = serde_json::json!({ "t": "takeover", "k": "x", "reason": "captcha", "site": "a.example", "expiresAt": 1 });
        let blob = seal_alert(&secret.public_key(), "dev1", "sess1", &payload);
        assert_eq!(open_alert(&secret, "dev1", "sess1", &blob), Some(payload));
        assert_eq!(open_alert(&secret, "dev2", "sess1", &blob), None);
        assert_eq!(open_alert(&secret, "dev1", "sess2", &blob), None);
        let other = SecretKey::random(&mut OsRng);
        assert_eq!(open_alert(&other, "dev1", "sess1", &blob), None);
        assert_eq!(open_alert(&secret, "dev1", "sess1", "short"), None);
        assert_eq!(open_alert(&secret, "dev1", "sess1", "!!!"), None);
    }

    /// Blob sealed by `sealAlert` in protocol/src/alerts.ts (WebCrypto) to the JWK below.
    #[test]
    fn opens_alert_sealed_by_the_typescript_protocol() {
        let jwk = include_str!("../tests/fixtures/alert-jwk.json");
        let blob = include_str!("../tests/fixtures/alert-blob.txt").trim();
        let secret = secret_from_jwk(jwk).unwrap();
        let opened = open_alert(&secret, "dev_fixture", "sess_fixture", blob).expect("opens");
        assert_eq!(opened["site"], "bank.example");
        assert_eq!(opened["reason"], "2fa");
    }
}
