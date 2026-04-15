//! Object-level (plant-scoped) authorisation helpers.
//!
//! Semantics
//! ---------
//! A user may hold multiple role assignments. Each row in `user_roles`
//! carries an optional `plant_scope`:
//!
//! * `plant_scope = NULL` — the role grant is **global**: every plant id
//!   is in scope for the permissions that role carries.
//! * `plant_scope = X`    — the role grant is **scoped**: only plant id
//!   `X` is in scope.
//!
//! Effective scope is the **union** of the per-row scopes: if any row is
//! global the principal is globally authorised; otherwise only the union
//! of scoped plant ids is allowed.
//!
//! Callers consume either:
//!
//! * [`PlantScope::contains`] — when they already have a `PlantScope`
//!   loaded for the request and need to check several ids cheaply.
//! * [`load_plant_scope`]     — to fetch the scope set from the database.
//! * [`require_plant_access`] — convenience wrapper that fetches + checks
//!   in one step and converts a denial to `ApiError::Forbidden`.
//!
//! Plant-scope enforcement is layered **on top of** role/permission
//! checks: the caller must first hold the requested permission via
//! [`Principal::require`], and then have the target plant in scope.

use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use mrp_common::error::{ApiError, ErrorCode};

use crate::middleware::Principal;
use mrp_storage::schema::user_roles;

/// Resolved set of plant ids a principal may operate on.
#[derive(Debug, Clone)]
pub enum PlantScope {
    /// Principal holds at least one unscoped (global) role grant. Every
    /// plant id is in scope.
    Global,
    /// Principal holds only scoped role grants. Only the listed plant ids
    /// are in scope. Always non-empty when constructed from
    /// [`load_plant_scope`] returning `Restricted` — an empty list would
    /// mean "no plants at all", which is encoded as
    /// [`PlantScope::NoneAssigned`].
    Restricted(Vec<i64>),
    /// Principal has no role assignments at all (rare; e.g. freshly
    /// created users). Treated as denying every plant.
    NoneAssigned,
}

impl PlantScope {
    /// True iff the principal may operate on `plant_id`.
    pub fn contains(&self, plant_id: i64) -> bool {
        match self {
            Self::Global => true,
            Self::Restricted(ids) => ids.iter().any(|p| *p == plant_id),
            Self::NoneAssigned => false,
        }
    }

    /// Returns `None` for `Global` (no filter needed), otherwise a list
    /// of explicit ids that list/query helpers must restrict to.
    pub fn allow_list(&self) -> Option<&[i64]> {
        match self {
            Self::Global => None,
            Self::Restricted(v) => Some(v.as_slice()),
            // Empty allowlist is encoded by callers as an empty slice.
            Self::NoneAssigned => Some(&[]),
        }
    }
}

/// Load the principal's effective plant scope from the database.
pub async fn load_plant_scope(
    conn: &mut AsyncPgConnection,
    principal: &Principal,
) -> Result<PlantScope, ApiError> {
    let rows: Vec<Option<i64>> = user_roles::table
        .filter(user_roles::user_id.eq(principal.user_id))
        .select(user_roles::plant_scope)
        .load::<Option<i64>>(conn)
        .await
        .map_err(ApiError::from)?;
    if rows.is_empty() {
        return Ok(PlantScope::NoneAssigned);
    }
    if rows.iter().any(|r| r.is_none()) {
        return Ok(PlantScope::Global);
    }
    let mut ids: Vec<i64> = rows.into_iter().flatten().collect();
    ids.sort();
    ids.dedup();
    Ok(PlantScope::Restricted(ids))
}

/// Convenience helper combining [`load_plant_scope`] and a `contains`
/// check. Returns `ApiError::Forbidden` when the plant is out of scope.
pub async fn require_plant_access(
    conn: &mut AsyncPgConnection,
    principal: &Principal,
    plant_id: i64,
) -> Result<PlantScope, ApiError> {
    let scope = load_plant_scope(conn, principal).await?;
    if !scope.contains(plant_id) {
        return Err(ApiError::new(
            ErrorCode::Forbidden,
            format!("plant {plant_id} is outside the principal's plant scope"),
        ));
    }
    Ok(scope)
}

/// Resolve the plant id that a warehouse belongs to.
pub async fn plant_for_warehouse(
    conn: &mut AsyncPgConnection,
    warehouse_id: i64,
) -> Result<i64, ApiError> {
    use mrp_storage::schema::warehouses;
    let pid: Option<i64> = warehouses::table
        .filter(warehouses::deleted_at.is_null())
        .filter(warehouses::id.eq(warehouse_id))
        .select(warehouses::plant_id)
        .first::<i64>(conn)
        .await
        .optional()
        .map_err(ApiError::from)?;
    pid.ok_or_else(|| ApiError::not_found("warehouse"))
}

/// Resolve the plant id that a work-center belongs to (via its
/// production line).
pub async fn plant_for_work_center(
    conn: &mut AsyncPgConnection,
    work_center_id: i64,
) -> Result<i64, ApiError> {
    use mrp_storage::schema::{production_lines, work_centers};
    let pid: Option<i64> = work_centers::table
        .inner_join(production_lines::table.on(work_centers::production_line_id.eq(production_lines::id)))
        .filter(work_centers::deleted_at.is_null())
        .filter(work_centers::id.eq(work_center_id))
        .select(production_lines::plant_id)
        .first::<i64>(conn)
        .await
        .optional()
        .map_err(ApiError::from)?;
    pid.ok_or_else(|| ApiError::not_found("work center"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_contains_everything() {
        let s = PlantScope::Global;
        assert!(s.contains(1));
        assert!(s.contains(999));
        assert!(s.allow_list().is_none());
    }

    #[test]
    fn restricted_only_listed() {
        let s = PlantScope::Restricted(vec![2, 5]);
        assert!(!s.contains(1));
        assert!(s.contains(2));
        assert!(!s.contains(3));
        assert!(s.contains(5));
        assert_eq!(s.allow_list(), Some([2i64, 5].as_slice()));
    }

    #[test]
    fn none_assigned_denies() {
        let s = PlantScope::NoneAssigned;
        assert!(!s.contains(1));
        assert_eq!(s.allow_list(), Some([].as_slice()));
    }
}
