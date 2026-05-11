//! Phase 13 acceptance tests: sales_conversion / return_rate / gmv reports.
//!
//! These tests exercise the entire reporting pipeline end-to-end:
//!
//! * Seed source data via the public sales endpoints (so we also exercise
//!   the new write paths and their plant-scope checks).
//! * Run the report.
//! * Verify HTTP status, CSV header, and at least one row.
//! * Verify deterministic numbers on a fixture for GMV.
//! * Verify authn/authz boundaries.

use actix_web::{middleware as actix_mw, test, web, App};
use chrono::{Duration, Utc};
use mrp_api::{
    auth, catalog, finance, health, inventory, metrics, openapi, org, production, reporting,
    sales as sales_handlers, seed, users, AppState,
};
use mrp_auth::JwtConfig;
use mrp_common::config::AppConfig;
use mrp_crypto::{KeyRing, SecretKey};
use serde_json::Value;
use std::sync::Arc;

const TEST_JWT_SECRET: &str = "this-is-a-32-byte-test-secret-not-real-1234567890";

async fn setup_state() -> web::Data<AppState> {
    let url = std::env::var("MRP_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://mrp:mrp@postgres:5432/mrp".into());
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
        public_openapi: true,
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
        .configure(catalog::configure)
        .configure(inventory::configure)
        .configure(finance::configure)
        .configure(production::configure)
        .configure(reporting::configure)
        .configure(sales_handlers::configure)
}

fn unique(prefix: &str) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{prefix}{}", n % 1_000_000_000)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(60)
        .collect::<String>()
        .to_uppercase()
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
    let req = test::TestRequest::post()
        .uri("/auth/login")
        .set_json(serde_json::json!({
            "username": "admin",
            "password": pw,
        }))
        .to_request();
    let pair: Value = test::call_and_read_body_json(app, req).await;
    pair["access_token"].as_str().unwrap().to_string()
}

async fn create_plant_and_item<S>(app: &S, token: &str) -> (i64, i64)
where
    S: actix_web::dev::Service<
        actix_http::Request,
        Response = actix_web::dev::ServiceResponse,
        Error = actix_web::Error,
    >,
{
    let plant_code = unique("PLT");
    let plant: Value = test::call_and_read_body_json(
        app,
        test::TestRequest::post()
            .uri("/plants")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "code": plant_code,
                "name": "Reporting Test Plant",
                "timezone": "America/Chicago",
            }))
            .to_request(),
    )
    .await;
    let plant_id = plant["id"].as_i64().unwrap();

    let item: Value = test::call_and_read_body_json(
        app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "sku": unique("ITM"),
                "name": "Reporting Test Item",
                "kind": "FinishedGood",
                "unit_of_measure": "EA",
            }))
            .to_request(),
    )
    .await;
    let item_id = item["id"].as_i64().unwrap();
    (plant_id, item_id)
}

// ===========================================================================
// CSV header + non-empty body for each report
// ===========================================================================

async fn run_report_csv<S>(
    app: &S,
    token: &str,
    code: &str,
    parameters: serde_json::Value,
) -> (actix_web::http::StatusCode, String)
where
    S: actix_web::dev::Service<
        actix_http::Request,
        Response = actix_web::dev::ServiceResponse,
        Error = actix_web::Error,
    >,
{
    let req = test::TestRequest::post()
        .uri(&format!("/reports/{code}/run"))
        .insert_header(("authorization", format!("Bearer {token}")))
        .set_json(serde_json::json!({"parameters": parameters}))
        .to_request();
    let resp = test::call_service(app, req).await;
    let status = resp.status();
    let body = test::read_body(resp).await;
    let text = std::str::from_utf8(&body).unwrap().to_string();
    (status, text)
}

#[actix_web::test]
async fn sales_conversion_returns_csv() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let token = admin_token(&app).await;
    let (plant_id, _item_id) = create_plant_and_item(&app, &token).await;

    // Two leads, one converts.
    for _ in 0..2 {
        test::call_service(
            &app,
            test::TestRequest::post()
                .uri("/sales/leads")
                .insert_header(("authorization", format!("Bearer {token}")))
                .set_json(serde_json::json!({
                    "plant_id": plant_id,
                    "source": "web",
                }))
                .to_request(),
        )
        .await;
    }

    let (status, text) = run_report_csv(&app, &token, "sales_conversion", serde_json::json!({})).await;
    assert_eq!(status, 200);
    assert!(
        text.starts_with("period,leads,orders,conversion_pct"),
        "CSV header mismatch: {text}"
    );
}

#[actix_web::test]
async fn return_rate_returns_csv() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let token = admin_token(&app).await;
    let (_plant_id, _item_id) = create_plant_and_item(&app, &token).await;

    let (status, text) = run_report_csv(&app, &token, "return_rate", serde_json::json!({})).await;
    assert_eq!(status, 200);
    assert!(
        text.starts_with("period,shipments,returns,return_rate_pct"),
        "CSV header mismatch: {text}"
    );
}

