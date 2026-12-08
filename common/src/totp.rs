//! Mobil anahtar: zamana bağlı, 30 saniyede bir değişen 5 haneli kod (TOTP benzeri).
//!
//! Algoritma (mobil uygulamadaki `mobil/lib/totp.dart` ile birebir aynıdır):
//! - Anahtar: öğretmene verilen şifre; büyük harfe çevrilir, harf ve rakam dışındaki
//!   karakterler (tire, boşluk) atılır. HMAC anahtarı bu metnin ASCII baytlarıdır.
//! - Adım: `unix_saniye / 30`, 8 baytlık big-endian tamsayı.
//! - Kod: HMAC-SHA256(anahtar, adım), RFC 4226 dinamik kesme, `mod 100000`, 5 hane.
//!
//! Kodu bağlı öğrenci bilgisayarlarında yönetim bilgisayarı, bağlantı yokken öğrenci
//! bilgisayarındaki Lab Kilit servisi doğrular.

use rand::Rng;
use sha2::{Digest, Sha256};

/// Kodun geçerli olduğu süre (saniye).
pub const STEP_SECS: i64 = 30;
/// Kod uzunluğu.
pub const DIGITS: usize = 5;
/// Saat farkı için önceki ve sonraki kaç adım kabul edilir.
pub const DRIFT_STEPS: i64 = 1;

/// Karışabilecek karakterler (I, O, 0, 1) çıkarılmış alfabe.
const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// HMAC-SHA256 (RFC 2104).
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; BLOCK];
    let mut opad = [0x5cu8; BLOCK];
    for i in 0..BLOCK {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let inner = Sha256::new().chain_update(ipad).chain_update(msg).finalize();
    Sha256::new().chain_update(opad).chain_update(inner).finalize().into()
}

/// Kullanıcının yazdığı anahtarı karşılaştırılabilir biçime getirir.
pub fn normalize_secret(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect()
}

/// Yeni bir mobil anahtar üretir: `XXXX-XXXX-XXXX-XXXX` (80 bit).
pub fn generate_secret() -> String {
    let mut rng = rand::thread_rng();
    let raw: String = (0..16).map(|_| ALPHABET[rng.gen_range(0..ALPHABET.len())] as char).collect();
    format_secret(&raw)
}

/// Anahtarı 4'lü gruplar hâlinde gösterir.
pub fn format_secret(s: &str) -> String {
    let n = normalize_secret(s);
    n.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("-")
}

/// Verilen adım için kod.
pub fn code_at(secret: &str, step: i64) -> String {
    let key = normalize_secret(secret);
    let mac = hmac_sha256(key.as_bytes(), &(step as u64).to_be_bytes());
    let off = (mac[31] & 0x0f) as usize;
    let bin = ((mac[off] as u32 & 0x7f) << 24)
        | ((mac[off + 1] as u32) << 16)
        | ((mac[off + 2] as u32) << 8)
        | (mac[off + 3] as u32);
    format!("{:0width$}", bin % 10u32.pow(DIGITS as u32), width = DIGITS)
}

pub fn step_of(unix_secs: i64) -> i64 {
    unix_secs.div_euclid(STEP_SECS)
}

pub fn unix_now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Kod geçerliyse eşleşen adımı döndürür (saat farkı için ±1 adım tolerans).
pub fn verify(secret: &str, code: &str, unix_secs: i64) -> Option<i64> {
    let code = code.trim();
    if code.len() != DIGITS || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let now = step_of(unix_secs);
    (now - DRIFT_STEPS..=now + DRIFT_STEPS).find(|&s| crate::crypto::ct_eq(&code_at(secret, s), code))
}

