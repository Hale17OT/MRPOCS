//! Phase 13 bulk-endpoint acceptance tests.
//!
//! Covers the partial-success contract documented in
//! [`docs/bulk_endpoints.md`](../../../docs/bulk_endpoints.md):
//!
//! * exactly 1,000 records accepted,
//! * 1,001 rejected with payload_too_large,
//! * mixed valid/invalid rows return 207 with errors[],
//! * authz / state checks (BOM editable state, vendor existence) hold,
//! * plant-scope and permission checks pass through unchanged.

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
        .app_data(
            actix_web::web::JsonConfig::default().limit(8 * 1024 * 1024),
        )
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

#[allow(dead_code)]
fn _force_org_link() {
    // Ensures the org crate stays referenced even if no test in this file
    // mentions org by name directly.
    let _ = org::configure;
}

fn unique_token() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64
}

fn sku(n: usize, tag: u64) -> String {
    format!("BULK{tag}-{n:05}")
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

fn build_items_payload(count: usize, tag: u64) -> serde_json::Value {
    let items: Vec<serde_json::Value> = (0..count)
        .map(|n| {
            serde_json::json!({
                "sku": sku(n, tag),
                "name": format!("Bulk Item {n}"),
                "kind": "FinishedGood",
                "unit_of_measure": "EA",
            })
        })
        .collect();
    serde_json::json!({"items": items})
}

#[actix_web::test]
async fn bulk_items_accepts_one_thousand() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let token = admin_token(&app).await;
    let tag = unique_token();
    let body = build_items_payload(1000, tag);
    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/items/bulk")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(body)
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 201);
    let body: Value = test::read_body_json(resp).await;
    assert_eq!(body["requested"].as_u64(), Some(1000));
    assert_eq!(body["succeeded"].as_u64(), Some(1000));
    assert_eq!(body["failed"].as_u64(), Some(0));
}

#[actix_web::test]
async fn bulk_items_rejects_one_thousand_one() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let token = admin_token(&app).await;
    let tag = unique_token();
    let body = build_items_payload(1001, tag);
    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/items/bulk")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(body)
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 413);
    let body: Value = test::read_body_json(resp).await;
    assert_eq!(body["code"], "payload_too_large");
}

#[actix_web::test]
async fn bulk_items_partial_success_reports_errors() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let token = admin_token(&app).await;
    let tag = unique_token();
    let req_body = serde_json::json!({
        "items": [
            { "sku": sku(0, tag), "name": "OK", "kind": "FinishedGood", "unit_of_measure": "EA" },
            { "sku": "bad sku has spaces", "name": "Bad", "kind": "FinishedGood", "unit_of_measure": "EA" },
            { "sku": sku(2, tag), "name": "OK2", "kind": "NotARealKind", "unit_of_measure": "EA" },
        ]
    });
    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/items/bulk")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(req_body)
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 207, "partial success must be 207 Multi-Status");
    let body: Value = test::read_body_json(resp).await;
    assert_eq!(body["succeeded"].as_u64(), Some(1));
    assert_eq!(body["failed"].as_u64(), Some(2));
    let errors = body["errors"].as_array().unwrap();
    assert!(errors.iter().any(|e| e["index"].as_u64() == Some(1)));
    assert!(errors.iter().any(|e| e["index"].as_u64() == Some(2)));
}

#[actix_web::test]
async fn bulk_items_requires_write_permission() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let admin = admin_token(&app).await;
    let tag = unique_token();

    // Roleless user has no items:write.
    let username = format!("bulkreader{tag}");
    let _ = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/users")
            .insert_header(("authorization", format!("Bearer {admin}")))
            .set_json(serde_json::json!({
                "username": username,
                "email": format!("{username}@test.local"),
                "password": "Correct!Password123",
                "full_name": "Bulk Reader",
                "roles": []
            }))
            .to_request(),
    )
    .await;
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
    let token = pair["access_token"].as_str().unwrap().to_string();

    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/items/bulk")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(build_items_payload(1, tag))
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 403);
}

