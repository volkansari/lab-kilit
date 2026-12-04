use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::Local;
use lab_common::crypto::random_token;
use lab_common::models::*;
use lab_common::protocol::ToClient;
use lab_common::util::{data_dir, load_json, save_json};
use lab_common::SERVER_FILE_PORT;
use serde::{Deserialize, Serialize};

/// Diskte saklanan yönetim verisi.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ServerData {
    pub school: SchoolInfo,
    pub lessons: Vec<Lesson>,
    pub announcements: Vec<Announcement>,
    pub notifications: Vec<Notification>,
    pub settings: Settings,
    pub keys: Vec<KeyEntry>,
    pub lab_secret: String,
    pub groups: Vec<String>,
    /// Yöneticinin atadığı grup (istemci kimliği -> grup)
    pub client_groups: HashMap<String, String>,
    pub known: BTreeMap<String, KnownClient>,
    /// Bildirim kimliği -> onaylayan bilgisayarlar
    pub acks: HashMap<u64, Vec<String>>,
    pub next_id: u64,
    pub lessons_initialized: bool,
    /// Google Drive ortak paylaşım ayarları
    pub drive: crate::drive::DriveConfig,
    /// Kilit ekranı medyası (sırası gösterim sırasıdır)
    pub media: Vec<MediaItem>,
    /// Panel açılışında GitHub'da yeni sürüm denetlenmesin
    pub skip_update_check: bool,
}

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct KnownClient {
    pub hostname: String,
    pub ip: String,
    pub os: String,
    pub group: String,
}

/// Çalışma anındaki istemci bilgisi.
pub struct ClientConn {
    pub id: String,
    pub hostname: String,
    pub ip: String,
    pub os: String,
    pub version: String,
    pub group: String,
    pub file_port: u16,
    pub locked: bool,
    pub unlocked_by: Option<String>,
    pub online: bool,
    pub tx: Option<Sender<ToClient>>,
    pub conn_no: u64,
}

#[derive(Clone)]
pub enum TStatus {
    Running,
    Done,
    Failed(String),
}

#[derive(Clone)]
pub struct TransferJob {
    pub target: String,
    pub file: String,
    pub sent: u64,
    pub total: u64,
    pub status: TStatus,
}

#[derive(Clone, Default)]
pub struct DesktopFrame {
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
    pub error: Option<String>,
}

pub struct Shared {
    pub data: ServerData,
    pub clients: BTreeMap<String, ClientConn>,
    pub log: VecDeque<String>,
    pub transfers: Vec<TransferJob>,
    pub received: Vec<(String, PathBuf)>,
    pub ctx: Option<eframe::egui::Context>,
    pub listen_error: Option<String>,
    pub echo_log: bool,
    pub desktop_frames: HashMap<String, DesktopFrame>,
    /// IP adresine göre son hatalı mobil kod denemeleri (kaba kuvvet sınırı).
    pub mobile_fails: HashMap<String, Vec<std::time::Instant>>,
    pub drive_status: crate::drive::DriveStatus,
    path: PathBuf,
    conn_counter: u64,
}

pub type SharedRef = Arc<Mutex<Shared>>;