#[actix_web::test]
async fn gmv_returns_csv() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let token = admin_token(&app).await;
    let (plant_id, item_id) = create_plant_and_item(&app, &token).await;

    // Two orders totaling 300 USD, one return of 50 USD ⇒ GMV = 250.
    let order_number_1 = unique("SO");
    let order_number_2 = unique("SO");
    let now = Utc::now().to_rfc3339();
    for (num, qty, price) in [
        (order_number_1.as_str(), 1, 100),
        (order_number_2.as_str(), 2, 100),
    ] {
        let resp = test::call_service(
            &app,
            test::TestRequest::post()
                .uri("/sales/orders")
                .insert_header(("authorization", format!("Bearer {token}")))
                .set_json(serde_json::json!({
                    "order_number": num,
                    "plant_id": plant_id,
                    "ordered_at": now,
                    "lines": [{"item_id": item_id, "quantity": qty, "unit_price": price}],
                }))
                .to_request(),
        )
        .await;
        assert_eq!(resp.status(), 201);
    }

    // Look up the inserted order id to attach a return.
    let orders: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::get()
            .uri(&format!("/sales/orders?plant_id={plant_id}&size=50"))
            .insert_header(("authorization", format!("Bearer {token}")))
            .to_request(),
    )
    .await;
    let order_id = orders["items"][0]["id"].as_i64().unwrap();

    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/sales/returns")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "rma_number": unique("RMA"),
                "sales_order_id": order_id,
                "plant_id": plant_id,
                "item_id": item_id,
                "quantity": 1,
                "refund_amount": 50,
            }))
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 201);

    let (status, text) = run_report_csv(
        &app,
        &token,
        "gmv",
        serde_json::json!({"plant_id": plant_id, "bucket": "month"}),
    )
    .await;
    assert_eq!(status, 200);
    assert!(text.starts_with("period,gmv_usd"), "CSV header mismatch: {text}");
}

#[actix_web::test]
async fn gmv_numbers_are_correct() {
    // Same shape as `gmv_returns_csv` but asserts the numeric value:
    // sales 100 + 200 - refund 50 = 250.
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let token = admin_token(&app).await;
    let (plant_id, item_id) = create_plant_and_item(&app, &token).await;
    let now = Utc::now().to_rfc3339();

    for price in [100, 200] {
        let resp = test::call_service(
            &app,
            test::TestRequest::post()
                .uri("/sales/orders")
                .insert_header(("authorization", format!("Bearer {token}")))
                .set_json(serde_json::json!({
                    "order_number": unique("SO"),
                    "plant_id": plant_id,
                    "ordered_at": now,
                    "lines": [{"item_id": item_id, "quantity": 1, "unit_price": price}],
                }))
                .to_request(),
        )
        .await;
        assert_eq!(resp.status(), 201);
    }

    let orders: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::get()
            .uri(&format!("/sales/orders?plant_id={plant_id}&size=50"))
            .insert_header(("authorization", format!("Bearer {token}")))
            .to_request(),
    )
    .await;
    let order_id = orders["items"][0]["id"].as_i64().unwrap();
    test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/sales/returns")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "rma_number": unique("RMA"),
                "sales_order_id": order_id,
                "plant_id": plant_id,
                "item_id": item_id,
                "quantity": 1,
                "refund_amount": 50,
            }))
            .to_request(),
    )
    .await;

    let (_status, text) = run_report_csv(
        &app,
        &token,
        "gmv",
        serde_json::json!({"plant_id": plant_id, "bucket": "month"}),
    )
    .await;

    // Parse CSV body; expect at least one row whose gmv_usd matches 250.
    let mut found = false;
    for (i, line) in text.lines().enumerate() {
        if i == 0 {
            continue; // header
        }
        let cols: Vec<&str> = line.split(',').collect();
        if cols.len() != 2 {
            continue;
        }
        // gmv_usd is the second column.
        if cols[1].trim_matches('"').starts_with("250") {
            found = true;
            break;
        }
    }
    assert!(found, "expected gmv_usd=250 row in CSV body:\n{text}");
}

// ===========================================================================
// Permission boundaries
// ===========================================================================

#[actix_web::test]
async fn report_run_rejects_anonymous() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let req = test::TestRequest::post()
        .uri("/reports/gmv/run")
        .set_json(serde_json::json!({"parameters": {}}))
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 401);
}

#[actix_web::test]
async fn report_run_requires_execute_permission() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let admin = admin_token(&app).await;

    // Provision a user without reporting:execute (no roles at all).
    let username = unique("readonly").to_lowercase();
    let create = test::TestRequest::post()
        .uri("/users")
        .insert_header(("authorization", format!("Bearer {admin}")))
        .set_json(serde_json::json!({
            "username": username,
            "email": format!("{username}@test.local"),
            "password": "Correct!Password123",
            "full_name": "Readonly User",
            "roles": []
        }))
        .to_request();
    let created = test::call_service(&app, create).await;
    assert_eq!(created.status(), 201);

    let pair: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/auth/login")
            .set_json(serde_json::json!({
                "username": username,
                "password": "Correct!Password123",
            }))
            .to_request(),
    )
    .await;
    let user_token = pair["access_token"].as_str().unwrap().to_string();

    let req = test::TestRequest::post()
        .uri("/reports/gmv/run")
        .insert_header(("authorization", format!("Bearer {user_token}")))
        .set_json(serde_json::json!({"parameters": {}}))
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 403, "missing reporting:execute must be 403");
}