#[actix_web::test]
async fn bulk_vendor_items_inserts_rows() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let token = admin_token(&app).await;
    let tag = unique_token();

    // One vendor + two items to attach.
    let vendor: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/vendors")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "code": format!("VND{tag}"),
                "name": "Bulk Vendor",
            }))
            .to_request(),
    )
    .await;
    let vendor_id = vendor["id"].as_i64().unwrap();

    let mut item_ids = Vec::new();
    for n in 0..3 {
        let item: Value = test::call_and_read_body_json(
            &app,
            test::TestRequest::post()
                .uri("/items")
                .insert_header(("authorization", format!("Bearer {token}")))
                .set_json(serde_json::json!({
                    "sku": format!("VITM{tag}-{n}"),
                    "name": "Vendor item",
                    "kind": "RawMaterial",
                    "unit_of_measure": "EA",
                }))
                .to_request(),
        )
        .await;
        item_ids.push(item["id"].as_i64().unwrap());
    }

    let req_body = serde_json::json!({
        "vendor_id": vendor_id,
        "items": item_ids.iter().enumerate().map(|(i, id)| {
            serde_json::json!({
                "item_id": id,
                "vendor_sku": format!("VSKU{tag}-{i}"),
                "unit_price": "10.5000",
            })
        }).collect::<Vec<_>>(),
    });

    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/vendor-items/bulk")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(req_body)
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 201);
    let body: Value = test::read_body_json(resp).await;
    assert_eq!(body["succeeded"].as_u64(), Some(3));
}

// ===========================================================================
// PATCH /items/bulk
// ===========================================================================

#[actix_web::test]
async fn bulk_update_items_partial_success() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let token = admin_token(&app).await;
    let tag = unique_token();

    // Seed two real items to update.
    let mut ids = Vec::new();
    for n in 0..2 {
        let item: Value = test::call_and_read_body_json(
            &app,
            test::TestRequest::post()
                .uri("/items")
                .insert_header(("authorization", format!("Bearer {token}")))
                .set_json(serde_json::json!({
                    "sku": format!("PATCH{tag}-{n}"),
                    "name": "Old",
                    "kind": "FinishedGood",
                    "unit_of_measure": "EA",
                }))
                .to_request(),
        )
        .await;
        ids.push(item["id"].as_i64().unwrap());
    }

    let req_body = serde_json::json!({
        "items": [
            { "id": ids[0], "name": "New 0", "is_active": false, "abc_class": "A" },
            { "id": ids[1], "lead_time_days": 21, "safety_stock": "5.0000" },
            { "id": 999_999_999i64, "name": "missing" }
        ]
    });
    let resp = test::call_service(
        &app,
        test::TestRequest::patch()
            .uri("/items/bulk")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(req_body)
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 207);
    let body: Value = test::read_body_json(resp).await;
    assert_eq!(body["succeeded"].as_u64(), Some(2));
    assert_eq!(body["failed"].as_u64(), Some(1));
    assert_eq!(
        body["errors"][0]["index"].as_u64(),
        Some(2),
        "missing-id row must be index 2"
    );

    // Verify the updates landed.
    let fetched: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::get()
            .uri(&format!("/items/{}", ids[0]))
            .insert_header(("authorization", format!("Bearer {token}")))
            .to_request(),
    )
    .await;
    assert_eq!(fetched["name"], "New 0");
    assert_eq!(fetched["abc_class"], "A");
    assert_eq!(fetched["is_active"], false);
}

#[actix_web::test]
async fn bulk_update_items_rejects_too_many() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let token = admin_token(&app).await;
    let items: Vec<serde_json::Value> = (0..1001)
        .map(|n| serde_json::json!({"id": n as i64, "is_active": false}))
        .collect();
    let resp = test::call_service(
        &app,
        test::TestRequest::patch()
            .uri("/items/bulk")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({"items": items}))
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 413);
}

// ===========================================================================
// PATCH /vendor-items/bulk
// ===========================================================================

#[actix_web::test]
async fn bulk_update_vendor_items_happy_path() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let token = admin_token(&app).await;
    let tag = unique_token();

    let vendor: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/vendors")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "code": format!("VND{tag}"),
                "name": "Patch Vendor",
            }))
            .to_request(),
    )
    .await;
    let vendor_id = vendor["id"].as_i64().unwrap();

    let item: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "sku": format!("PITM{tag}"),
                "name": "Patch item",
                "kind": "RawMaterial",
                "unit_of_measure": "EA",
            }))
            .to_request(),
    )
    .await;
    let item_id = item["id"].as_i64().unwrap();

    // Seed one vendor-item row to update.
    let create_resp: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/vendor-items/bulk")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "vendor_id": vendor_id,
                "items": [{
                    "item_id": item_id,
                    "vendor_sku": format!("VSKU{tag}"),
                    "unit_price": "10.0000",
                }]
            }))
            .to_request(),
    )
    .await;
    let vendor_item_id = create_resp["created_ids"][0].as_i64().unwrap();

    // Update unit_price + is_preferred.
    let resp = test::call_service(
        &app,
        test::TestRequest::patch()
            .uri("/vendor-items/bulk")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "items": [{
                    "id": vendor_item_id,
                    "unit_price": "15.5000",
                    "is_preferred": true,
                }]
            }))
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 201);
    let body: Value = test::read_body_json(resp).await;
    assert_eq!(body["succeeded"].as_u64(), Some(1));
}

