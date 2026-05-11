//! Phase 9 finance integration test: voucher balance, cost rollup, variance.

use actix_web::{middleware as actix_mw, test, web, App};
use chrono::Duration;
use mrp_api::{
    auth, catalog, finance, health, inventory, metrics, mrp as mrp_handlers, openapi, org,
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
        .configure(finance::configure)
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
async fn balanced_voucher_posts_successfully() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let pair: Value = test::call_and_read_body_json(&app, login_req().to_request()).await;
    let token = pair["access_token"].as_str().unwrap().to_string();
    let auth = ("authorization", format!("Bearer {token}"));

    // Post a balanced voucher: dr Inventory 100, cr AP 100.
    let response: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/finance/journal-vouchers")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "voucher_date": "05/19/2026",
                "description": "Receipt of raw material",
                "source_doc_type": "GoodsReceipt",
                "source_doc_id": 999,
                "lines": [
                    {"account_code": "1100", "debit": "100.00", "memo": "RM receipt"},
                    {"account_code": "2100", "credit": "100.00", "memo": "AP credit"}
                ]
            }))
            .to_request(),
    )
    .await;
    assert_eq!(response["voucher"]["status"], "Posted");
    assert_eq!(response["voucher"]["source_doc_type"], "GoodsReceipt");
    assert_eq!(response["voucher"]["source_doc_id"], 999);
    assert_eq!(response["lines"].as_array().unwrap().len(), 2);
}

#[actix_web::test]
async fn unbalanced_voucher_is_rejected() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let pair: Value = test::call_and_read_body_json(&app, login_req().to_request()).await;
    let token = pair["access_token"].as_str().unwrap().to_string();
    let auth = ("authorization", format!("Bearer {token}"));

    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/finance/journal-vouchers")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "voucher_date": "05/19/2026",
                "description": "Unbalanced",
                "source_doc_type": "Test",
                "source_doc_id": 1,
                "lines": [
                    {"account_code": "1100", "debit": "100.00"},
                    {"account_code": "2100", "credit": "50.00"}
                ]
            }))
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 400);
    let body: Value = test::read_body_json(resp).await;
    assert_eq!(body["code"], "validation");
}

#[actix_web::test]
async fn cost_rollup_sums_material_labour_overhead() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let pair: Value = test::call_and_read_body_json(&app, login_req().to_request()).await;
    let token = pair["access_token"].as_str().unwrap().to_string();
    let auth = ("authorization", format!("Bearer {token}"));

    // Build plant → line → work-center with labour 20/hr, overhead 10/hr.
    let plant: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/plants")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"code": unique("PFIN"), "name": "F"}))
            .to_request(),
    )
    .await;
    let plant_id = plant["id"].as_i64().unwrap();
    let line: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/production-lines")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"plant_id": plant_id, "code": unique("LF"), "name": "L"}))
            .to_request(),
    )
    .await;
    let line_id = line["id"].as_i64().unwrap();
    let wc: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/work-centers")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "production_line_id": line_id, "code": unique("WCF"), "name": "WC",
                "labour_rate_per_hour": "20.00", "overhead_rate_per_hour": "10.00"
            }))
            .to_request(),
    )
    .await;
    let wc_id = wc["id"].as_i64().unwrap();

    // Items: RM @ 5.00 standard, FG built from 2 RM.
    let rm: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "sku": unique("FRM"), "name": "RM",
                "kind": "RawMaterial", "unit_of_measure": "KG",
                "standard_cost": "5.00"
            }))
            .to_request(),
    )
    .await;
    let rm_id = rm["id"].as_i64().unwrap();
    let fg: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "sku": unique("FFG"), "name": "FG",
                "kind": "FinishedGood", "unit_of_measure": "EA",
                "standard_cost": "0"
            }))
            .to_request(),
    )
    .await;
    let fg_id = fg["id"].as_i64().unwrap();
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

    // Routing: one operation, 30 min setup + 30 min/unit run = 1 hour total.
    let routing: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/routings")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "item_id": fg_id, "version": "V1",
                "effective_from": "01/01/2026", "effective_to": "12/31/2030"
            }))
            .to_request(),
    )
    .await;
    let routing_id = routing["id"].as_i64().unwrap();
    test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!("/routings/{routing_id}/operations"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "sequence": 1, "work_center_id": wc_id,
                "setup_minutes": "30", "run_minutes_per_unit": "30"
            }))
            .to_request(),
    )
    .await;
    for action in ["submit_for_approval", "approve"] {
        test::call_service(
            &app,
            test::TestRequest::post()
                .uri(&format!("/routings/{routing_id}/transitions"))
                .insert_header(auth.clone())
                .set_json(serde_json::json!({"action": action}))
                .to_request(),
        )
        .await;
    }

    // Rollup: 2 RM × $5 = $10 material; 1 hour × ($20 labour + $10 overhead)
    // = $30 labour+overhead; total $40.
    let rollup: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/finance/cost-rollup")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"item_id": fg_id}))
            .to_request(),
    )
    .await;
    assert_eq!(rollup["rollup"]["material_cost"], "10.0000");
    assert_eq!(rollup["rollup"]["labour_cost"], "20.0000");
    assert_eq!(rollup["rollup"]["overhead_cost"], "10.0000");
    assert_eq!(rollup["rollup"]["total_cost"], "40.0000");
}
