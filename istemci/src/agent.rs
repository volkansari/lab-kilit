//! İstemci ajanı: arka planda çalışır, sunucuya bağlanır, kilit ekranını yönetir,
//! dosya alır, zamanlanmış görevleri ve engellenen programları uygular.

use std::io::{BufRead, BufReader, Write};
use std::net::{IpAddr, Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDate, Timelike};
use lab_common::models::{ClientBundle, IdleAction, KeyKind, PeerInfo, Settings};
use lab_common::net::{connect, read_frame, write_frame};
use lab_common::protocol::{ToClient, ToServer};
use lab_common::transfer::{self, SecretFn};
use lab_common::util::{countdown, incoming_dir};
use lab_common::{discovery, CLIENT_FILE_PORT, LOCAL_CTRL_PORT, SERVER_PORT, VERSION};
use sysinfo::System;

use crate::config::ClientConfig;
use crate::ipc::{CtrlReq, CtrlResp, LockIn, LockMedia, LockOut, LockScreenData, PopupData};
use crate::platform;

pub struct Agent {
    cfg: ClientConfig,
    hostname: String,
    locked: bool,
    locked_since: Instant,
    unlocked_by: Option<String>,
    usb_unlocked_hash: Option<String>,
    to_server: Option<mpsc::Sender<ToServer>>,
    server_ip: Option<IpAddr>,
    peers: Vec<PeerInfo>,
    lock_child: Option<(Child, ChildStdin)>,
    last_spawn: Option<Instant>,
    /// Ders sayacı penceresi (kilit açıkken)
    timer_child: Option<(Child, ChildStdin)>,
    last_timer_spawn: Option<Instant>,
    last_minute: Option<(NaiveDate, u32)>,
    idle_action_done: bool,
    tm_disabled: bool,
    desktop_fps: u8,
    last_desktop_frame: Option<Instant>,
    /// Drive eşitlemesi çalışıyor / bitince yeniden çalışmalı
    drive_running: bool,
    drive_again: bool,
    media_running: bool,
    media_again: bool,
}

type AgentRef = Arc<Mutex<Agent>>;

fn lock(a: &AgentRef) -> MutexGuard<'_, Agent> {
    a.lock().unwrap_or_else(|e| e.into_inner())
}

impl Agent {
    fn settings(&self) -> Settings {
        self.cfg.settings()
    }

    fn send(&self, msg: ToServer) {
        if let Some(tx) = &self.to_server {
            let _ = tx.send(msg);
        }
    }

    fn log(&self, text: impl Into<String>) {
        let text = text.into();
        eprintln!("[lab-istemci] {text}");
        self.send(ToServer::Log(text));
    }

    fn set_locked(&mut self, me: &AgentRef, locked: bool, by: Option<String>) {
        if self.locked == locked {
            if locked {
                self.ensure_lock_ui(me);
            }
            return;
        }
        self.locked = locked;
        if locked {
            self.locked_since = Instant::now();
            self.unlocked_by = None;
            self.usb_unlocked_hash = None;
            self.idle_action_done = false;
            self.last_spawn = None;
            self.kill_timer();
            if self.settings().disable_task_manager {
                platform::set_task_manager(false);
                self.tm_disabled = true;
            }
            self.ensure_lock_ui(me);
        } else {
            self.unlocked_by = by;
            self.kill_lock_ui();
            if self.tm_disabled {
                platform::set_task_manager(true);
                self.tm_disabled = false;
            }
        }
        self.send(ToServer::Status { locked: self.locked, unlocked_by: self.unlocked_by.clone() });
    }

    /// Kilitlenirse açılabilir mi: yönetim paneline bağlı (panel / mobil kod) veya USB anahtar kayıtlı.
    fn can_unlock_later(&self) -> bool {
        self.to_server.is_some()
            || self.cfg.bundle.as_ref().is_some_and(|b| b.keys.iter().any(|k| matches!(k.kind, KeyKind::Usb { .. })))
    }