// ===========================================================================
// Org-domain bulk creates
// ===========================================================================

#[actix_web::test]
async fn bulk_create_warehouses_happy_path() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let token = admin_token(&app).await;
    let tag = unique_token();

    let plant: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/plants")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "code": format!("BULK{tag}"),
                "name": "Bulk Plant",
                "timezone": "America/Chicago",
            }))
            .to_request(),
    )
    .await;
    let plant_id = plant["id"].as_i64().unwrap();

    let warehouses: Vec<serde_json::Value> = (0..3)
        .map(|n| {
            serde_json::json!({
                "plant_id": plant_id,
                "code": format!("WH{tag}-{n}"),
                "name": format!("Warehouse {n}"),
            })
        })
        .collect();
    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/warehouses/bulk")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({"warehouses": warehouses}))
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 201);
    let body: Value = test::read_body_json(resp).await;
    assert_eq!(body["succeeded"].as_u64(), Some(3));
}

#[actix_web::test]
async fn bulk_create_warehouses_rejects_too_many() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let token = admin_token(&app).await;
    let warehouses: Vec<serde_json::Value> = (0..1001)
        .map(|n| {
            serde_json::json!({
                "plant_id": 1,
                "code": format!("X{n:04}"),
                "name": "x",
            })
        })
        .collect();
    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/warehouses/bulk")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({"warehouses": warehouses}))
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 413);
}

#[actix_web::test]
async fn bulk_create_production_lines_happy_path() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let token = admin_token(&app).await;
    let tag = unique_token();

    let plant: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/plants")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "code": format!("BPL{tag}"),
                "name": "Bulk Lines Plant",
                "timezone": "America/Chicago",
            }))
            .to_request(),
    )
    .await;
    let plant_id = plant["id"].as_i64().unwrap();

    let lines: Vec<serde_json::Value> = (0..2)
        .map(|n| {
            serde_json::json!({
                "plant_id": plant_id,
                "code": format!("LN{tag}-{n}"),
                "name": format!("Line {n}"),
            })
        })
        .collect();
    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri("/production-lines/bulk")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({"production_lines": lines}))
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 201);
    let body: Value = test::read_body_json(resp).await;
    assert_eq!(body["succeeded"].as_u64(), Some(2));
}

#[actix_web::test]
async fn bulk_bom_rejects_active_bom() {
    let state = setup_state().await;
    let app = test::init_service(build_app(state)).await;
    let token = admin_token(&app).await;
    let tag = unique_token();

    // Build a BOM and activate it via the existing single-row flow.
    let parent: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "sku": format!("FG{tag}"),
                "name": "Active FG",
                "kind": "FinishedGood",
                "unit_of_measure": "EA",
            }))
            .to_request(),
    )
    .await;
    let child: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/items")
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "sku": format!("RM{tag}"),
                "name": "RM",
                "kind": "RawMaterial",
                "unit_of_measure": "KG",
            }))
            .to_request(),
    )
    .await;
    let parent_id = parent["id"].as_i64().unwrap();
    let child_id = child["id"].as_i64().unwrap();

    let bom: Value = test::call_and_read_body_json(
        &app,
        test::TestRequest::post()
            .uri("/bom")
            .insert_header(("authorization", format!("Bearer {token}")))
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

    // Add one component, then transition Draft → PendingApproval → Active.
    test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!("/bom/{bom_id}/components"))
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(serde_json::json!({
                "child_item_id": child_id,
                "sequence": 1,
                "quantity_per": "1",
                "unit_of_measure": "KG",
                "effective_from": "01/01/2026",
                "effective_to": "12/31/2030",
            }))
            .to_request(),
    )
    .await;
    for action in ["submit_for_approval", "approve"] {
        test::call_service(
            &app,
            test::TestRequest::post()
                .uri(&format!("/bom/{bom_id}/transitions"))
                .insert_header(("authorization", format!("Bearer {token}")))
                .set_json(serde_json::json!({"action": action}))
                .to_request(),
        )
        .await;
    }

    // Now bulk-append components against the Active BOM — must be rejected.
    let req_body = serde_json::json!({
        "bom_id": bom_id,
        "components": [{
            "child_item_id": child_id,
            "sequence": 2,
            "quantity_per": "1",
            "unit_of_measure": "KG",
            "effective_from": "01/01/2026",
            "effective_to": "12/31/2030",
        }]
    });
    let resp = test::call_service(
        &app,
        test::TestRequest::post()
            .uri(&format!("/bom/{bom_id}/components/bulk"))
            .insert_header(("authorization", format!("Bearer {token}")))
            .set_json(req_body)
            .to_request(),
    )
    .await;
    assert_eq!(resp.status(), 400);
}