pub fn lock(s: &SharedRef) -> MutexGuard<'_, Shared> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    pub fn load() -> SharedRef {
        let path = data_dir().join("yonetim.json");
        let mut data: ServerData = load_json(&path).unwrap_or_default();
        if data.lab_secret.is_empty() {
            data.lab_secret = random_token(16);
        }
        if !data.lessons_initialized {
            data.lessons = default_lessons();
            data.lessons_initialized = true;
        }
        let clients = data
            .known
            .iter()
            .map(|(id, k)| {
                (
                    id.clone(),
                    ClientConn {
                        id: id.clone(),
                        hostname: k.hostname.clone(),
                        ip: k.ip.clone(),
                        os: k.os.clone(),
                        version: String::new(),
                        group: k.group.clone(),
                        file_port: lab_common::CLIENT_FILE_PORT,
                        locked: false,
                        unlocked_by: None,
                        online: false,
                        tx: None,
                        conn_no: 0,
                    },
                )
            })
            .collect();
        let s = Shared {
            data,
            clients,
            log: VecDeque::new(),
            transfers: Vec::new(),
            received: Vec::new(),
            ctx: None,
            listen_error: None,
            echo_log: false,
            desktop_frames: HashMap::new(),
            mobile_fails: HashMap::new(),
            drive_status: Default::default(),
            path,
            conn_counter: 0,
        };
        s.save();
        Arc::new(Mutex::new(s))
    }

    pub fn save(&self) {
        if let Err(e) = save_json(&self.path, &self.data) {
            eprintln!("Kaydedilemedi: {e}");
        }
    }

    pub fn data_path(&self) -> &PathBuf {
        &self.path
    }

    pub fn next_id(&mut self) -> u64 {
        self.data.next_id += 1;
        self.data.next_id
    }

    pub fn next_conn(&mut self) -> u64 {
        self.conn_counter += 1;
        self.conn_counter
    }

    pub fn log(&mut self, msg: impl Into<String>) {
        let line = format!("{}  {}", Local::now().format("%H:%M:%S"), msg.into());
        if self.echo_log {
            println!("[günlük] {line}");
        }
        self.log.push_back(line);
        while self.log.len() > 500 {
            self.log.pop_front();
        }
        self.repaint();
    }

    pub fn repaint(&self) {
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
    }

    pub fn bundle_for(&self, group: &str) -> ClientBundle {
        let now = Local::now().naive_local();
        let today = now.date();
        ClientBundle {
            school: self.data.school.clone(),
            lessons: self.data.lessons.clone(),
            announcements: self
                .data
                .announcements
                .iter()
                .filter(|a| a.targets(group) && !a.is_expired(now))
                .cloned()
                .collect(),
            notifications: self
                .data
                .notifications
                .iter()
                .filter(|n| n.targets(group) && n.is_active(today))
                .cloned()
                .collect(),
            settings: self.data.settings.clone(),
            // Mobil anahtarların gizli değeri öğrenci bilgisayarlarına gönderilmez.
            keys: self.data.keys.iter().filter(|k| !matches!(k.kind, KeyKind::Mobile { .. })).cloned().collect(),
            lab_secret: self.data.lab_secret.clone(),
            group: group.to_string(),
            mobile_unlock: self.data.keys.iter().any(|k| matches!(k.kind, KeyKind::Mobile { .. })),
            drive: crate::drive::bundle_folders(&self.data.drive, group),
            media: self.data.media.iter().filter(|m| m.enabled && m.targets(group)).cloned().collect(),
        }
    }

    /// Tüm çevrimiçi istemcilere güncel yapılandırmayı gönderir.
    pub fn push_bundles(&self) {
        for c in self.clients.values() {
            if let Some(tx) = &c.tx {
                let _ = tx.send(ToClient::Bundle(self.bundle_for(&c.group)));
            }
        }
    }

    pub fn peers(&self) -> Vec<PeerInfo> {
        let mut v = vec![PeerInfo {
            id: "__ogretmen__".into(),
            name: "Öğretmen Bilgisayarı".into(),
            addr: format!("SERVER:{SERVER_FILE_PORT}"),
            group: String::new(),
            is_teacher: true,
        }];
        v.extend(self.clients.values().filter(|c| c.online).map(|c| PeerInfo {
            id: c.id.clone(),
            name: c.hostname.clone(),
            addr: format!("{}:{}", c.ip, c.file_port),
            group: c.group.clone(),
            is_teacher: false,
        }));
        v
    }

    pub fn push_peers(&self) {
        let peers = self.peers();
        for c in self.clients.values() {
            if let Some(tx) = &c.tx {
                let _ = tx.send(ToClient::Peers(peers.clone()));
            }
        }
    }

    /// Verilen istemcilere mesaj gönderir; gönderilebilen sayısını döndürür.
    pub fn send_to<'a>(&self, ids: impl IntoIterator<Item = &'a String>, msg: ToClient) -> usize {
        let mut n = 0;
        for id in ids {
            if let Some(tx) = self.clients.get(id).and_then(|c| c.tx.as_ref()) {
                if tx.send(msg.clone()).is_ok() {
                    n += 1;
                }
            }
        }
        n
    }

    pub fn all_groups(&self) -> Vec<String> {
        let mut set: BTreeSet<String> = self.data.groups.iter().cloned().collect();
        for c in self.clients.values() {
            if !c.group.is_empty() {
                set.insert(c.group.clone());
            }
        }
        set.into_iter().collect()
    }

    pub fn set_group(&mut self, id: &str, group: &str) {
        let group = group.trim().to_string();
        self.data.client_groups.insert(id.to_string(), group.clone());
        if !group.is_empty() && !self.data.groups.contains(&group) {
            self.data.groups.push(group.clone());
            self.data.groups.sort();
        }
        if let Some(k) = self.data.known.get_mut(id) {
            k.group = group.clone();
        }
        let bundle = self.bundle_for(&group);
        if let Some(c) = self.clients.get_mut(id) {
            c.group = group.clone();
            if let Some(tx) = &c.tx {
                let _ = tx.send(ToClient::SetGroup(group));
                let _ = tx.send(ToClient::Bundle(bundle));
            }
        }
    }
}
