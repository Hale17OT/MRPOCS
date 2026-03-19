//! Repository functions — small, async, transactional. Each function takes
//! a `&mut AsyncPgConnection` so callers control transactions.

pub mod audit;
pub mod auth;
pub mod personnel_secrets;
pub mod finance;
pub mod inventory;
pub mod items;
pub mod mrp;
pub mod notifications;
pub mod org;
pub mod procurement;
pub mod production;
pub mod quality;
pub mod reporting;
pub mod sales;
pub mod system_params;
