use serde::{Deserialize, Serialize};

use crate::models::{ClientBundle, PeerInfo, PowerAction};

/// Yeni mesajları (ekran önizlemesi, uzaktan kontrol, uzaktan güncelleme, çevrimdışı mobil kod)
/// anlayan en eski sürüm. Eski sürümler bilmedikleri mesajı alınca bağlantıyı keser; bu yüzden
/// panel ve istemci bu mesajları yalnızca karşı taraf en az bu sürümdeyse gönderir.
pub const PROTOCOL_V2: &str = "1.6.0";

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

/// Kurulum paketindeki `anahtarlar.json`: panelin açık anahtarı ve (istenirse) kilit açma anahtarları.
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

/// Kurulum paketindeki anahtar dosyasının adı.
pub const KEY_PACKAGE_FILE: &str = "anahtarlar.json";

/// Şifreli paketin içi: bir mobil anahtar.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct MobileSecret {
    pub id: u64,
    pub teacher: String,
    pub secret: String,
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
}
