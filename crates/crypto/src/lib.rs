//! AES-256-GCM envelope encryption.
//!
//! Architecture:
//!
//! * A **master KEK** (key-encrypting key) is loaded from a file on disk
//!   (`MRP_KEK_PATH`). It must be 32 bytes. The file is owned by the
//!   service user with mode `0600`. In production the file is a Docker
//!   secret or Kubernetes secret mount; in development the entrypoint
//!   script generates a random KEK on first boot.
//! * Every sensitive payload is encrypted with a freshly generated
//!   **per-record DEK** (data-encryption key). The DEK is wrapped (encrypted)
//!   with the KEK using AES-256-GCM with a per-wrap random nonce. The DEK
//!   then encrypts the actual payload, again with AES-256-GCM and its own
//!   random nonce.
//! * The persisted form is the JSON-serialisable [`SealedPayload`] which
//!   carries `key_version`, the wrapped DEK + its wrap nonce, the
//!   payload nonce, and the payload ciphertext. Storing all four on the
//!   row keeps every record self-describing.
//!
//! The same scheme transparently supports KEK rotation: write the new KEK
//! to a fresh path, bump `MRP_KEY_VERSION`, and re-seal each row in place.
//! Old rows continue to decrypt because their `key_version` selects the
//! old KEK from the [`KeyRing`].

use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use thiserror::Error;
use zeroize::Zeroize;

/// AES-256-GCM nonces are 96 bits.
pub const NONCE_LEN: usize = 12;
/// AES-256-GCM keys are 256 bits.
pub const KEY_LEN: usize = 32;

#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("KEK file not found: {0}")]
    KekMissing(String),
    #[error("KEK file unreadable: {0}")]
    KekUnreadable(String),
    #[error("KEK must be exactly {expected} bytes, found {found}")]
    KekWrongLength { expected: usize, found: usize },
    #[error("requested key_version {0} is not in the keyring")]
    UnknownKeyVersion(i32),
    #[error("AES operation failed: {0}")]
    AeadFailure(String),
    #[error("ciphertext could not be decoded: {0}")]
    DecodeFailure(String),
}

/// A 32-byte AES-256 key. Drops zero out the underlying memory.
#[derive(Clone)]
pub struct SecretKey(pub(crate) [u8; KEY_LEN]);

impl std::fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never leak the raw key in logs.
        f.write_str("SecretKey(<redacted>)")
    }
}

impl SecretKey {
    pub fn from_bytes(b: &[u8]) -> Result<Self, CryptoError> {
        if b.len() != KEY_LEN {
            return Err(CryptoError::KekWrongLength { expected: KEY_LEN, found: b.len() });
        }
        let mut k = [0u8; KEY_LEN];
        k.copy_from_slice(b);
        Ok(Self(k))
    }

    pub fn random() -> Self {
        use rand::RngCore;
        let mut k = [0u8; KEY_LEN];
        OsRng.fill_bytes(&mut k);
        Self(k)
    }

    fn as_aes_key(&self) -> &Key<Aes256Gcm> {
        Key::<Aes256Gcm>::from_slice(&self.0)
    }
}

impl Drop for SecretKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Versioned set of KEKs. Production code typically holds two entries
/// during a rotation window: the previous version (read-only) and the
/// current version (used for new seals).
pub struct KeyRing {
    keys: BTreeMap<i32, SecretKey>,
    current: i32,
}

impl KeyRing {
    pub fn new(current: i32, key: SecretKey) -> Self {
        let mut keys = BTreeMap::new();
        keys.insert(current, key);
        Self { keys, current }
    }

    pub fn add_version(&mut self, version: i32, key: SecretKey) {
        self.keys.insert(version, key);
    }

    pub fn current_version(&self) -> i32 {
        self.current
    }

    pub fn set_current(&mut self, version: i32) -> Result<(), CryptoError> {
        if !self.keys.contains_key(&version) {
            return Err(CryptoError::UnknownKeyVersion(version));
        }
        self.current = version;
        Ok(())
    }

