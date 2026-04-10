//! Public surface of the API crate.

pub mod audit;
pub mod auth;
pub mod catalog;
pub mod finance;
pub mod health;
pub mod inventory;
pub mod metrics;
pub mod middleware;
pub mod mrp;
pub mod notifications;
pub mod openapi;
pub mod org;
pub mod procurement;
pub mod production;
pub mod quality;
pub mod reporting;
pub mod sales;
pub mod scheduler;
pub mod seed;
pub mod state;
pub mod system_params;
pub mod users;

pub use state::AppState;
