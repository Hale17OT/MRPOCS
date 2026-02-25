//! JWT issuing and verification.
//!
//! Two token shapes are issued:
//!
//! * **Access tokens** — short-lived (default 8h), claims include the
//!   `sub` (user id), `roles` (role codes), and `perms` (permission strings).
//!   These are presented in the `Authorization: Bearer …` header.
//! * **Refresh tokens** — long-lived (default 30 days). Each carries a
//!   `family_id` (UUID) and a `jti` (the token's own uuid). The token
//!   string is also hashed and persisted server-side so revocation and
//!   reuse-detection can happen even though the token itself is stateless.
//!
//! All tokens use HS256 with a workspace-supplied secret. The crate does
//! not consult the database; it returns a `RefreshIssue` for callers to
//! persist.

use chrono::{DateTime, Duration, Utc};
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use std::time::SystemTime;
use thiserror::Error;
use uuid::Uuid;
use zeroize::Zeroize;

#[derive(Debug, Error)]
pub enum JwtError {
    #[error("token expired")]
    Expired,
    #[error("token signature invalid")]
    InvalidSignature,
    #[error("token malformed: {0}")]
    Malformed(String),
    #[error("token wrong audience: expected {expected}, got {got}")]
    WrongAudience { expected: String, got: String },
    #[error("secret must be at least 32 bytes")]
    WeakSecret,
}

impl From<jsonwebtoken::errors::Error> for JwtError {
    fn from(e: jsonwebtoken::errors::Error) -> Self {
        use jsonwebtoken::errors::ErrorKind;
        match e.kind() {
            ErrorKind::ExpiredSignature => Self::Expired,
            ErrorKind::InvalidSignature => Self::InvalidSignature,
            ErrorKind::InvalidToken => Self::Malformed("invalid token".into()),
            other => Self::Malformed(format!("{other:?}")),
        }
    }
}

pub struct JwtConfig {
    secret: Vec<u8>,
    issuer: String,
    pub access_ttl: Duration,
    pub refresh_ttl: Duration,
}

impl std::fmt::Debug for JwtConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JwtConfig")
            .field("issuer", &self.issuer)
            .field("access_ttl_secs", &self.access_ttl.num_seconds())
            .field("refresh_ttl_secs", &self.refresh_ttl.num_seconds())
            .field("secret_len", &self.secret.len())
            .finish()
    }
}

impl JwtConfig {
    pub fn new(secret: &str, issuer: &str, access_ttl: Duration, refresh_ttl: Duration) -> Result<Self, JwtError> {
        if secret.as_bytes().len() < 32 {
            return Err(JwtError::WeakSecret);
        }
        Ok(Self {
            secret: secret.as_bytes().to_vec(),
            issuer: issuer.to_string(),
            access_ttl,
            refresh_ttl,
        })
    }

    fn encoding_key(&self) -> EncodingKey {
        EncodingKey::from_secret(&self.secret)
    }

    fn decoding_key(&self) -> DecodingKey {
        DecodingKey::from_secret(&self.secret)
    }

    pub fn issuer(&self) -> &str {
        &self.issuer
    }
}

impl Drop for JwtConfig {
    fn drop(&mut self) {
        self.secret.zeroize();
    }
}