    fn lock_screen_data(&self) -> LockScreenData {
        let b = self.cfg.bundle.clone().unwrap_or_default();
        let media = if b.settings.show_media {
            let dir = lab_common::util::media_cache_dir();
            b.media
                .iter()
                .filter(|m| crate::media_sync::is_ready(&dir, m))
                .map(|m| LockMedia { path: crate::media_sync::local_path(&dir, m), kind: m.kind, seconds: m.seconds })
                .collect()
        } else {
            Vec::new()
        };
        LockScreenData {
            media,
            school: b.school,
            lessons: b.lessons,
            announcements: b.announcements,
            settings: b.settings,
            keys: b.keys,
            hostname: self.hostname.clone(),
            group: self.cfg.group.clone(),
            connected: self.to_server.is_some(),
            mobile_unlock: b.mobile_unlock,
        }
    }

    fn send_lock(&mut self, msg: &LockIn) {
        let mut dead = false;
        if let Some((_, stdin)) = &mut self.lock_child {
            let line = serde_json::to_string(msg).unwrap_or_default();
            dead = writeln!(stdin, "{line}").and_then(|_| stdin.flush()).is_err();
        }
        if dead {
            self.kill_lock_ui();
        }
    }

    fn push_lock_state(&mut self) {
        let data = self.lock_screen_data();
        self.send_lock(&LockIn::State(Box::new(data)));
    }

    /// Kilit ekranı çalışmıyorsa başlatır (kapatılırsa yeniden açar).
    fn ensure_lock_ui(&mut self, me: &AgentRef) {
        if let Some((child, _)) = &mut self.lock_child {
            if matches!(child.try_wait(), Ok(None)) {
                return;
            }
            self.lock_child = None;
        }
        if self.last_spawn.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        self.last_spawn = Some(Instant::now());
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("lab-istemci"));
        match Command::new(exe).arg("lock-ui").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn() {
            Ok(mut child) => {
                let stdin = child.stdin.take();
                let stdout = child.stdout.take();
                if let (Some(stdin), Some(stdout)) = (stdin, stdout) {
                    let me2 = me.clone();
                    thread::spawn(move || read_lock_ui(me2, stdout));
                    self.lock_child = Some((child, stdin));
                    self.push_lock_state();
                } else {
                    let _ = child.kill();
                }
            }
            Err(e) => eprintln!("Kilit ekranı başlatılamadı: {e}"),
        }
    }

    fn kill_lock_ui(&mut self) {
        if let Some((mut child, _)) = self.lock_child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn lessons(&self) -> Vec<lab_common::models::Lesson> {
        self.cfg.bundle.as_ref().map(|b| b.lessons.clone()).unwrap_or_default()
    }

    /// Ders sayacı penceresini gerektiğinde açar, gerekmiyorsa kapatır:
    /// kilit açık, ayar açık ve şu an ders ya da teneffüs ise gösterilir.
    fn update_timer(&mut self) {
        let lessons = self.lessons();
        let want = !self.locked
            && self.settings().show_lesson_timer
            && countdown(&lessons, lab_common::util::now_secs()).is_some();
        if !want {
            self.kill_timer();
            return;
        }
        if let Some((child, _)) = &mut self.timer_child {
            if matches!(child.try_wait(), Ok(None)) {
                return;
            }
            self.timer_child = None;
        }
        // Kapatılırsa (ör. Alt+F4) bir süre sonra yeniden açılır.
        if self.last_timer_spawn.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return;
        }
        self.last_timer_spawn = Some(Instant::now());
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("lab-istemci"));
        match Command::new(exe).arg("sayac").stdin(Stdio::piped()).stdout(Stdio::null()).spawn() {
            Ok(mut child) => match child.stdin.take() {
                Some(stdin) => {
                    self.timer_child = Some((child, stdin));
                    self.push_timer_lessons();
                }
                None => {
                    let _ = child.kill();
                }
            },
            Err(e) => eprintln!("Ders sayacı başlatılamadı: {e}"),
        }
    }

    fn push_timer_lessons(&mut self) {
        let line = serde_json::to_string(&self.lessons()).unwrap_or_default();
        let mut dead = false;
        if let Some((_, stdin)) = &mut self.timer_child {
            dead = writeln!(stdin, "{line}").and_then(|_| stdin.flush()).is_err();
        }
        if dead {
            self.kill_timer();
        }
    }

    fn kill_timer(&mut self) {
        if let Some((mut child, _)) = self.timer_child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        // Kilit açılınca sayaç beklemeden gelsin.
        self.last_timer_spawn = None;
    }

    fn apply_bundle(&mut self, b: ClientBundle) {
        if !b.group.is_empty() {
            self.cfg.group = b.group.clone();
        }
        self.cfg.bundle = Some(b);
        self.cfg.save();
        self.push_lock_state();
        self.push_timer_lessons();
    }

    fn resolved_peers(&self) -> Vec<PeerInfo> {
        let server = self.server_ip.map(|i| i.to_string()).unwrap_or_default();
        self.peers
            .iter()
            .filter(|p| p.id != self.cfg.id)
            .filter(|p| !p.is_teacher || !server.is_empty())
            .map(|p| {
                let mut p = p.clone();
                if p.addr.starts_with("SERVER:") {
                    p.addr = p.addr.replacen("SERVER", &server, 1);
                }
                p
            })
            .collect()
    }
}

