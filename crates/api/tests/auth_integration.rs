//! End-to-end auth integration test.
//!
//! Runs inside the `tests` compose service against the same Postgres used by
//! the `api` service. Each test reseeds a deterministic admin user under a
//! unique username to avoid contention with other tests sharing the database.

use actix_web::{middleware as actix_mw, test, web, App};
use chrono::Duration;
use mrp_api::{auth, health, metrics, openapi, seed, users, AppState};
use mrp_auth::JwtConfig;
use mrp_common::config::AppConfig;
use mrp_crypto::{KeyRing, SecretKey};
use mrp_storage::repos::auth as auth_repo;
use serde_json::Value;
use std::sync::Arc;

const TEST_JWT_SECRET: &str = "this-is-a-32-byte-test-secret-not-real-1234567890";

async fn setup_state(unique_admin: &str) -> web::Data<AppState> {
    // Connect to the same Postgres the api service uses. The tests service
    // resolves `postgres` by Docker DNS.
    let database_url = std::env::var("MRP_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://mrp:mrp@postgres:5432/mrp".to_string());

    // Migrations + bootstrap seed — both idempotent.
    mrp_storage::run_pending_migrations(&database_url).expect("migrations");

    let config = AppConfig {
        bind: "0.0.0.0:0".into(),
        database_url: database_url.clone(),
        pool_max_size: 4,
        kek_path: "/tmp/test-kek".into(),
        jwt_secret: TEST_JWT_SECRET.into(),
        access_token_ttl_seconds: 300,
        refresh_token_ttl_seconds: 3600,
        bcrypt_cost: 4,
        max_login_attempts: 3,
        lockout_duration_seconds: 60,
        public_openapi: true,
        mode: "tests".into(),
        log_level: "warn".into(),
        auto_cancel_interval_seconds: 0,
    };

    // Seed once for the shared admin/roles.
    let pool = mrp_storage::build_pool(&database_url, 4).await.expect("pool");
    seed::run_idempotent_seed(&pool, &config).await.expect("seed");

    // Provision a per-test admin user so concurrent integration tests do not
    // collide on login_attempts/lockout state. Scope the connection so it
    // drops before we hand `pool` to the AppState.
    {
        let mut conn = pool.get().await.expect("conn");
        let pw_hash = mrp_auth::hash_password("Correct!Password123", 4).expect("hash");
        let admin_role = auth_repo::find_role_by_code(&mut conn, "SystemAdmin")
            .await
            .expect("find admin role")
            .expect("admin role exists");
        let user = auth_repo::insert_user(
            &mut conn,
            mrp_storage::models::auth::NewUser {
                username: unique_admin,
                email: &format!("{unique_admin}@test.local"),
                password_hash: &pw_hash,
                full_name: "Test Admin",
                encrypted_payload: None,
                encrypted_nonce: None,
                key_version: None,
                is_active: true,
                created_by: None,
            },
        )
        .await
        .expect("insert user");
        auth_repo::assign_role(
            &mut conn,
            mrp_storage::models::auth::NewUserRole {
                user_id: user.id,
                role_id: admin_role.id,
                plant_scope: None,
                assigned_by: None,
            },
        )
        .await
        .expect("assign role");
    }

    let jwt = Arc::new(
        JwtConfig::new(
            TEST_JWT_SECRET,
            "mrp.local",
            Duration::seconds(config.access_token_ttl_seconds as i64),
            Duration::seconds(config.refresh_token_ttl_seconds as i64),
        )
        .expect("jwt config"),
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

fn make_app(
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
}

fn unique_username(prefix: &str) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    format!("{prefix}-{}", nanos % 1_000_000_000)
}

#[actix_web::test]
async fn login_returns_token_pair_for_correct_credentials() {
    let username = unique_username("ok");
    let state = setup_state(&username).await;
    let app = test::init_service(make_app(state)).await;

    let req = test::TestRequest::post()
        .uri("/auth/login")
        .set_json(serde_json::json!({
            "username": username,
            "password": "Correct!Password123",
        }))
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 200, "expected 200 OK on valid login");

    let body: Value = test::read_body_json(resp).await;
    assert!(body["access_token"].as_str().unwrap().len() > 20);
    assert!(body["refresh_token"].as_str().unwrap().len() > 20);
    assert_eq!(body["token_type"], "Bearer");
    assert!(body["roles"].as_array().unwrap().iter().any(|r| r == "SystemAdmin"));
}

#[actix_web::test]
async fn login_rejects_wrong_password() {
    let username = unique_username("bad");
    let state = setup_state(&username).await;
    let app = test::init_service(make_app(state)).await;

    let req = test::TestRequest::post()
        .uri("/auth/login")
        .set_json(serde_json::json!({
            "username": username,
            "password": "not-the-password",
        }))
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 401);
    let body: Value = test::read_body_json(resp).await;
    assert_eq!(body["code"], "invalid_credentials");
}

