//! RFC 7807 problem+json error responses.
//!
//! Every fallible API path returns `ApiResult<T>`. The HTTP layer converts
//! `ApiError` into a `problem+json` body with a stable `code` field for
//! client-side dispatch, plus a human-readable `detail` string.

use actix_web::{http::StatusCode, HttpResponse, ResponseError};
use serde::Serialize;
use std::fmt;
use utoipa::ToSchema;

/// Stable machine-readable error code. Every variant maps to a fixed HTTP
/// status and is part of the public API contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    // 400-class
    BadRequest,
    Validation,
    InvalidEnum,
    InvalidState,
    OutOfRange,
    // 401/403
    Unauthorized,
    InvalidCredentials,
    TokenExpired,
    TokenReused,
    AccountLocked,
    Forbidden,
    // 404
    NotFound,
    // 409
    Conflict,
    OptimisticLock,
    UniqueViolation,
    ReferentialIntegrity,
    // 413/422
    PayloadTooLarge,
    Unprocessable,
    // 429
    RateLimited,
    // 500-class
    Internal,
    DatabaseError,
    CryptoError,
    ConfigError,
    DependencyUnavailable,
}

impl ErrorCode {
    pub fn status(self) -> StatusCode {
        match self {
            Self::BadRequest
            | Self::Validation
            | Self::InvalidEnum
            | Self::InvalidState
            | Self::OutOfRange => StatusCode::BAD_REQUEST,

            Self::Unauthorized
            | Self::InvalidCredentials
            | Self::TokenExpired
            | Self::TokenReused
            | Self::AccountLocked => StatusCode::UNAUTHORIZED,

            Self::Forbidden => StatusCode::FORBIDDEN,
            Self::NotFound => StatusCode::NOT_FOUND,

            Self::Conflict
            | Self::OptimisticLock
            | Self::UniqueViolation
            | Self::ReferentialIntegrity => StatusCode::CONFLICT,

            Self::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::Unprocessable => StatusCode::UNPROCESSABLE_ENTITY,
            Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,

            Self::Internal
            | Self::DatabaseError
            | Self::CryptoError
            | Self::ConfigError
            | Self::DependencyUnavailable => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::BadRequest => "bad_request",
            Self::Validation => "validation",
            Self::InvalidEnum => "invalid_enum",
            Self::InvalidState => "invalid_state",
            Self::OutOfRange => "out_of_range",
            Self::Unauthorized => "unauthorized",
            Self::InvalidCredentials => "invalid_credentials",
            Self::TokenExpired => "token_expired",
            Self::TokenReused => "token_reused",
            Self::AccountLocked => "account_locked",
            Self::Forbidden => "forbidden",
            Self::NotFound => "not_found",
            Self::Conflict => "conflict",
            Self::OptimisticLock => "optimistic_lock",
            Self::UniqueViolation => "unique_violation",
            Self::ReferentialIntegrity => "referential_integrity",
            Self::PayloadTooLarge => "payload_too_large",
            Self::Unprocessable => "unprocessable",
            Self::RateLimited => "rate_limited",
            Self::Internal => "internal",
            Self::DatabaseError => "database_error",
            Self::CryptoError => "crypto_error",
            Self::ConfigError => "config_error",
            Self::DependencyUnavailable => "dependency_unavailable",
        }
    }
}

/// Field-level validation failure, surfaced under `errors[]` in the body.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct FieldError {
    pub field: String,
    pub message: String,
}

#[derive(Debug)]
pub struct ApiError {
    pub code: ErrorCode,
    pub detail: String,
    pub field_errors: Vec<FieldError>,
}

impl ApiError {
    pub fn new(code: ErrorCode, detail: impl Into<String>) -> Self {
        Self { code, detail: detail.into(), field_errors: Vec::new() }
    }

    pub fn with_fields(mut self, errs: Vec<FieldError>) -> Self {
        self.field_errors = errs;
        self
    }

    pub fn not_found(what: impl fmt::Display) -> Self {
        Self::new(ErrorCode::NotFound, format!("{what} not found"))
    }

    pub fn validation(detail: impl Into<String>) -> Self {
        Self::new(ErrorCode::Validation, detail)
    }

    pub fn forbidden(detail: impl Into<String>) -> Self {
        Self::new(ErrorCode::Forbidden, detail)
    }

    pub fn internal(detail: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, detail)
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code.as_str(), self.detail)
    }
}

impl std::error::Error for ApiError {}

#[derive(Serialize, ToSchema)]
pub struct ProblemDetails {
    /// URI reference identifying the problem type (currently the error code).
    pub r#type: String,
    /// Short human-readable summary.
    pub title: String,
    /// HTTP status code.
    pub status: u16,
    /// Detailed human-readable explanation.
    pub detail: String,
    /// Stable machine-readable code (same as `type` without the prefix).
    pub code: String,
    /// Field-level validation errors, when applicable.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<FieldError>,
}

impl ResponseError for ApiError {
    fn status_code(&self) -> StatusCode {
        self.code.status()
    }

    fn error_response(&self) -> HttpResponse {
        let status = self.code.status();
        let body = ProblemDetails {
            r#type: format!("urn:mrp:error:{}", self.code.as_str()),
            title: status.canonical_reason().unwrap_or("Error").to_string(),
            status: status.as_u16(),
            detail: self.detail.clone(),
            code: self.code.as_str().to_string(),
            errors: self.field_errors.clone(),
        };
        HttpResponse::build(status)
            .insert_header(("content-type", "application/problem+json"))
            .json(body)
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

impl From<diesel::result::Error> for ApiError {
    fn from(e: diesel::result::Error) -> Self {
        use diesel::result::{DatabaseErrorKind, Error};
        match e {
            Error::NotFound => ApiError::new(ErrorCode::NotFound, "record not found"),
            Error::DatabaseError(DatabaseErrorKind::UniqueViolation, info) => {
                ApiError::new(ErrorCode::UniqueViolation, info.message().to_string())
            }
            Error::DatabaseError(DatabaseErrorKind::ForeignKeyViolation, info) => {
                ApiError::new(ErrorCode::ReferentialIntegrity, info.message().to_string())
            }
            Error::DatabaseError(DatabaseErrorKind::CheckViolation, info) => {
                ApiError::new(ErrorCode::Validation, info.message().to_string())
            }
            other => ApiError::new(ErrorCode::DatabaseError, other.to_string()),
        }
    }
}

impl From<validator::ValidationErrors> for ApiError {
    fn from(errs: validator::ValidationErrors) -> Self {
        let mut fields = Vec::new();
        for (field, kinds) in errs.field_errors() {
            for err in kinds {
                fields.push(FieldError {
                    field: field.to_string(),
                    message: err
                        .message
                        .clone()
                        .map(|c| c.into_owned())
                        .unwrap_or_else(|| err.code.to_string()),
                });
            }
        }
        ApiError::new(ErrorCode::Validation, "request failed validation").with_fields(fields)
    }
}