fn read_lock_ui(me: AgentRef, stdout: ChildStdout) {
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        match serde_json::from_str::<LockOut>(&line) {
            Ok(LockOut::MobileCode { code }) => {
                let mut a = lock(&me);
                if a.to_server.is_some() {
                    a.send(ToServer::MobileCode { code });
                } else {
                    a.send_lock(&LockIn::CodeRejected {
                        message: "Sunucu bağlantısı yok. Mobil kod yalnızca sunucuya bağlıyken kullanılabilir.".into(),
                    });
                }
            }
            Err(_) => {}
        }
    }
}

/// Bildirim/mesaj penceresini ayrı süreçte açar.
fn spawn_popup(me: &AgentRef, data: PopupData, ack_id: Option<u64>) {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("lab-istemci"));
    let Ok(mut child) = Command::new(exe).arg("popup").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn() else {
        return;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(serde_json::to_string(&data).unwrap_or_default().as_bytes());
    }
    let stdout = child.stdout.take();
    let me = me.clone();
    thread::spawn(move || {
        if let Some(out) = stdout {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if line.trim() == "ACK" {
                    if let Some(id) = ack_id {
                        lock(&me).send(ToServer::NotificationAck { id });
                    }
                }
            }
        }
        let _ = child.wait();
    });
}

pub fn run(server: Option<String>, group: Option<String>) {
    // Yerel kontrol portu aynı zamanda tek örnek kilidi görevi görür.
    let ctrl = match TcpListener::bind(("127.0.0.1", LOCAL_CTRL_PORT)) {
        Ok(l) => l,
        Err(_) => {
            eprintln!("Lab Kilit istemcisi zaten çalışıyor.");
            return;
        }
    };

    let mut cfg = ClientConfig::load();
    if let Some(s) = server {
        cfg.server = s;
    }
    if let Some(g) = group {
        cfg.group = g;
    }
    cfg.save();
    // Önceki çalıştırma çökmüşse Görev Yöneticisi kapalı kalmış olabilir.
    platform::set_task_manager(true);

    let lock_on_start = cfg.bundle.as_ref().map(|b| b.settings.lock_on_start).unwrap_or(true);
    let me: AgentRef = Arc::new(Mutex::new(Agent {
        cfg,
        hostname: platform::hostname(),
        locked: false,
        locked_since: Instant::now(),
        unlocked_by: None,
        usb_unlocked_hash: None,
        to_server: None,
        server_ip: None,
        peers: Vec::new(),
        lock_child: None,
        last_spawn: None,
        timer_child: None,
        last_timer_spawn: None,
        last_minute: None,
        idle_action_done: false,
        tm_disabled: false,
        desktop_fps: 0,
        last_desktop_frame: None,
        drive_running: false,
        drive_again: false,
        media_running: false,
        media_again: false,
    }));
    if lock_on_start {
        let mut a = lock(&me);
        a.set_locked(&me, true, None);
    }

    // Yerel kontrol (dosya gönderme penceresi için)
    {
        let me = me.clone();
        thread::spawn(move || {
            for stream in ctrl.incoming().flatten() {
                let me = me.clone();
                thread::spawn(move || handle_ctrl(me, stream));
            }
        });
    }

    // Dosya alma servisi
    {
        let m1 = me.clone();
        let secret: SecretFn = Arc::new(move || lock(&m1).cfg.bundle.as_ref().map(|b| b.lab_secret.clone()));
        let m2 = me.clone();
        let on_recv = Arc::new(move |path: PathBuf, sender: String| {
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let locked = {
                let a = lock(&m2);
                a.log(format!("📥 Dosya alındı: {name} ({sender})"));
                a.locked
            };
            if !locked {
                spawn_popup(
                    &m2,
                    PopupData {
                        kind: "file".into(),
                        title: "Dosya alındı".into(),
                        body: format!("{sender} size bir dosya gönderdi:\n\n{name}\n\nKonum: {}", incoming_dir().display()),
                        size: None,
                        require_approval: false,
                    },
                    None,
                );
            }
        });
        if let Err(e) = transfer::serve_files(CLIENT_FILE_PORT, secret, incoming_dir(), on_recv) {
            eprintln!("Dosya alma servisi başlatılamadı (port {CLIENT_FILE_PORT}): {e}");
        }
    }

    // Sunucu bağlantısı
    {
        let me = me.clone();
        thread::spawn(move || net_loop(me));
    }

    // Zamanlayıcı
    let mut sys = System::new();
    let mut counter: u64 = 0;
    loop {
        tick(&me, &mut sys, counter);
        // Drive klasörlerini 10 dakikada bir yeniden denetle (silinen/bozulan dosyalar geri gelsin).
        if counter % 600 == 599 {
            start_drive_sync(&me);
            start_media_sync(&me);
        }
        counter += 1;
        thread::sleep(Duration::from_secs(1));
    }
}

