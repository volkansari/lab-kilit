use serde::{Deserialize, Serialize};

use crate::models::{ClientBundle, PeerInfo, PowerAction};

/// Yeni mesajları (ekran önizlemesi, uzaktan kontrol, uzaktan güncelleme, çevrimdışı mobil kod)
/// anlayan en eski sürüm. Eski sürümler bilmedikleri mesajı alınca bağlantıyı keser; bu yüzden
/// panel ve istemci bu mesajları yalnızca karşı taraf en az bu sürümdeyse gönderir.
pub const PROTOCOL_V2: &str = "1.6.0";

/// Uzaktan kaldırma ve sınıf Drive hesabı mesajlarını anlayan en eski sürüm.
pub const PROTOCOL_V3: &str = "1.8.0";

/// Uyandırma aracılığı (`ToClient::Wake`) mesajını anlayan en eski sürüm.
pub const PROTOCOL_V4: &str = "1.9.0";

/// Panelden ad değiştirme (`ToClient::SetName`) mesajını anlayan en eski sürüm.
pub const PROTOCOL_V5: &str = "1.11.0";

/// Bilgisayara panelden verilen ad en fazla bu kadar karakter olabilir.
pub const MAX_NAME_CHARS: usize = 40;

/// Panelden verilen bilgisayar adını temizler: baştaki/sondaki boşluklar ve kontrol karakterleri
/// atılır, [`MAX_NAME_CHARS`] karakterde kesilir. Boş sonuç: sistemin bilgisayar adı kullanılır.
pub fn clean_name(name: &str) -> String {
    let s: String = name.chars().filter(|c| !c.is_control()).collect();
    s.trim().chars().take(MAX_NAME_CHARS).collect::<String>().trim_end().to_string()
}

/// İstemciden yönetim paneline giden mesajlar.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ToServer {
    Hello {
        id: String,
        hostname: String,
        os: String,
        version: String,
        file_port: u16,
        group: String,
        locked: bool,
    },
    Status {
        locked: bool,
        unlocked_by: Option<String>,
    },
    NotificationAck {
        id: u64,
    },
    Log(String),
    Pong,
    DesktopFrame {
        width: u32,
        height: u32,
        png: Vec<u8>,
    },
    DesktopError(String),
    /// Kilit ekranına girilen 5 haneli mobil kod; sunucu doğrular.
    MobileCode { code: String },
    // --- 1.6.0 ve sonrası (yalnızca panel 1.6.0+ ise gönderilir) ---
    /// İstemci bilgileri: platform ("windows-x86_64", "linux-x86_64-pardus23" ...) ve
    /// yönetici yetkili Lab Kilit servisinin durumu.
    Info(ClientInfo),
    /// `ToClient::Screen` isteğine yanıt: ekran görüntüsü (JPEG).
    Screen {
        /// Ekranın gerçek boyutu
        width: u32,
        height: u32,
        #[serde(with = "crate::b64")]
        jpeg: Vec<u8>,
    },
    /// Servisin mobil kod anahtarları için imzalı teklifi (panel şifreli anahtarlarla yanıtlar).
    MobileOffer(MobileOffer),
    /// Uzaktan güncellemenin durumu.
    UpdateStatus { done: bool, ok: bool, message: String },
    // --- 1.8.0 ve sonrası (yalnızca paketteki `drive_rev` doluysa gönderilir) ---
    /// Servisin sınıf Drive hesabı için imzalı teklifi (panel şifreli yetkiyle yanıtlar).
    DriveOffer(MobileOffer),
    // --- 1.11.0 ve sonrası (yalnızca `ToClient::SetName` yanıtı olarak gönderilir) ---
    /// Bilgisayarın geçerli adı (panelden verilen ad ya da boşsa sistemin adı).
    Name(String),
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ClientInfo {
    pub platform: String,
    /// Lab Kilit servisi çalışıyor (uzaktan güncelleme ve çevrimdışı mobil kod için gerekir).
    pub service: bool,
    /// Servisin sakladığı mobil kod anahtarı sayısı.
    pub mobile_keys: usize,
    /// Uzaktan kontrol (fare/klavye) kullanılabilir mi; değilse nedeni.
    pub control_error: Option<String>,
    /// Servisin kalıcı Ed25519 açık anahtarı (uzaktan kaldırma komutu buna imzalanır).
    #[serde(with = "crate::b64")]
    pub service_pub: Vec<u8>,
    /// Ağ kartları (MAC adresleri): bilgisayar kapalıyken Wake on LAN / WLAN ile uyandırmak için.
    pub nics: Vec<crate::wol::NetIface>,
    /// Servisin ağ kartlarında uyandırmayı açma sonucu (boş: henüz denenmedi / servis yok)
    pub wake: String,
}

