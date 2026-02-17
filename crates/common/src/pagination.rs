//! Pagination helpers shared by list endpoints.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageRequest {
    pub page: u32,
    pub size: u32,
}

pub const DEFAULT_PAGE_SIZE: u32 = 50;

pub fn normalize(page: Option<u32>, size: Option<u32>) -> PageRequest {
    PageRequest {
        page: page.unwrap_or(1).max(1),
        size: size.unwrap_or(DEFAULT_PAGE_SIZE).max(1),
    }
}
