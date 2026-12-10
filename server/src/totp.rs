//! Double authentification : codes à 6 chiffres qui changent toutes les 30 secondes (TOTP,
//! RFC 6238), compatibles avec Google Authenticator, Microsoft Authenticator, FreeOTP…
//!
//! Ces applications utilisent HMAC-SHA1 : SHA-1 est écrit ici (quelques lignes) plutôt que
//! d'ajouter une dépendance. SHA-1 reste sûr pour cet usage (HMAC), malgré ses collisions.

use std::{collections::HashMap, sync::Mutex, sync::OnceLock};

use rand::RngCore;
use sha2::{Digest, Sha256};

const STEP_MS: i64 = 30_000;

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, v) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

fn hmac_sha1(key: &[u8], msg: &[u8]) -> [u8; 20] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..20].copy_from_slice(&sha1(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    inner.extend_from_slice(msg);
    let mut outer: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    outer.extend_from_slice(&sha1(&inner));
    sha1(&outer)
}

const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

fn base32_encode(data: &[u8]) -> String {
    let mut out = String::new();
    let (mut buf, mut bits) = (0u32, 0);
    for &b in data {
        buf = (buf << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            out.push(B32[((buf >> (bits - 5)) & 31) as usize] as char);
            bits -= 5;
        }
    }
    if bits > 0 {
        out.push(B32[((buf << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn base32_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut buf, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|c| !matches!(c, b' ' | b'=' | b'-')) {
        let v = B32.iter().position(|&x| x == c.to_ascii_uppercase())? as u32;
        buf = (buf << 5) | v;
        bits += 5;
        if bits >= 8 {
            out.push(((buf >> (bits - 8)) & 0xFF) as u8);
            bits -= 8;
        }
    }
    Some(out)
}

/// Nouveau secret aléatoire de 160 bits, en base32.
pub fn new_secret() -> String {
    let mut raw = [0u8; 20];
    rand::thread_rng().fill_bytes(&mut raw);
    base32_encode(&raw)
}

fn code_at(key: &[u8], step: i64) -> u32 {
    let mac = hmac_sha1(key, &(step as u64).to_be_bytes());
    let off = (mac[19] & 0x0f) as usize;
    let bin = u32::from_be_bytes([mac[off] & 0x7f, mac[off + 1], mac[off + 2], mac[off + 3]]);
    bin % 1_000_000
}

/// Vérifie un code (décalage d'horloge toléré : ±30 s). Renvoie le pas de temps reconnu,
/// qui doit être plus récent que `last_step` : un même code ne sert qu'une fois.
pub fn verify(secret: &str, code: &str, now_ms: i64, last_step: Option<i64>) -> Option<i64> {
    let code = code.trim().replace(' ', "");
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let wanted: u32 = code.parse().ok()?;
    let key = base32_decode(secret)?;
    let now = now_ms / STEP_MS;
    (now - 1..=now + 1).find(|&s| last_step.is_none_or(|l| s > l) && code_at(&key, s) == wanted)
}

/// Adresse otpauth:// à mettre dans un QR code pour l'application d'authentification.
pub fn uri(issuer: &str, account: &str, secret: &str) -> String {
    let enc = |s: &str| crate::model::percent_encode(s);
    format!("otpauth://totp/{}:{}?secret={secret}&issuer={}&algorithm=SHA1&digits=6&period=30", enc(issuer), enc(account), enc(issuer))
}

/// Dix codes de secours (format xxxx-xxxx), et leurs empreintes à stocker.
pub fn recovery_codes() -> (Vec<String>, String) {
    const ALPHA: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut rng = rand::thread_rng();
    let codes: Vec<String> = (0..10)
        .map(|_| {
            let mut raw = [0u8; 8];
            rng.fill_bytes(&mut raw);
            let s: String = raw.iter().map(|b| ALPHA[*b as usize % ALPHA.len()] as char).collect();
            format!("{}-{}", &s[..4], &s[4..])
        })
        .collect();
    let hashes = codes.iter().map(|c| hash_recovery(c)).collect::<Vec<_>>().join(",");
    (codes, hashes)
}

pub fn hash_recovery(code: &str) -> String {
    let norm: String = code.trim().to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    hex::encode(Sha256::digest(norm.as_bytes()))
}

/// Essais de codes ratés par compte : au-delà de 5 en 10 minutes, la vérification est bloquée.
fn failures() -> &'static Mutex<HashMap<i64, (u32, i64)>> {
    static F: OnceLock<Mutex<HashMap<i64, (u32, i64)>>> = OnceLock::new();
    F.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn locked(user_id: i64, now_ms: i64) -> bool {
    let map = failures().lock().expect("verrou");
    map.get(&user_id).is_some_and(|(n, since)| *n >= 5 && now_ms - since < 600_000)
}

pub fn record_failure(user_id: i64, now_ms: i64) {
    let mut map = failures().lock().expect("verrou");
    let e = map.entry(user_id).or_insert((0, now_ms));
    if now_ms - e.1 >= 600_000 {
        *e = (0, now_ms);
    }
    e.0 += 1;
}

pub fn clear_failures(user_id: i64) {
    failures().lock().expect("verrou").remove(&user_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_vectors() {
        assert_eq!(hex::encode(sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex::encode(sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    }

    #[test]
    fn rfc6238_sha1() {
        // Vecteurs de la RFC 6238 (secret « 12345678901234567890 », 8 chiffres ramenés à 6).
        let key = b"12345678901234567890";
        assert_eq!(code_at(key, 59 / 30), 94287082 % 1_000_000);
        assert_eq!(code_at(key, 1111111109 / 30), 7081804 % 1_000_000);
        assert_eq!(code_at(key, 2000000000 / 30), 69279037 % 1_000_000);
    }

    #[test]
    fn base32_roundtrip() {
        let s = new_secret();
        assert_eq!(base32_encode(&base32_decode(&s).unwrap()), s);
    }
}
