#![allow(clippy::unwrap_used)]

use cyberarche_application::ports::mcp::SecretBox;
use cyberarche_application::ports::telemetry::{Clock, IdGenerator};
use cyberarche_platform::{FernetSecretBox, SystemClock, UuidIds};

#[test]
fn fernet_rejects_weak_derivation_key() {
    let error = FernetSecretBox::new("short").err().unwrap();
    assert!(error.to_string().contains("at least 32 characters"));
}

#[test]
fn fernet_roundtrip_with_strong_key() {
    let secret_box = FernetSecretBox::new("a-sufficiently-long-passphrase-of-32+chars").unwrap();
    let ciphertext = secret_box.encrypt("secret-value");
    assert_ne!(ciphertext, b"secret-value");
    assert_eq!(secret_box.decrypt(&ciphertext).unwrap(), "secret-value");
}

/// PostgreSQL rounds to microseconds, so a finer time would read back changed.
#[test]
fn the_clock_has_the_precision_of_the_database() {
    assert_eq!(SystemClock.now().timestamp_subsec_nanos() % 1_000, 0);
}

#[test]
fn ids_are_32_hex_digits() {
    let id = UuidIds.new_id();
    assert_eq!(id.len(), 32);
    assert!(id.chars().all(|digit| digit.is_ascii_hexdigit()));
    assert_ne!(id, UuidIds.new_id());
}
