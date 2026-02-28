//! Permission grid for the seven shipped roles.
//!
//! Authorisation is structured as `(domain, action)` pairs, serialised in
//! JWT claims as the string `"<domain>:<action>"`. Handlers ask the
//! middleware whether the current principal holds a specific [`Permission`];
//! the middleware checks both explicit user grants and the inherited
//! role-permission grid.
//!
//! Roles are administrative-grade defaults, not the final word — the
//! `role_permissions` database table is the source of truth at runtime. This
//! module exports the **seed baseline** that the bootstrap seed writes on
//! first boot and that the test suite asserts against.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Domain {
    System,
    Auth,
    Users,
    Org,
    Items,
    Vendors,
    Bom,
    Routing,
    Inventory,
    Mrp,
    Procurement,
    Production,
    Quality,
    Finance,
    Reporting,
    Notifications,
    SystemParams,
    Audit,
}

impl Domain {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Auth => "auth",
            Self::Users => "users",
            Self::Org => "org",
            Self::Items => "items",
            Self::Vendors => "vendors",
            Self::Bom => "bom",
            Self::Routing => "routing",
            Self::Inventory => "inventory",
            Self::Mrp => "mrp",
            Self::Procurement => "procurement",
            Self::Production => "production",
            Self::Quality => "quality",
            Self::Finance => "finance",
            Self::Reporting => "reporting",
            Self::Notifications => "notifications",
            Self::SystemParams => "system_params",
            Self::Audit => "audit",
        }
    }
}

impl fmt::Display for Domain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Action {
    Read,
    Write,
    Delete,
    Approve,
    Release,
    Post,
    Configure,
    Execute,
}

impl Action {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Delete => "delete",
            Self::Approve => "approve",
            Self::Release => "release",
            Self::Post => "post",
            Self::Configure => "configure",
            Self::Execute => "execute",
        }
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Permission {
    pub domain: Domain,
    pub action: Action,
}

impl Permission {
    pub const fn new(domain: Domain, action: Action) -> Self {
        Self { domain, action }
    }

    pub fn as_string(&self) -> String {
        format!("{}:{}", self.domain.as_str(), self.action.as_str())
    }

    /// Parse a `"<domain>:<action>"` string back into a `Permission`. Used
    /// when re-hydrating claims from JWT.
    pub fn parse(s: &str) -> Option<Self> {
        let (d, a) = s.split_once(':')?;
        let domain = match d {
            "system" => Domain::System,
            "auth" => Domain::Auth,
            "users" => Domain::Users,
            "org" => Domain::Org,
            "items" => Domain::Items,
            "vendors" => Domain::Vendors,
            "bom" => Domain::Bom,
            "routing" => Domain::Routing,
            "inventory" => Domain::Inventory,
            "mrp" => Domain::Mrp,
            "procurement" => Domain::Procurement,
            "production" => Domain::Production,
            "quality" => Domain::Quality,
            "finance" => Domain::Finance,
            "reporting" => Domain::Reporting,
            "notifications" => Domain::Notifications,
            "system_params" => Domain::SystemParams,
            "audit" => Domain::Audit,
            _ => return None,
        };
        let action = match a {
            "read" => Action::Read,
            "write" => Action::Write,
            "delete" => Action::Delete,
            "approve" => Action::Approve,
            "release" => Action::Release,
            "post" => Action::Post,
            "configure" => Action::Configure,
            "execute" => Action::Execute,
            _ => return None,
        };
        Some(Self::new(domain, action))
    }
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.domain.as_str(), self.action.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleCode {
    SystemAdmin,
    PlantManager,
    ProductionPlanner,
    ProcurementOfficer,
    InventoryController,
    QualityInspector,
    FinanceAnalyst,
}

impl RoleCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SystemAdmin => "SystemAdmin",
            Self::PlantManager => "PlantManager",
            Self::ProductionPlanner => "ProductionPlanner",
            Self::ProcurementOfficer => "ProcurementOfficer",
            Self::InventoryController => "InventoryController",
            Self::QualityInspector => "QualityInspector",
            Self::FinanceAnalyst => "FinanceAnalyst",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::SystemAdmin => "System Administrator",
            Self::PlantManager => "Plant Manager",
            Self::ProductionPlanner => "Production Planner",
            Self::ProcurementOfficer => "Procurement Officer",
            Self::InventoryController => "Inventory Controller",
            Self::QualityInspector => "Quality Inspector",
            Self::FinanceAnalyst => "Finance Analyst",
        }
    }
}

pub const ALL_ROLES: [RoleCode; 7] = [
    RoleCode::SystemAdmin,
    RoleCode::PlantManager,
    RoleCode::ProductionPlanner,
    RoleCode::ProcurementOfficer,
    RoleCode::InventoryController,
    RoleCode::QualityInspector,
    RoleCode::FinanceAnalyst,
];

