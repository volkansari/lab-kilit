use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::Local;
use lab_common::crypto::random_token;
use lab_common::models::*;
use lab_common::protocol::{ClientInfo, MobileSecret, ToClient, PROTOCOL_V2};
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
    /// Yöneticinin verdiği ad (istemci kimliği -> ad); yoksa bilgisayarın kendi adı görünür
    pub client_names: HashMap<String, String>,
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
    /// Bilgisayar kartlarında ekran önizlemesi gösterilmesin
    pub hide_thumbs: bool,
    /// İstemci kimliği -> Lab Kilit servisinin sabitlenmiş kimlik anahtarı (base64). Mobil kod
    /// anahtarları yalnızca bu anahtara şifrelenir; anahtar değişirse yönetici onayı gerekir.
    pub service_keys: HashMap<String, String>,
    /// Yönetim paneli girişi: yönetici şifresinin Argon2id özeti (boş: henüz belirlenmedi)
    pub admin_password: String,
    /// Panel açılırken şifre sorulmasın (bu bilgisayarda otomatik giriş)
    pub auto_login: bool,
    /// Mobil bulut köprüsü (Firebase): telefondan kilit açma ve yönetim
    pub bulut: crate::bulut::BulutConfig,
}

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct KnownClient {
    pub hostname: String,
    pub ip: String,
    pub os: String,
    pub group: String,
    /// Ağ kartları (MAC adresleri): bilgisayar kapalıyken Wake on LAN / WLAN ile uyandırmak için
    #[serde(default)]
    pub nics: Vec<lab_common::wol::NetIface>,
}

/// Uyandırma sonucu.
#[derive(Default)]
pub struct WakeReport {
    /// Sihirli paket gönderilen bilgisayar sayısı
    pub computers: usize,
    /// Paketi kendi ağına yayan çevrimiçi bilgisayar sayısı
    pub relays: usize,
    /// MAC adresi bilinmeyen bilgisayarlar
    pub missing: Vec<String>,
}

impl WakeReport {
    pub fn text(&self) -> String {
        let mut t = format!("⏰ {} bilgisayara uyandırma paketi gönderildi", self.computers);
        if self.relays > 0 {
            t.push_str(&format!(" ({} bilgisayar aracılık etti)", self.relays));
        }
        if !self.missing.is_empty() {
            t.push_str(&format!(
                ". MAC adresi bilinmiyor (1.9+ istemciyle en az bir kez bağlanmalı): {}",
                self.missing.join(", ")
            ));
        }
        t
    }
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
    pub ext: ClientExt,
}

/// 1.6+ istemcilerin bildirdiği ek bilgiler ve panelin istemciyle ilgili durumu.
#[derive(Clone, Default)]
pub struct ClientExt {
    pub info: ClientInfo,
    /// Gönderilen son ekran görüntüsü isteği (aralık, genişlik, kalite)
    pub screen_sent: Option<(u32, u32, u8)>,
    /// Uzaktan güncellemenin durumu
    pub update: Option<UpdateState>,
    /// İstemcinin bağlanırken bildirdiği ad (panelden verilen ad kaldırılınca eski istemcilerde kullanılır)
    pub reported_name: String,
}

#[derive(Clone, Debug)]
pub struct UpdateState {
    pub done: bool,
    pub ok: bool,
    pub message: String,
}

impl ClientConn {
    /// İstemci yeni mesajları (ekran önizlemesi, uzaktan kontrol, güncelleme) anlıyor mu?
    pub fn v2(&self) -> bool {
        lab_common::release::at_least(&self.version, PROTOCOL_V2)
    }
}

/// Önizleme kartları için ekran görüntüsü aralığı ve boyutu
pub const THUMB_INTERVAL_MS: u32 = 3000;
pub const THUMB_WIDTH: u32 = 400;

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

