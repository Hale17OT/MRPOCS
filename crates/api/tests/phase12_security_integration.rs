//! Phase 12 acceptance tests: OpenAPI gating, plant-scope enforcement,
//! AR automation parity, auto-cancel sweep, audit completeness,
//! reporting contract narrowing, encryption-at-rest persistence.
//!
//! These tests are structured as a self-contained integration suite and
//! share a single Postgres + connection pool. They use `MRP_PUBLIC_OPENAPI`
//! both true and false via swappable `AppConfig` instances; each test
//! builds its own Actix app so the gating closure binds the right value.

use actix_web::{middleware as actix_mw, test, web, App};
use chrono::Duration;
use diesel::prelude::*;
use diesel_async::RunQueryDsl;
use mrp_api::{
    auth, catalog, finance, health, inventory, metrics, openapi, org, production, reporting, seed,
    users, AppState,
};
use mrp_auth::JwtConfig;
use mrp_common::config::AppConfig;
use mrp_crypto::{KeyRing, SecretKey};
use serde_json::Value;
use std::sync::Arc;

const TEST_JWT_SECRET: &str = "this-is-a-32-byte-test-secret-not-real-1234567890";

fn database_url() -> String {
    std::env::var("MRP_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://mrp:mrp@postgres:5432/mrp".into())
}

async fn setup_state(public_openapi: bool) -> web::Data<AppState> {
    let url = database_url();
    mrp_storage::run_pending_migrations(&url).expect("migrations");
    let config = AppConfig {
        bind: "0.0.0.0:0".into(),
        database_url: url.clone(),
        pool_max_size: 4,
        kek_path: "/tmp/test-kek".into(),
        jwt_secret: TEST_JWT_SECRET.into(),
        access_token_ttl_seconds: 600,
        refresh_token_ttl_seconds: 3600,
        bcrypt_cost: 4,
        max_login_attempts: 50,
        lockout_duration_seconds: 60,
        public_openapi,
        mode: "tests".into(),
        log_level: "warn".into(),
        auto_cancel_interval_seconds: 0,
    };
    let pool = mrp_storage::build_pool(&url, 4).await.expect("pool");
    seed::run_idempotent_seed(&pool, &config).await.expect("seed");
    let jwt = Arc::new(
        JwtConfig::new(
            TEST_JWT_SECRET,
            "mrp.local",
            Duration::seconds(config.access_token_ttl_seconds as i64),
            Duration::seconds(config.refresh_token_ttl_seconds as i64),
        )
        .expect("jwt"),
    );
    let keyring = Arc::new(KeyRing::new(1, SecretKey::random()));
    let metrics_obj = metrics::Metrics::new().expect("metrics");
    web::Data::new(AppState {
        config,
        pool,
        metrics: metrics_obj,
        jwt,
        keyring,
    })
}

fn build_app_with_visibility(
    state: web::Data<AppState>,
    public_openapi: bool,
) -> App<
    impl actix_web::dev::ServiceFactory<
        actix_web::dev::ServiceRequest,
        Config = (),
        Response = actix_web::dev::ServiceResponse,
        Error = actix_web::Error,
        InitError = (),
    >,
> {
    App::new()
        .app_data(state)
        .wrap(actix_mw::NormalizePath::trim())
        .configure(health::configure)
        .configure(metrics::configure)
        .configure(move |cfg| openapi::configure_with_visibility(cfg, public_openapi))
        .configure(auth::configure)
        .configure(users::configure)
        .configure(org::configure)
        .configure(catalog::configure)
        .configure(inventory::configure)
        .configure(finance::configure)
        .configure(production::configure)
        .configure(reporting::configure)
}

fn login_request(username: &str, password: &str) -> actix_web::test::TestRequest {
    test::TestRequest::post()
        .uri("/auth/login")
        .set_json(serde_json::json!({
            "username": username,
            "password": password,
        }))
}

