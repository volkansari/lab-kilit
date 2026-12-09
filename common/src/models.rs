use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};

/// Okul bilgileri (kilit ekranında gösterilir).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SchoolInfo {
    pub name: String,
    pub il: String,
    pub ilce: String,
    pub adres: String,
    pub telefon: String,
    pub faks: String,
}

/// Bir ders saati. Değerler gece yarısından itibaren dakika cinsindendir.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Lesson {
    pub start_min: u32,
    pub end_min: u32,
}

impl Lesson {
    pub fn new(start_min: u32, end_min: u32) -> Self {
        Self { start_min, end_min }
    }
}

/// Varsayılan ders programı: 08:30'da başlayan 8 ders, 40 dk ders, 10 dk teneffüs,
/// 4. dersten sonra 40 dk öğle arası.
pub fn default_lessons() -> Vec<Lesson> {
    generate_lessons(8 * 60 + 30, 40, 10, 8, Some(4), 40)
}

pub fn generate_lessons(
    first_start: u32,
    lesson_len: u32,
    break_len: u32,
    count: u32,
    lunch_after: Option<u32>,
    lunch_len: u32,
) -> Vec<Lesson> {
    let mut v = Vec::new();
    let mut t = first_start;
    for i in 1..=count {
        let end = t + lesson_len;
        if end >= 24 * 60 {
            break;
        }
        v.push(Lesson::new(t, end));
        t = end
            + if lunch_after == Some(i) {
                lunch_len
            } else {
                break_len
            };
    }
    v
}

/// Kilit ekranında gösterilen duyuru.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Announcement {
    pub id: u64,
    pub title: String,
    pub summary: String,
    pub body: String,
    pub start: NaiveDateTime,
    pub end: NaiveDate,
    /// Boş ise tüm sınıflar/gruplar.
    pub groups: Vec<String>,
    /// Biçimli içerik (panelin görsel editörü; [`crate::html::sanitize`] ile temizlenmiş). Boşsa
    /// `summary` ve `body` düz metin olarak gösterilir. Eski istemciler bu alanı bilmez; onlar için
    /// `body` HTML'in düz metin karşılığıdır.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub html: String,
    /// Kilit ekranında gösterim süresi (saniye); 0: varsayılan ([`ANNOUNCEMENT_SECONDS`]).
    /// İçerik ekrana sığmazsa süre kaydırmaya yetecek kadar uzar.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub seconds: u32,
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

/// Duyuruların varsayılan gösterim süresi (saniye).
pub const ANNOUNCEMENT_SECONDS: u32 = 15;

impl Announcement {
    /// Kilit ekranında gösterilecek HTML: biçimli içerik ya da düz metinden üretilen paragraflar.
    pub fn content_html(&self) -> String {
        if !self.html.trim().is_empty() {
            return self.html.clone();
        }
        let mut out = String::new();
        if !self.summary.trim().is_empty() {
            out.push_str("<p><i>");
            out.push_str(&crate::html::escape(self.summary.trim()).replace('\n', "<br>"));
            out.push_str("</i></p>");
        }
        out.push_str(&crate::html::text_to_html(&self.body));
        out
    }

    /// Gösterim süresi (saniye, en az 3).
    pub fn display_seconds(&self) -> u32 {
        if self.seconds == 0 {
            ANNOUNCEMENT_SECONDS
        } else {
            self.seconds.clamp(3, 600)
        }
    }

    pub fn is_active(&self, now: NaiveDateTime) -> bool {
        now >= self.start && now.date() <= self.end
    }
    pub fn is_expired(&self, now: NaiveDateTime) -> bool {
        now.date() > self.end
    }
    pub fn targets(&self, group: &str) -> bool {
        targets(&self.groups, group)
    }
}

