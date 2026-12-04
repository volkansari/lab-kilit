//! İmza ve şifreleme:
//! - Resmi sürümlerin doğrulanması: GitHub Actions her sürümün SHA-256 listelerini gizli bir
//!   Ed25519 anahtarıyla imzalar (`<liste>.sig`). Öğrenci bilgisayarlarındaki Lab Kilit servisi
//!   yalnızca bu imzayı taşıyan dosyaları kurar; başkası (ör. ağdaki sahte bir "yönetim")
//!   bilgisayarlara program kurduramaz.
//! - Mobil kod anahtarlarının aktarımı: Her öğrenci bilgisayarındaki servisin kalıcı bir
//!   Ed25519 kimliği vardır. Servis imzalı geçici bir X25519 anahtarı sunar, yönetim paneli
//!   anahtarları buna göre şifreler (ChaCha20-Poly1305). Ağı dinleyen ya da paketi taşıyan
//!   istemci programı içeriği okuyamaz; paketi yalnızca o servis açabilir.

use ring::rand::SystemRandom;
use ring::signature::{self, Ed25519KeyPair, KeyPair};
use ring::{aead, agreement};

/// Sürüm imzalama anahtarının açık yarısı (gizli yarı GitHub deposunda `LABKILIT_SIGNING_KEY`).
pub const RELEASE_PUBLIC_KEY: [u8; 32] = [
    0x0b, 0x03, 0x35, 0x1e, 0x59, 0xaa, 0xc5, 0x23, 0xa8, 0xdc, 0xb6, 0xf1, 0xc7, 0x6e, 0x6f, 0xe9, 0x2b, 0xf5, 0xe6,
    0x1f, 0xae, 0xde, 0x24, 0x5d, 0x28, 0x92, 0x13, 0x91, 0x0a, 0xe3, 0x8e, 0x0e,
];

const OFFER_CONTEXT: &[u8] = b"lab-kilit mobil anahtar teklifi v1";
const KEY_CONTEXT: &[u8] = b"lab-kilit mobil anahtar v1";

/// Bir sürüm dosyasının (SHA-256 listesi) resmi imzasını denetler.
pub fn verify_release(message: &[u8], sig: &[u8]) -> bool {
    verify_with(&RELEASE_PUBLIC_KEY, message, sig)
}

fn verify_with(public_key: &[u8], message: &[u8], sig: &[u8]) -> bool {
    signature::UnparsedPublicKey::new(&signature::ED25519, public_key).verify(message, sig).is_ok()
}

/// Servisin kalıcı kimliği.
pub struct Identity(Ed25519KeyPair);

impl Identity {
    /// Yeni bir kimlik üretir (PKCS#8 baytları; yalnızca servisin okuyabildiği dosyada saklanır).
    pub fn generate_pkcs8() -> Result<Vec<u8>, String> {
        Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .map(|d| d.as_ref().to_vec())
            .map_err(|_| "Kimlik anahtarı üretilemedi".to_string())
    }

    pub fn from_pkcs8(bytes: &[u8]) -> Result<Self, String> {
        Ed25519KeyPair::from_pkcs8(bytes).map(Self).map_err(|e| format!("Kimlik anahtarı okunamadı: {e}"))
    }

    pub fn public(&self) -> Vec<u8> {
        self.0.public_key().as_ref().to_vec()
    }
}

/// Servisin, yönetimden gelecek şifreli paketi açmak için beklettiği geçici anahtar.
pub struct PendingOffer {
    key: agreement::EphemeralPrivateKey,
    pub eph_pub: Vec<u8>,
}

/// Servis: imzalı yeni bir teklif hazırlar. Dönen (geçici açık anahtar, imza) yönetime gönderilir.
pub fn make_offer(id: &Identity) -> Result<(PendingOffer, Vec<u8>), String> {
    let rng = SystemRandom::new();
    let key = agreement::EphemeralPrivateKey::generate(&agreement::X25519, &rng).map_err(|_| "Anahtar üretilemedi")?;
    let eph_pub = key.compute_public_key().map_err(|_| "Anahtar üretilemedi")?.as_ref().to_vec();
    let sig = id.0.sign(&[OFFER_CONTEXT, &eph_pub].concat()).as_ref().to_vec();
    Ok((PendingOffer { key, eph_pub }, sig))
}

fn derive(shared: &[u8], service_eph: &[u8], panel_eph: &[u8]) -> [u8; 32] {
    crate::crypto::sha256(&[KEY_CONTEXT, shared, service_eph, panel_eph].concat())
}

fn aead_key(k: &[u8; 32]) -> Result<aead::LessSafeKey, String> {
    aead::UnboundKey::new(&aead::CHACHA20_POLY1305, k).map(aead::LessSafeKey::new).map_err(|_| "Şifreleme hatası".into())
}