/// Drive klasörlerini arka planda eşitler. Çalışırken yeni paket gelirse bitince tekrar çalışır.
fn start_drive_sync(me: &AgentRef) {
    {
        let mut a = lock(me);
        if a.drive_running {
            a.drive_again = true;
            return;
        }
        if a.server_ip.is_none() || a.cfg.bundle.is_none() {
            return;
        }
        a.drive_running = true;
    }
    let me = me.clone();
    thread::spawn(move || {
        let mut retries = 0;
        loop {
            let job = {
                let a = lock(&me);
                match (a.server_ip, a.cfg.bundle.as_ref()) {
                    (Some(ip), Some(b)) => Some((ip.to_string(), b.lab_secret.clone(), b.drive.clone())),
                    _ => None,
                }
            };
            let Some((server, secret, folders)) = job else { break };
            let res = crate::drive_sync::sync(&server, &secret, &folders);
            let mut a = lock(&me);
            if !res.updated.is_empty() {
                a.log(format!("☁ Drive: {} dosya eşitlendi", res.updated.len()));
            }
            if res.removed > 0 {
                a.log(format!("☁ Drive: {} dosya kaldırıldı", res.removed));
            }
            if let Some(e) = res.errors.first() {
                a.log(format!("☁ Drive eşitleme hatası ({} dosya): {e}", res.errors.len()));
            }
            if !res.updated.is_empty() && !a.locked {
                let mut body: Vec<String> =
                    res.updated.iter().take(10).map(|(folder, name)| format!("• {folder} / {name}")).collect();
                if res.updated.len() > 10 {
                    body.push(format!("… ve {} dosya daha", res.updated.len() - 10));
                }
                body.push(format!("\nKlasör: {}", lab_common::util::drive_dir().display()));
                let data = PopupData {
                    kind: "message".into(),
                    title: "Öğretmenden yeni dosyalar".into(),
                    body: body.join("\n"),
                    size: None,
                    require_approval: false,
                };
                drop(a);
                spawn_popup(&me, data, None);
                a = lock(&me);
            }
            if a.drive_again {
                a.drive_again = false;
                continue;
            }
            if !res.errors.is_empty() && retries < 3 {
                retries += 1;
                drop(a);
                thread::sleep(Duration::from_secs(30));
                continue;
            }
            a.drive_running = false;
            break;
        }
        // Erken çıkışta da bayrak temizlensin.
        lock(&me).drive_running = false;
    });
}

