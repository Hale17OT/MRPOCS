//! Phase 5 inventory integration tests. Each test exercises one valuation
//! engine end-to-end through `POST /inventory/movements`.

use actix_web::{middleware as actix_mw, test, web, App};
use chrono::Duration;
use mrp_api::{auth, catalog, health, inventory, metrics, openapi, org, seed, users, AppState};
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
async fn fifo_consumes_oldest_layer_first() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let pair: Value = test::call_and_read_body_json(&app, login_req().to_request()).await;
    let token = pair["access_token"].as_str().unwrap().to_string();
    // Plant + warehouse.
    let plant: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/plants")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({"code": unique("PLT"), "name": "Inv"}))
            .to_request(),
    )
    .await;
    let plant_id = plant["id"].as_i64().unwrap();
    let wh_resp: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/warehouses")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({"plant_id": plant_id, "code": unique("WH"), "name": "WH"}))
            .to_request(),
    )
    .await;
    let wh = wh_resp["id"].as_i64().unwrap();
    let item_resp: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "sku": unique("INV"), "name": "Item",
                "kind": "RawMaterial", "unit_of_measure": "KG",
                "valuation_method": "FIFO", "standard_cost": "1.00",
            }))
            .to_request(),
    )
    .await;
    let item = item_resp["id"].as_i64().unwrap();

    // Receive 100 @ 2.00, then 50 @ 3.00.
    for (qty, cost) in [("100", "2.00"), ("50", "3.00")] {
        let resp = test::call_service(
            &app,
            test::TestRequest::post()
                .uri("/inventory/movements")
                .insert_header(("authorization", format!("Bearer {token}")))
                .set_json(serde_json::json!({
                    "movement_kind": "Receive",
                    "item_id": item,
                    "warehouse_id": wh,
                    "quantity": qty,
                    "unit_cost": cost,
                }))
                .to_request(),
        )
        .await;
        assert_eq!(resp.status(), 200);
    }

    // Issue 120 — first 100 from layer1 @2, next 20 from layer2 @3.
    let issue: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/inventory/movements")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "movement_kind": "Issue",
                "item_id": item,
                "warehouse_id": wh,
                "quantity": "120",
            }))
            .to_request(),
    )
    .await;
    assert_eq!(issue["total_cost"], "260.0000");
    assert_eq!(issue["unit_cost"], "2.1667");
    assert_eq!(issue["balance_after"], "30.0000");
}

#[actix_web::test]
async fn wavg_running_cost_is_updated_on_receive() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let pair: Value = test::call_and_read_body_json(&app, login_req().to_request()).await;
    let token = pair["access_token"].as_str().unwrap().to_string();
    let plant: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/plants")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({"code": unique("PLT"), "name": "Inv"}))
            .to_request(),
    )
    .await;
    let plant_id = plant["id"].as_i64().unwrap();
    let wh_resp: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/warehouses")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({"plant_id": plant_id, "code": unique("WH"), "name": "WH"}))
            .to_request(),
    )
    .await;
    let wh = wh_resp["id"].as_i64().unwrap();
    let item_resp: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "sku": unique("INV"), "name": "Item",
                "kind": "RawMaterial", "unit_of_measure": "KG",
                "valuation_method": "WAVG", "standard_cost": "1.00",
            }))
            .to_request(),
    )
    .await;
    let item = item_resp["id"].as_i64().unwrap();

    // Receive 10 @ 2.00 then 10 @ 4.00. avg = 3.00.
    for (qty, cost) in [("10", "2.00"), ("10", "4.00")] {
        let resp = test::call_service(
            &app,
            test::TestRequest::post()
                .uri("/inventory/movements")
                .insert_header(("authorization", format!("Bearer {token}")))
                .set_json(serde_json::json!({
                    "movement_kind": "Receive",
                    "item_id": item,
                    "warehouse_id": wh,
                    "quantity": qty,
                    "unit_cost": cost,
                }))
                .to_request(),
        )
        .await;
        assert_eq!(resp.status(), 200);
    }

    // Issue 5 — must be charged at running avg 3.00, total 15.0000.
    let issue: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/inventory/movements")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "movement_kind": "Issue",
                "item_id": item,
                "warehouse_id": wh,
                "quantity": "5",
            }))
            .to_request(),
    )
    .await;
    assert_eq!(issue["unit_cost"], "3.0000");
    assert_eq!(issue["total_cost"], "15.0000");
    assert_eq!(issue["balance_after"], "15.0000");
}

#[actix_web::test]
async fn issue_against_insufficient_inventory_is_rejected() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let pair: Value = test::call_and_read_body_json(&app, login_req().to_request()).await;
    let token = pair["access_token"].as_str().unwrap().to_string();
    let plant: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/plants")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({"code": unique("PLT"), "name": "Inv"}))
            .to_request(),
    )
    .await;
    let plant_id = plant["id"].as_i64().unwrap();
    let wh_resp: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/warehouses")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({"plant_id": plant_id, "code": unique("WH"), "name": "WH"}))
            .to_request(),
    )
    .await;
    let wh = wh_resp["id"].as_i64().unwrap();
    let item_resp: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "sku": unique("INV"), "name": "Item",
                "kind": "RawMaterial", "unit_of_measure": "KG",
                "valuation_method": "FIFO", "standard_cost": "1.00",
            }))
            .to_request(),
    )
    .await;
    let item = item_resp["id"].as_i64().unwrap();

    test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/inventory/movements")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "movement_kind": "Receive",
                "item_id": item,
                "warehouse_id": wh,
                "quantity": "5",
                "unit_cost": "1.00",
            }))
            .to_request(),
    )
    .await;

    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/inventory/movements")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "movement_kind": "Issue",
                "item_id": item,
                "warehouse_id": wh,
                "quantity": "10",
            }))
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 409);
}