pub fn targets(groups: &[String], group: &str) -> bool {
    groups.is_empty() || groups.iter().any(|g| g.eq_ignore_ascii_case(group))
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum PopupSize {
    #[default]
    Small,
    Medium,
    Full,
}

impl PopupSize {
    pub const ALL: [PopupSize; 3] = [PopupSize::Small, PopupSize::Medium, PopupSize::Full];
    pub fn label(&self) -> &'static str {
        match self {
            PopupSize::Small => "Küçük (800x600)",
            PopupSize::Medium => "Orta (1024x768)",
            PopupSize::Full => "Tam ekran",
        }
    }
    pub fn dims(&self) -> Option<[f32; 2]> {
        match self {
            PopupSize::Small => Some([800.0, 600.0]),
            PopupSize::Medium => Some([1024.0, 768.0]),
            PopupSize::Full => None,
        }
    }
}

/// Kilit açıkken öğrenci ekranında açılan bildirim penceresi.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Notification {
    pub id: u64,
    pub title: String,
    pub body: String,
    pub end: NaiveDate,
    pub size: PopupSize,
    /// Öğretmen "okudum/onaylıyorum" düğmesine basmalı ve onay sunucuya bildirilir.
    pub require_approval: bool,
    pub groups: Vec<String>,
}

