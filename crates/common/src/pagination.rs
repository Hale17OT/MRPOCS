//! Pagination contract: default page size 50, hard cap 500. Bulk-write endpoints
//! cap at 1,000 records per request — enforced centrally via
//! [`validate_bulk_size`] so every handler returns the same error code.

use serde::{Deserialize, Serialize};
use utoipa::IntoParams;

use crate::error::{ApiError, ErrorCode};

pub const DEFAULT_PAGE_SIZE: u32 = 50;
pub const MAX_PAGE_SIZE: u32 = 500;
pub const MAX_BULK_RECORDS: usize = 1_000;

/// Per-row failure entry returned by bulk-write endpoints. The `index`
/// refers to the zero-based position of the offending row in the original
/// request array. Centralised here so every domain emits identical
/// response shapes.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct BulkRowError {
    pub index: usize,
    pub code: String,
    pub message: String,
}

/// Standard envelope returned by every bulk-write endpoint. See
/// `docs/bulk_endpoints.md` for the HTTP-status contract.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct BulkOpResult {
    pub requested: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub created_ids: Vec<i64>,
    pub errors: Vec<BulkRowError>,
}

impl BulkOpResult {
    pub fn empty(requested: usize) -> Self {
        Self {
            requested,
            succeeded: 0,
            failed: 0,
            created_ids: Vec::with_capacity(requested),
            errors: Vec::new(),
        }
    }

    /// Map aggregate counters to the canonical HTTP status:
    /// 201 (all OK), 207 (mixed), or 400 (all failed).
    pub fn http_status(&self) -> u16 {
        if self.failed == 0 {
            201
        } else if self.succeeded == 0 {
            400
        } else {
            207
        }
    }
}

/// Reject bulk-write requests whose payload exceeds [`MAX_BULK_RECORDS`].
///
/// `received == 0` is treated as a validation error: empty bulk requests
/// are almost always a client mistake and silent no-ops mask the bug. The
/// `resource` argument is interpolated into the error detail so the
/// caller can tell which collection breached the cap.
pub fn validate_bulk_size(resource: &str, received: usize) -> Result<(), ApiError> {
    if received == 0 {
        return Err(ApiError::new(
            ErrorCode::Validation,
            format!("bulk {resource} request must contain at least one record"),
        ));
    }
    if received > MAX_BULK_RECORDS {
        return Err(ApiError::new(
            ErrorCode::PayloadTooLarge,
            format!(
                "bulk {resource} request exceeds the {MAX_BULK_RECORDS}-record cap (received {received})"
            ),
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub struct PaginationLimits {
    pub default_size: u32,
    pub max_size: u32,
}

impl Default for PaginationLimits {
    fn default() -> Self {
        Self { default_size: DEFAULT_PAGE_SIZE, max_size: MAX_PAGE_SIZE }
    }
}

#[derive(Debug, Clone, Deserialize, IntoParams)]
pub struct PageParams {
    /// 1-based page number. Defaults to 1.
    #[serde(default = "default_page")]
    pub page: u32,
    /// Items per page. Defaults to 50, hard cap 500.
    #[serde(default = "default_size")]
    pub size: u32,
}

fn default_page() -> u32 { 1 }
fn default_size() -> u32 { DEFAULT_PAGE_SIZE }

impl Default for PageParams {
    fn default() -> Self {
        Self { page: 1, size: DEFAULT_PAGE_SIZE }
    }
}

impl PageParams {
    /// Validates and clamps against the supplied limits.
    pub fn resolve(mut self, limits: PaginationLimits) -> Result<Self, ApiError> {
        if self.page == 0 {
            return Err(ApiError::new(
                ErrorCode::OutOfRange,
                "page must be >= 1",
            ));
        }
        if self.size == 0 {
            self.size = limits.default_size;
        }
        if self.size > limits.max_size {
            return Err(ApiError::new(
                ErrorCode::OutOfRange,
                format!("size must be <= {}", limits.max_size),
            ));
        }
        Ok(self)
    }

    pub fn offset(&self) -> i64 {
        ((self.page - 1) as i64) * (self.size as i64)
    }

    pub fn limit(&self) -> i64 {
        self.size as i64
    }
}

/// Generic paginated envelope. The concrete `T` is registered with `utoipa`
/// at each endpoint that returns a page; this struct intentionally does not
/// derive `ToSchema` itself because utoipa 5 does not infer schemas for
/// arbitrary generic parameters.
#[derive(Debug, Clone, Serialize)]
pub struct PageResponse<T>
where
    T: Serialize,
{
    pub items: Vec<T>,
    pub page: u32,
    pub size: u32,
    pub total: i64,
    pub total_pages: u32,
}

impl<T> PageResponse<T>
where
    T: Serialize,
{
    pub fn new(items: Vec<T>, params: &PageParams, total: i64) -> Self {
        let size = params.size.max(1);
        let total_pages = if total <= 0 {
            0
        } else {
            ((total as u64 + size as u64 - 1) / size as u64) as u32
        };
        Self { items, page: params.page, size, total, total_pages }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_apply() {
        let p = PageParams::default().resolve(PaginationLimits::default()).unwrap();
        assert_eq!(p.page, 1);
        assert_eq!(p.size, DEFAULT_PAGE_SIZE);
        assert_eq!(p.offset(), 0);
        assert_eq!(p.limit(), DEFAULT_PAGE_SIZE as i64);
    }

    #[test]
    fn rejects_zero_page() {
        let p = PageParams { page: 0, size: 10 };
        assert!(p.resolve(PaginationLimits::default()).is_err());
    }

    #[test]
    fn rejects_oversize() {
        let p = PageParams { page: 1, size: MAX_PAGE_SIZE + 1 };
        assert!(p.resolve(PaginationLimits::default()).is_err());
    }

    #[test]
    fn computes_offset() {
        let p = PageParams { page: 3, size: 25 }.resolve(PaginationLimits::default()).unwrap();
        assert_eq!(p.offset(), 50);
        assert_eq!(p.limit(), 25);
    }

    #[test]
    fn total_pages_rounds_up() {
        let r = PageResponse::new(vec![1u32, 2, 3], &PageParams { page: 1, size: 10 }, 23);
        assert_eq!(r.total_pages, 3);
    }

    #[test]
    fn bulk_size_validation() {
        assert!(validate_bulk_size("items", 1).is_ok());
        assert!(validate_bulk_size("items", MAX_BULK_RECORDS).is_ok());

        let too_many = validate_bulk_size("items", MAX_BULK_RECORDS + 1).unwrap_err();
        assert_eq!(too_many.code, ErrorCode::PayloadTooLarge);

        let empty = validate_bulk_size("items", 0).unwrap_err();
        assert_eq!(empty.code, ErrorCode::Validation);
    }
}