#[actix_web::test]
async fn refresh_rotates_and_detects_reuse() {
    let username = unique_username("rot");
    let state = setup_state(&username).await;
    let app = test::init_service(make_app(state)).await;

    // Login → first token pair.
    let login = test::TestRequest::post()
        .uri("/auth/login")
        .set_json(serde_json::json!({
            "username": username,
            "password": "Correct!Password123",
        }))
        .to_request();
    let resp = test::call_service(&app, login).await;
    assert_eq!(resp.status(), 200);
    let pair: Value = test::read_body_json(resp).await;
    let refresh_token = pair["refresh_token"].as_str().unwrap().to_string();

    // First rotation succeeds.
    let r1 = test::TestRequest::post()
        .uri("/auth/refresh")
        .set_json(serde_json::json!({"refresh_token": refresh_token}))
        .to_request();
    let r1 = test::call_service(&app, r1).await;
    assert_eq!(r1.status(), 200, "first rotation must succeed");

    // Reuse of the original refresh token must be rejected with `token_reused`.
    let r2 = test::TestRequest::post()
        .uri("/auth/refresh")
        .set_json(serde_json::json!({"refresh_token": refresh_token}))
        .to_request();
    let r2 = test::call_service(&app, r2).await;
    assert_eq!(r2.status(), 401, "reuse must yield 401");
    let body: Value = test::read_body_json(r2).await;
    assert_eq!(body["code"], "token_reused");
}

#[actix_web::test]
async fn lockout_engages_after_threshold() {
    let username = unique_username("lock");
    let state = setup_state(&username).await;
    let app = test::init_service(make_app(state)).await;

    // Three bad attempts at the configured max_login_attempts=3 must trip
    // the lockout policy and yield `account_locked` on the next attempt.
    for _ in 0..3 {
        let req = test::TestRequest::post()
            .uri("/auth/login")
            .set_json(serde_json::json!({
                "username": username,
                "password": "wrong",
            }))
            .to_request();
        let resp = test::call_service(&app, req).await;
        assert!(resp.status() == 401);
    }
    // Fourth attempt — even with the correct password — must be locked.
    let req = test::TestRequest::post()
        .uri("/auth/login")
        .set_json(serde_json::json!({
            "username": username,
            "password": "Correct!Password123",
        }))
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 401);
    let body: Value = test::read_body_json(resp).await;
    assert_eq!(body["code"], "account_locked");
}

#[actix_web::test]
async fn me_requires_bearer_token() {
    let username = unique_username("me");
    let state = setup_state(&username).await;
    let app = test::init_service(make_app(state)).await;

    // Anonymous → 401.
    let req = test::TestRequest::get().uri("/users/me").to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 401);

    // With token → 200.
    let login = test::TestRequest::post()
        .uri("/auth/login")
        .set_json(serde_json::json!({
            "username": username,
            "password": "Correct!Password123",
        }))
        .to_request();
    let pair: Value = test::call_and_read_body_json(&app, login).await;
    let token = pair["access_token"].as_str().unwrap();

    let req = test::TestRequest::get()
        .uri("/users/me")
        .insert_header(("authorization", format!("Bearer {token}")))
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 200);
    let body: Value = test::read_body_json(resp).await;
    assert_eq!(body["username"], username);
    assert!(body["roles"].as_array().unwrap().iter().any(|r| r == "SystemAdmin"));
}

#[actix_web::test]
async fn rbac_forbids_users_write_for_low_privilege_role() {
    // Provision a QualityInspector user — has no `users:write` permission.
    let inspector = unique_username("qi");
    let state = setup_state(&inspector).await;
    // Replace SystemAdmin assignment with QualityInspector.
    {
        let mut conn = state.pool.get().await.unwrap();
        let user = auth_repo::find_user_by_username(&mut conn, &inspector)
            .await
            .unwrap()
            .unwrap();
        // Drop SystemAdmin via SQL since we don't have a repo helper.
        use diesel_async::RunQueryDsl;
        let _: usize = diesel::sql_query("DELETE FROM user_roles WHERE user_id = $1")
            .bind::<diesel::sql_types::BigInt, _>(user.id)
            .execute(&mut *conn)
            .await
            .unwrap();
        let qi_role = auth_repo::find_role_by_code(&mut conn, "QualityInspector")
            .await
            .unwrap()
            .expect("QualityInspector role exists from seed");
        auth_repo::assign_role(
            &mut conn,
            mrp_storage::models::auth::NewUserRole {
                user_id: user.id,
                role_id: qi_role.id,
                plant_scope: None,
                assigned_by: None,
            },
        )
        .await
        .unwrap();
    }

    let app = test::init_service(make_app(state.clone())).await;

    let login = test::TestRequest::post()
        .uri("/auth/login")
        .set_json(serde_json::json!({
            "username": inspector,
            "password": "Correct!Password123",
        }))
        .to_request();
    let pair: Value = test::call_and_read_body_json(&app, login).await;
    let token = pair["access_token"].as_str().unwrap();

    // Attempt to create a user; must be 403.
    let req = test::TestRequest::post()
        .uri("/users")
        .insert_header(("authorization", format!("Bearer {token}")))
        .set_json(serde_json::json!({
            "username": "should-not-create",
            "email": "x@y.local",
            "password": "Whatever12345",
            "roles": [],
        }))
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), 403);
    let body: Value = test::read_body_json(resp).await;
    assert_eq!(body["code"], "forbidden");
}

#[actix_web::test]
async fn encrypted_envelope_round_trips() {
    // Exercises the crypto crate via the keyring used at runtime. Confirms
    // that what the seed/admin handlers will eventually persist (encrypted
    // personnel payloads) round-trips through the same code path.
    let ring = KeyRing::new(1, SecretKey::random());
    let sealed = mrp_crypto::seal_string(&ring, "Sensitive payroll detail").unwrap();
    let opened = mrp_crypto::open_string(&ring, &sealed).unwrap();
    assert_eq!(opened, "Sensitive payroll detail");

    // Tamper detection.
    let mut bad = sealed.clone();
    bad.ciphertext[0] ^= 0x01;
    assert!(mrp_crypto::open_string(&ring, &bad).is_err());
}
