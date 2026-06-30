#![no_main]

use libfuzzer_sys::fuzz_target;
use mrp_crypto::{open, open_string, KeyRing, SealedPayload, SecretKey};
use std::sync::OnceLock;

fuzz_target!(|data: &[u8]| {
    let Ok(sealed) = serde_json::from_slice::<SealedPayload>(data) else {
        return;
    };

    let ring = keyring();
    let _ = open(ring, &sealed);
    let _ = open_string(ring, &sealed);
});

fn keyring() -> &'static KeyRing {
    static KEYRING: OnceLock<KeyRing> = OnceLock::new();
    KEYRING.get_or_init(|| {
        let mut ring = KeyRing::new(1, fixed_key(0x11));
        ring.add_version(2, fixed_key(0x22));
        ring
    })
}

fn fixed_key(byte: u8) -> SecretKey {
    SecretKey::from_bytes(&[byte; 32]).expect("fixed test key must be 32 bytes")
}
