//! JWT-bearer authentication extractor + permission guard.
//!
//! Handlers that need authentication accept a [`Principal`] parameter; the
//! extractor pulls the `Authorization: Bearer …` header, validates the token
//! against the workspace `JwtConfig`, and yields a [`Principal`] carrying
//! the user id, roles, and permission strings.
//!
//! For RBAC enforcement, handlers wrap their work in `principal.require(...)`
//! which returns `ApiError::Forbidden` when the permission is missing.

use actix_web::dev::Payload;
use actix_web::{FromRequest, HttpRequest};
use futures::future::{ready, Ready};
use mrp_auth::{verify_access_token, Permission};
use mrp_common::error::{ApiError, ErrorCode};

use crate::AppState;

#[derive(Debug, Clone)]
pub struct Principal {
    pub user_id: i64,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
}

impl Principal {
    pub fn has_permission(&self, p: Permission) -> bool {
        let needle = p.as_string();
        self.permissions.iter().any(|s| s == &needle)
    }

    pub fn require(&self, p: Permission) -> Result<(), ApiError> {
        if self.has_permission(p) {
            Ok(())
        } else {
            Err(ApiError::new(
                ErrorCode::Forbidden,
                format!("missing permission '{}'", p.as_string()),
            ))
        }
    }
}

impl FromRequest for Principal {
    type Error = ApiError;
    type Future = Ready<Result<Self, Self::Error>>;

    fn from_request(req: &HttpRequest, _: &mut Payload) -> Self::Future {
        let state = match req.app_data::<actix_web::web::Data<AppState>>() {
            Some(s) => s.clone(),
            None => {
                return ready(Err(ApiError::new(
                    ErrorCode::Internal,
                    "AppState missing from request",
                )));
            }
        };

        let header = match req.headers().get("authorization") {
            Some(h) => h,
            None => {
                return ready(Err(ApiError::new(
                    ErrorCode::Unauthorized,
                    "missing Authorization header",
                )))
            }
        };
        let raw = match header.to_str() {
            Ok(s) => s,
            Err(_) => {
                return ready(Err(ApiError::new(
                    ErrorCode::Unauthorized,
                    "Authorization header is not valid UTF-8",
                )))
            }
        };
        let token = match raw.strip_prefix("Bearer ").or_else(|| raw.strip_prefix("bearer ")) {
            Some(t) => t.trim(),
            None => {
                return ready(Err(ApiError::new(
                    ErrorCode::Unauthorized,
                    "Authorization header must use Bearer scheme",
                )))
            }
        };
        match verify_access_token(&state.jwt, token) {
            Ok(claims) => ready(Ok(Principal {
                user_id: claims.sub,
                roles: claims.roles,
                permissions: claims.perms,
            })),
            Err(mrp_auth::JwtError::Expired) => {
                ready(Err(ApiError::new(ErrorCode::TokenExpired, "access token expired")))
            }
            Err(_) => ready(Err(ApiError::new(
                ErrorCode::Unauthorized,
                "access token rejected",
            ))),
        }
    }
}

#[cfg(test)]
mod unit_tests {
    //! Pure-function unit coverage for the `Principal` permission checks.
    //! The bearer-token extraction path itself is exercised by the
    //! `auth_integration` suite; this module locks down the in-memory
    //! authorisation branches that every handler depends on.
    use super::*;
    use mrp_auth::{Action, Domain, Permission};

    fn principal_with(perms: &[&str]) -> Principal {
        Principal {
            user_id: 99,
            roles: vec!["TestRole".into()],
            permissions: perms.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn has_permission_matches_exact_string() {
        let p = principal_with(&["items:write", "vendors:read"]);
        assert!(p.has_permission(Permission::new(Domain::Items, Action::Write)));
        assert!(p.has_permission(Permission::new(Domain::Vendors, Action::Read)));
        assert!(!p.has_permission(Permission::new(Domain::Items, Action::Delete)));
    }

    #[test]
    fn require_returns_ok_for_held_permission() {
        let p = principal_with(&["audit:read"]);
        assert!(p
            .require(Permission::new(Domain::Audit, Action::Read))
            .is_ok());
    }

    #[test]
    fn require_returns_forbidden_for_missing_permission() {
        let p = principal_with(&["items:read"]);
        let err = p
            .require(Permission::new(Domain::Items, Action::Delete))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Forbidden);
        assert!(err.detail.contains("items:delete"));
    }

    #[test]
    fn empty_permissions_set_denies_everything() {
        let p = principal_with(&[]);
        for action in [Action::Read, Action::Write, Action::Delete] {
            assert!(p
                .require(Permission::new(Domain::Items, action))
                .is_err());
        }
    }

    #[test]
    fn case_sensitive_permission_check() {
        // Permission strings are lowercase by contract; an uppercase
        // grant must not satisfy a lowercase check.
        let p = principal_with(&["ITEMS:WRITE"]);
        assert!(!p.has_permission(Permission::new(Domain::Items, Action::Write)));
    }
}

