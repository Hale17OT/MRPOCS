//! Phase 6 MRP integration test.
//!
//! Receives raw material, defines a BOM with a single component, then runs
//! MRP for a finished-good demand and asserts the engine produced the
//! expected planned orders.

use actix_web::{middleware as actix_mw, test, web, App};
use chrono::Duration;
use mrp_api::{auth, catalog, health, inventory, metrics, mrp as mrp_handlers, openapi, org, seed, users, AppState};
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
async fn mrp_run_emits_dependent_purchase_requisition() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let pair: Value = test::call_and_read_body_json(&app, login_req().to_request()).await;
    let token = pair["access_token"].as_str().unwrap().to_string();
    let auth = ("authorization", format!("Bearer {token}"));

    // Plant + warehouse.
    let plant: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/plants")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"code": unique("MPLT"), "name": "MRP Plant"}))
            .to_request(),
    )
    .await;
    let plant_id = plant["id"].as_i64().unwrap();
    let wh: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/warehouses")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"plant_id": plant_id, "code": unique("MWH"), "name": "WH"}))
            .to_request(),
    )
    .await;
    let wh_id = wh["id"].as_i64().unwrap();

    // FinishedGood with 3-day lead, RawMaterial with 7-day lead + 5 safety.
    let fg: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "sku": unique("MFG"), "name": "FG",
                "kind": "FinishedGood", "unit_of_measure": "EA",
                "lead_time_days": 3,
            }))
            .to_request(),
    )
    .await;
    let fg_id = fg["id"].as_i64().unwrap();
    let rm: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "sku": unique("MRM"), "name": "RM",
                "kind": "RawMaterial", "unit_of_measure": "KG",
                "lead_time_days": 7, "safety_stock": "5",
            }))
            .to_request(),
    )
    .await;
    let rm_id = rm["id"].as_i64().unwrap();

    // BOM: 1 FG needs 2 RM.
    let bom: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/bom")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "parent_item_id": fg_id, "version": "V1",
                "effective_from": "01/01/2026", "effective_to": "12/31/2030"
            }))
            .to_request(),
    )
    .await;
    let bom_id = bom["id"].as_i64().unwrap();
    test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!("/bom/{bom_id}/components"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "child_item_id": rm_id, "sequence": 1, "quantity_per": "2",
                "unit_of_measure": "KG",
                "effective_from": "01/01/2026", "effective_to": "12/31/2030"
            }))
            .to_request(),
    )
    .await;
    for action in ["submit_for_approval", "approve"] {
        test::call_service(
            &app,
            test::TestRequest::post()
                .uri(&format!("/bom/{bom_id}/transitions"))
                .insert_header(auth.clone())
                .set_json(serde_json::json!({"action": action}))
                .to_request(),
        )
        .await;
    }

    // Receive 10 KG of RM.
    test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/inventory/movements")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "movement_kind": "Receive",
                "item_id": rm_id, "warehouse_id": wh_id,
                "quantity": "10", "unit_cost": "3.00",
            }))
            .to_request(),
    )
    .await;

    // Run MRP for 50 FG due 2026-12-01.
    let run: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/mrp/runs")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "plant_id": plant_id,
                "horizon_days": 180,
                "demands": [{"item_id": fg_id, "quantity": "50", "due_date": "12/01/2026"}]
            }))
            .to_request(),
    )
    .await;
    assert_eq!(run["status"], "Completed");
    assert_eq!(run["sku_count"], 2);

    let prod = run["planned_production_orders"].as_array().unwrap();
    assert_eq!(prod.len(), 1, "expected one planned production order");
    assert_eq!(prod[0]["item_id"], fg_id);
    assert_eq!(prod[0]["quantity"], "50.0000");
    assert_eq!(prod[0]["required_by"], "12/01/2026");
    // lead 3 days → start_by = 2026-11-28
    assert_eq!(prod[0]["start_by"], "11/28/2026");

    let purch = run["planned_purchase_requisitions"].as_array().unwrap();
    assert_eq!(purch.len(), 1, "expected one planned purchase requisition");
    assert_eq!(purch[0]["item_id"], rm_id);
    // 50*2 = 100 gross, safety 5, on-hand 10 → net 95
    assert_eq!(purch[0]["quantity"], "95.0000");
    // required_by 2026-11-28 (= FG start_by), order_by 2026-11-21 (lead 7)
    assert_eq!(purch[0]["required_by"], "11/28/2026");
    assert_eq!(purch[0]["order_by"], "11/21/2026");

    // RoutingMissing exception is expected — no routing was created.
    let exceptions = run["exceptions"].as_array().unwrap();
    assert!(exceptions.iter().any(|e| e["classification"] == "RoutingMissing"));

    // Releasing a planned production order moves it to Released.
    let release: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri(&format!("/mrp/planned-orders/{}/release", prod[0]["id"].as_i64().unwrap()))
            .insert_header(auth.clone())
            .to_request(),
    )
    .await;
    assert_eq!(release["status"], "Released");
}
