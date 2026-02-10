//! Cross-cutting primitives: errors, pagination, datetime serde, config loading.
//!
//! No domain logic lives in this crate. Every other crate may depend on it; it
//! must not depend on any other workspace crate.

pub mod config;
pub mod datetime;
pub mod error;
pub mod pagination;

pub use error::{ApiError, ApiResult, ErrorCode};
pub use pagination::{PageParams, PageResponse, PaginationLimits};