async fn admin_token<S>(app: &S) -> String
where
    S: actix_web::dev::Service<
        actix_http::Request,
        Response = actix_web::dev::ServiceResponse,
        Error = actix_web::Error,
    >,
{
    let pw = std::env::var("MRP_ADMIN_PASSWORD").unwrap_or_else(|_| "ChangeMe!Now42".into());
    let req = login_request("admin", &pw).to_request();
    let pair: Value = test::call_and_read_body_json(app, req).await;
    pair["access_token"].as_str().unwrap().to_string()
}

// =============================================================================
// A — OpenAPI exposure control
// =============================================================================

#[actix_web::test]
async fn public_openapi_allows_anonymous() {
    let state = setup_state(true).await;
    let app = test::init_service(build_app_with_visibility(state, true)).await;
    let req = test::TestRequest::get().uri("/openapi.json").to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 200, "public mode must serve spec anonymously");
}

#[actix_web::test]
async fn private_openapi_rejects_anonymous() {
    let state = setup_state(false).await;
    let app = test::init_service(build_app_with_visibility(state, false)).await;
    let req = test::TestRequest::get().uri("/openapi.json").to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(
        resp.status(),
        401,
        "private mode must reject anonymous OpenAPI access"
    );
}

#[actix_web::test]
async fn private_openapi_accepts_system_read() {
    // Admin holds system:read.
    let state = setup_state(false).await;
    let app = test::init_service(build_app_with_visibility(state, false)).await;
    let token = admin_token(&app).await;
    let req = test::TestRequest::get()
        .uri("/openapi.json")
        .insert_header(("authorization", format!("Bearer {token}")))
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 200);
}

#[actix_web::test]
async fn private_swagger_redirect_gated() {
    let state = setup_state(false).await;
    let app = test::init_service(build_app_with_visibility(state, false)).await;
    let req = test::TestRequest::get().uri("/swagger-ui").to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 401);
}

// =============================================================================
// G — Reporting contract narrowing
// =============================================================================

#[actix_web::test]
async fn commerce_reports_now_supported() {
    // The phase-12 contract narrowed sales_conversion / return_rate / gmv
    // to 422. Phase-13 wires real source data; this regression test makes
    // sure the previously-unsupported codes now return 200.
    let state = setup_state(true).await;
    let app = test::init_service(build_app_with_visibility(state, true)).await;
    let token = admin_token(&app).await;
    for code in ["sales_conversion", "return_rate", "gmv"] {
        let req = test::TestRequest::post()
            .uri(&format!("/reports/{code}/run"))
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({"parameters": {}}))
            .to_request();
        let resp = test::call_service(&app, req).await;
        assert_eq!(
            resp.status(),
            200,
            "{code} must now succeed (was 422 in phase 12)"
        );
    }
}

#[actix_web::test]
async fn supported_report_returns_csv() {
    let state = setup_state(true).await;
    let app = test::init_service(build_app_with_visibility(state, true)).await;
    let token = admin_token(&app).await;
    let req = test::TestRequest::post()
        .uri("/reports/mrp_exception_summary/run")
        .insert_header(("authorization", format!("Bearer {token}")))
        .set_json(serde_json::json!({"parameters": {}}))
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 200);
    let body = test::read_body(resp).await;
    let text = std::str::from_utf8(&body).unwrap();
    // CSV header is always present even when zero rows.
    assert!(text.starts_with("classification"));
}

// =============================================================================
// E — Auto-cancel sweep
// =============================================================================

#[actix_web::test]
async fn auto_cancel_sweep_dry_run_lists_matches_without_mutating() {
    let state = setup_state(true).await;
    let app = test::init_service(build_app_with_visibility(state, true)).await;
    let token = admin_token(&app).await;

    // Override a high timeout so nothing real is mutated by the dry-run.
    let req = test::TestRequest::post()
        .uri("/system/orders/auto-cancel")
        .insert_header(("authorization", format!("Bearer {token}")))
        .set_json(serde_json::json!({
            "timeout_minutes_override": 525_600,
            "dry_run": true,
        }))
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 200);
    let body: Value = test::read_body_json(resp).await;
    assert!(body["dry_run"].as_bool().unwrap_or(false));
    assert_eq!(body["timeout_minutes"].as_i64(), Some(525_600));
    assert!(body["cancelled"].as_array().unwrap().is_empty());
}

