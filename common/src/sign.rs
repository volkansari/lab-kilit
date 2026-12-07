//! İmza ve şifreleme:
//! - Resmi sürümlerin doğrulanması: GitHub Actions her sürümün SHA-256 listelerini gizli bir
//!   Ed25519 anahtarıyla imzalar (`<liste>.sig`). Öğrenci bilgisayarlarındaki Lab Kilit servisi
//!   yalnızca bu imzayı taşıyan dosyaları kurar; başkası (ör. ağdaki sahte bir "yönetim")
//!   bilgisayarlara program kurduramaz.
//! - Mobil kod anahtarlarının aktarımı: Her öğrenci bilgisayarındaki servisin kalıcı bir
//!   Ed25519 kimliği vardır. Servis imzalı geçici bir X25519 anahtarı sunar, yönetim paneli
//!   anahtarları buna göre şifreler (ChaCha20-Poly1305). Ağı dinleyen ya da paketi taşıyan
//!   istemci programı içeriği okuyamaz; paketi yalnızca o servis açabilir.
//! - Panelin imzası: Yönetim panelinin de kalıcı bir Ed25519 kimliği vardır ve her anahtar paketini
//!   imzalar. Servis panelin açık anahtarını sabitler (kurulum paketinden ya da ilk görüşte) ve yalnızca
//!   onun imzaladığı paketleri kabul eder; öğrenci kendi anahtarını servise yükleyemez, öğretmen
//!   anahtarlarını silemez.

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
const PANEL_CONTEXT: &[u8] = b"lab-kilit panel anahtar paketi v1";

/// Yönetim panelinin anahtar paketine attığı imzanın kapsadığı metin. Servisin bu teklif için ürettiği
/// geçici anahtarı da içerir: imza başka bir teklife ya da başka bir bilgisayara taşınamaz.
/// Parçalar uzunluklarıyla yazılır (sınırlar kaydırılarak başka bir anlam üretilemesin).
pub fn panel_message(service_eph: &[u8], panel_eph: &[u8], data: &[u8], rev: &str, usb: &[String]) -> Vec<u8> {
    let mut m = PANEL_CONTEXT.to_vec();
    let mut part = |b: &[u8]| {
        m.extend_from_slice(&(b.len() as u32).to_be_bytes());
        m.extend_from_slice(b);
    };
    part(service_eph);
    part(panel_eph);
    part(data);
    part(rev.as_bytes());
    part(&(usb.len() as u32).to_be_bytes());
    for h in usb {
        part(h.as_bytes());
    }
    m
}

const UNINSTALL_CONTEXT: &[u8] = b"lab-kilit uzaktan kaldirma v1";
/// Uzaktan kaldırma komutunun geçerli olduğu süre (saniye, saat farkı dahil).
pub const UNINSTALL_WINDOW_SECS: i64 = 600;

/// Uzaktan kaldırma komutuna panelin attığı imzanın kapsadığı metin: hedef bilgisayarın servis
/// kimliği ve zaman. İmza başka bir bilgisayara taşınamaz, kısa süre sonra geçersiz olur.
pub fn uninstall_message(service_pub: &[u8], unix: i64) -> Vec<u8> {
    let mut m = UNINSTALL_CONTEXT.to_vec();
    m.extend_from_slice(&(service_pub.len() as u32).to_be_bytes());
    m.extend_from_slice(service_pub);
    m.extend_from_slice(&unix.to_be_bytes());
    m
}

/// Servis tarafı: kaldırma komutu sabitlenmiş panelden mi, bu bilgisayar için mi, süresi geçmemiş mi?
pub fn check_uninstall(panel_pub: Option<&[u8]>, service_pub: &[u8], unix: i64, now: i64, sig: &[u8]) -> Result<(), String> {
    let pin = panel_pub.ok_or("Bu bilgisayar henüz bir yönetim paneline bağlanmamış (panel anahtarı yok); uzaktan kaldırılamaz.")?;
    if (now - unix).abs() > UNINSTALL_WINDOW_SECS {
        return Err("Kaldırma komutunun süresi geçmiş (bilgisayarların saatini kontrol edin).".into());
    }
    if !verify_panel(pin, &uninstall_message(service_pub, unix), sig) {
        return Err("Kaldırma komutu bu bilgisayarın yönetim panelince imzalanmamış; reddedildi.".into());
    }
    Ok(())
}

/// Yönetim panelinin imzasını denetler.
pub fn verify_panel(panel_pub: &[u8], message: &[u8], sig: &[u8]) -> bool {
    panel_pub.len() == 32 && verify_with(panel_pub, message, sig)
}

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

    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        self.0.sign(message).as_ref().to_vec()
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
    fn uninstall_command_bound_to_panel_pc_and_time() {
        let panel = Identity::from_pkcs8(&Identity::generate_pkcs8().unwrap()).unwrap();
        let fake = Identity::from_pkcs8(&Identity::generate_pkcs8().unwrap()).unwrap();
        let (pc, other_pc) = ([1u8; 32], [2u8; 32]);
        let now = 1_800_000_000;
        let sig = panel.sign(&uninstall_message(&pc, now));
        let pin = panel.public();
        assert!(check_uninstall(Some(&pin), &pc, now, now + 60, &sig).is_ok());
        // Sabitlenmiş panel yoksa, başka bilgisayar, süresi geçmiş ya da sahte panel: reddedilir.
        assert!(check_uninstall(None, &pc, now, now, &sig).is_err());
        assert!(check_uninstall(Some(&pin), &other_pc, now, now, &sig).is_err());
        assert!(check_uninstall(Some(&pin), &pc, now, now + UNINSTALL_WINDOW_SECS + 1, &sig).is_err());
        let fake_sig = fake.sign(&uninstall_message(&pc, now));
        assert!(check_uninstall(Some(&pin), &pc, now, now, &fake_sig).is_err());
    }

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
    fn panel_signature_binds_offer_and_contents() {
        let panel = Identity::from_pkcs8(&Identity::generate_pkcs8().unwrap()).unwrap();
        let other = Identity::from_pkcs8(&Identity::generate_pkcs8().unwrap()).unwrap();
        let usb = vec!["ab".to_string()];
        let m = panel_message(b"svc", b"pan", b"data", "r1", &usb);
        let sig = panel.sign(&m);
        assert!(verify_panel(&panel.public(), &m, &sig));
        // Başka bir panelin imzası, başka bir teklif, değişen içerik ya da USB listesi kabul edilmez.
        assert!(!verify_panel(&other.public(), &m, &sig));
        assert!(!verify_panel(&panel.public(), &panel_message(b"svX", b"pan", b"data", "r1", &usb), &sig));
        assert!(!verify_panel(&panel.public(), &panel_message(b"svc", b"pan", b"dataX", "r1", &usb), &sig));
        assert!(!verify_panel(&panel.public(), &panel_message(b"svc", b"pan", b"data", "r2", &usb), &sig));
        assert!(!verify_panel(&panel.public(), &panel_message(b"svc", b"pan", b"data", "r1", &[]), &sig));
        assert!(!verify_panel(&[], &m, &sig));
        // Parça sınırları kaydırılamaz.
        assert_ne!(panel_message(b"ab", b"c", b"", "", &[]), panel_message(b"a", b"bc", b"", "", &[]));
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