fn handle_ctrl(me: AgentRef, mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let Ok(req) = read_frame::<_, CtrlReq>(&mut stream) else { return };
    let resp = {
        let mut a = lock(&me);
        if let CtrlReq::Lock = req {
            // Açılamayacak bir kilide girilmesin: sunucu bağlantısı ya da USB anahtar gerekir.
            if a.can_unlock_later() && !a.locked {
                a.set_locked(&me, true, None);
                a.log("🔒 Bilgisayar, istemci penceresinden kilitlendi");
            }
        }
        CtrlResp {
            hostname: a.hostname.clone(),
            secret: a.cfg.bundle.as_ref().map(|b| b.lab_secret.clone()).unwrap_or_default(),
            peers: a.resolved_peers(),
            connected: a.to_server.is_some(),
            allow_peer_transfer: a.settings().allow_peer_transfer,
            group: a.cfg.group.clone(),
            server: a.server_ip.map(|i| i.to_string()).unwrap_or_else(|| a.cfg.server.clone()),
            can_lock: a.can_unlock_later(),
        }
    };
    let _ = write_frame(&mut stream, &resp);
}

fn net_loop(me: AgentRef) {
    loop {
        let server = lock(&me).cfg.server.clone();
        let addr = if server.trim().is_empty() {
            match discovery::discover(Duration::from_secs(3)) {
                Some(ip) => ip.to_string(),
                None => {
                    thread::sleep(Duration::from_secs(3));
                    continue;
                }
            }
        } else {
            server.trim().to_string()
        };
        match connect(&addr, SERVER_PORT, Duration::from_secs(5)) {
            Ok(stream) => {
                eprintln!("[lab-istemci] Sunucuya bağlanıldı: {addr}");
                let _ = session(&me, stream);
                let mut a = lock(&me);
                a.to_server = None;
                a.push_lock_state();
                eprintln!("[lab-istemci] Sunucu bağlantısı koptu");
            }
            Err(e) => eprintln!("[lab-istemci] Sunucuya bağlanılamadı ({addr}): {e}"),
        }
        thread::sleep(Duration::from_secs(3));
    }
}

fn session(me: &AgentRef, stream: TcpStream) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(45)))?;
    let server_ip = stream.peer_addr()?.ip();
    let mut writer = stream.try_clone()?;
    let (tx, rx) = mpsc::channel::<ToServer>();
    {
        let mut a = lock(me);
        a.server_ip = Some(server_ip);
        let hello = ToServer::Hello {
            id: a.cfg.id.clone(),
            hostname: a.hostname.clone(),
            os: platform::os_name(),
            version: VERSION.into(),
            file_port: CLIENT_FILE_PORT,
            group: a.cfg.group.clone(),
            locked: a.locked,
        };
        let _ = tx.send(hello);
        let _ = tx.send(ToServer::Status { locked: a.locked, unlocked_by: a.unlocked_by.clone() });
        a.to_server = Some(tx);
    }
    thread::spawn(move || {
        for m in rx {
            if write_frame(&mut writer, &m).is_err() {
                break;
            }
        }
        let _ = writer.shutdown(Shutdown::Both);
    });
    let mut reader = stream;
    loop {
        let msg: ToClient = read_frame(&mut reader)?;
        handle(me, msg);
    }
}

