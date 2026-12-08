//! Ajan ile alt süreçler (kilit ekranı, bildirim penceresi, dosya gönderme penceresi)
//! arasındaki mesajlar.

use lab_common::models::*;
use serde::{Deserialize, Serialize};

/// Kilit ekranında gösterilecek her şey.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LockScreenData {
    pub school: SchoolInfo,
    pub lessons: Vec<Lesson>,
    pub announcements: Vec<Announcement>,
    pub settings: Settings,
    pub keys: Vec<KeyEntry>,
    /// USB anahtarla açılabilir (yönetimden gelen ya da serviste saklanan USB anahtarları)
    #[serde(default)]
    pub has_usb: bool,
    pub hostname: String,
    pub group: String,
    pub connected: bool,
    /// Mobil kodla açma kullanılabilir (sunucuda mobil anahtar var).
    pub mobile_unlock: bool,
    /// Kilit ekranında sırayla tam ekran gösterilecek, önbelleğe inmiş resim ve videolar.
    #[serde(default)]
    pub media: Vec<LockMedia>,
    /// Tahta QR kodu (`lab_common::tahta`): telefon okutunca kodu gösterir, sınıfa dosya gönderir.
    #[serde(default)]
    pub qr: String,
}

/// Kilit ekranında gösterilecek, diskte hazır bir medya dosyası.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct LockMedia {
    pub path: std::path::PathBuf,
    pub kind: MediaKind,
    /// Resmin ekranda kalma süresi (saniye).
    pub seconds: u32,
}

/// Ajan -> kilit ekranı (stdin üzerinden JSON satırları)
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum LockIn {
    State(Box<LockScreenData>),
    AdminMessage { title: String, body: String },
    /// Mobil kod reddedildi (kabul edilirse ajan kilit ekranını kapatır).
    CodeRejected { message: String },
}

/// Kilit ekranı -> ajan (stdout üzerinden JSON satırları)
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum LockOut {
    /// Girilen 5 haneli mobil kod; ajan sunucuya doğrulatır.
    MobileCode { code: String },
}

/// Bildirim / mesaj penceresi verisi (stdin üzerinden JSON).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PopupData {
    pub kind: String,
    pub title: String,
    pub body: String,
    pub size: Option<PopupSize>,
    pub require_approval: bool,
}

/// Dosya gönderme penceresi -> ajan (127.0.0.1 yerel kontrol portu)
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum CtrlReq {
    Peers,
    /// Öğrenci bilgisayarı kendisi kilitler (istemci penceresindeki "Kilitle" menüsü).
    Lock,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CtrlResp {
    pub hostname: String,
    pub secret: String,
    pub peers: Vec<PeerInfo>,
    pub connected: bool,
    pub allow_peer_transfer: bool,
    pub group: String,
    /// Bağlı olunan yönetim bilgisayarının adresi (bağlı değilse ayarlardaki adres)
    pub server: String,
    /// Kilitlenirse açılabilir mi? (Sunucuya bağlı veya USB anahtar kayıtlı.)
    pub can_lock: bool,
}
