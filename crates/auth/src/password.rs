//! Bcrypt password hashing.
//!
//! Cost 12 is the project default; configurable per-call to keep tests
//! fast (cost 4) without compromising production hashes.

use bcrypt::{hash, verify, BcryptError};
use thiserror::Error;

pub const DEFAULT_COST: u32 = 12;
/// Minimum acceptable password length. Surfaces as a `ValidationError`
/// before reaching the bcrypt call.
pub const MIN_PASSWORD_LEN: usize = 10;
/// Bcrypt rejects inputs longer than 72 bytes; keep the same hard ceiling.
pub const MAX_PASSWORD_LEN: usize = 72;

#[derive(Debug, Error)]
pub enum PasswordError {
    #[error("password must be between {min} and {max} bytes", min = MIN_PASSWORD_LEN, max = MAX_PASSWORD_LEN)]
    InvalidLength,
    #[error("bcrypt failure: {0}")]
    Bcrypt(String),
}

impl From<BcryptError> for PasswordError {
    fn from(e: BcryptError) -> Self {
        Self::Bcrypt(e.to_string())
    }
}

/// Validate and hash a password using bcrypt at the supplied cost.
pub fn hash_password(plaintext: &str, cost: u32) -> Result<String, PasswordError> {
    validate(plaintext)?;
    Ok(hash(plaintext, cost)?)
}

/// Verify a candidate plaintext against a stored bcrypt hash. A wrong
/// password is `Ok(false)`; only structural failures return `Err`.
pub fn verify_password(plaintext: &str, hashed: &str) -> Result<bool, PasswordError> {
    if plaintext.is_empty() || plaintext.len() > MAX_PASSWORD_LEN {
        return Ok(false);
    }
    Ok(verify(plaintext, hashed)?)
}

fn validate(plaintext: &str) -> Result<(), PasswordError> {
    let len = plaintext.len();
    if !(MIN_PASSWORD_LEN..=MAX_PASSWORD_LEN).contains(&len) {
        return Err(PasswordError::InvalidLength);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAST: u32 = 4;

    #[test]
    fn round_trip() {
        let h = hash_password("hunter2-strong!", FAST).unwrap();
        assert!(verify_password("hunter2-strong!", &h).unwrap());
        assert!(!verify_password("wrong-password", &h).unwrap());
    }

    #[test]
    fn rejects_too_short() {
        let err = hash_password("short", FAST).unwrap_err();
        assert!(matches!(err, PasswordError::InvalidLength));
    }

    #[test]
    fn rejects_too_long() {
        let too_long = "x".repeat(MAX_PASSWORD_LEN + 1);
        let err = hash_password(&too_long, FAST).unwrap_err();
        assert!(matches!(err, PasswordError::InvalidLength));
    }

    #[test]
    fn verify_handles_empty() {
        let h = hash_password("hunter2-strong!", FAST).unwrap();
        assert!(!verify_password("", &h).unwrap());
    }

    #[test]
    fn verify_rejects_malformed_hash() {
        let err = verify_password("hunter2-strong!", "not-a-bcrypt-hash").unwrap_err();
        assert!(matches!(err, PasswordError::Bcrypt(_)));
    }
}