// Her paket iki taze geçici anahtardan türetilmiş, bir kez kullanılan bir anahtarla şifrelenir;
// bu yüzden sabit nonce güvenlidir.
fn nonce() -> aead::Nonce {
    aead::Nonce::assume_unique_for_key([0u8; 12])
}

/// Yönetim paneli: teklifin servis kimliğiyle imzalandığını denetler ve `plain` veriyi yalnızca
/// o servisin açabileceği biçimde şifreler. Dönen: (panelin geçici açık anahtarı, şifreli veri).
pub fn seal(service_pub: &[u8], eph_pub: &[u8], sig: &[u8], plain: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
    if !verify_with(service_pub, &[OFFER_CONTEXT, eph_pub].concat(), sig) {
        return Err("Servis teklifinin imzası geçersiz".into());
    }
    let rng = SystemRandom::new();
    let mine = agreement::EphemeralPrivateKey::generate(&agreement::X25519, &rng).map_err(|_| "Anahtar üretilemedi")?;
    let my_pub = mine.compute_public_key().map_err(|_| "Anahtar üretilemedi")?.as_ref().to_vec();
    let peer = agreement::UnparsedPublicKey::new(&agreement::X25519, eph_pub);
    let key = agreement::agree_ephemeral(mine, &peer, |shared| derive(shared, eph_pub, &my_pub))
        .map_err(|_| "Anahtar anlaşması başarısız")?;
    let mut buf = plain.to_vec();
    aead_key(&key)?
        .seal_in_place_append_tag(nonce(), aead::Aad::from(KEY_CONTEXT), &mut buf)
        .map_err(|_| "Şifreleme hatası")?;
    Ok((my_pub, buf))
}

/// Servis: bekleyen teklifle şifrelenmiş paketi açar.
pub fn open(pending: PendingOffer, panel_pub: &[u8], sealed: &[u8]) -> Result<Vec<u8>, String> {
    let PendingOffer { key, eph_pub } = pending;
    let peer = agreement::UnparsedPublicKey::new(&agreement::X25519, panel_pub);
    let k = agreement::agree_ephemeral(key, &peer, |shared| derive(shared, &eph_pub, panel_pub))
        .map_err(|_| "Anahtar anlaşması başarısız")?;
    let mut buf = sealed.to_vec();
    let plain = aead_key(&k)?
        .open_in_place(nonce(), aead::Aad::from(KEY_CONTEXT), &mut buf)
        .map_err(|_| "Şifreli paket açılamadı")?;
    Ok(plain.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_signature() {
        // `openssl pkeyutl -sign -rawin` ile gerçek imzalama anahtarından üretilen örnek.
        let sig = hex::decode(
            "a15c34156ce83595355f97bbbd26e5f9751f3bac3fd1562f8fe17c6f2fb253413ffdfba3a6ff0ccf35c391e0ba96004183d5b86ab8bba99e1a5baf68ad581c0a",
        )
        .unwrap();
        assert!(verify_release(b"deneme", &sig));
        assert!(!verify_release(b"denemE", &sig));
        assert!(!verify_release(b"deneme", &sig[..63]));
    }

    #[test]
    fn seal_and_open() {
        let id = Identity::from_pkcs8(&Identity::generate_pkcs8().unwrap()).unwrap();
        let (pending, sig) = make_offer(&id).unwrap();
        let (panel_pub, sealed) = seal(&id.public(), &pending.eph_pub, &sig, b"gizli anahtarlar").unwrap();
        assert_ne!(&sealed[..], b"gizli anahtarlar");
        assert_eq!(open(pending, &panel_pub, &sealed).unwrap(), b"gizli anahtarlar");
    }

    #[test]
    fn seal_rejects_foreign_offer() {
        let id = Identity::from_pkcs8(&Identity::generate_pkcs8().unwrap()).unwrap();
        let other = Identity::from_pkcs8(&Identity::generate_pkcs8().unwrap()).unwrap();
        let (pending, sig) = make_offer(&other).unwrap();
        // Başka bir kimliğin imzaladığı teklif, sabitlenmiş servis anahtarıyla kabul edilmez.
        assert!(seal(&id.public(), &pending.eph_pub, &sig, b"x").is_err());
    }

    #[test]
    fn open_rejects_tampering() {
        let id = Identity::from_pkcs8(&Identity::generate_pkcs8().unwrap()).unwrap();
        let (pending, sig) = make_offer(&id).unwrap();
        let (panel_pub, mut sealed) = seal(&id.public(), &pending.eph_pub, &sig, b"gizli").unwrap();
        sealed[0] ^= 1;
        assert!(open(pending, &panel_pub, &sealed).is_err());
    }
}
