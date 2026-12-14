//! Encryption of secrets at rest (TOTP keys) and random tokens.
//!
//! The key is derived from `AUTH_SECRET` (`install_secret`, called by the
//! server at startup and by tests): `SHA-256("planio-security-v1" || secret)`.
//! Values are XChaCha20-Poly1305 with a random 192-bit nonce, stored as
//! `v1:<base64(nonce || ciphertext)>`. Rotating `AUTH_SECRET` makes stored
//! TOTP secrets unreadable (affected users then sign in with a recovery code
//! and enroll again).

use std::sync::OnceLock;

use base64::{Engine, engine::general_purpose::STANDARD};
use chacha20poly1305::{
    Key, XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit},
};
use sha2::{Digest, Sha256};

use crate::{Error, Result};

static KEY: OnceLock<[u8; 32]> = OnceLock::new();

/// Derive the encryption key from the server secret (first call wins).
pub fn install_secret(auth_secret: &[u8]) {
    KEY.get_or_init(|| {
        let mut h = Sha256::new();
        h.update(b"planio-security-v1");
        h.update(auth_secret);
        h.finalize().into()
    });
}

fn cipher() -> Result<XChaCha20Poly1305> {
    let key = KEY
        .get()
        .ok_or_else(|| Error::Internal("security key not installed".into()))?;
    Ok(XChaCha20Poly1305::new(&Key::from(*key)))
}

/// Random bytes from the OS.
pub fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|e| Error::Internal(format!("rng: {e}")))?;
    Ok(bytes)
}

/// A 256-bit random token, hex encoded.
pub fn random_token() -> Result<String> {
    Ok(hex::encode(random_bytes::<32>()?))
}

/// SHA-256, hex encoded.
pub fn sha256_hex(input: &str) -> String {
    hex::encode(Sha256::digest(input.as_bytes()))
}

/// Constant-time equality (see `repo::access::constant_time_eq`).
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    crate::repo::access::constant_time_eq(a, b)
}

pub fn encrypt(plain: &[u8]) -> Result<String> {
    let nonce = random_bytes::<24>()?;
    let ct = cipher()?
        .encrypt(&XNonce::from(nonce), plain)
        .map_err(|_| Error::Internal("encrypt".into()))?;
    let mut out = nonce.to_vec();
    out.extend_from_slice(&ct);
    Ok(format!("v1:{}", STANDARD.encode(out)))
}

pub fn decrypt(stored: &str) -> Result<Vec<u8>> {
    let raw = stored
        .strip_prefix("v1:")
        .and_then(|b| STANDARD.decode(b).ok())
        .filter(|b| b.len() > 24)
        .ok_or_else(|| Error::Internal("malformed secret".into()))?;
    let (nonce, ct) = raw.split_at(24);
    let nonce: [u8; 24] = nonce.try_into().expect("24 bytes");
    cipher()?
        .decrypt(&XNonce::from(nonce), ct)
        .map_err(|_| Error::Internal("secret can't be decrypted (AUTH_SECRET changed?)".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        install_secret(b"0123456789abcdef0123456789abcdef");
        let s = encrypt(b"hello").unwrap();
        assert!(s.starts_with("v1:"));
        assert_ne!(encrypt(b"hello").unwrap(), s, "random nonce");
        assert_eq!(decrypt(&s).unwrap(), b"hello");
        let mut tampered = s.clone();
        tampered.pop();
        tampered.push(if s.ends_with('A') { 'B' } else { 'A' });
        assert!(decrypt(&tampered).is_err());
    }
}