impl Notification {
    pub fn is_active(&self, today: NaiveDate) -> bool {
        today <= self.end
    }
    pub fn targets(&self, group: &str) -> bool {
        targets(&self.groups, group)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum IdleAction {
    #[default]
    KeepRunning,
    Shutdown,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ShutdownTime {
    pub enabled: bool,
    pub hour: u32,
    pub minute: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Kilitli durumda bu kadar dakika anahtar kullanılmazsa `idle_action` uygulanır.
    pub idle_minutes: u32,
    pub idle_action: IdleAction,
    /// Günlük otomatik kapanma saatleri.
    pub shutdown_times: Vec<ShutdownTime>,
    /// Günün son dersi bitince bilgisayar kapansın (istemci kendi ders programıyla, yönetim
    /// bağlantısı olmadan da uygular).
    pub shutdown_after_last_lesson: bool,
    /// Son ders bitiminden kaç dakika sonra kapansın (0–120).
    pub last_lesson_shutdown_delay: u32,
    /// Bilgisayar açıldığında (istemci başladığında) kilitli başlasın.
    pub lock_on_start: bool,
    /// Her ders bitiminde (teneffüste) kilitlensin.
    pub lock_at_lesson_end: bool,
    /// USB anahtarla açıldıysa, USB çıkarılınca tekrar kilitlensin.
    pub lock_on_usb_removal: bool,
    /// Kilitliyken Görev Yöneticisi engellensin (Windows).
    pub disable_task_manager: bool,
    /// Öğrenciler kendi aralarında dosya gönderebilsin.
    pub allow_peer_transfer: bool,
    /// Kilit ekranı ayarları.
    pub lock_message: String,
    pub lock_bg: [u8; 3],
    pub show_clock: bool,
    pub show_announcements: bool,
    pub show_lesson_status: bool,
    /// Ders bitiminde öğrenci bilgisayarlarında zil çalsın.
    pub bell_at_lesson_end: bool,
    /// Ders başlangıcında da zil çalsın.
    pub bell_at_lesson_start: bool,
    /// Kilit açıkken ekranın köşesinde dersin bitimine kalan süre gösterilsin.
    pub show_lesson_timer: bool,
    /// Çalışması engellenen programlar (ör. "steam.exe").
    pub blocked_processes: Vec<String>,
    /// Kilit ekranında tam ekran resim / video gösterisi (medya listesi boş değilse).
    pub show_media: bool,
}

/// 1.5 ve öncesinin varsayılan kilit mesajı (artık olmayan öğretmen şifresinden söz eder).
const OLD_LOCK_MESSAGE: &str =
    "Bu bilgisayar kilitlidir. Kullanmak için öğretmen şifresini girin veya USB anahtarı takın.";

impl Settings {
    /// "Son ders bitince kapan" açıksa kapanmanın başlayacağı an (gün içindeki dakika).
    /// Ders programı boşsa `None`.
    pub fn last_lesson_shutdown_minute(&self, lessons: &[Lesson]) -> Option<u32> {
        if !self.shutdown_after_last_lesson {
            return None;
        }
        let last = lessons.iter().map(|l| l.end_min).max()?;
        Some((last + self.last_lesson_shutdown_delay.min(120)) % (24 * 60))
    }

    /// Eski sürümlerden kalan kayıtlı ayarları günceller. Değişiklik olduysa `true` döner.
    pub fn migrate(&mut self) -> bool {
        if self.lock_message.trim() == OLD_LOCK_MESSAGE {
            self.lock_message = Settings::default().lock_message;
            return true;
        }
        false
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            idle_minutes: 20,
            idle_action: IdleAction::KeepRunning,
            shutdown_times: vec![
                ShutdownTime { enabled: true, hour: 17, minute: 30 },
                ShutdownTime { enabled: false, hour: 17, minute: 30 },
                ShutdownTime { enabled: false, hour: 17, minute: 30 },
            ],
            shutdown_after_last_lesson: false,
            last_lesson_shutdown_delay: 0,
            lock_on_start: true,
            lock_at_lesson_end: false,
            lock_on_usb_removal: true,
            disable_task_manager: true,
            allow_peer_transfer: true,
            lock_message: "Bu bilgisayar kilitlidir. Kullanmak için öğretmenin telefonundaki 5 haneli kodu girin.".into(),
            lock_bg: [18, 52, 96],
            show_clock: true,
            show_announcements: true,
            show_lesson_status: true,
            bell_at_lesson_end: true,
            bell_at_lesson_start: false,
            show_lesson_timer: true,
            blocked_processes: Vec::new(),
            show_media: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum KeyKind {
    /// Argon2 PHC biçiminde şifre özeti.
    Password { hash: String },
    /// USB bellekteki anahtar dosyasının içeriğinin SHA-256 özeti.
    Usb { token_hash: String, disk: String },
    /// Mobil uygulamanın 5 haneli kod ürettiği gizli anahtar.
    /// Yalnızca yönetim bilgisayarında saklanır, istemcilere gönderilmez.
    Mobile { secret: String },
}

/// Bir öğretmen anahtarı. Düz şifre hiçbir yerde saklanmaz.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct KeyEntry {
    pub id: u64,
    pub teacher: String,
    pub kind: KeyKind,
    pub created: NaiveDateTime,
    /// Yönetici anahtarı (mobil): telefondan duyuru, medya ve ayar yönetimi de yapılabilir.
    /// Öğretmen anahtarı yalnızca kilit açar / kilitler.
    #[serde(default)]
    pub admin: bool,
}

impl KeyEntry {
    pub fn kind_label(&self) -> String {
        match &self.kind {
            KeyKind::Password { .. } => "Şifre".into(),
            KeyKind::Usb { disk, .. } => format!("USB ({disk})"),
            KeyKind::Mobile { .. } if self.admin => "Mobil kod (yönetici)".into(),
            KeyKind::Mobile { .. } => "Mobil kod (öğretmen)".into(),
        }
    }
}

/// Sunucunun bir istemciye gönderdiği yapılandırma paketi.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ClientBundle {
    pub school: SchoolInfo,
    pub lessons: Vec<Lesson>,
    pub announcements: Vec<Announcement>,
    pub notifications: Vec<Notification>,
    pub settings: Settings,
    pub keys: Vec<KeyEntry>,
    pub lab_secret: String,
    pub group: String,
    /// Sunucuda mobil anahtar var: kilit ekranında 5 haneli kod alanı gösterilir.
    /// (Mobil anahtarların kendisi istemcilere gönderilmez; kodu sunucu doğrular.)
    pub mobile_unlock: bool,
    /// Bu bilgisayarda eşitlenecek Google Drive klasörleri (dosyalar yönetimden çekilir).
    pub drive: Vec<DriveFolderSync>,
    /// Kilit ekranında sırayla gösterilecek resim ve videolar (dosyalar yönetimden çekilir).
    pub media: Vec<MediaItem>,
    /// Paneli gönderen yönetim programının sürümü (eski paneller boş bırakır).
    pub panel_version: String,
    /// Mobil anahtarların sürümü (özet). İstemcideki servisin anahtarları farklıysa servis,
    /// panelden şifreli yeni anahtarları ister (çevrimdışı mobil kod için). Mobil anahtar yoksa boş.
    pub mobile_rev: String,
    /// Bu bilgisayarın grubunun Drive hesabının sürümü (özet). Servisteki farklıysa servis panelden
    /// şifreli yetkiyi ister ve klasörü kendisi eşitler. Grubun hesabı yoksa `Some("")`; eski paneller
    /// göndermez (`None`), o zaman servise teklif yapılmaz.
    pub drive_rev: Option<String>,
    /// Mobil bulut köprüsü açıksa okul kimliği ve ortak anahtar (eski paneller göndermez).
    pub bulut: Option<BundleCloud>,
}

/// Öğrenci bilgisayarının mobil bulut bilgisi (bkz. [`crate::bulut`]).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BundleCloud {
    /// Okul kimliği
    pub sid: String,
    /// Okulun ortak anahtarı (base64): durum ve medya parçaları
    pub kt: String,
    /// Panelin uyguladığı son işlem kimliği; bilgisayar yalnızca sonrakileri kendisi uygular
    pub son: String,
}

/// İstemcilerin medya dosyalarını çekerken kullandığı klasör adı (`transfer::fetch_file`).
pub const MEDIA_FETCH_FOLDER: &str = "__medya__";

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum MediaKind {
    #[default]
    Image,
    Video,
}

impl MediaKind {
    /// Dosya uzantısından tür; desteklenmeyen uzantıda `None`.
    pub fn of(name: &str) -> Option<MediaKind> {
        let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
        match ext.as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" => Some(MediaKind::Image),
            "mp4" | "m4v" | "webm" | "mkv" | "avi" | "mov" | "mpg" | "mpeg" | "wmv" | "ogv" | "flv" => Some(MediaKind::Video),
            _ => None,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            MediaKind::Image => "Resim",
            MediaKind::Video => "Video",
        }
    }
}

/// Kilit ekranında gösterilen bir resim veya video.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MediaItem {
    pub id: u64,
    /// Diskteki benzersiz dosya adı (ör. "12-tanitim.mp4"); istemci bu adla çeker.
    pub file: String,
    /// Kullanıcının gördüğü ad (eklenen dosyanın özgün adı).
    pub title: String,
    pub kind: MediaKind,
    pub size: u64,
    /// Resmin ekranda kalma süresi (saniye). Videolar sonuna kadar oynatılır.
    pub seconds: u32,
    /// Boş ise tüm sınıflar/gruplar.
    pub groups: Vec<String>,
    pub enabled: bool,
}

