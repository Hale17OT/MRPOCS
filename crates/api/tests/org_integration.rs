//! Phase 3 org master-data integration test.
//!
//! Exercises the cap policy (warehouses per plant, shifts per work-center
//! per day) and capacity calculation against the live Postgres backing the
//! `tests` compose service.

use actix_web::{middleware as actix_mw, test, web, App};
use chrono::Duration;
use mrp_api::{auth, health, metrics, openapi, org, seed, users, AppState};
use mrp_auth::JwtConfig;
use mrp_common::config::AppConfig;
use mrp_crypto::{KeyRing, SecretKey};
use serde_json::Value;
use std::sync::Arc;

const TEST_JWT_SECRET: &str = "this-is-a-32-byte-test-secret-not-real-1234567890";

async fn setup_state() -> web::Data<AppState> {
    let database_url = std::env::var("MRP_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://mrp:mrp@postgres:5432/mrp".to_string());
    mrp_storage::run_pending_migrations(&database_url).expect("migrations");

    let config = AppConfig {
        bind: "0.0.0.0:0".into(),
        database_url: database_url.clone(),
        pool_max_size: 4,
        kek_path: "/tmp/test-kek".into(),
        jwt_secret: TEST_JWT_SECRET.into(),
        access_token_ttl_seconds: 600,
        refresh_token_ttl_seconds: 3600,
        bcrypt_cost: 4,
        max_login_attempts: 50,
        lockout_duration_seconds: 60,
        public_openapi: true,
        mode: "tests".into(),
        log_level: "warn".into(),
        auto_cancel_interval_seconds: 0,
    };

    let pool = mrp_storage::build_pool(&database_url, 4).await.expect("pool");
    seed::run_idempotent_seed(&pool, &config).await.expect("seed");

    let jwt = Arc::new(
        JwtConfig::new(
            TEST_JWT_SECRET,
            "mrp.local",
            Duration::seconds(600),
            Duration::seconds(3600),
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

fn build_app(
    state: web::Data<AppState>,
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
        .configure(openapi::configure)
        .configure(auth::configure)
        .configure(users::configure)
        .configure(org::configure)
}

fn admin_password() -> String {
    std::env::var("MRP_ADMIN_PASSWORD").unwrap_or_else(|_| "ChangeMe!Now42".into())
}

fn admin_login_req() -> actix_web::test::TestRequest {
    test::TestRequest::post().uri("/auth/login").set_json(serde_json::json!({
        "username": "admin",
        "password": admin_password(),
    }))
}

fn unique_code(prefix: &str) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    // Code regex: ^[A-Z][A-Z0-9_-]{1,31}$
    format!("{prefix}{}", n % 1_000_000_000)
        .to_uppercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(32)
        .collect()
}

#[actix_web::test]
async fn capacity_report_reflects_assigned_shifts() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let pair: Value = test::call_and_read_body_json(&app, admin_login_req().to_request()).await;
    let token = pair["access_token"].as_str().expect("access_token").to_string();

    let plant_code = unique_code("PLT");
    let line_code = unique_code("LN");
    let wc_code = unique_code("WC");
    let shift_code = unique_code("SH");

    // Plant
    let plant: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/plants")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({"code": plant_code, "name": "Test Plant"}))
            .to_request(),
    )
    .await;
    let plant_id = plant["id"].as_i64().unwrap();

    // Production line
    let line: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/production-lines")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "plant_id": plant_id, "code": line_code, "name": "Test Line"
            }))
            .to_request(),
    )
    .await;
    let line_id = line["id"].as_i64().unwrap();

    // Work center
    let wc: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/work-centers")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "production_line_id": line_id, "code": wc_code, "name": "Test WC"
            }))
            .to_request(),
    )
    .await;
    let wc_id = wc["id"].as_i64().unwrap();

    // 8-hour shift (06:00 → 14:00)
    let shift: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/shifts")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "plant_id": plant_id,
                "code": shift_code,
                "name": "Day",
                "start_minute": 360,
                "end_minute": 840,
            }))
            .to_request(),
    )
    .await;
    let shift_id = shift["id"].as_i64().unwrap();
    assert_eq!(shift["duration_minutes"], 480);

    // Assign shift effective 2026-05-19
    let assign_resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!("/work-centers/{wc_id}/shifts"))
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "shift_id": shift_id,
                "effective_from": "05/19/2026",
            }))
            .to_request(),
    )
    .await;
    assert_eq!(assign_resp.status(), 201);

    // Capacity for that single day must be 480 minutes (8 hours), planned 0.
    let cap: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::get()
            .uri(&format!(
                "/work-centers/{wc_id}/capacity?from=05/19/2026&to=05/19/2026"
            ))
            .insert_header(("authorization", format!("Bearer {token}")))
            .to_request(),
    )
    .await;
    assert_eq!(cap["total_available_minutes"], 480);
    assert_eq!(cap["total_planned_minutes"], 0);
    assert_eq!(cap["aggregate_overallocated"], false);
}

#[actix_web::test]
async fn warehouse_cap_enforced_per_plant() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let pair: Value = test::call_and_read_body_json(&app, admin_login_req().to_request()).await;
    let token = pair["access_token"].as_str().expect("access_token").to_string();

    let plant_code = unique_code("PLTW");
    let plant: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/plants")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({"code": plant_code, "name": "Cap Test"}))
            .to_request(),
    )
    .await;
    let plant_id = plant["id"].as_i64().unwrap();

    // Create 20 warehouses — should all succeed.
    for i in 0..20 {
        let resp = test::call_service(
            &app,
            test::TestRequest::post()
                .uri("/warehouses")
                .insert_header(("authorization", format!("Bearer {token}")))
                .set_json(serde_json::json!({
                    "plant_id": plant_id,
                    "code": format!("WH{:02}", i + 1),
                    "name": format!("Warehouse {}", i + 1),
                }))
                .to_request(),
        )
        .await;
        assert_eq!(resp.status(), 201, "warehouse {} should succeed", i + 1);
    }
    // 21st must be 409.
    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/warehouses")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "plant_id": plant_id,
                "code": "WH21",
                "name": "Overflow",
            }))
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 409);
    let body: Value = test::read_body_json(resp).await;
    assert_eq!(body["code"], "conflict");
}

#[actix_web::test]
async fn org_endpoints_require_auth() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;

    let resp = test::call_service(
        &app,
        test::TestRequest::get().uri("/plants").to_request(),
    )
    .await;
    assert_eq!(resp.status(), 401);
}