#[actix_web::test]
async fn auto_cancel_requires_system_configure() {
    // A fresh user with no roles cannot invoke the sweep.
    let state = setup_state(true).await;
    let app = test::init_service(build_app_with_visibility(state.clone(), true)).await;
    let admin = admin_token(&app).await;
    let username = format!("noscope-{}", unique());

    let create = test::TestRequest::post()
        .uri("/users")
        .insert_header(("authorization", format!("Bearer {admin}")))
        .set_json(serde_json::json!({
            "username": username,
            "email": format!("{username}@test.local"),
            "password": "Correct!Password123",
            "full_name": "No Scope",
            "roles": []
        }))
        .to_request();
    let resp = test::call_service(&app, create).await;
    assert_eq!(resp.status(), 201, "user create must succeed for admin");

    // Login as the new user.
    let pair: Value = test::call_and_read_body_json(
        &app,
        login_request(&username, "Correct!Password123").to_request(),
    )
    .await;
    let token = pair["access_token"].as_str().unwrap();
    let sweep = test::TestRequest::post()
        .uri("/system/orders/auto-cancel")
        .insert_header(("authorization", format!("Bearer {token}")))
        .set_json(serde_json::json!({"dry_run": true}))
        .to_request();
    let resp = test::call_service(&app, sweep).await;
    assert_eq!(resp.status(), 403);
}

// =============================================================================
// C — Encryption-at-rest persistence
// =============================================================================

#[actix_web::test]
async fn create_user_writes_sealed_personnel_secret() {
    let state = setup_state(true).await;
    let app = test::init_service(build_app_with_visibility(state.clone(), true)).await;
    let admin = admin_token(&app).await;
    let username = format!("crypto-{}", unique());

    let create = test::TestRequest::post()
        .uri("/users")
        .insert_header(("authorization", format!("Bearer {admin}")))
        .set_json(serde_json::json!({
            "username": username,
            "email": format!("{username}@test.local"),
            "password": "Correct!Password123",
            "full_name": "Crypto Tester",
            "roles": []
        }))
        .to_request();
    let body: Value = test::call_and_read_body_json(&app, create).await;
    let user_id = body["id"].as_i64().expect("user id");

    // Direct DB query: row must exist, ciphertext must not contain the
    // plaintext full name.
    use mrp_storage::schema::personnel_secrets;
    let mut conn = state.pool.get().await.expect("conn");
    let row: Option<(i64, i32, Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>)> = personnel_secrets::table
        .filter(personnel_secrets::user_id.eq(user_id))
        .select((
            personnel_secrets::user_id,
            personnel_secrets::key_version,
            personnel_secrets::wrap_nonce,
            personnel_secrets::wrapped_dek,
            personnel_secrets::payload_nonce,
            personnel_secrets::ciphertext,
        ))
        .first::<(i64, i32, Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>)>(&mut conn)
        .await
        .optional()
        .expect("query");
    let (_, key_version, wrap_nonce, wrapped_dek, payload_nonce, ciphertext) =
        row.expect("personnel_secrets row must exist after user create");
    assert_eq!(key_version, 1);
    assert_eq!(wrap_nonce.len(), 12);
    assert_eq!(payload_nonce.len(), 12);
    assert!(!wrapped_dek.is_empty());
    // Plaintext must not appear in the ciphertext.
    assert!(
        ciphertext
            .windows("Crypto Tester".len())
            .all(|w| w != b"Crypto Tester"),
        "ciphertext must not contain plaintext PII"
    );
}