impl MediaItem {
    pub fn targets(&self, group: &str) -> bool {
        targets(&self.groups, group)
    }
}

/// Panelin Drive'da tüm bilgisayarlar için açtığı klasörün adı (sınıf klasörleri sınıf adını taşır).
pub const DRIVE_ALL_FOLDER: &str = "Tüm Sınıflar";

/// İstemcide eşitlenen bir Drive klasörünün içeriği.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DriveFolderSync {
    /// Drive klasör kimliği
    pub id: String,
    /// Klasör adı (istemcide ~/LabKilit/Drive/<ad>)
    pub name: String,
    pub files: Vec<DriveFileInfo>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DriveFileInfo {
    /// Klasör içinde benzersiz, temizlenmiş dosya adı
    pub name: String,
    pub size: u64,
    /// Değişiklik etiketi (Drive md5 özeti veya değiştirilme zamanı)
    pub version: String,
}

/// Dosya gönderilebilecek bir bilgisayar.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PeerInfo {
    pub id: String,
    pub name: String,
    /// "ip:port". Öğretmen bilgisayarı için "SERVER:port" gönderilir;
    /// istemci bunu bağlı olduğu sunucu adresiyle değiştirir.
    pub addr: String,
    pub group: String,
    pub is_teacher: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum PowerAction {
    Shutdown,
    Restart,
    Logoff,
}

