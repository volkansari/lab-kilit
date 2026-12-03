use serde::{Deserialize, Serialize};

use crate::models::{ClientBundle, PeerInfo, PowerAction};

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
}