const AUD_ACCESS: &str = "mrp.access";
const AUD_REFRESH: &str = "mrp.refresh";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccessClaims {
    pub sub: i64,            // user id
    pub iss: String,
    pub aud: String,
    pub exp: i64,
    pub iat: i64,
    pub jti: String,
    pub roles: Vec<String>,  // role codes, e.g. ["SystemAdmin", "PlantManager"]
    pub perms: Vec<String>,  // permission strings, e.g. ["users:write", "plants:read"]
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RefreshClaims {
    pub sub: i64,
    pub iss: String,
    pub aud: String,
    pub exp: i64,
    pub iat: i64,
    pub jti: String,         // unique per token
    pub family_id: String,   // shared across the rotation chain
}

/// Caller-visible result of refresh-token issuance. The token string is
/// returned to the client; the hash is persisted server-side so revocation
/// and reuse detection work without the original token material.
pub struct RefreshIssue {
    pub token: String,
    pub claims: RefreshClaims,
    pub token_hash: String,
    pub expires_at: DateTime<Utc>,
}

fn now() -> DateTime<Utc> {
    let st = SystemTime::now();
    DateTime::<Utc>::from(st)
}

pub fn issue_access_token(
    cfg: &JwtConfig,
    user_id: i64,
    roles: &[String],
    perms: &[String],
) -> Result<String, JwtError> {
    issue_access_token_at(cfg, user_id, roles, perms, now())
}

pub fn issue_access_token_at(
    cfg: &JwtConfig,
    user_id: i64,
    roles: &[String],
    perms: &[String],
    issued_at: DateTime<Utc>,
) -> Result<String, JwtError> {
    let exp = issued_at + cfg.access_ttl;
    let claims = AccessClaims {
        sub: user_id,
        iss: cfg.issuer.clone(),
        aud: AUD_ACCESS.into(),
        exp: exp.timestamp(),
        iat: issued_at.timestamp(),
        jti: Uuid::new_v4().to_string(),
        roles: roles.to_vec(),
        perms: perms.to_vec(),
    };
    Ok(encode(&Header::new(Algorithm::HS256), &claims, &cfg.encoding_key())?)
}

pub fn verify_access_token(cfg: &JwtConfig, token: &str) -> Result<AccessClaims, JwtError> {
    let mut v = Validation::new(Algorithm::HS256);
    v.set_audience(&[AUD_ACCESS]);
    v.set_issuer(&[&cfg.issuer]);
    // Enable nbf validation so a token with a future `not-before` claim is
    // rejected. Locally-issued tokens never carry nbf, but defence-in-depth
    // keeps tampered tokens from passing.
    v.validate_nbf = true;
    v.leeway = 30; // 30-second clock skew tolerance.
    let data = decode::<AccessClaims>(token, &cfg.decoding_key(), &v)?;
    Ok(data.claims)
}

pub fn issue_refresh_token(
    cfg: &JwtConfig,
    user_id: i64,
    family_id: Uuid,
) -> Result<RefreshIssue, JwtError> {
    issue_refresh_token_at(cfg, user_id, family_id, now())
}

pub fn issue_refresh_token_at(
    cfg: &JwtConfig,
    user_id: i64,
    family_id: Uuid,
    issued_at: DateTime<Utc>,
) -> Result<RefreshIssue, JwtError> {
    let exp = issued_at + cfg.refresh_ttl;
    let claims = RefreshClaims {
        sub: user_id,
        iss: cfg.issuer.clone(),
        aud: AUD_REFRESH.into(),
        exp: exp.timestamp(),
        iat: issued_at.timestamp(),
        jti: Uuid::new_v4().to_string(),
        family_id: family_id.to_string(),
    };
    let token = encode(&Header::new(Algorithm::HS256), &claims, &cfg.encoding_key())?;
    let token_hash = hash_token(&token);
    Ok(RefreshIssue { token, claims, token_hash, expires_at: exp })
}

pub fn verify_refresh_token(cfg: &JwtConfig, token: &str) -> Result<RefreshClaims, JwtError> {
    let mut v = Validation::new(Algorithm::HS256);
    v.set_audience(&[AUD_REFRESH]);
    v.set_issuer(&[&cfg.issuer]);
    v.validate_nbf = true;
    v.leeway = 30;
    let data = decode::<RefreshClaims>(token, &cfg.decoding_key(), &v)?;
    Ok(data.claims)
}

/// SHA-256 hex of a token, used for server-side reuse detection. Avoids
/// storing the bearer token itself in the database while still allowing
/// lookups by hash.
pub fn hash_token(token: &str) -> String {
    use base64::Engine;
    // We sha-256 then base64url-encode for compactness. `bcrypt`-style cost
    // is unnecessary because the input has 256 bits of entropy from the
    // signed JWT; the hash exists purely to avoid storing the bearer token
    // in plaintext.
    let digest = sha256(token.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(bytes);
    let out = h.finalize();
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&out);
    arr
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> JwtConfig {
        JwtConfig::new(
            "this-is-32-bytes-long-test-secret-padding-1234567890",
            "mrp.test",
            Duration::seconds(60),
            Duration::days(7),
        )
        .unwrap()
    }

    #[test]
    fn rejects_short_secret() {
        let err = JwtConfig::new("short", "x", Duration::seconds(1), Duration::seconds(1)).unwrap_err();
        assert!(matches!(err, JwtError::WeakSecret));
    }

    #[test]
    fn access_round_trip() {
        let c = cfg();
        let token = issue_access_token(&c, 42, &["SystemAdmin".into()], &["users:write".into()]).unwrap();
        let claims = verify_access_token(&c, &token).unwrap();
        assert_eq!(claims.sub, 42);
        assert_eq!(claims.aud, AUD_ACCESS);
        assert_eq!(claims.roles, vec!["SystemAdmin"]);
        assert_eq!(claims.perms, vec!["users:write"]);
    }

    #[test]
    fn refresh_round_trip_with_family() {
        let c = cfg();
        let family = Uuid::new_v4();
        let issued = issue_refresh_token(&c, 7, family).unwrap();
        let claims = verify_refresh_token(&c, &issued.token).unwrap();
        assert_eq!(claims.sub, 7);
        assert_eq!(claims.family_id, family.to_string());
        assert_eq!(claims.aud, AUD_REFRESH);
        assert_eq!(issued.token_hash.len(), 43); // base64-url-no-pad of 32 bytes
    }

    #[test]
    fn audience_mismatch_rejected() {
        let c = cfg();
        // An access token must not pass refresh validation.
        let token = issue_access_token(&c, 1, &[], &[]).unwrap();
        let err = verify_refresh_token(&c, &token).unwrap_err();
        assert!(matches!(err, JwtError::Malformed(_)));
    }

    #[test]
    fn expired_token_rejected() {
        let c = cfg();
        let past = Utc::now() - Duration::days(1);
        let token = issue_access_token_at(&c, 1, &[], &[], past).unwrap();
        let err = verify_access_token(&c, &token).unwrap_err();
        assert!(matches!(err, JwtError::Expired));
    }

    #[test]
    fn tampered_token_rejected() {
        let c = cfg();
        let token = issue_access_token(&c, 1, &[], &[]).unwrap();
        let mut chars: Vec<char> = token.chars().collect();
        let last = chars.last_mut().unwrap();
        *last = if *last == 'A' { 'B' } else { 'A' };
        let tampered: String = chars.into_iter().collect();
        let err = verify_access_token(&c, &tampered).unwrap_err();
        assert!(matches!(err, JwtError::InvalidSignature | JwtError::Malformed(_)));
    }

    #[test]
    fn hash_is_deterministic_and_short() {
        let h1 = hash_token("abc.def.ghi");
        let h2 = hash_token("abc.def.ghi");
        assert_eq!(h1, h2);
        assert_eq!(h1.len(), 43);
    }
}
