//! Shared symmetric cryptography helpers used across the workspace.
//!
//! * [`hkdf_blake3`] — RFC 5869-shaped extract-and-expand KDF built on keyed BLAKE3.
//! * [`seal`] / [`open`] — XChaCha20-Poly1305 AEAD with a random 192-bit nonce
//!   prepended to the ciphertext.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

/// Length in bytes of an XChaCha20-Poly1305 nonce.
pub const NONCE_LEN: usize = 24;
/// Length in bytes of the Poly1305 authentication tag.
pub const TAG_LEN: usize = 16;

/// Errors produced by the AEAD helpers.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CryptoError {
    #[error("ciphertext is too short")]
    Truncated,
    #[error("authentication failed: wrong key or tampered data")]
    Authentication,
}

/// Fill a fixed-size array with cryptographically secure random bytes.
pub fn random_array<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).expect("operating system RNG unavailable");
    out
}

/// Fill a vector of `len` cryptographically secure random bytes.
pub fn random_vec(len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    getrandom::fill(&mut out).expect("operating system RNG unavailable");
    out
}

/// HKDF-BLAKE3: `PRK = BLAKE3-keyed(BLAKE3(salt), ikm)`, `OKM = BLAKE3-keyed-XOF(PRK, info)`.
///
/// BLAKE3 in keyed mode is a PRF, so this mirrors HKDF-Extract / HKDF-Expand while
/// providing arbitrary output length through the BLAKE3 extendable output function.
pub fn hkdf_blake3(salt: &[u8], ikm: &[u8], info: &[u8], out: &mut [u8]) {
    let salt_key: [u8; 32] = *blake3::hash(salt).as_bytes();
    let prk = Zeroizing::new(*blake3::keyed_hash(&salt_key, ikm).as_bytes());
    let mut hasher = blake3::Hasher::new_keyed(&prk);
    hasher.update(info);
    hasher.finalize_xof().fill(out);
}

/// Convenience wrapper returning a 32-byte key from [`hkdf_blake3`].
pub fn derive_key32(salt: &[u8], ikm: &[u8], info: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0u8; 32]);
    hkdf_blake3(salt, ikm, info, out.as_mut());
    out
}

/// Encrypt `plaintext` with XChaCha20-Poly1305. Output layout: `nonce(24) || ciphertext || tag(16)`.
pub fn seal(key: &[u8; 32], plaintext: &[u8], aad: &[u8]) -> Vec<u8> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let nonce_bytes: [u8; NONCE_LEN] = random_array();
    let nonce = XNonce::from_slice(&nonce_bytes);
    let ct =
        cipher.encrypt(nonce, Payload { msg: plaintext, aad }).expect("XChaCha20-Poly1305 encryption cannot fail for in-memory buffers");
    let mut out = Vec::with_capacity(NONCE_LEN + ct.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ct);
    out
}

/// Decrypt a buffer produced by [`seal`].
pub fn open(key: &[u8; 32], sealed: &[u8], aad: &[u8]) -> Result<Vec<u8>, CryptoError> {
    if sealed.len() < NONCE_LEN + TAG_LEN {
        return Err(CryptoError::Truncated);
    }
    let (nonce_bytes, ct) = sealed.split_at(NONCE_LEN);
    let cipher = XChaCha20Poly1305::new(key.into());
    cipher.decrypt(XNonce::from_slice(nonce_bytes), Payload { msg: ct, aad }).map_err(|_| CryptoError::Authentication)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_open_roundtrip_and_tamper_detection() {
        let key = random_array::<32>();
        let sealed = seal(&key, b"hello rustmesh", b"aad");
        assert_eq!(open(&key, &sealed, b"aad").unwrap(), b"hello rustmesh");
        assert_eq!(open(&key, &sealed, b"other"), Err(CryptoError::Authentication));
        let mut tampered = sealed.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert_eq!(open(&key, &tampered, b"aad"), Err(CryptoError::Authentication));
        assert_eq!(open(&key, &sealed[..10], b"aad"), Err(CryptoError::Truncated));
    }

    #[test]
    fn hkdf_is_deterministic_and_domain_separated() {
        let a = derive_key32(b"salt", b"ikm", b"info-a");
        let b = derive_key32(b"salt", b"ikm", b"info-a");
        let c = derive_key32(b"salt", b"ikm", b"info-b");
        assert_eq!(*a, *b);
        assert_ne!(*a, *c);
    }
}
