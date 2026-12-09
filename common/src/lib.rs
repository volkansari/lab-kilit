//! Lab Kilit - yönetim paneli ve istemciler arasında paylaşılan kod:
//! veri modelleri, ağ protokolü, çerçeveleme, şifreleme yardımcıları,
//! dosya transferi ve sunucu keşfi.

pub mod b64;
pub mod bell;
pub mod bulut;
pub mod crypto;
pub mod discovery;
pub mod gdrive;
pub mod html;
#[cfg(feature = "ui")]
pub mod html_view;
pub mod ikon;
pub mod kurulum;
pub mod models;
pub mod net;
pub mod protocol;
pub mod release;
pub mod sign;
pub mod tahta;
pub mod totp;
pub mod transfer;
pub mod util;
pub mod wol;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Yönetim panelinin istemci bağlantılarını dinlediği TCP portu.
pub const SERVER_PORT: u16 = 7878;
/// Sunucu keşfi için UDP yayın portu.
pub const DISCOVERY_PORT: u16 = 7879;
/// İstemcilerin dosya kabul ettiği TCP portu.
pub const CLIENT_FILE_PORT: u16 = 7880;
/// Yönetim (öğretmen) bilgisayarının dosya kabul ettiği TCP portu.
pub const SERVER_FILE_PORT: u16 = 7877;
/// İstemci ajanının yalnızca 127.0.0.1 üzerinde açtığı yerel kontrol portu.
pub const LOCAL_CTRL_PORT: u16 = 7881;
/// Öğrenci bilgisayarındaki yönetici yetkili Lab Kilit servisinin yalnızca 127.0.0.1 üzerindeki portu
/// (uzaktan güncelleme, çevrimdışı mobil kod).
pub const SERVICE_PORT: u16 = 7882;

/// USB anahtar dosyasının adı (USB belleğin kök dizininde durur).
pub const USB_KEY_FILE: &str = "lab-kilit.key";