/// Yönetim panelinden istemciye giden mesajlar.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ToClient {
    Welcome { bundle: ClientBundle },
    Bundle(ClientBundle),
    Lock,
    Unlock,
    Message { title: String, body: String },
    Power(PowerAction),
    Run(String),
    SetGroup(String),
    Peers(Vec<PeerInfo>),
    Ping,
    StartDesktop { fps: u8 },
    StopDesktop,
    /// Mobil kod doğrulama sonucu. Geçerliyse `teacher` doludur ve istemci kilidi açar.
    MobileCodeResult { ok: bool, teacher: Option<String>, message: String },
    /// Zili hemen çal (yönetim panelinden deneme / elle zil).
    Bell,
    // --- 1.6.0 ve sonrası (yalnızca istemci 1.6.0+ ise gönderilir) ---
    /// Ekran görüntüsü akışı: `interval_ms` aralıkla, en fazla `max_width` genişlikte JPEG.
    /// `interval_ms == 0`: akış durur.
    Screen { interval_ms: u32, max_width: u32, quality: u8 },
    /// Uzaktan kontrol: fare ve klavye.
    Input(RemoteInput),
    /// Servis için şifrelenmiş mobil kod anahtarları (`MobileOffer` yanıtı).
    MobileKeys(SealedKeys),
    /// Bu sürüme güncelle: dosyalar yönetimden `UPDATE_FETCH_FOLDER` klasöründen çekilir.
    Update { version: String },
    /// Servis için şifrelenmiş sınıf Drive hesabı (`DriveOffer` yanıtı; düz metin [`DirectDrive`]).
    DriveCreds(SealedKeys),
    /// Lab Kilit'i bu bilgisayardan kaldır (yalnızca istemci [`PROTOCOL_V3`]+ ise gönderilir).
    /// İmza: [`crate::sign::uninstall_message`] (servis kimliği + zaman); servis doğrular.
    Uninstall {
        unix: i64,
        #[serde(with = "crate::b64")]
        sig: Vec<u8>,
    },
    // --- 1.9.0 ve sonrası (yalnızca istemci [`PROTOCOL_V4`]+ ise gönderilir) ---
    /// Bu MAC adreslerine kendi ağından sihirli paket gönder (panel başka ağdayken aracılık).
    Wake { macs: Vec<String> },
    // --- 1.11.0 ve sonrası (yalnızca istemci [`PROTOCOL_V5`]+ ise gönderilir) ---
    /// Bilgisayarın Lab Kilit'te görünen adı (boş: sistemin bilgisayar adı). İstemci
    /// `ToServer::Name` ile geçerli adını bildirir.
    SetName(String),
}

/// Sınıfın kendi Google Drive hesabı: öğrenci bilgisayarındaki Lab Kilit servisi bu klasörü
/// yönetim paneline gerek kalmadan doğrudan eşitler (yalnızca okuma izni).
/// Servise yalnızca şifreli ve panel imzalı gelir; servis klasöründe (öğrenci okuyamaz) saklanır.
/// `refresh_token` boşsa servis kayıtlı hesabı siler.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DirectDrive {
    pub client_id: String,
    pub client_secret: String,
    pub refresh_token: String,
    /// Eşitlenecek Drive klasörü
    pub folder_id: String,
    pub folder_name: String,
    /// Drive'ın kontrol aralığı (saniye)
    pub poll_secs: u32,
}

