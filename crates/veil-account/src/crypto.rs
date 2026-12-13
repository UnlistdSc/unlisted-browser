//! End-to-end encryption of the synced document.
//!
//! - Key: Argon2id(password, salt = SHA-256("unlisted-browser-sync/v1|" + lower-case address)),
//!   m = 64 MiB, t = 3, p = 1, 32 bytes. Derived on this computer at sign-in; the password is
//!   never stored and never leaves the computer except in the login request itself.
//! - Blob: `UNLSYNC1` + 24-byte random nonce + XChaCha20-Poly1305(zstd(JSON)), associated
//!   data = `UNLSYNC1` + lower-case address. The server only ever sees the blob.

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::Error;

pub const MAGIC: &[u8; 8] = b"UNLSYNC1";
pub const NONCE_LEN: usize = 24;
pub const KEY_LEN: usize = 32;
const SALT_PREFIX: &str = "unlisted-browser-sync/v1|";
/// Decompressed documents larger than this are refused (a zstd bomb cannot fill memory).
pub const MAX_PLAINTEXT: usize = 64 * 1024 * 1024;
const ZSTD_LEVEL: i32 = 9;

pub type Key = Zeroizing<[u8; KEY_LEN]>;

pub fn salt(address: &str) -> [u8; 32] {
    Sha256::digest(format!("{SALT_PREFIX}{}", address.to_ascii_lowercase()).as_bytes()).into()
}

/// Argon2id with the fixed v1 parameters (~0.3–1 s; run off the UI thread).
pub fn derive_key(password: &str, address: &str) -> Result<Key, Error> {
    let params = Params::new(64 * 1024, 3, 1, Some(KEY_LEN)).map_err(|e| Error::Local(format!("argon2 params: {e}")))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    argon
        .hash_password_into(password.as_bytes(), &salt(address), key.as_mut_slice())
        .map_err(|e| Error::Local(format!("argon2: {e}")))?;
    Ok(key)
}

fn aad(address: &str) -> Vec<u8> {
    let mut a = MAGIC.to_vec();
    a.extend_from_slice(address.to_ascii_lowercase().as_bytes());
    a
}

pub fn seal(key: &Key, address: &str, plaintext: &[u8]) -> Result<Vec<u8>, Error> {
    let packed = zstd::bulk::compress(plaintext, ZSTD_LEVEL).map_err(|e| Error::Local(format!("zstd: {e}")))?;
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(|e| Error::Local(format!("random: {e}")))?;
    let cipher = XChaCha20Poly1305::new(key.as_slice().into());
    let aad = aad(address);
    let ct = cipher
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: &packed, aad: &aad })
        .map_err(|_| Error::Local("encryption failed".into()))?;
    let mut out = Vec::with_capacity(MAGIC.len() + NONCE_LEN + ct.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// `Err(CannotDecrypt)` for a wrong key, another address, a damaged blob or a foreign format.
pub fn open(key: &Key, address: &str, blob: &[u8]) -> Result<Vec<u8>, Error> {
    if blob.len() < MAGIC.len() + NONCE_LEN + 16 || &blob[..MAGIC.len()] != MAGIC {
        return Err(Error::CannotDecrypt);
    }
    let (nonce, ct) = blob[MAGIC.len()..].split_at(NONCE_LEN);
    let cipher = XChaCha20Poly1305::new(key.as_slice().into());
    let aad = aad(address);
    let packed = cipher.decrypt(XNonce::from_slice(nonce), Payload { msg: ct, aad: &aad }).map_err(|_| Error::CannotDecrypt)?;
    use std::io::Read;
    let mut out = Vec::new();
    zstd::stream::read::Decoder::new(packed.as_slice())
        .map_err(|_| Error::CannotDecrypt)?
        .take(MAX_PLAINTEXT as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| Error::CannotDecrypt)?;
    if out.len() > MAX_PLAINTEXT {
        return Err(Error::Server("the copy in the account is too large".into()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(b: u8) -> Key {
        Zeroizing::new([b; KEY_LEN])
    }

    #[test]
    fn derive_is_deterministic_and_address_bound() {
        let a = derive_key("correct horse", "Alice@unlistd.xyz").unwrap();
        let b = derive_key("correct horse", "alice@unlistd.xyz").unwrap();
        let c = derive_key("correct horse", "bob@unlistd.xyz").unwrap();
        let d = derive_key("other", "alice@unlistd.xyz").unwrap();
        assert_eq!(*a, *b, "address is lower-cased");
        assert_ne!(*a, *c);
        assert_ne!(*a, *d);
        assert_eq!(salt("A@B.C"), salt("a@b.c"));
    }

    #[test]
    fn seal_open_round_trip_and_failures() {
        let k = key(7);
        let msg = br#"{"version":1,"hello":"world"}"#.repeat(100);
        let blob = seal(&k, "alice@unlistd.xyz", &msg).unwrap();
        assert_eq!(&blob[..8], MAGIC);
        assert!(blob.len() < msg.len(), "compressed");
        assert_eq!(open(&k, "ALICE@unlistd.xyz", &blob).unwrap(), msg);
        // A fresh nonce every time.
        assert_ne!(seal(&k, "alice@unlistd.xyz", &msg).unwrap()[8..32], blob[8..32]);
        assert_eq!(open(&key(8), "alice@unlistd.xyz", &blob), Err(Error::CannotDecrypt));
        assert_eq!(open(&k, "bob@unlistd.xyz", &blob), Err(Error::CannotDecrypt), "bound to the address");
        let mut bad = blob.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert_eq!(open(&k, "alice@unlistd.xyz", &bad), Err(Error::CannotDecrypt));
        assert_eq!(open(&k, "alice@unlistd.xyz", b"garbage"), Err(Error::CannotDecrypt));
    }
}