/// Kilit ekranı medyasını arka planda indirir; biten dosyalar kilit ekranına hemen gönderilir.
/// Çalışırken yeni paket gelirse bitince tekrar çalışır. Medya kapalıysa önbelleğe dokunulmaz
/// (yeniden açılınca dosyalar tekrar indirilmesin).
fn start_media_sync(me: &AgentRef) {
    {
        let mut a = lock(me);
        if a.media_running {
            a.media_again = true;
            return;
        }
        let enabled = a.cfg.bundle.as_ref().is_some_and(|b| b.settings.show_media);
        if a.server_ip.is_none() || !enabled {
            return;
        }
        a.media_running = true;
    }
    let me = me.clone();
    thread::spawn(move || {
        let mut retries = 0;
        loop {
            let job = {
                let a = lock(&me);
                match (a.server_ip, a.cfg.bundle.as_ref()) {
                    (Some(ip), Some(b)) if b.settings.show_media => Some((ip.to_string(), b.lab_secret.clone(), b.media.clone())),
                    _ => None,
                }
            };
            let Some((server, secret, items)) = job else { break };
            let res = crate::media_sync::sync(&server, &secret, &items);
            let mut a = lock(&me);
            if res.downloaded > 0 || res.removed > 0 {
                a.log(format!("🖼 Kilit ekranı medyası: {} indirildi, {} silindi", res.downloaded, res.removed));
                a.push_lock_state();
            }
            if let Some(e) = res.errors.first() {
                a.log(format!("🖼 Medya indirme hatası ({} dosya): {e}", res.errors.len()));
            }
            if a.media_again {
                a.media_again = false;
                continue;
            }
            if !res.errors.is_empty() && retries < 3 {
                retries += 1;
                drop(a);
                thread::sleep(Duration::from_secs(30));
                continue;
            }
            break;
        }
        lock(&me).media_running = false;
    });
}

fn handle(me: &AgentRef, msg: ToClient) {
    let mut a = lock(me);
    match msg {
        ToClient::Welcome { bundle } | ToClient::Bundle(bundle) => {
            a.apply_bundle(bundle);
            drop(a);
            start_drive_sync(me);
            start_media_sync(me);
        }
        ToClient::Lock => a.set_locked(me, true, None),
        ToClient::Unlock => a.set_locked(me, false, Some("Yönetici".into())),
        ToClient::MobileCodeResult { ok, teacher, message } => {
            if ok && a.locked {
                let by = format!("{} (mobil kod)", teacher.unwrap_or_default());
                a.set_locked(me, false, Some(by.clone()));
                a.log(format!("Kilit açıldı: {by}"));
            } else if !ok {
                a.send_lock(&LockIn::CodeRejected { message });
            }
        }
        ToClient::Message { title, body } => {
            if a.locked {
                a.send_lock(&LockIn::AdminMessage { title, body });
            } else {
                drop(a);
                spawn_popup(me, PopupData { kind: "message".into(), title, body, size: None, require_approval: false }, None);
            }
        }
        ToClient::Power(p) => {
            a.log(format!("{} komutu alındı", p.label()));
            platform::power(p);
        }
        ToClient::Run(cmd) => {
            a.log(format!("Çalıştırılıyor: {cmd}"));
            platform::run_command(&cmd);
        }
        ToClient::SetGroup(g) => {
            a.cfg.group = g;
            a.cfg.save();
            a.push_lock_state();
        }
        ToClient::Peers(p) => a.peers = p,
        ToClient::Ping => a.send(ToServer::Pong),
        ToClient::StartDesktop { fps } => {
            a.desktop_fps = fps.clamp(1, 10);
            a.last_desktop_frame = None;
            a.log(format!("Uzak masaüstü izleme başladı ({} FPS)", a.desktop_fps));
        }
        ToClient::Bell => {
            a.log("🔔 Zil çalındı (yönetim panelinden)");
            lab_common::bell::play();
        }
        ToClient::StopDesktop => {
            a.desktop_fps = 0;
            a.last_desktop_frame = None;
            a.log("Uzak masaüstü izleme durduruldu");
        }
    }
}