/// Bir istemciden gelen son ekran görüntüsü (ağ iş parçacığında çözülmüş).
#[derive(Clone, Default)]
pub struct ScreenImage {
    pub image: Option<Arc<eframe::egui::ColorImage>>,
    /// Ekranın gerçek boyutu
    pub width: u32,
    pub height: u32,
    /// Her yeni görüntüde artar (doku yalnızca değişince yüklenir)
    pub seq: u64,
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
    pub screens: HashMap<String, ScreenImage>,
    pub screen_seq: u64,
    /// Servis kimliği değişen istemciler: kimlik -> yeni anahtar (onay bekliyor)
    pub key_conflicts: BTreeMap<String, String>,
    /// IP adresine göre son hatalı mobil kod denemeleri (kaba kuvvet sınırı).
    pub mobile_fails: HashMap<String, Vec<std::time::Instant>>,
    pub drive_status: crate::drive::DriveStatus,
    /// Panelin kalıcı imza kimliği (`panel.key`): öğrenci bilgisayarlarındaki servis yalnızca bu
    /// kimliğin imzaladığı anahtar paketlerini kabul eder.
    pub panel_id: Arc<lab_common::sign::Identity>,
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
        data.settings.migrate();
        // Okul kimliği QR kodlarına yazılır; köprü kapalıyken de bulunur.
        data.bulut.ensure_ids();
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
                        ext: ClientExt::default(),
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
            screens: HashMap::new(),
            screen_seq: 0,
            key_conflicts: BTreeMap::new(),
            mobile_fails: HashMap::new(),
            drive_status: Default::default(),
            panel_id: Arc::new(load_panel_identity()),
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
            panel_version: lab_common::VERSION.to_string(),
            mobile_rev: self.mobile_rev(),
            drive_rev: Some(self.data.drive.direct_rev(group)),
            bulut: self.data.bulut.for_bundle(),
        }
    }

    /// Mobil kod anahtarları (çevrimdışı doğrulama için istemcilerdeki servise şifreli gönderilir).
    pub fn mobile_secrets(&self) -> Vec<MobileSecret> {
        let mut v: Vec<MobileSecret> = self
            .data
            .keys
            .iter()
            .filter_map(|k| match &k.kind {
                KeyKind::Mobile { secret } => {
                    Some(MobileSecret { id: k.id, teacher: k.teacher.clone(), secret: secret.clone(), admin: k.admin })
                }
                _ => None,
            })
            .collect();
        v.sort_by_key(|m| m.id);
        v
    }

    /// USB anahtarlarının özetleri (sıralı); servise imzalı paketle gider.
    pub fn usb_hashes(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .data
            .keys
            .iter()
            .filter_map(|k| match &k.kind {
                KeyKind::Usb { token_hash, .. } => Some(token_hash.clone()),
                _ => None,
            })
            .collect();
        v.sort();
        v.dedup();
        v
    }

    /// Servise giden anahtarların (mobil + USB) sürümü (özet); anahtar yoksa boş.
    pub fn mobile_rev(&self) -> String {
        let keys = self.mobile_secrets();
        let usb = self.usb_hashes();
        if keys.is_empty() && usb.is_empty() {
            return String::new();
        }
        let json = serde_json::to_vec(&(&keys, &usb)).unwrap_or_default();
        lab_common::crypto::sha256_hex(&json)[..16].to_string()
    }

    /// İstemcilerden istenen ekran görüntüsü akışını ayarlar: uzak masaüstü penceresindeki
    /// bilgisayar hızlı ve büyük, diğerleri (önizleme açıksa) birkaç saniyede bir küçük görüntü gönderir.
    pub fn sync_screens(&mut self, full: Option<(&str, u8)>, thumbs: bool) {
        for c in self.clients.values_mut() {
            if !c.online || !c.v2() {
                continue;
            }
            let want = match full {
                Some((id, fps)) if id == c.id => (1000 / fps.clamp(1, 15) as u32, 1920, 70),
                _ if thumbs => (THUMB_INTERVAL_MS, THUMB_WIDTH, 55),
                _ => (0, 0, 0),
            };
            if c.ext.screen_sent != Some(want) {
                if let Some(tx) = &c.tx {
                    if tx.send(ToClient::Screen { interval_ms: want.0, max_width: want.1, quality: want.2 }).is_ok() {
                        c.ext.screen_sent = Some(want);
                    }
                }
            }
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

    /// Lab Kilit'i seçilen bilgisayarlardan kaldırır. Her bilgisayara, kendi servis kimliğine ve zamana
    /// bağlı, panel anahtarıyla imzalı bir komut gider; servis yalnızca sabitlediği panelin imzasını
    /// kabul eder. Dönen: (gönderilen sayısı, gönderilemeyenler ve nedeni)
    pub fn uninstall(&mut self, ids: &[String]) -> (usize, Vec<String>) {
        let now = lab_common::totp::unix_now();
        let mut sent = 0;
        let mut skipped = Vec::new();
        for id in ids {
            let Some(c) = self.clients.get(id) else { continue };
            let why = if !c.online || c.tx.is_none() {
                Some("çevrimdışı")
            } else if !lab_common::release::at_least(&c.version, lab_common::protocol::PROTOCOL_V3) {
                Some("istemci eski sürüm; önce güncelleyin")
            } else if c.ext.info.service_pub.len() != 32 {
                Some("Lab Kilit servisi çalışmıyor")
            } else if self
                .data
                .service_keys
                .get(id)
                .is_some_and(|k| *k != lab_common::b64::encode(&c.ext.info.service_pub))
            {
                Some("servis kimliği değişmiş (Anahtarlar penceresinden onaylayın)")
            } else {
                None
            };
            if let Some(why) = why {
                skipped.push(format!("{}: {why}", c.hostname));
                continue;
            }
            let sig = self.panel_id.sign(&lab_common::sign::uninstall_message(&c.ext.info.service_pub, now));
            if c.tx.as_ref().is_some_and(|tx| tx.send(ToClient::Uninstall { unix: now, sig }).is_ok()) {
                sent += 1;
                let host = c.hostname.clone();
                self.log(format!("🗑 {host}: Lab Kilit kaldırma komutu gönderildi"));
            }
        }
        (sent, skipped)
    }

    /// Seçilen bilgisayarları Wake on LAN / WLAN ile uyandırır: sihirli paket panelden genel yayına ve
    /// bilgisayarların ağlarının yayın adreslerine gider. Panel başka bir ağdaysa (yönlendiriciler yayını
    /// geçirmez) aynı ağdaki çevrimiçi 1.9+ bilgisayarlardan en fazla ikisi paketi kendi ağına yayar.
    pub fn wake(&mut self, ids: &[String]) -> WakeReport {
        use lab_common::wol;
        use std::net::Ipv4Addr;
        let mut rep = WakeReport::default();
        let mut macs: Vec<[u8; 6]> = Vec::new();
        // (yayın adresi, önek)
        let mut nets: Vec<(Ipv4Addr, u8)> = Vec::new();
        for id in ids {
            let Some(k) = self.data.known.get(id) else { continue };
            let mut any = false;
            for n in &k.nics {
                if let Some(m) = wol::parse_mac(&n.mac) {
                    any = true;
                    if !macs.contains(&m) {
                        macs.push(m);
                    }
                }
                if let Some(b) = n.broadcast() {
                    if !nets.iter().any(|x| x.0 == b) {
                        nets.push((b, n.prefix));
                    }
                }
            }
            if any {
                rep.computers += 1;
            } else {
                rep.missing.push(k.hostname.clone());
            }
        }
        if macs.is_empty() {
            return rep;
        }
        let mut relays: Vec<String> = Vec::new();
        for (b, prefix) in &nets {
            let near = self
                .clients
                .values()
                .filter(|c| c.online && lab_common::release::at_least(&c.version, lab_common::protocol::PROTOCOL_V4))
                .filter(|c| c.ip.parse::<Ipv4Addr>().is_ok_and(|ip| wol::same_subnet(ip, *b, *prefix)))
                .filter(|c| !relays.contains(&c.id))
                .take(2)
                .map(|c| c.id.clone())
                .collect::<Vec<_>>();
            relays.extend(near);
        }
        let mac_text: Vec<String> = macs.iter().map(wol::format_mac).collect();
        rep.relays = self.send_to(&relays, ToClient::Wake { macs: mac_text });
        let bcasts: Vec<Ipv4Addr> = nets.iter().map(|x| x.0).collect();
        std::thread::spawn(move || {
            wol::send(&macs, &bcasts);
        });
        self.log(rep.text());
        rep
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

    /// Bilgisayara Lab Kilit'te görünecek bir ad verir (boş: bilgisayarın kendi adı).
    /// 1.11+ istemciler adı kilit ekranında, tahta QR kodunda ve mobilde de kullanır.
    pub fn set_name(&mut self, id: &str, name: &str) {
        let name = lab_common::protocol::clean_name(name);
        if name.is_empty() {
            self.data.client_names.remove(id);
        } else {
            self.data.client_names.insert(id.to_string(), name.clone());
        }
        let mut shown = name.clone();
        if let Some(c) = self.clients.get_mut(id) {
            if shown.is_empty() {
                // Yeni istemci kendi adını `ToServer::Name` ile bildirir; o gelene kadar bağlanırken bildirdiği ad.
                shown = c.ext.reported_name.clone();
            }
            if !shown.is_empty() {
                c.hostname = shown.clone();
            }
            if let Some(tx) = &c.tx {
                if lab_common::release::at_least(&c.version, lab_common::protocol::PROTOCOL_V5) {
                    let _ = tx.send(ToClient::SetName(name.clone()));
                }
            }
        }
        if let Some(k) = self.data.known.get_mut(id) {
            if !shown.is_empty() {
                k.hostname = shown;
            }
        }
        self.save();
        self.push_peers();
        self.repaint();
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

/// Panelin imza kimliğini yükler; yoksa üretip `panel.key` dosyasına kaydeder.
/// Bu dosya kaybolursa (ör. panel başka bilgisayara taşındı) öğrenci bilgisayarları yeni panelin
/// paketlerini reddeder: yeni kurulum paketiyle ya da `lab-istemci panel-sifirla` ile sıfırlanır.
fn load_panel_identity() -> lab_common::sign::Identity {
    use lab_common::sign::Identity;
    let path = data_dir().join("panel.key");
    if let Ok(bytes) = std::fs::read(&path) {
        if let Ok(id) = Identity::from_pkcs8(&bytes) {
            return id;
        }
        // Bozuk dosya sessizce ezilmesin.
        let _ = std::fs::rename(&path, path.with_extension("key.bozuk"));
    }
    let bytes = Identity::generate_pkcs8().expect("Ed25519 anahtarı üretilemedi");
    if let Err(e) = std::fs::create_dir_all(data_dir()).and_then(|_| std::fs::write(&path, &bytes)) {
        eprintln!("Panel anahtarı kaydedilemedi ({}): {e}", path.display());
    }
    Identity::from_pkcs8(&bytes).expect("Ed25519 anahtarı okunamadı")
}