impl PowerAction {
    pub fn label(&self) -> &'static str {
        match self {
            PowerAction::Shutdown => "Kapat",
            PowerAction::Restart => "Yeniden Başlat",
            PowerAction::Logoff => "Oturumu Kapat",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_kind_from_extension() {
        assert_eq!(MediaKind::of("afis.PNG"), Some(MediaKind::Image));
        assert_eq!(MediaKind::of("foto.jpeg"), Some(MediaKind::Image));
        assert_eq!(MediaKind::of("anim.gif"), Some(MediaKind::Image));
        assert_eq!(MediaKind::of("tanitim.mp4"), Some(MediaKind::Video));
        assert_eq!(MediaKind::of("klip.WebM"), Some(MediaKind::Video));
        assert_eq!(MediaKind::of("belge.pdf"), None);
        assert_eq!(MediaKind::of("uzantisiz"), None);
    }

    #[test]
    fn media_targets_and_old_bundles() {
        let m = MediaItem { groups: vec!["10-A".into()], enabled: true, ..Default::default() };
        assert!(m.targets("10-a"));
        assert!(!m.targets("11-B"));
        // Eski sürüm yönetimden gelen paket (medya alanı yok) sorunsuz okunur.
        let b: ClientBundle = serde_json::from_str(r#"{"group":"10-A"}"#).unwrap();
        assert!(b.media.is_empty());
        assert!(b.settings.show_media);
    }
}

#[cfg(test)]
mod settings_migrate_tests {
    use super::*;

    #[test]
    fn last_lesson_shutdown() {
        let lessons = [Lesson::new(8 * 60 + 30, 9 * 60 + 10), Lesson::new(15 * 60 + 20, 16 * 60), Lesson::new(9 * 60 + 20, 10 * 60)];
        let mut s = Settings::default();
        assert_eq!(s.last_lesson_shutdown_minute(&lessons), None);
        s.shutdown_after_last_lesson = true;
        assert_eq!(s.last_lesson_shutdown_minute(&lessons), Some(16 * 60));
        s.last_lesson_shutdown_delay = 15;
        assert_eq!(s.last_lesson_shutdown_minute(&lessons), Some(16 * 60 + 15));
        assert_eq!(s.last_lesson_shutdown_minute(&[]), None);
        // Gece yarısını geçerse ertesi günün dakikası
        s.last_lesson_shutdown_delay = 500;
        assert_eq!(s.last_lesson_shutdown_minute(&[Lesson::new(23 * 60, 23 * 60 + 30)]), Some(90));
        // Eski ayar dosyasında alan yoksa kapalıdır.
        let old: Settings = serde_json::from_str(r#"{"idle_minutes":10}"#).unwrap();
        assert!(!old.shutdown_after_last_lesson);
    }

    #[test]
    fn replaces_old_default_lock_message() {
        let mut s = Settings { lock_message: OLD_LOCK_MESSAGE.into(), ..Settings::default() };
        assert!(s.migrate());
        assert_eq!(s.lock_message, Settings::default().lock_message);
    }

    #[test]
    fn keeps_custom_lock_message() {
        let mut s = Settings { lock_message: "Okulumuzun kendi mesajı".into(), ..Settings::default() };
        assert!(!s.migrate());
        assert_eq!(s.lock_message, "Okulumuzun kendi mesajı");
    }
}