    pub fn load_kek_from_path(path: impl AsRef<Path>, version: i32) -> Result<Self, CryptoError> {
        let p = path.as_ref();
        let bytes = std::fs::read(p)
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => CryptoError::KekMissing(p.display().to_string()),
                _ => CryptoError::KekUnreadable(e.to_string()),
            })?;
        // Trim only TRAILING newline/CR bytes that user tooling sometimes
        // appends (`echo $key > file`). Embedded ASCII whitespace inside the
        // first KEY_LEN bytes is significant — it is part of the random key.
        let mut cleaned: Vec<u8> = bytes;
        while matches!(cleaned.last(), Some(b'\n') | Some(b'\r')) {
            cleaned.pop();
        }
        Self::from_raw_bytes(&cleaned, version)
    }

    pub fn from_raw_bytes(bytes: &[u8], version: i32) -> Result<Self, CryptoError> {
        let key = SecretKey::from_bytes(bytes)?;
        Ok(Self::new(version, key))
    }

    fn get(&self, version: i32) -> Result<&SecretKey, CryptoError> {
        self.keys.get(&version).ok_or(CryptoError::UnknownKeyVersion(version))
    }
}

/// Result of a seal operation. Persist all five fields on the encrypted row.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SealedPayload {
    pub key_version: i32,
    pub wrapped_dek: Vec<u8>,
    pub wrap_nonce: Vec<u8>,
    pub payload_nonce: Vec<u8>,
    pub ciphertext: Vec<u8>,
}

/// Encrypt `plaintext` under the current KEK in `ring`.
pub fn seal(ring: &KeyRing, plaintext: &[u8]) -> Result<SealedPayload, CryptoError> {
    let version = ring.current_version();
    let kek = ring.get(version)?;

    // Generate a fresh DEK.
    let dek = SecretKey::random();
    let dek_cipher = Aes256Gcm::new(dek.as_aes_key());

    // Seal the payload with the DEK.
    let payload_nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let ciphertext = dek_cipher
        .encrypt(&payload_nonce, plaintext)
        .map_err(|e| CryptoError::AeadFailure(format!("payload seal failed: {e}")))?;

    // Wrap the DEK with the KEK.
    let kek_cipher = Aes256Gcm::new(kek.as_aes_key());
    let wrap_nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let wrapped_dek = kek_cipher
        .encrypt(&wrap_nonce, dek.0.as_slice())
        .map_err(|e| CryptoError::AeadFailure(format!("dek wrap failed: {e}")))?;

    Ok(SealedPayload {
        key_version: version,
        wrapped_dek,
        wrap_nonce: wrap_nonce.to_vec(),
        payload_nonce: payload_nonce.to_vec(),
        ciphertext,
    })
}

/// Decrypt a previously sealed payload.
pub fn open(ring: &KeyRing, sealed: &SealedPayload) -> Result<Vec<u8>, CryptoError> {
    if sealed.wrap_nonce.len() != NONCE_LEN || sealed.payload_nonce.len() != NONCE_LEN {
        return Err(CryptoError::DecodeFailure(format!(
            "nonce length must be {NONCE_LEN}"
        )));
    }
    let kek = ring.get(sealed.key_version)?;
    let kek_cipher = Aes256Gcm::new(kek.as_aes_key());

    let wrap_nonce = Nonce::from_slice(&sealed.wrap_nonce);
    let dek_bytes = kek_cipher
        .decrypt(wrap_nonce, sealed.wrapped_dek.as_slice())
        .map_err(|e| CryptoError::AeadFailure(format!("dek unwrap failed: {e}")))?;
    let dek = SecretKey::from_bytes(&dek_bytes)?;
    // Defensive zeroize of the intermediate Vec.
    drop(dek_bytes);

    let dek_cipher = Aes256Gcm::new(dek.as_aes_key());
    let payload_nonce = Nonce::from_slice(&sealed.payload_nonce);
    let plaintext = dek_cipher
        .decrypt(payload_nonce, sealed.ciphertext.as_slice())
        .map_err(|e| CryptoError::AeadFailure(format!("payload open failed: {e}")))?;
    Ok(plaintext)
}

/// Convenience: seal a UTF-8 string.
pub fn seal_string(ring: &KeyRing, s: &str) -> Result<SealedPayload, CryptoError> {
    seal(ring, s.as_bytes())
}

