//! Secrets stored by the Python service stay readable, and the other way round.
#![allow(clippy::unwrap_used)]

use cyberarche_application::ports::mcp::SecretBox;
use cyberarche_platform::FernetSecretBox;
use serde::Deserialize;

#[derive(Deserialize)]
struct Vector {
    secret: String,
    ciphertext: Option<String>,
}

#[derive(Deserialize)]
struct Fixture {
    plaintext: String,
    vectors: Vec<Vector>,
}

/// Recorded from the Python service before it was removed.
fn fixture() -> Fixture {
    serde_json::from_str(include_str!("fixtures/secrets.json")).unwrap()
}

#[test]
fn keys_are_read_as_python_reads_them() {
    let Fixture { plaintext, vectors } = fixture();
    for Vector { secret, ciphertext } in vectors {
        let secret_box = FernetSecretBox::new(&secret);
        let Some(ciphertext) = ciphertext else {
            assert!(secret_box.is_err(), "{secret:?} should be refused");
            continue;
        };
        let decrypted = secret_box.unwrap().decrypt(ciphertext.as_bytes());
        assert_eq!(decrypted.unwrap(), plaintext, "{secret:?}");
    }
}

#[test]
fn a_wrong_key_or_changed_ciphertext_is_an_error() {
    let secret_box = FernetSecretBox::new(&"k".repeat(32)).unwrap();
    let mut ciphertext = secret_box.encrypt("secret");
    let other = FernetSecretBox::new(&"o".repeat(32)).unwrap();
    assert!(other.decrypt(&ciphertext).is_err());
    ciphertext[20] ^= 1;
    assert!(secret_box.decrypt(&ciphertext).is_err());
    assert!(secret_box.decrypt(&[0xff, 0xfe]).is_err());
}
