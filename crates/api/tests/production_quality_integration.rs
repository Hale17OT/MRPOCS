//! Phase 8 production + quality integration test.

use actix_web::{middleware as actix_mw, test, web, App};
use chrono::Duration;
use mrp_api::{
    auth, catalog, health, inventory, metrics, mrp as mrp_handlers, openapi, org,
    procurement, production, quality, seed, users, AppState,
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
        .configure(production::configure)
        .configure(quality::configure)
}

fn login_req() -> actix_web::test::TestRequest {
    test::TestRequest::post()
        .uri("/auth/login")
        .set_json(serde_json::json!({
            "username": "admin",
            "password": std::env::var("MRP_ADMIN_PASSWORD").unwrap_or_else(|_| "ChangeMe!Now42".into()),
        }))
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

#[actix_web::test]
async fn production_order_completes_and_lands_in_inventory() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let pair: Value = test::call_and_read_body_json(&app, login_req().to_request()).await;
    let token = pair["access_token"].as_str().unwrap().to_string();
    let auth = ("authorization", format!("Bearer {token}"));

    let plant: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/plants")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"code": unique("P8"), "name": "P"}))
            .to_request(),
    )
    .await;
    let plant_id = plant["id"].as_i64().unwrap();
    let wh: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/warehouses")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"plant_id": plant_id, "code": unique("WH"), "name": "WH"}))
            .to_request(),
    )
    .await;
    let wh_id = wh["id"].as_i64().unwrap();
    let item: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "sku": unique("FG"), "name": "FG",
                "kind": "FinishedGood", "unit_of_measure": "EA",
                "standard_cost": "10.00",
            }))
            .to_request(),
    )
    .await;
    let item_id = item["id"].as_i64().unwrap();
    let order: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/production-orders")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "order_number": unique("PROD"), "item_id": item_id,
                "plant_id": plant_id, "warehouse_id": wh_id,
                "quantity": "5", "required_by": "06/19/2026", "start_by": "05/19/2026"
            }))
            .to_request(),
    )
    .await;
    let order_id = order["id"].as_i64().unwrap();
    test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!("/production-orders/{order_id}/release"))
            .insert_header(auth.clone())
            .to_request(),
    )
    .await;
    let complete: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri(&format!("/production-orders/{order_id}/complete"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"quantity": "5"}))
            .to_request(),
    )
    .await;
    assert_eq!(complete["completion"]["quantity"], "5.0000");
    assert_eq!(complete["order"]["status"], "Completed");

    // Inventory now has 5 units of FG at standard cost.
    let bal: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::get()
            .uri(&format!("/inventory/balances?item_id={item_id}"))
            .insert_header(auth.clone())
            .to_request(),
    )
    .await;
    let total: f64 = bal["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["quantity"].as_str().unwrap().parse::<f64>().unwrap())
        .sum();
    assert!((total - 5.0).abs() < 0.0001);
}

#[actix_web::test]
async fn aql_inspection_triggers_ncr_when_rate_above_threshold() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let pair: Value = test::call_and_read_body_json(&app, login_req().to_request()).await;
    let token = pair["access_token"].as_str().unwrap().to_string();
    let auth = ("authorization", format!("Bearer {token}"));

    let plant: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/plants")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"code": unique("QPLT"), "name": "Q"}))
            .to_request(),
    )
    .await;
    let plant_id = plant["id"].as_i64().unwrap();
    let item: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "sku": unique("QIT"), "name": "Q",
                "kind": "RawMaterial", "unit_of_measure": "EA",
            }))
            .to_request(),
    )
    .await;
    let item_id = item["id"].as_i64().unwrap();

    let defect: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/quality/defect-codes")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"code": unique("D"), "description": "X", "severity": "Minor"}))
            .to_request(),
    )
    .await;
    let defect_id = defect["id"].as_i64().unwrap();

    let plan: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/quality/inspection-plans")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "code": unique("PL"), "name": "Plan", "aql": "1.0", "item_id": item_id
            }))
            .to_request(),
    )
    .await;
    let plan_id = plan["id"].as_i64().unwrap();

    // Lot size 100 → general level II sample size 20, AQL 1.0 accept max 1.
    // Reject 3 → 15% rate, well above 2%.
    let result: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/quality/inspections")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "plan_id": plan_id, "item_id": item_id, "plant_id": plant_id,
                "lot_size": 100,
                "defects": [{"defect_code_id": defect_id, "count": 3}]
            }))
            .to_request(),
    )
    .await;
    assert_eq!(result["inspection"]["sample_size"], 20);
    assert_eq!(result["inspection"]["accept_max"], 1);
    assert_eq!(result["inspection"]["disposition"], "Rejected");
    assert!(result["auto_generated_ncr"].is_object(), "NCR should be auto-generated");
    assert_eq!(result["auto_generated_ncr"]["plant_id"], plant_id);
}

#[actix_web::test]
async fn aql_inspection_accepts_within_threshold_no_ncr() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let pair: Value = test::call_and_read_body_json(&app, login_req().to_request()).await;
    let token = pair["access_token"].as_str().unwrap().to_string();
    let auth = ("authorization", format!("Bearer {token}"));

    let item: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "sku": unique("QITOK"), "name": "Q",
                "kind": "RawMaterial", "unit_of_measure": "EA",
            }))
            .to_request(),
    )
    .await;
    let item_id = item["id"].as_i64().unwrap();
    let plan: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/quality/inspection-plans")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "code": unique("PL"), "name": "Plan", "aql": "2.5", "item_id": item_id
            }))
            .to_request(),
    )
    .await;
    let plan_id = plan["id"].as_i64().unwrap();
    // Inspection with zero defects, lot size 100 → sample size 20, AQL 2.5
    // accept max = 1. Zero defects accepted.
    let result: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/quality/inspections")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "plan_id": plan_id, "item_id": item_id,
                "lot_size": 100,
                "defects": []
            }))
            .to_request(),
    )
    .await;
    assert_eq!(result["inspection"]["disposition"], "Accepted");
    assert!(result["auto_generated_ncr"].is_null());
}