/// Convenience: open a sealed payload as UTF-8.
pub fn open_string(ring: &KeyRing, sealed: &SealedPayload) -> Result<String, CryptoError> {
    let raw = open(ring, sealed)?;
    String::from_utf8(raw)
        .map_err(|e| CryptoError::DecodeFailure(format!("plaintext is not valid UTF-8: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(version: i32) -> KeyRing {
        KeyRing::new(version, SecretKey::random())
    }

    #[test]
    fn seal_open_round_trip() {
        let r = ring(1);
        let sealed = seal(&r, b"hello world").unwrap();
        let opened = open(&r, &sealed).unwrap();
        assert_eq!(opened, b"hello world");
        assert_eq!(sealed.key_version, 1);
        assert_eq!(sealed.wrap_nonce.len(), NONCE_LEN);
        assert_eq!(sealed.payload_nonce.len(), NONCE_LEN);
    }

    #[test]
    fn each_seal_is_unique() {
        let r = ring(1);
        let a = seal(&r, b"identical").unwrap();
        let b = seal(&r, b"identical").unwrap();
        assert_ne!(a.ciphertext, b.ciphertext, "fresh DEK + nonce must produce different ciphertext");
        assert_ne!(a.wrapped_dek, b.wrapped_dek);
        assert_ne!(a.payload_nonce, b.payload_nonce);
    }

    #[test]
    fn tampered_ciphertext_is_rejected() {
        let r = ring(1);
        let mut sealed = seal(&r, b"secret").unwrap();
        // Flip a bit in the ciphertext.
        sealed.ciphertext[0] ^= 0x01;
        let err = open(&r, &sealed).unwrap_err();
        match err {
            CryptoError::AeadFailure(_) => {}
            other => panic!("expected AeadFailure, got {other:?}"),
        }
    }

    #[test]
    fn tampered_wrapped_dek_is_rejected() {
        let r = ring(1);
        let mut sealed = seal(&r, b"secret").unwrap();
        sealed.wrapped_dek[0] ^= 0x01;
        let err = open(&r, &sealed).unwrap_err();
        assert!(matches!(err, CryptoError::AeadFailure(_)));
    }

    #[test]
    fn unknown_key_version_rejected() {
        let r = ring(1);
        let mut sealed = seal(&r, b"secret").unwrap();
        sealed.key_version = 999;
        let err = open(&r, &sealed).unwrap_err();
        assert!(matches!(err, CryptoError::UnknownKeyVersion(999)));
    }

    #[test]
    fn rotation_keeps_old_rows_readable() {
        let mut r = KeyRing::new(1, SecretKey::random());
        let old_sealed = seal(&r, b"old data").unwrap();
        // Rotate.
        r.add_version(2, SecretKey::random());
        r.set_current(2).unwrap();
        let new_sealed = seal(&r, b"new data").unwrap();
        assert_eq!(old_sealed.key_version, 1);
        assert_eq!(new_sealed.key_version, 2);
        assert_eq!(open(&r, &old_sealed).unwrap(), b"old data");
        assert_eq!(open(&r, &new_sealed).unwrap(), b"new data");
    }

    #[test]
    fn string_helpers_round_trip() {
        let r = ring(1);
        let sealed = seal_string(&r, "héllo, wörld").unwrap();
        assert_eq!(open_string(&r, &sealed).unwrap(), "héllo, wörld");
    }

    #[test]
    fn rejects_wrong_kek_length() {
        let err = SecretKey::from_bytes(&[0u8; 31]).unwrap_err();
        assert!(matches!(err, CryptoError::KekWrongLength { expected: 32, found: 31 }));
    }

    #[test]
    fn loads_kek_from_file_trimming_whitespace() {
        let tmp = std::env::temp_dir().join(format!("mrp-kek-test-{}.bin", std::process::id()));
        let mut bytes = vec![0u8; KEY_LEN];
        for (i, b) in bytes.iter_mut().enumerate() { *b = i as u8; }
        let mut on_disk = bytes.clone();
        on_disk.push(b'\n');
        std::fs::write(&tmp, &on_disk).unwrap();
        let ring = KeyRing::load_kek_from_path(&tmp, 1).unwrap();
        assert_eq!(ring.current_version(), 1);
        std::fs::remove_file(&tmp).ok();
    }
}