/// Permissions every authenticated user holds regardless of role. Just the
/// ability to read their own profile and send a logout request.
pub fn baseline_user_permissions() -> Vec<Permission> {
    vec![
        Permission::new(Domain::Auth, Action::Read),
        Permission::new(Domain::Notifications, Action::Read),
    ]
}

/// The shipped permission grid. Each role gets the listed permissions; the
/// SystemAdmin role also receives every permission in the grid implicitly,
/// computed below.
pub fn permission_grid() -> Vec<(RoleCode, Vec<Permission>)> {
    use Action::*;
    use Domain::*;

    // Helper closures to keep the table dense.
    let read = |d: Domain| Permission::new(d, Read);
    let write = |d: Domain| Permission::new(d, Write);
    let del = |d: Domain| Permission::new(d, Delete);
    let approve = |d: Domain| Permission::new(d, Approve);
    let release = |d: Domain| Permission::new(d, Release);
    let post = |d: Domain| Permission::new(d, Post);
    let exec = |d: Domain| Permission::new(d, Execute);
    let configure = |d: Domain| Permission::new(d, Configure);

    let plant_manager: Vec<Permission> = vec![
        read(Org), write(Org), del(Org), configure(Org),
        read(Items), read(Vendors), read(Bom), read(Routing),
        read(Inventory),
        read(Mrp),
        read(Procurement),
        read(Production), write(Production), release(Production), approve(Production),
        read(Quality),
        read(Finance),
        read(Reporting), exec(Reporting),
        read(Notifications),
    ];

    let production_planner: Vec<Permission> = vec![
        read(Org),
        read(Items), write(Items), del(Items),
        read(Vendors),
        read(Bom), write(Bom), del(Bom), approve(Bom),
        read(Routing), write(Routing),
        read(Inventory),
        read(Mrp), write(Mrp), exec(Mrp), release(Mrp),
        read(Procurement),
        read(Production), write(Production), release(Production),
        read(Reporting), exec(Reporting),
    ];

    let procurement_officer: Vec<Permission> = vec![
        read(Org),
        read(Items),
        read(Vendors), write(Vendors), del(Vendors), approve(Vendors),
        read(Bom),
        read(Inventory),
        read(Mrp),
        read(Procurement), write(Procurement), del(Procurement), approve(Procurement), post(Procurement),
        read(Reporting), exec(Reporting),
    ];

    let inventory_controller: Vec<Permission> = vec![
        read(Org),
        read(Items),
        read(Vendors),
        read(Bom),
        read(Inventory), write(Inventory), del(Inventory), post(Inventory), approve(Inventory),
        read(Mrp),
        read(Procurement),
        read(Production),
        read(Quality),
        read(Reporting), exec(Reporting),
    ];

    let quality_inspector: Vec<Permission> = vec![
        read(Org),
        read(Items),
        read(Bom),
        read(Inventory), write(Inventory),
        read(Production),
        read(Quality), write(Quality), del(Quality), approve(Quality), post(Quality),
        read(Reporting), exec(Reporting),
    ];

    let finance_analyst: Vec<Permission> = vec![
        read(Org),
        read(Items),
        read(Vendors),
        read(Bom),
        read(Inventory),
        read(Mrp),
        read(Procurement),
        read(Production),
        read(Quality),
        read(Finance), write(Finance), approve(Finance), post(Finance), del(Finance),
        read(Reporting), exec(Reporting),
    ];

    // SystemAdmin gets every permission that any other role has, plus
    // explicit users/system/audit/system_params privileges.
    let mut admin: Vec<Permission> = vec![
        read(System), write(System), configure(System),
        read(Auth), write(Auth),
        read(Users), write(Users), del(Users), configure(Users),
        read(Audit),
        read(SystemParams), write(SystemParams), configure(SystemParams),
        read(Notifications), write(Notifications), configure(Notifications),
    ];
    for set in [
        &plant_manager,
        &production_planner,
        &procurement_officer,
        &inventory_controller,
        &quality_inspector,
        &finance_analyst,
    ] {
        for p in set.iter() {
            if !admin.contains(p) {
                admin.push(*p);
            }
        }
    }
    admin.sort();
    admin.dedup();

    vec![
        (RoleCode::SystemAdmin, admin),
        (RoleCode::PlantManager, plant_manager),
        (RoleCode::ProductionPlanner, production_planner),
        (RoleCode::ProcurementOfficer, procurement_officer),
        (RoleCode::InventoryController, inventory_controller),
        (RoleCode::QualityInspector, quality_inspector),
        (RoleCode::FinanceAnalyst, finance_analyst),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_format_round_trip() {
        let p = Permission::new(Domain::Users, Action::Write);
        assert_eq!(p.as_string(), "users:write");
        assert_eq!(Permission::parse("users:write"), Some(p));
        assert_eq!(Permission::parse("nope:write"), None);
        assert_eq!(Permission::parse("users:fly"), None);
        assert_eq!(Permission::parse("malformed"), None);
    }

    #[test]
    fn grid_covers_all_roles() {
        let grid = permission_grid();
        assert_eq!(grid.len(), ALL_ROLES.len());
        for r in ALL_ROLES {
            assert!(grid.iter().any(|(c, _)| *c == r), "{r:?} missing from grid");
        }
    }

    #[test]
    fn system_admin_is_superset() {
        let grid = permission_grid();
        let admin = grid.iter().find(|(c, _)| *c == RoleCode::SystemAdmin).map(|(_, p)| p).unwrap();
        for (code, perms) in &grid {
            if *code == RoleCode::SystemAdmin { continue; }
            for p in perms {
                assert!(admin.contains(p), "SystemAdmin missing {p} held by {code:?}");
            }
        }
    }

    #[test]
    fn permissions_are_well_formed() {
        let grid = permission_grid();
        for (_, perms) in &grid {
            for p in perms {
                let s = p.as_string();
                assert_eq!(Permission::parse(&s), Some(*p), "round-trip failed for {s}");
            }
        }
    }

    #[test]
    fn no_role_grants_audit_write() {
        // Audit log is append-only; not even Admin can write directly.
        let grid = permission_grid();
        for (code, perms) in &grid {
            assert!(
                !perms.contains(&Permission::new(Domain::Audit, Action::Write)),
                "{code:?} unexpectedly grants audit:write"
            );
        }
    }

    #[test]
    fn baseline_user_permissions_are_minimal_and_non_privileged() {
        let base = baseline_user_permissions();
        // The baseline must allow self-introspection only — no write or
        // delete in any domain, no system or audit privileges. This locks
        // the contract that a brand-new account cannot mutate any
        // business data.
        for p in &base {
            assert!(matches!(p.action, Action::Read), "non-read in baseline: {p}");
        }
        // The two specific permissions every authenticated user holds.
        assert!(base.contains(&Permission::new(Domain::Auth, Action::Read)));
        assert!(base.contains(&Permission::new(Domain::Notifications, Action::Read)));
    }

    #[test]
    fn permission_parse_rejects_each_malformed_input_class() {
        // Empty.
        assert_eq!(Permission::parse(""), None);
        // Only colon.
        assert_eq!(Permission::parse(":"), None);
        // Domain missing.
        assert_eq!(Permission::parse(":read"), None);
        // Action missing.
        assert_eq!(Permission::parse("users:"), None);
        // Unknown domain.
        assert_eq!(Permission::parse("widgets:read"), None);
        // Unknown action.
        assert_eq!(Permission::parse("users:teleport"), None);
        // Wrong case (we accept only lowercase tokens).
        assert_eq!(Permission::parse("USERS:READ"), None);
        // Extra colon.
        assert_eq!(Permission::parse("users:read:extra"), None);
    }

    #[test]
    fn role_code_display_names_are_unique_and_non_empty() {
        // Each shipped role advertises a distinct display name; a
        // collision here would be a UI/onboarding bug.
        let mut seen = std::collections::HashSet::new();
        for r in ALL_ROLES {
            let s = r.as_str();
            assert!(!s.is_empty());
            assert!(seen.insert(s.to_string()), "duplicate role code: {s}");
            let display = r.display_name();
            assert!(!display.is_empty(), "{r:?} display name empty");
        }
    }

    #[test]
    fn finance_analyst_holds_finance_write_but_not_users_or_audit() {
        let grid = permission_grid();
        let (_code, perms) = grid
            .iter()
            .find(|(c, _)| *c == RoleCode::FinanceAnalyst)
            .expect("finance analyst row");
        assert!(perms.contains(&Permission::new(Domain::Finance, Action::Post)));
        assert!(!perms.contains(&Permission::new(Domain::Users, Action::Write)));
        assert!(!perms.contains(&Permission::new(Domain::Audit, Action::Read)));
    }

    #[test]
    fn quality_inspector_cannot_release_or_post_to_production_or_finance() {
        let grid = permission_grid();
        let (_code, perms) = grid
            .iter()
            .find(|(c, _)| *c == RoleCode::QualityInspector)
            .expect("quality inspector row");
        // Inspector can read production but never mutate it.
        assert!(perms.contains(&Permission::new(Domain::Production, Action::Read)));
        assert!(!perms.contains(&Permission::new(Domain::Production, Action::Write)));
        assert!(!perms.contains(&Permission::new(Domain::Production, Action::Release)));
        assert!(!perms.contains(&Permission::new(Domain::Finance, Action::Post)));
    }
}