// =============================================================================
// F — Audit completeness
// =============================================================================

#[actix_web::test]
async fn user_create_writes_audit_row() {
    let state = setup_state(true).await;
    let app = test::init_service(build_app_with_visibility(state.clone(), true)).await;
    let admin = admin_token(&app).await;
    let username = format!("audit-{}", unique());

    let create = test::TestRequest::post()
        .uri("/users")
        .insert_header(("authorization", format!("Bearer {admin}")))
        .set_json(serde_json::json!({
            "username": username,
            "email": format!("{username}@test.local"),
            "password": "Correct!Password123",
            "full_name": "Audit User",
            "roles": []
        }))
        .to_request();
    let body: Value = test::call_and_read_body_json(&app, create).await;
    let user_id = body["id"].as_i64().expect("user id");

    let mut conn = state.pool.get().await.expect("conn");
    let events = mrp_storage::repos::audit::list_for_record(
        &mut conn,
        "users",
        &user_id.to_string(),
        10,
    )
    .await
    .expect("audit lookup");
    assert!(!events.is_empty(), "user create must leave an audit trail");
    // Either application-layer (insert with actor_user_id set) or
    // backstop (`actor_label = 'db.trigger'`) qualifies.
    let any_application_layer = events
        .iter()
        .any(|e| e.action == "insert" && e.actor_user_id.is_some());
    let any_backstop = events
        .iter()
        .any(|e| e.actor_label.as_deref() == Some("db.trigger"));
    assert!(
        any_application_layer || any_backstop,
        "expected application or backstop audit row, got {events:#?}"
    );
}

// =============================================================================
// B (extended) — cross-domain plant-scope deny
// =============================================================================

#[actix_web::test]
async fn scoped_principal_denied_cross_plant_warehouse() {
    let state = setup_state(true).await;
    let app = test::init_service(build_app_with_visibility(state.clone(), true)).await;
    let admin = admin_token(&app).await;

    // Admin creates two plants and a warehouse under plant_a.
    let pa_code = format!("PLTA{}", unique());
    let pb_code = format!("PLTB{}", unique());
    let plant_a: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/plants")
            .insert_header(("authorization", format!("Bearer {admin}")))
            .set_json(serde_json::json!({"code": pa_code, "name": "Plant A"}))
            .to_request(),
    )
    .await;
    let plant_a_id = plant_a["id"].as_i64().unwrap();
    let plant_b: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/plants")
            .insert_header(("authorization", format!("Bearer {admin}")))
            .set_json(serde_json::json!({"code": pb_code, "name": "Plant B"}))
            .to_request(),
    )
    .await;
    let plant_b_id = plant_b["id"].as_i64().unwrap();

    // Create a scoped user assigned to PlantManager limited to plant_b.
    let username = format!("scoped-{}", unique());
    let _: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/users")
            .insert_header(("authorization", format!("Bearer {admin}")))
            .set_json(serde_json::json!({
                "username": username,
                "email": format!("{username}@test.local"),
                "password": "Correct!Password123",
                "full_name": "Scoped Manager",
                "roles": []
            }))
            .to_request(),
    )
    .await;
    // Look up user id via the principal endpoint after login.
    let pair: Value = test::call_and_read_body_json(
        &app,
        login_request(&username, "Correct!Password123").to_request(),
    )
    .await;
    let user_token = pair["access_token"].as_str().unwrap().to_string();
    let me: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::get()
            .uri("/users/me")
            .insert_header(("authorization", format!("Bearer {user_token}")))
            .to_request(),
    )
    .await;
    let user_id = me["id"].as_i64().unwrap();

    // Admin grants PlantManager scoped to plant_b only.
    let _: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri(&format!("/users/{user_id}/roles"))
            .insert_header(("authorization", format!("Bearer {admin}")))
            .set_json(serde_json::json!({
                "role": "PlantManager",
                "plant_scope": plant_b_id,
            }))
            .to_request(),
    )
    .await;

    // Re-login to pick up new role.
    let pair: Value = test::call_and_read_body_json(
        &app,
        login_request(&username, "Correct!Password123").to_request(),
    )
    .await;
    let user_token = pair["access_token"].as_str().unwrap().to_string();

    // Attempt to create a warehouse under plant_a → must be 403.
    let create_a = test::TestRequest::post()
        .uri("/warehouses")
        .insert_header(("authorization", format!("Bearer {user_token}")))
        .set_json(serde_json::json!({
            "plant_id": plant_a_id,
            "code": format!("WHA{}", unique()),
            "name": "Forbidden Warehouse"
        }))
        .to_request();
    let resp = test::call_service(&app, create_a).await;
    assert_eq!(resp.status(), 403, "scoped user must not create warehouse cross-plant");

    // Warehouse under plant_b should still succeed.
    let create_b = test::TestRequest::post()
        .uri("/warehouses")
        .insert_header(("authorization", format!("Bearer {user_token}")))
        .set_json(serde_json::json!({
            "plant_id": plant_b_id,
            "code": format!("WHB{}", unique()),
            "name": "Allowed Warehouse"
        }))
        .to_request();
    let resp = test::call_service(&app, create_b).await;
    assert_eq!(resp.status(), 201, "scoped user must succeed in-scope");
}