/// Uzaktan kontrol olayı. Konumlar ekranın sol üst köşesine göre 0..1 arasıdır.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum RemoteInput {
    Move { x: f32, y: f32 },
    Button { x: f32, y: f32, button: MouseButton, down: bool },
    /// Tekerlek adımı (pozitif: yukarı / sağa)
    Scroll { dx: i32, dy: i32 },
    /// Bir tuşa bas-bırak (değiştirici tuşlarla). Tuş adları: `KEY_NAMES`.
    Key { key: String, ctrl: bool, shift: bool, alt: bool, meta: bool },
    /// Yazı (klavye düzeninden bağımsız; Türkçe karakterler dahil)
    Text(String),
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// `RemoteInput::Key` için tanınan tuş adları (harf ve rakamlar ayrıca: "A".."Z", "0".."9").
pub const KEY_NAMES: &[&str] = &[
    "Enter", "Tab", "Backspace", "Escape", "Space", "Delete", "Insert", "Home", "End", "PageUp", "PageDown",
    "Left", "Right", "Up", "Down", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
    "Super", "Menu",
];

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct MobileOffer {
    /// Servisin kalıcı Ed25519 açık anahtarı (panel ilk görüşte sabitler)
    #[serde(with = "crate::b64")]
    pub service_pub: Vec<u8>,
    /// Geçici X25519 açık anahtarı
    #[serde(with = "crate::b64")]
    pub eph_pub: Vec<u8>,
    #[serde(with = "crate::b64")]
    pub sig: Vec<u8>,
    /// Servisin elindeki anahtarların sürümü (paketteki `mobile_rev` ile aynıysa gerek yok)
    pub rev: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct SealedKeys {
    #[serde(with = "crate::b64")]
    pub eph_pub: Vec<u8>,
    #[serde(with = "crate::b64")]
    pub data: Vec<u8>,
    pub rev: String,
    /// USB anahtarlarının SHA-256 özetleri (gizli değil; panelin imzası kapsar).
    #[serde(default)]
    pub usb: Vec<String>,
    /// Panelin kalıcı Ed25519 açık anahtarı ve [`crate::sign::panel_message`] imzası.
    /// 1.6 panelleri göndermez (boş).
    #[serde(default, with = "crate::b64")]
    pub panel_pub: Vec<u8>,
    #[serde(default, with = "crate::b64")]
    pub panel_sig: Vec<u8>,
}

/// Kurulum paketindeki `anahtarlar.lkp`: panelin açık anahtarı ve (istenirse) kilit açma anahtarları.
/// Kurulum yönetici yetkisiyle Lab Kilit servisine aktarır (`lab-istemci anahtar-yukle`); böylece
/// bilgisayar yönetime hiç bağlanmadan da açılabilir. İlk bağlantıda güncel anahtarlar panelden gelir.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct KeyPackage {
    #[serde(with = "crate::b64")]
    pub panel_pub: Vec<u8>,
    pub mobile: Vec<MobileSecret>,
    pub usb: Vec<String>,
}

/// Kurulum paketindeki anahtar dosyasının adı (şifreli; bkz. [`KeyPackage::seal`]).
pub const KEY_PACKAGE_FILE: &str = "anahtarlar.lkp";

/// Şifreli anahtar dosyasının başlığı.
const PACKAGE_MAGIC: &[u8] = b"LKP1";

/// Gömülü paket anahtarı. Amaç dosyanın bilgisayarda ya da tahtada açılınca doğrudan
/// okunmamasıdır; program açık kaynak olduğundan kararlı birine karşı koruma değildir.
fn package_key() -> ring::aead::LessSafeKey {
    let k = crate::crypto::sha256(b"Lab Kilit kurulum anahtar paketi / v1 / 7f3c9a1e");
    ring::aead::LessSafeKey::new(ring::aead::UnboundKey::new(&ring::aead::CHACHA20_POLY1305, &k).expect("anahtar uzunluğu"))
}

