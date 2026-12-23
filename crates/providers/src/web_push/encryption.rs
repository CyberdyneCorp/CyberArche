//! Message encryption for Web Push (RFC 8291) in one `aes128gcm` record
//! (RFC 8188).

use aes_gcm::aead::Aead;
use aes_gcm::{Aes128Gcm, KeyInit};
use anyhow::{Context, anyhow, ensure};
use hkdf::Hkdf;
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey, ecdh};
use sha2::Sha256;

const RECORD_SIZE: usize = 4096;
/// The end marker and the authentication tag.
const OVERHEAD: usize = 17;
const LAST_RECORD: u8 = 2;
const SALT_LENGTH: usize = 16;

/// Encrypts with a new key and salt for the owner of the `receiver` key.
pub(super) fn encrypt(message: &[u8], receiver: &[u8], secret: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut salt = [0; SALT_LENGTH];
    let mut key = [0; 32];
    getrandom::fill(&mut salt).context("no random numbers")?;
    getrandom::fill(&mut key).context("no random numbers")?;
    // Almost every number of this size is a valid key.
    let key = SecretKey::from_slice(&key).context("unusable random key")?;
    encrypt_with(message, receiver, secret, &key, &salt)
}

fn encrypt_with(
    message: &[u8],
    receiver: &[u8],
    secret: &[u8],
    sender: &SecretKey,
    salt: &[u8; SALT_LENGTH],
) -> anyhow::Result<Vec<u8>> {
    ensure!(
        message.len() + OVERHEAD <= RECORD_SIZE,
        "the message is too long"
    );
    let receiver = PublicKey::from_sec1_bytes(receiver).context("invalid receiver key")?;
    let shared = ecdh::diffie_hellman(sender.to_nonzero_scalar(), receiver.as_affine());
    let receiver = receiver.to_sec1_point(false);
    let sender = sender.public_key().to_sec1_point(false);

    let info = [b"WebPush: info\0", receiver.as_bytes(), sender.as_bytes()].concat();
    let input: [u8; 32] = derive(secret, shared.raw_secret_bytes(), &info)?;
    let key: [u8; 16] = derive(salt, &input, b"Content-Encoding: aes128gcm\0")?;
    let nonce: [u8; 12] = derive(salt, &input, b"Content-Encoding: nonce\0")?;

    let record = [message, &[LAST_RECORD]].concat();
    let encrypted = Aes128Gcm::new(&key.into()).encrypt(&nonce.into(), record.as_slice());
    let encrypted = encrypted.map_err(|_| anyhow!("cannot encrypt the message"))?;

    let sender = sender.as_bytes();
    let record_size = u32::try_from(RECORD_SIZE)?.to_be_bytes();
    let sender_length = [u8::try_from(sender.len())?];
    Ok([salt, &record_size[..], &sender_length, sender, &encrypted].concat())
}

fn derive<const LENGTH: usize>(
    salt: &[u8],
    input: &[u8],
    info: &[u8],
) -> anyhow::Result<[u8; LENGTH]> {
    let mut derived = [0; LENGTH];
    let expanded = Hkdf::<Sha256>::new(Some(salt), input).expand(info, &mut derived);
    expanded.map_err(|_| anyhow!("invalid key length"))?;
    Ok(derived)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::super::BASE64;
    use super::*;
    use base64::Engine;

    /// The example in RFC 8291, section 5.
    #[test]
    fn encrypts_the_example_of_the_standard() {
        let decode = |text: &str| BASE64.decode(text).unwrap();
        let sender = decode("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw");
        let encrypted = encrypt_with(
            b"When I grow up, I want to be a watermelon",
            &decode(
                "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcx\
                 aOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
            ),
            &decode("BTBZMqHH6r4Tts7J_aSIgg"),
            &SecretKey::from_slice(&sender).unwrap(),
            &decode("DGv6ra1nlYgDCS1FRnbzlw").try_into().unwrap(),
        );
        let expected = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27ml\
                        mlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPT\
                        pK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN";
        assert_eq!(BASE64.encode(encrypted.unwrap()), expected);
    }

    #[test]
    fn refuses_messages_that_need_a_second_record() {
        let receiver = SecretKey::from_slice(&[7; 32]).unwrap().public_key();
        let receiver = receiver.to_sec1_point(false);
        let encrypt = |length| encrypt(&vec![b'x'; length], receiver.as_bytes(), &[1; 16]);
        assert!(encrypt(4079).is_ok());
        assert!(encrypt(4080).is_err());
    }
}
