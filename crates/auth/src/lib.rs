//! Authentication and authorisation primitives.
//!
//! * [`password`] — bcrypt hashing + verification (cost 12 by default).
//! * [`jwt`]      — issuing and verifying short-lived access tokens
//!                  (HS256) and long-lived refresh tokens, with a stable
//!                  family-id claim so the API layer can implement
//!                  single-use rotation with theft detection.
//! * [`permissions`] — the seven shipped roles and the `(domain, action)`
//!                  permission grid they grant.
//!
//! The crate does **no** I/O. Database persistence of users, roles, tokens
//! and lockouts lives in the API/storage layer; this crate produces and
//! validates the cryptographic and policy primitives consumed by it.

pub mod jwt;
pub mod password;
pub mod permissions;

pub use jwt::{
    hash_token, issue_access_token, issue_refresh_token, verify_access_token, verify_refresh_token,
    AccessClaims, JwtConfig, JwtError, RefreshClaims, RefreshIssue,
};
pub use password::{hash_password, verify_password, PasswordError};
pub use permissions::{
    baseline_user_permissions, permission_grid, Action, Domain, Permission, RoleCode, ALL_ROLES,
};
