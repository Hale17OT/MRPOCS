//! Phase 4 integration test: item master, BOM lifecycle, vendor CSV import.

use actix_web::{middleware as actix_mw, test, web, App};
use chrono::Duration;
use mrp_api::{auth, catalog, health, metrics, openapi, org, seed, users, AppState};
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
}

fn admin_login_req() -> actix_web::test::TestRequest {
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
async fn bom_lifecycle_draft_to_active() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let pair: Value = test::call_and_read_body_json(&app, admin_login_req().to_request()).await;
    let token = pair["access_token"].as_str().unwrap().to_string();
    let auth = ("authorization", format!("Bearer {token}"));

    // Parent item (FinishedGood)
    let parent: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "sku": unique("FG"),
                "name": "Test FG",
                "kind": "FinishedGood",
                "unit_of_measure": "EA"
            }))
            .to_request(),
    )
    .await;
    let parent_id = parent["id"].as_i64().unwrap();

    // Child item (RawMaterial)
    let child: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "sku": unique("RM"),
                "name": "Test RM",
                "kind": "RawMaterial",
                "unit_of_measure": "KG"
            }))
            .to_request(),
    )
    .await;
    let child_id = child["id"].as_i64().unwrap();

    // Create BOM
    let bom: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/bom")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "parent_item_id": parent_id,
                "version": "V1",
                "effective_from": "01/01/2026",
                "effective_to": "12/31/2030",
            }))
            .to_request(),
    )
    .await;
    let bom_id = bom["id"].as_i64().unwrap();
    assert_eq!(bom["status"], "Draft");

    // Add component
    let add = test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!("/bom/{bom_id}/components"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "child_item_id": child_id,
                "sequence": 1,
                "quantity_per": "2.5",
                "scrap_pct": "1.5",
                "unit_of_measure": "KG",
                "effective_from": "01/01/2026",
                "effective_to": "12/31/2030",
            }))
            .to_request(),
    )
    .await;
    assert_eq!(add.status(), 201);

    // Submit for approval
    let submit: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri(&format!("/bom/{bom_id}/transitions"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"action": "submit_for_approval"}))
            .to_request(),
    )
    .await;
    assert_eq!(submit["status"], "PendingApproval");

    // Approve
    let approved: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri(&format!("/bom/{bom_id}/transitions"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"action": "approve"}))
            .to_request(),
    )
    .await;
    assert_eq!(approved["status"], "Active");
    assert!(approved["approved_by"].as_i64().is_some());

    // Approving from Active must fail (no submit→approve→approve loop).
    let again = test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!("/bom/{bom_id}/transitions"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"action": "approve"}))
            .to_request(),
    )
    .await;
    assert_eq!(again.status(), 400);

    // Adding a component to an Active BOM must fail with 400.
    let edit = test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!("/bom/{bom_id}/components"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "child_item_id": child_id,
                "sequence": 2,
                "quantity_per": "1",
                "unit_of_measure": "KG",
                "effective_from": "01/01/2026",
                "effective_to": "12/31/2030",
            }))
            .to_request(),
    )
    .await;
    assert_eq!(edit.status(), 400);
}

#[actix_web::test]
async fn active_bom_overlap_is_blocked() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let pair: Value = test::call_and_read_body_json(&app, admin_login_req().to_request()).await;
    let token = pair["access_token"].as_str().unwrap().to_string();
    let auth = ("authorization", format!("Bearer {token}"));

    let parent: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "sku": unique("OVERLAP"),
                "name": "Overlap Test",
                "kind": "FinishedGood",
                "unit_of_measure": "EA"
            }))
            .to_request(),
    )
    .await;
    let pid = parent["id"].as_i64().unwrap();

    // Create + activate version 1.
    let b1: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/bom")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "parent_item_id": pid,
                "version": "V1",
                "effective_from": "01/01/2026",
                "effective_to": "06/30/2026",
            }))
            .to_request(),
    )
    .await;
    let b1_id = b1["id"].as_i64().unwrap();
    test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!("/bom/{b1_id}/transitions"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"action": "submit_for_approval"}))
            .to_request(),
    )
    .await;
    let a1 = test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!("/bom/{b1_id}/transitions"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"action": "approve"}))
            .to_request(),
    )
    .await;
    assert_eq!(a1.status(), 200);

    // Create version 2 with overlapping dates; approval must be rejected by
    // the GIST exclusion constraint.
    let b2: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/bom")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "parent_item_id": pid,
                "version": "V2",
                "effective_from": "06/01/2026",   // overlaps with V1 (Jan-Jun)
                "effective_to": "12/31/2026",
            }))
            .to_request(),
    )
    .await;
    let b2_id = b2["id"].as_i64().unwrap();
    test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!("/bom/{b2_id}/transitions"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"action": "submit_for_approval"}))
            .to_request(),
    )
    .await;
    let approve_overlap = test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!("/bom/{b2_id}/transitions"))
            .insert_header(auth.clone())
            .set_json(serde_json::json!({"action": "approve"}))
            .to_request(),
    )
    .await;
    // Either DatabaseError (raw exclusion violation surfaced) or 409 — both
    // are acceptable as long as the row is not promoted. The DB-level GIST
    // exclusion currently surfaces as a generic DatabaseError; later phases
    // may catch the specific kind and remap to 409.
    assert!(
        approve_overlap.status() == 500 || approve_overlap.status() == 409,
        "expected 409 or 500, got {}",
        approve_overlap.status()
    );

    // Verify V2 stayed in PendingApproval.
    let v2_after: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::get()
            .uri(&format!("/bom/{b2_id}"))
            .insert_header(auth.clone())
            .to_request(),
    )
    .await;
    assert_eq!(v2_after["status"], "PendingApproval");
}

#[actix_web::test]
async fn vendor_csv_import_partial() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state.clone())).await;
    let pair: Value = test::call_and_read_body_json(&app, admin_login_req().to_request()).await;
    let token = pair["access_token"].as_str().unwrap().to_string();
    let auth = ("authorization", format!("Bearer {token}"));

    // Item to reference from CSV.
    let real_sku = unique("CSVITM");
    test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "sku": real_sku,
                "name": "CSV item",
                "kind": "RawMaterial",
                "unit_of_measure": "EA"
            }))
            .to_request(),
    )
    .await;

    let vendor: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/vendors")
            .insert_header(auth.clone())
            .set_json(serde_json::json!({
                "code": unique("VND"),
                "name": "CSV Vendor",
            }))
            .to_request(),
    )
    .await;
    let vid = vendor["id"].as_i64().unwrap();

    let csv = format!(
        "vendor_sku,item_sku,unit_price,currency,lead_time_days,min_order_qty,is_preferred\n\
         VS-1,{real_sku},2.5000,USD,7,10,true\n\
         VS-2,UNKNOWN-SKU,1.0,USD,5,1,false\n\
         VS-3,{real_sku},3.0,XX,5,1,false\n"
    );
    let report: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri(&format!("/vendors/{vid}/import"))
            .insert_header(auth.clone())
            .insert_header(("content-type", "text/csv"))
            .set_payload(csv)
            .to_request(),
    )
    .await;
    assert_eq!(report["rows_total"], 3);
    assert_eq!(report["rows_accepted"], 1);
    assert_eq!(report["rows_rejected"], 2);
    assert_eq!(report["errors"].as_array().unwrap().len(), 2);
}
