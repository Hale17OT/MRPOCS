#![no_main]

use chrono::Duration;
use libfuzzer_sys::fuzz_target;
use mrp_auth::{hash_token, verify_access_token, verify_refresh_token, JwtConfig};
use std::sync::OnceLock;

const MAX_TOKEN_LEN: usize = 8192;

fuzz_target!(|data: &[u8]| {
    let Ok(token) = std::str::from_utf8(data) else {
        return;
    };
    if token.len() > MAX_TOKEN_LEN {
        return;
    }

    let cfg = jwt_config();
    let _ = hash_token(token);
    let _ = verify_access_token(cfg, token);
    let _ = verify_refresh_token(cfg, token);
});

fn jwt_config() -> &'static JwtConfig {
    static JWT_CONFIG: OnceLock<JwtConfig> = OnceLock::new();
    JWT_CONFIG.get_or_init(|| {
        JwtConfig::new(
            "this-is-a-32-byte-test-secret-not-real-1234567890",
            "mrp.local",
            Duration::seconds(600),
            Duration::seconds(3600),
        )
        .expect("fixed test JWT config must be valid")
    })
}