fn tick(me: &AgentRef, sys: &mut System, counter: u64) {
    let now = Local::now();
    let today = now.date_naive();
    let minute = now.hour() * 60 + now.minute();

    let (settings, usb_keys, locked, usb_hash, blocked) = {
        let mut a = lock(me);
        let settings = a.settings();
        if a.locked {
            a.ensure_lock_ui(me);
        }
        a.update_timer();

        if a.desktop_fps > 0 {
            let interval_ms = 1000 / a.desktop_fps as u64;
            let due = a
                .last_desktop_frame
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(interval_ms));
            if due {
                a.last_desktop_frame = Some(Instant::now());
                match platform::capture_screen_png() {
                    Ok((width, height, png)) => a.send(ToServer::DesktopFrame { width, height, png }),
                    Err(e) => {
                        a.send(ToServer::DesktopError(e));
                        // Hata kalıcıysa (ör. Wayland) her karede tekrar denenmesin.
                        a.desktop_fps = 0;
                    }
                }
            }
        }

        // Dakikada bir yapılan kontroller
        if a.last_minute != Some((today, minute)) {
            let first = a.last_minute.is_none();
            a.last_minute = Some((today, minute));
            if !first {
                for st in &settings.shutdown_times {
                    if st.enabled && st.hour * 60 + st.minute == minute {
                        a.log("Zamanlanmış kapanma başlatıldı");
                        platform::scheduled_shutdown();
                    }
                }
                let lessons = a.lessons();
                let ends = lessons.iter().any(|l| l.end_min == minute);
                let starts = lessons.iter().any(|l| l.start_min == minute);
                if (settings.bell_at_lesson_end && ends) || (settings.bell_at_lesson_start && starts) {
                    lab_common::bell::play();
                }
                if settings.lock_at_lesson_end && !a.locked && ends {
                    a.log("Ders bitti, bilgisayar kilitlendi");
                    a.set_locked(me, true, None);
                }
            }
        }

        // Anahtar kullanılmazsa kapanma
        if a.locked
            && settings.idle_action == IdleAction::Shutdown
            && !a.idle_action_done
            && a.locked_since.elapsed() >= Duration::from_secs(settings.idle_minutes.max(1) as u64 * 60)
        {
            a.idle_action_done = true;
            a.log(format!("{} dakika anahtar kullanılmadı, bilgisayar kapatılıyor", settings.idle_minutes));
            platform::power(lab_common::models::PowerAction::Shutdown);
        }

        // Kilit açıkken bekleyen bildirimleri göster
        if !a.locked {
            let pending: Vec<_> = a
                .cfg
                .bundle
                .as_ref()
                .map(|b| {
                    b.notifications
                        .iter()
                        .filter(|n| n.is_active(today) && !a.cfg.shown_notifications.contains(&n.id))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            if !pending.is_empty() {
                for n in &pending {
                    a.cfg.shown_notifications.push(n.id);
                }
                a.cfg.save();
                drop(a);
                for n in pending {
                    spawn_popup(
                        me,
                        PopupData {
                            kind: "notification".into(),
                            title: n.title.clone(),
                            body: n.body.clone(),
                            size: Some(n.size),
                            require_approval: n.require_approval,
                        },
                        n.require_approval.then_some(n.id),
                    );
                }
                a = lock(me);
            }
        }

        let usb_keys: Vec<(String, String)> = a
            .cfg
            .bundle
            .as_ref()
            .map(|b| {
                b.keys
                    .iter()
                    .filter_map(|k| match &k.kind {
                        KeyKind::Usb { token_hash, .. } => Some((token_hash.clone(), k.teacher.clone())),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        (settings.clone(), usb_keys, a.locked, a.usb_unlocked_hash.clone(), settings.blocked_processes.clone())
    };

    // USB anahtar kontrolü (2 saniyede bir)
    if counter.is_multiple_of(2) && !usb_keys.is_empty() && (locked || (usb_hash.is_some() && settings.lock_on_usb_removal)) {
        let found = platform::scan_usb_tokens();
        let mut a = lock(me);
        if a.locked {
            if let Some((h, teacher)) = usb_keys.iter().find(|(h, _)| found.contains(h)) {
                a.set_locked(me, false, Some(format!("{teacher} (USB)")));
                a.usb_unlocked_hash = Some(h.clone());
                a.log(format!("USB anahtar ile açıldı: {teacher}"));
            }
        } else if let Some(h) = &a.usb_unlocked_hash {
            if !found.contains(h) {
                a.log("USB anahtar çıkarıldı, bilgisayar kilitlendi");
                a.set_locked(me, true, None);
            }
        }
    }

    // Engellenen programlar (3 saniyede bir)
    if counter.is_multiple_of(3) && !blocked.is_empty() {
        let killed = platform::kill_blocked(sys, &blocked);
        if !killed.is_empty() {
            lock(me).log(format!("Engellenen program kapatıldı: {}", killed.join(", ")));
        }
    }
}