/// Mobil uygulamanın QR kodla okuduğu anahtar bağlantısı:
/// `labkilit://anahtar?ad=<öğretmen>&k=<ABCD-EFGH-JKLM-NPQR>` (ad, yüzde kodlamalı UTF-8).
/// Bulut köprüsü için ayrıca `&o=<okul kimliği>&n=<anahtar no>` ve yönetici anahtarında `&y=1`.
/// Biçim, `mobil/lib/totp.dart` içindeki `parseKeyUri` ile aynıdır.
pub fn key_uri(teacher: &str, secret: &str, cloud: Option<CloudRef<'_>>) -> String {
    let mut uri = format!("labkilit://anahtar?ad={}&k={}", percent_encode(teacher.trim()), format_secret(secret));
    if let Some(c) = cloud {
        uri.push_str(&format!("&o={}&n={}", percent_encode(c.school_id), c.key_id));
        if c.admin {
            uri.push_str("&y=1");
        }
    }
    uri
}

/// QR bağlantısındaki bulut bilgisi.
#[derive(Clone, Copy)]
pub struct CloudRef<'a> {
    pub school_id: &'a str,
    pub key_id: u64,
    pub admin: bool,
}

/// RFC 3986: harf, rakam ve `-._~` dışındaki baytlar `%XX` olur.
pub(crate) fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_rfc4231_case2() {
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(hex::encode(mac), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn hmac_long_key() {
        // RFC 4231 test 6: 131 baytlık anahtar
        let key = [0xaau8; 131];
        let mac = hmac_sha256(&key, b"Test Using Larger Than Block-Size Key - Hash Key First");
        assert_eq!(hex::encode(mac), "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54");
    }

    #[test]
    fn secret_format() {
        let s = generate_secret();
        assert_eq!(s.len(), 19);
        assert_eq!(normalize_secret(&s).len(), 16);
        assert_eq!(normalize_secret(" abcd-efgh jkLM "), "ABCDEFGHJKLM");
        assert_eq!(format_secret("abcdefghjklmnpqr"), "ABCD-EFGH-JKLM-NPQR");
    }

    #[test]
    fn codes() {
        let secret = "ABCD-EFGH-JKLM-NPQR";
        assert_eq!(code_at(secret, 0), code_at("abcd efgh jklm npqr", 0));
        let t = 1_800_000_000;
        let c = code_at(secret, step_of(t));
        assert_eq!(c.len(), 5);
        assert_eq!(verify(secret, &c, t), Some(step_of(t)));
        assert_eq!(verify(secret, &c, t + 30), Some(step_of(t)));
        assert_eq!(verify(secret, &c, t - 30), Some(step_of(t)));
        assert_eq!(verify(secret, &c, t + 90), None);
        assert_eq!(verify(secret, "12a45", t), None);
        assert_eq!(verify(secret, "1234", t), None);
    }

    /// Mobil uygulamayla ortak test vektörleri (mobil/test/totp_test.dart).
    #[test]
    fn shared_vectors() {
        assert_eq!(code_at("ABCD-EFGH-JKLM-NPQR", 0), "38773");
        assert_eq!(code_at("ABCD-EFGH-JKLM-NPQR", 1), "41125");
        assert_eq!(code_at("ABCD-EFGH-JKLM-NPQR", 60_000_000), "62265");
    }

    /// Mobil uygulamayla ortak QR bağlantısı vektörü (mobil/test/totp_test.dart).
    #[test]
    fn key_uri_vector() {
        assert_eq!(
            key_uri(" Ayşe Öğretmen ", "abcdefghjklmnpqr", None),
            "labkilit://anahtar?ad=Ay%C5%9Fe%20%C3%96%C4%9Fretmen&k=ABCD-EFGH-JKLM-NPQR"
        );
        assert_eq!(
            key_uri("Ali", "abcdefghjklmnpqr", Some(CloudRef { school_id: "Ab_9-xyzXYZ0123456789a", key_id: 12, admin: true })),
            "labkilit://anahtar?ad=Ali&k=ABCD-EFGH-JKLM-NPQR&o=Ab_9-xyzXYZ0123456789a&n=12&y=1"
        );
    }
}
