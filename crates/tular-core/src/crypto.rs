use crate::error::{Error, Result, invalid};
use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use hmac::{Hmac, KeyInit as HmacKeyInit, Mac};
use rand::{Rng, RngExt};
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

/// Subkeys derived from the master secret.
#[derive(Clone)]
pub struct Secrets {
    aes: [u8; 32],
    visitor: [u8; 32],
    #[allow(dead_code)] // reserved for future token signing
    token: [u8; 32],
}

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secrets(..)")
    }
}

fn derive(master: &[u8], label: &str) -> [u8; 32] {
    let mut mac =
        <HmacSha256 as HmacKeyInit>::new_from_slice(master).expect("HMAC accepts any key length");
    mac.update(label.as_bytes());
    mac.finalize().into_bytes().into()
}

impl Secrets {
    pub fn from_master_b64(s: &str) -> Result<Self> {
        let s = s.trim();
        let raw = STANDARD
            .decode(s)
            .or_else(|_| URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')))
            .map_err(|_| invalid("", "invalid_secret", "secret key is not valid base64"))?;
        if raw.len() != 32 {
            return Err(invalid(
                "",
                "invalid_secret",
                "secret key must decode to exactly 32 bytes",
            ));
        }
        Ok(Self {
            aes: derive(&raw, "aes"),
            visitor: derive(&raw, "visitor"),
            token: derive(&raw, "token"),
        })
    }

    /// AES-256-GCM, returns base64(nonce || ciphertext).
    pub fn encrypt(&self, plaintext: &str) -> String {
        let cipher = Aes256Gcm::new_from_slice(&self.aes).expect("key is 32 bytes");
        let mut nonce_bytes = [0u8; 12];
        rand::rng().fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::try_from(&nonce_bytes[..]).expect("nonce is 12 bytes");
        let ct = cipher
            .encrypt(&nonce, plaintext.as_bytes())
            .expect("AES-GCM encryption of in-memory data cannot fail");
        let mut out = nonce_bytes.to_vec();
        out.extend_from_slice(&ct);
        STANDARD.encode(out)
    }

    pub fn decrypt(&self, enc: &str) -> Result<String> {
        let bad = || Error::Internal(anyhow::anyhow!("cannot decrypt value"));
        let raw = STANDARD.decode(enc.trim()).map_err(|_| bad())?;
        if raw.len() < 12 + 16 {
            return Err(bad());
        }
        let (nonce_bytes, ct) = raw.split_at(12);
        let cipher = Aes256Gcm::new_from_slice(&self.aes).expect("key is 32 bytes");
        let pt = cipher
            .decrypt(&Nonce::try_from(nonce_bytes).map_err(|_| bad())?, ct)
            .map_err(|_| bad())?;
        String::from_utf8(pt).map_err(|_| bad())
    }

    /// sha256 hex of (daily HMAC salt, ip, ua). The salt rotates with `day_key`,
    /// so visitors cannot be correlated across days.
    pub fn visitor_hash(&self, day_key: &str, ip: &str, ua: &str) -> String {
        let salt = hmac_sha256_hex(&self.visitor, day_key.as_bytes());
        let mut h = Sha256::new();
        h.update(salt.as_bytes());
        h.update(b"|");
        h.update(ip.as_bytes());
        h.update(b"|");
        h.update(ua.as_bytes());
        hex::encode(h.finalize())
    }
}

pub fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// URL-safe base64 without padding of `bytes` random bytes.
pub fn random_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

/// Random code from the unambiguous alphabet ABCDEFGHJKMNPQRSTUVWXYZ23456789.
pub fn random_code(len: usize) -> String {
    let mut rng = rand::rng();
    (0..len)
        .map(|_| CODE_ALPHABET[rng.random_range(0..CODE_ALPHABET.len())] as char)
        .collect()
}

/// Random base62 string (used for API keys).
pub fn random_base62(len: usize) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = rand::rng();
    (0..len)
        .map(|_| A[rng.random_range(0..A.len())] as char)
        .collect()
}

pub fn hmac_sha256_hex(key: &[u8], msg: &[u8]) -> String {
    let mut mac =
        <HmacSha256 as HmacKeyInit>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(msg);
    hex::encode(mac.finalize().into_bytes())
}

pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secrets() -> Secrets {
        Secrets::from_master_b64(&STANDARD.encode([7u8; 32])).unwrap()
    }

    #[test]
    fn encrypt_roundtrip() {
        let s = secrets();
        let enc = s.encrypt("BCA 1234567890 a.n. Budi");
        assert_ne!(enc, "BCA 1234567890 a.n. Budi");
        assert_eq!(s.decrypt(&enc).unwrap(), "BCA 1234567890 a.n. Budi");
        // nonce is random
        assert_ne!(s.encrypt("x"), s.encrypt("x"));
    }

    #[test]
    fn tamper_fails() {
        let s = secrets();
        let enc = s.encrypt("secret");
        let mut raw = STANDARD.decode(&enc).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 0x01;
        assert!(s.decrypt(&STANDARD.encode(raw)).is_err());
        assert!(s.decrypt("not base64 !!").is_err());
        assert!(s.decrypt("").is_err());
        let other = Secrets::from_master_b64(&STANDARD.encode([8u8; 32])).unwrap();
        assert!(other.decrypt(&enc).is_err());
    }

    #[test]
    fn master_key_validation() {
        assert!(Secrets::from_master_b64("short").is_err());
        assert!(Secrets::from_master_b64(&STANDARD.encode([1u8; 16])).is_err());
    }

    #[test]
    fn visitor_hash_rotates_daily() {
        let s = secrets();
        let a = s.visitor_hash("2026-12-06", "1.2.3.4", "ua");
        assert_eq!(a, s.visitor_hash("2026-12-06", "1.2.3.4", "ua"));
        assert_ne!(a, s.visitor_hash("2026-12-07", "1.2.3.4", "ua"));
        assert_ne!(a, s.visitor_hash("2026-12-06", "1.2.3.5", "ua"));
        assert_eq!(a.len(), 64);
    }

    #[test]
    fn codes_and_tokens() {
        let c = random_code(8);
        assert_eq!(c.len(), 8);
        assert!(c.bytes().all(|b| CODE_ALPHABET.contains(&b)));
        assert!(random_token(32).len() >= 42);
        assert_ne!(random_token(16), random_token(16));
        assert_eq!(random_base62(32).len(), 32);
    }

    #[test]
    fn known_vectors() {
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // RFC 4231 test case 2
        assert_eq!(
            hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert!(constant_time_eq("a", "a"));
        assert!(!constant_time_eq("a", "b"));
        assert!(!constant_time_eq("a", "ab"));
    }
}