impl KeyPackage {
    /// Paketi şifreler: `LKP1` + 12 bayt nonce + ChaCha20-Poly1305 şifreli JSON.
    pub fn seal(&self) -> Result<Vec<u8>, String> {
        use ring::rand::SecureRandom;
        let mut nonce = [0u8; 12];
        ring::rand::SystemRandom::new().fill(&mut nonce).map_err(|_| "Rastgele sayı üretilemedi".to_string())?;
        let mut data = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        package_key()
            .seal_in_place_append_tag(ring::aead::Nonce::assume_unique_for_key(nonce), ring::aead::Aad::from(PACKAGE_MAGIC), &mut data)
            .map_err(|_| "Şifreleme hatası".to_string())?;
        let mut out = PACKAGE_MAGIC.to_vec();
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&data);
        Ok(out)
    }

    /// Şifreli paketi açar. Eski panellerin düz `anahtarlar.json` dosyaları da kabul edilir.
    pub fn open(bytes: &[u8]) -> Result<KeyPackage, String> {
        if let Some(rest) = bytes.strip_prefix(PACKAGE_MAGIC) {
            if rest.len() < 12 + 16 {
                return Err("Anahtar dosyası eksik.".into());
            }
            let (nonce, data) = rest.split_at(12);
            let mut data = data.to_vec();
            let nonce = ring::aead::Nonce::try_assume_unique_for_key(nonce).map_err(|_| "Anahtar dosyası bozuk.".to_string())?;
            let plain = package_key()
                .open_in_place(nonce, ring::aead::Aad::from(PACKAGE_MAGIC), &mut data)
                .map_err(|_| "Anahtar dosyası bozuk ya da değiştirilmiş.".to_string())?;
            return serde_json::from_slice(plain).map_err(|e| format!("Anahtar dosyası geçersiz: {e}"));
        }
        let text = String::from_utf8_lossy(bytes);
        serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("Anahtar dosyası geçersiz: {e}"))
    }
}

#[cfg(test)]
mod package_tests {
    use super::*;

    #[test]
    fn key_package_sealed_and_legacy() {
        let p = KeyPackage {
            panel_pub: vec![7; 32],
            mobile: vec![MobileSecret { id: 3, teacher: "Ayşe".into(), secret: "ABCDEFGHJKLMNPQR".into(), admin: false }],
            usb: vec!["ab".into()],
        };
        let sealed = p.seal().unwrap();
        assert!(sealed.starts_with(PACKAGE_MAGIC));
        // Dosya açılınca anahtar ve öğretmen adı düz metin olarak görünmez.
        let text = String::from_utf8_lossy(&sealed);
        assert!(!text.contains("ABCDEFGHJKLMNPQR") && !text.contains("Ayşe"));
        assert_eq!(KeyPackage::open(&sealed).unwrap(), p);
        // Değiştirilmiş dosya reddedilir.
        let mut bad = sealed.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert!(KeyPackage::open(&bad).is_err());
        // Eski düz JSON (BOM'lu da) okunur.
        let mut legacy = "\u{feff}".as_bytes().to_vec();
        legacy.extend(serde_json::to_vec(&p).unwrap());
        assert_eq!(KeyPackage::open(&legacy).unwrap(), p);
    }
}

/// Şifreli paketin içi: bir mobil anahtar.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct MobileSecret {
    pub id: u64,
    pub teacher: String,
    pub secret: String,
    /// Yönetici anahtarı: telefondan gelen yönetim komutlarını (mesaj, güç, ayarlar ...) da imzalayabilir.
    #[serde(default)]
    pub admin: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_uses_base64() {
        let m = ToServer::Screen { width: 2, height: 1, jpeg: vec![1, 2, 3] };
        let s = serde_json::to_string(&m).unwrap();
        assert!(s.contains("\"AQID\""), "{s}");
        let back: ToServer = serde_json::from_str(&s).unwrap();
        assert!(matches!(back, ToServer::Screen { jpeg, .. } if jpeg == vec![1, 2, 3]));
    }

    #[test]
    fn hello_from_older_version() {
        // Eski istemcinin Hello mesajı aynen okunur.
        let s = r#"{"Hello":{"id":"a","hostname":"h","os":"o","version":"1.5.1","file_port":7880,"group":"","locked":false}}"#;
        assert!(matches!(serde_json::from_str::<ToServer>(s).unwrap(), ToServer::Hello { .. }));
    }

    #[test]
    fn computer_name_is_cleaned() {
        assert_eq!(clean_name("  Tahta 10-A \n"), "Tahta 10-A");
        assert_eq!(clean_name("Akıllı\tTahta"), "AkıllıTahta");
        assert_eq!(clean_name("   "), "");
        let long = "Ş".repeat(60);
        assert_eq!(clean_name(&long).chars().count(), MAX_NAME_CHARS);
        assert_eq!(clean_name(&format!("{} x", "a".repeat(MAX_NAME_CHARS - 1))), "a".repeat(MAX_NAME_CHARS - 1));
        let m = ToClient::SetName("Tahta 10-A".into());
        let s = serde_json::to_string(&m).unwrap();
        assert!(matches!(serde_json::from_str::<ToClient>(&s).unwrap(), ToClient::SetName(n) if n == "Tahta 10-A"));
    }
}
