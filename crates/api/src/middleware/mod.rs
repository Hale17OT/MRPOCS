//! HTTP middleware.

pub mod auth;
pub mod plant_auth;

pub use auth::Principal;
pub use plant_auth::{load_plant_scope, plant_for_warehouse, plant_for_work_center, require_plant_access, PlantScope};