// =============================================================================
// C (extended) — inline finance-amount envelope columns populated on insert
// =============================================================================

#[actix_web::test]
async fn voucher_post_writes_inline_seal_columns() {
    let state = setup_state(true).await;
    let app = test::init_service(build_app_with_visibility(state.clone(), true)).await;
    let token = admin_token(&app).await;
    let auth_header = ("authorization", format!("Bearer {token}"));

    let voucher: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/finance/journal-vouchers")
            .insert_header(auth_header.clone())
            .set_json(serde_json::json!({
                "voucher_date": "05/19/2026",
                "description": "Envelope test",
                "source_doc_type": "TestEnvelope",
                "source_doc_id": 1234,
                "lines": [
                    {"account_code": "1100", "debit": "42.00", "memo": "test"},
                    {"account_code": "2100", "credit": "42.00", "memo": "test"}
                ]
            }))
            .to_request(),
    )
    .await;
    let line_ids: Vec<i64> = voucher["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_i64().unwrap())
        .collect();
    assert_eq!(line_ids.len(), 2);

    // Every line must carry its envelope columns inline. The DB CHECK
    // also enforces all-or-none, so a single populated column implies
    // the rest are populated; we still verify each one to make the
    // intent explicit.
    use mrp_storage::schema::journal_voucher_lines;
    let mut conn = state.pool.get().await.expect("conn");
    for line_id in line_ids {
        let row: Option<(
            Option<i32>,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
            Option<Vec<u8>>,
        )> = journal_voucher_lines::table
            .filter(journal_voucher_lines::id.eq(line_id))
            .select((
                journal_voucher_lines::seal_key_version,
                journal_voucher_lines::seal_wrap_nonce,
                journal_voucher_lines::seal_wrapped_dek,
                journal_voucher_lines::seal_payload_nonce,
                journal_voucher_lines::seal_ciphertext,
            ))
            .first(&mut conn)
            .await
            .optional()
            .expect("query");
        let (kv, wn, wd, pn, ct) = row.expect("row must exist");
        assert_eq!(kv, Some(1), "seal_key_version must be the active KEK");
        assert_eq!(wn.as_ref().map(|v| v.len()), Some(12));
        assert_eq!(pn.as_ref().map(|v| v.len()), Some(12));
        assert!(wd.as_ref().map(|v| v.len()).unwrap_or(0) >= 16);
        assert!(ct.as_ref().map(|v| v.len()).unwrap_or(0) >= 16);
    }
}

// =============================================================================
// helpers
// =============================================================================

fn unique() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    format!("{}", n % 1_000_000_000_000)
}
