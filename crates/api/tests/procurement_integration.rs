//! Phase 7 procurement integration test: exact match + tolerance + exception.

use actix_web::{middleware as actix_mw, test, web, App};
use chrono::Duration;
use mrp_api::{
    auth, catalog, health, inventory, metrics, mrp as mrp_handlers, openapi, org, procurement,
    seed, users, AppState,
};
use mrp_auth::JwtConfig;
use mrp_common::config::AppConfig;
use mrp_crypto::{KeyRing, SecretKey};
use serde_json::Value;
use std::sync::Arc;

const TEST_JWT_SECRET: &str = "this-is-a-32-byte-test-secret-not-real-1234567890";

async fn setup_state() -> web::Data<AppState> {
    let database_url = std::env::var("MRP_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://mrp:mrp@postgres:5432/mrp".into());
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
        .configure(catalog::configure)
        .configure(inventory::configure)
        .configure(mrp_handlers::configure)
        .configure(procurement::configure)
}

fn unique(prefix: &str) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    format!("{prefix}{}", n % 1_000_000_000)
        .to_uppercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(60)
        .collect()
}

async fn setup_po(
    app: &impl actix_web::dev::Service<
        actix_http::Request,
        Response = actix_web::dev::ServiceResponse,
        Error = actix_web::Error,
    >,
    token: &str,
    vendor_qty_tol: &str,
    vendor_price_tol: &str,
) -> (i64, i64, i64) {
    let auth = ("authorization", format!("Bearer {token}"));
    let plant: Value = test::call_and_read_body_json(
        app,
        test::TestRequest::post()
            .uri("/plants")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"code": unique("PRPLT"), "name": "P"}))
            .to_request(),
    )
    .await;
    let plant_id = plant["id"].as_i64().unwrap();
    let wh: Value = test::call_and_read_body_json(
        app,
        test::TestRequest::post()
            .uri("/warehouses")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"plant_id": plant_id, "code": unique("PRWH"), "name": "W"}))
            .to_request(),
    )
    .await;
    let wh_id = wh["id"].as_i64().unwrap();
    let vendor: Value = test::call_and_read_body_json(
        app,
        test::TestRequest::post()
            .uri("/vendors")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "code": unique("PRVND"), "name": "V",
                "qty_tolerance_pct": vendor_qty_tol,
                "price_tolerance_pct": vendor_price_tol,
            }))
            .to_request(),
    )
    .await;
    let vendor_id = vendor["id"].as_i64().unwrap();
    let item: Value = test::call_and_read_body_json(
        app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "sku": unique("PRITM"), "name": "I",
                "kind": "RawMaterial", "unit_of_measure": "EA",
                "valuation_method": "FIFO",
            }))
            .to_request(),
    )
    .await;
    let item_id = item["id"].as_i64().unwrap();
    let po: Value = test::call_and_read_body_json(
        app,
        test::TestRequest::post()
            .uri("/purchase-orders")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "vendor_id": vendor_id,
                "plant_id": plant_id,
                "po_number": unique("PO"),
                "order_date": "05/19/2026",
                "required_by": "06/19/2026",
                "lines": [{"line_number": 1, "item_id": item_id, "quantity_ordered": "100", "unit_price": "2.50"}]
            }))
            .to_request(),
    )
    .await;
    let po_id = po["order"]["id"].as_i64().unwrap();
    let line_id = po["lines"][0]["id"].as_i64().unwrap();
    // Approve.
    test::call_service(
        app,
        test::TestRequest::post()
            .uri(&format!("/purchase-orders/{po_id}/approve"))
            .insert_header(auth.clone())
            .to_request(),
    )
    .await;
    (po_id, line_id, wh_id)
}

async fn admin_token(
    app: &impl actix_web::dev::Service<
        actix_http::Request,
        Response = actix_web::dev::ServiceResponse,
        Error = actix_web::Error,
    >,
) -> String {
    let resp: Value = test::call_and_read_body_json(
        app,
        test::TestRequest::post()
            .uri("/auth/login")
            .set_json(serde_json::json!({
                "username": "admin",
                "password": std::env::var("MRP_ADMIN_PASSWORD").unwrap_or_else(|_| "ChangeMe!Now42".into()),
            }))
            .to_request(),
    )
    .await;
    resp["access_token"].as_str().unwrap().to_string()
}

async fn receive_and_invoice(
    app: &impl actix_web::dev::Service<
        actix_http::Request,
        Response = actix_web::dev::ServiceResponse,
        Error = actix_web::Error,
    >,
    token: &str,
    po_id: i64,
    line_id: i64,
    wh_id: i64,
    receipt_qty: &str,
    invoice_qty: &str,
    invoice_price: &str,
) -> i64 {
    let auth = ("authorization", format!("Bearer {token}"));
    test::call_service(
        app,
        test::TestRequest::post()
            .uri(&format!("/purchase-orders/{po_id}/receipts"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "receipt_number": unique("GR"),
                "warehouse_id": wh_id,
                "lines": [{"po_line_id": line_id, "quantity": receipt_qty}]
            }))
            .to_request(),
    )
    .await;
    let invoice: Value = test::call_and_read_body_json(
        app,
        test::TestRequest::post()
            .uri(&format!("/purchase-orders/{po_id}/invoices"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "invoice_number": unique("INV"),
                "invoice_date": "05/19/2026",
                "lines": [{"po_line_id": line_id, "quantity": invoice_qty, "unit_price": invoice_price}]
            }))
            .to_request(),
    )
    .await;
    invoice["id"].as_i64().unwrap()
}

#[actix_web::test]
async fn three_way_match_exact() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let token = admin_token(&app).await;
    let (po_id, line_id, wh_id) = setup_po(&app, &token, "0", "0").await;
    let invoice_id =
        receive_and_invoice(&app, &token, po_id, line_id, wh_id, "100", "100", "2.50").await;
    let auth = ("authorization", format!("Bearer {token}"));
    let result: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri(&format!("/purchase-orders/{po_id}/match"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"invoice_id": invoice_id}))
            .to_request(),
    )
    .await;
    assert_eq!(result["outcome"], "Matched");
}

#[actix_web::test]
async fn three_way_match_within_tolerance() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let token = admin_token(&app).await;
    // Vendor allows 5% qty/price tolerance.
    let (po_id, line_id, wh_id) = setup_po(&app, &token, "5", "5").await;
    // Invoice 99 units (1% below received 100) at 2.55 (2% above ordered 2.50).
    let invoice_id =
        receive_and_invoice(&app, &token, po_id, line_id, wh_id, "100", "99", "2.55").await;
    let auth = ("authorization", format!("Bearer {token}"));
    let result: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri(&format!("/purchase-orders/{po_id}/match"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"invoice_id": invoice_id}))
            .to_request(),
    )
    .await;
    assert_eq!(result["outcome"], "MatchedWithinTolerance");
}

#[actix_web::test]
async fn three_way_match_exception_outside_tolerance() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let token = admin_token(&app).await;
    let (po_id, line_id, wh_id) = setup_po(&app, &token, "1", "1").await;
    // Invoice at 3.00 — 20% above ordered 2.50 → exceeds 1% tolerance.
    let invoice_id =
        receive_and_invoice(&app, &token, po_id, line_id, wh_id, "100", "100", "3.00").await;
    let auth = ("authorization", format!("Bearer {token}"));
    let result: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri(&format!("/purchase-orders/{po_id}/match"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"invoice_id": invoice_id}))
            .to_request(),
    )
    .await;
    assert_eq!(result["outcome"], "Exception");
}
