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
use lab_common::protocol::{ClientInfo, SealedKeys, ToClient, ToServer, PROTOCOL_V2};
use lab_common::release;
use lab_common::transfer::{self, SecretFn};
use lab_common::util::{countdown, incoming_dir};
use lab_common::{discovery, CLIENT_FILE_PORT, LOCAL_CTRL_PORT, SERVER_PORT, VERSION};
use sysinfo::System;

use crate::config::ClientConfig;
use crate::ipc::{CtrlReq, CtrlResp, LockIn, LockMedia, LockOut, LockScreenData, PopupData};
use crate::platform;
use crate::servis::{self, SvcReq, SvcResp};

mod bulut;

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
    /// Bu oturumda yönetimden ilk paket (Welcome) geldi mi (panel sürümü ancak o zaman bilinir)
    welcomed: bool,
    /// 1.6+ ekran görüntüsü akışı: (aralık ms, en büyük genişlik, JPEG kalitesi); aralık 0 = kapalı
    screen: (u32, u32, u8),
    screen_gen: u64,
    /// Lab Kilit servisinin durumu (çalışmıyorsa None)
    svc: Option<SvcInfo>,
    /// Yönetime son gönderilen istemci bilgisi (değişince yeniden gönderilir)
    info_sent: Option<ClientInfo>,
    /// Son mobil anahtar teklifi: (paket sürümü, zaman)
    offer_sent: Option<(String, Instant)>,
    /// Son sınıf Drive hesabı teklifi: (paket sürümü, zaman)
    drive_offer_sent: Option<(String, Instant)>,
    /// Servisin doğrudan eşitlediği klasörün son durumu (değişince yerel kopya güncellenir)
    direct_seen: Option<lab_common::models::DriveFolderSync>,
    updating: bool,
    /// Açılışta kilitlenecekti ama kilidi açacak bir anahtar yoktu: anahtar gelince kilitlenir.
    start_lock_pending: bool,
    /// Fiziksel ağ kartları (Wake on LAN/WLAN için panele bildirilir)
    nics: Vec<lab_common::wol::NetIface>,
    /// Telefonlardan gelen, doğrulanmış yönetici değişiklikleri (kimlik sırasıyla); panelin henüz
    /// uygulamadıkları (`bulut.son` sonrası) paketin üzerine işlenir.
    cloud_ops: std::collections::BTreeMap<String, lab_common::bulut::Islem>,
}

#[derive(Clone, Debug, PartialEq)]
struct SvcInfo {
    rev: String,
    keys: usize,
    /// Servisin korumalı klasöründeki USB anahtar özetleri
    usb: Vec<String>,
    /// Servisteki sınıf Drive hesabının sürümü (yoksa boş)
    drive_rev: String,
    /// Servisin kalıcı açık anahtarı (uzaktan kaldırma için panele bildirilir)
    service_pub: Vec<u8>,
    /// Servisin ağ kartlarında uyandırmayı açma sonucu
    wake: String,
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

    /// Kilitlenirse açılabilir mi: yönetim paneline bağlı (panel / mobil kod), USB anahtar kayıtlı
    /// ya da servis çevrimdışı mobil kod anahtarlarını saklıyor.
    fn can_unlock_later(&self) -> bool {
        self.to_server.is_some()
            || self.offline_mobile()
            || !self.usb_keys().is_empty()
    }

    /// USB anahtarları: (SHA-256 özeti, öğretmen). Yönetimden gelen paket ve servisin korumalı
    /// klasörü (panelin imzalı paketi ya da kurulum paketi) birleştirilir.
    fn usb_keys(&self) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = self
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
        for h in self.svc.iter().flat_map(|s| s.usb.iter()) {
            if !v.iter().any(|(x, _)| x == h) {
                v.push((h.clone(), "USB anahtar".into()));
            }
        }
        v
    }

    /// Açılışta anahtar olmadığı için ertelenen kilit, anahtar gelince devreye girer.
    fn start_lock_if_keyed(&mut self, me: &AgentRef) {
        if self.start_lock_pending && self.has_unlock_key() {
            self.start_lock_pending = false;
            if !self.locked {
                self.log("Kilit açma anahtarı geldi, bilgisayar kilitlendi");
                self.set_locked(me, true, None);
            }
        }
    }

    /// Kilit açma anahtarı tanımlı mı: servis çevrimdışı mobil anahtar saklıyor, USB anahtar kayıtlı
    /// ya da bağlı yönetim panelinde mobil anahtar var. Yoksa açılışta kilit devreye girmez.
    fn has_unlock_key(&self) -> bool {
        self.offline_mobile()
            || !self.usb_keys().is_empty()
            || (self.to_server.is_some() && self.cfg.bundle.as_ref().is_some_and(|b| b.mobile_unlock))
    }

    /// Yönetim bağlantısı olmadan mobil kod doğrulanabilir mi (servis anahtarları saklıyor)?
    fn offline_mobile(&self) -> bool {
        self.svc.as_ref().is_some_and(|s| s.keys > 0)
    }

    /// Bağlı yönetim paneli yeni mesajları (1.6+) anlıyor mu?
    fn panel_v2(&self) -> bool {
        self.welcomed
            && self.to_server.is_some()
            && self.cfg.bundle.as_ref().is_some_and(|b| release::at_least(&b.panel_version, PROTOCOL_V2))
    }

    fn client_info(&self) -> ClientInfo {
        ClientInfo {
            platform: release::platform(),
            service: self.svc.is_some(),
            mobile_keys: self.svc.as_ref().map_or(0, |s| s.keys),
            control_error: crate::input::unavailable(),
            service_pub: self.svc.as_ref().map(|s| s.service_pub.clone()).unwrap_or_default(),
            nics: self.nics.clone(),
            wake: self.svc.as_ref().map(|s| s.wake.clone()).unwrap_or_default(),
        }
    }

    /// İstemci bilgisi değiştiyse yönetime bildirir.
    fn send_info(&mut self) {
        if !self.panel_v2() {
            return;
        }
        let info = self.client_info();
        if self.info_sent.as_ref() != Some(&info) {
            self.send(ToServer::Info(info.clone()));
            self.info_sent = Some(info);
        }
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
            has_usb: !self.usb_keys().is_empty(),
            keys: b.keys,
            hostname: self.hostname.clone(),
            group: self.cfg.group.clone(),
            connected: self.to_server.is_some(),
            // Bağlıyken kodu yönetim, bağlı değilken servis doğrular.
            mobile_unlock: (self.to_server.is_some() && b.mobile_unlock) || self.offline_mobile(),
            qr: lab_common::tahta::TahtaQr::new(&self.hostname, &self.cfg.group, &self.cfg.id, &self.nics).uri(),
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

    fn apply_bundle(&mut self, mut b: ClientBundle) {
        if !b.group.is_empty() {
            self.cfg.group = b.group.clone();
        }
        match b.bulut.as_ref().map(|c| c.son.clone()) {
            Some(son) => {
                // Panelin uyguladıkları pakette zaten var; kalanlar üzerine işlenir.
                self.cloud_ops.retain(|id, _| *id > son);
                for op in self.cloud_ops.values() {
                    lab_common::bulut::apply_to_bundle(&mut b, op);
                }
            }
            None => self.cloud_ops.clear(),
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

/// Bilgisayarın Lab Kilit'te görünen adı: panelden verilen ad, yoksa sistemin adı.
fn display_name(name: &str) -> String {
    let name = lab_common::protocol::clean_name(name);
    if name.is_empty() {
        platform::hostname()
    } else {
        name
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
                } else if a.offline_mobile() {
                    drop(a);
                    let me = me.clone();
                    thread::spawn(move || verify_offline(me, code));
                } else {
                    a.send_lock(&LockIn::CodeRejected {
                        message: "Yönetim bağlantısı yok ve bu bilgisayarda çevrimdışı mobil kod anahtarı yok.".into(),
                    });
                }
            }
            Err(_) => {}
        }
    }
}

/// Yönetime bağlı değilken girilen mobil kodu servis doğrular.
fn verify_offline(me: AgentRef, code: String) {
    let resp = servis::call(&SvcReq::MobileVerify { code });
    let mut a = lock(&me);
    let message = match resp {
        Ok(SvcResp::Verified { teacher: Some(t), .. }) => {
            if a.locked {
                let by = format!("{t} (mobil kod, çevrimdışı)");
                a.set_locked(&me, false, Some(by.clone()));
                a.log(format!("Kilit açıldı: {by}"));
            }
            return;
        }
        Ok(SvcResp::Verified { message, .. }) => message,
        Ok(_) => "Beklenmeyen servis yanıtı".to_string(),
        Err(e) => e,
    };
    a.send_lock(&LockIn::CodeRejected { message });
}

/// Lab Kilit servisinin durumunu yeniler; değiştiyse kilit ekranını ve yönetimi bilgilendirir.
fn refresh_service(me: &AgentRef) {
    let st = match servis::call(&SvcReq::Status) {
        Ok(SvcResp::Status { mobile_rev, mobile_keys, usb, drive_rev, service_pub, wake, .. }) => {
            Some(SvcInfo { rev: mobile_rev, keys: mobile_keys, usb, drive_rev, service_pub, wake })
        }
        _ => None,
    };
    {
        let mut a = lock(me);
        if a.svc != st {
            a.svc = st;
            a.push_lock_state();
            a.start_lock_if_keyed(me);
        }
        a.send_info();
    }
    maybe_offer_keys(me);
    maybe_offer_drive(me);
}

/// Servisteki sınıf Drive hesabı paneldekinden farklıysa servis panelden şifreli yetkiyi ister.
/// Panel bu özelliği bilmiyorsa (`drive_rev` yok) teklif gönderilmez.
fn maybe_offer_drive(me: &AgentRef) {
    {
        let mut a = lock(me);
        if !a.panel_v2() {
            return;
        }
        let Some(rev) = a.cfg.bundle.as_ref().and_then(|b| b.drive_rev.clone()) else { return };
        match &a.svc {
            Some(s) if s.drive_rev != rev => {}
            _ => return,
        }
        if a.drive_offer_sent.as_ref().is_some_and(|(r, t)| *r == rev && t.elapsed() < Duration::from_secs(60)) {
            return;
        }
        a.drive_offer_sent = Some((rev, Instant::now()));
    }
    let me = me.clone();
    thread::spawn(move || match servis::call(&SvcReq::DriveOffer) {
        Ok(SvcResp::Offer(offer)) => lock(&me).send(ToServer::DriveOffer(offer)),
        Ok(SvcResp::Error(e)) | Err(e) => eprintln!("[lab-istemci] Drive teklifi alınamadı: {e}"),
        Ok(_) => {}
    });
}

fn install_drive_account(me: AgentRef, sealed: SealedKeys) {
    match servis::call(&SvcReq::DriveInstall(sealed)) {
        Ok(SvcResp::Ok) => {
            refresh_service(&me);
            lock(&me).log("☁ Sınıf Drive hesabı servise kaydedildi (doğrudan eşitleme)".to_string());
        }
        Ok(SvcResp::Error(e)) | Err(e) => lock(&me).log(format!("☁ Sınıf Drive hesabı servise kaydedilemedi: {e}")),
        Ok(_) => {}
    }
}

/// Servisin mobil anahtarları yönetimdekilerden farklıysa servis, yönetime imzalı bir teklif
/// gönderir; yönetim anahtarları yalnızca bu servisin açabileceği biçimde şifreleyip yollar.
fn maybe_offer_keys(me: &AgentRef) {
    {
        let mut a = lock(me);
        if !a.panel_v2() {
            return;
        }
        let rev = a.cfg.bundle.as_ref().map(|b| b.mobile_rev.clone()).unwrap_or_default();
        match &a.svc {
            Some(s) if s.rev != rev => {}
            _ => return,
        }
        if a.offer_sent.as_ref().is_some_and(|(r, t)| *r == rev && t.elapsed() < Duration::from_secs(60)) {
            return;
        }
        a.offer_sent = Some((rev, Instant::now()));
    }
    let me = me.clone();
    thread::spawn(move || match servis::call(&SvcReq::MobileOffer) {
        Ok(SvcResp::Offer(offer)) => lock(&me).send(ToServer::MobileOffer(offer)),
        Ok(SvcResp::Error(e)) | Err(e) => eprintln!("[lab-istemci] Mobil anahtar teklifi alınamadı: {e}"),
        Ok(_) => {}
    });
}

fn install_mobile_keys(me: AgentRef, sealed: SealedKeys) {
    match servis::call(&SvcReq::MobileInstall(sealed)) {
        Ok(SvcResp::Ok) => {
            refresh_service(&me);
            let a = lock(&me);
            let n = a.svc.as_ref().map_or(0, |s| s.keys);
            a.log(format!("📱 Çevrimdışı mobil kod anahtarları güncellendi ({n} anahtar)"));
        }
        Ok(SvcResp::Error(e)) | Err(e) => lock(&me).log(format!("📱 Mobil anahtarlar servise kaydedilemedi: {e}")),
        Ok(_) => {}
    }
}

/// Yönetimin istediği sürüme servis aracılığıyla güncellenir.
fn start_update(me: &AgentRef, version: String) {
    let job = {
        let mut a = lock(me);
        if a.updating {
            a.send(ToServer::UpdateStatus { done: true, ok: false, message: "Güncelleme zaten sürüyor.".into() });
            return;
        }
        match (a.server_ip, a.cfg.bundle.as_ref()) {
            (Some(ip), Some(b)) => {
                let job = (ip.to_string(), b.lab_secret.clone());
                a.updating = true;
                // Yeni sürüm açıldığında kilit durumu korunsun (Windows'ta kurulum istemciyi kapatır).
                a.cfg.resume_locked = Some(a.locked);
                a.cfg.save();
                Some(job)
            }
            _ => None,
        }
    };
    let Some((server, secret)) = job else { return };
    let me = me.clone();
    thread::spawn(move || {
        let status = |done: bool, ok: bool, message: String| lock(&me).send(ToServer::UpdateStatus { done, ok, message });
        lock(&me).log(format!("⬆ {version} sürümüne güncelleniyor"));
        let (ok, message, restart) = servis::update(&server, &secret, &version, |m| status(false, true, m.to_string()));
        status(true, ok, message);
        {
            let mut a = lock(&me);
            a.updating = false;
            if !ok {
                a.cfg.resume_locked = None;
                a.cfg.save();
            }
        }
        if ok && restart {
            thread::sleep(Duration::from_secs(1));
            restart_self(&me);
        }
    });
}

/// Ajanı (yeni kurulan) programla yeniden başlatır.
fn restart_self(me: &AgentRef) {
    {
        let mut a = lock(me);
        a.kill_lock_ui();
        a.kill_timer();
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Paket güncellenince çalışan dosya silinmiş görünür; kurulu yol tercih edilir.
        let installed = PathBuf::from("/usr/bin/lab-istemci");
        let exe = if installed.exists() { installed } else { std::env::current_exe().unwrap_or_default() };
        let err = Command::new(exe).args(std::env::args_os().skip(1)).exec();
        eprintln!("[lab-istemci] Yeniden başlatılamadı: {err}");
    }
    #[cfg(not(unix))]
    {
        let exe = std::env::current_exe().unwrap_or_default();
        if Command::new(exe).args(std::env::args_os().skip(1)).spawn().is_ok() {
            std::process::exit(0);
        }
    }
}

/// Yönetimin istediği aralıkla ekran görüntüsü gönderir (önizleme ve uzak masaüstü).
fn screen_loop(me: AgentRef) {
    let mut last: Option<Instant> = None;
    let mut gen = 0;
    loop {
        let ((interval, max_width, quality), g) = {
            let a = lock(&me);
            (a.screen, a.screen_gen)
        };
        if g != gen {
            gen = g;
            last = None;
        }
        if interval == 0 || last.is_some_and(|t| t.elapsed() < Duration::from_millis(interval as u64)) {
            thread::sleep(Duration::from_millis(30));
            continue;
        }
        last = Some(Instant::now());
        let frame = platform::capture_screen_rgba()
            .and_then(|(w, h, rgba)| platform::encode_jpeg(w, h, rgba, max_width, quality).map(|jpeg| (w, h, jpeg)));
        let mut a = lock(&me);
        if a.screen_gen != gen {
            continue;
        }
        match frame {
            Ok((width, height, jpeg)) => a.send(ToServer::Screen { width, height, jpeg }),
            Err(e) => {
                a.send(ToServer::DesktopError(e));
                // Hata kalıcıysa (ör. Wayland) sürekli denenmesin.
                a.screen.0 = 0;
            }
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

/// Bildirim alanı simgesinin durum metni (`short`: üzerine gelince görünen kısa hâli).
#[cfg_attr(not(windows), allow(dead_code))]
fn status_text(me: &AgentRef, short: bool) -> String {
    let a = lock(me);
    let conn = match a.server_ip {
        Some(ip) if a.to_server.is_some() => format!("Yönetime bağlı ({ip})"),
        _ => "Yönetime bağlı değil".to_string(),
    };
    let group = a.cfg.bundle.as_ref().map(|b| b.group.clone()).filter(|g| !g.is_empty()).unwrap_or_else(|| a.cfg.group.clone());
    let lock_state = if a.locked { "Kilitli" } else { "Kilit açık" };
    if short {
        let mut t = format!("Lab Kilit {VERSION}\n{conn}");
        if !group.is_empty() {
            t.push_str(&format!("\nGrup: {group}"));
        }
        return t;
    }
    let mut lines = vec![
        format!("Sürüm: {VERSION}"),
        format!("Bilgisayar: {}", a.hostname),
        format!("Durum: {conn}"),
        format!("Grup: {}", if group.is_empty() { "-" } else { group.as_str() }),
        format!("Kilit: {lock_state}"),
    ];
    lines.push(format!(
        "Lab Kilit servisi: {}",
        match &a.svc {
            Some(s) if s.keys > 0 => format!("çalışıyor ({} mobil anahtar)", s.keys),
            Some(_) => "çalışıyor".to_string(),
            None => "çalışmıyor".to_string(),
        }
    ));
    lines.push(format!("Drive klasörü: {}", lab_common::util::drive_dir().display()));
    lines.join("\n")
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

    // Uzaktan güncellemeden sonra önceki kilit durumu sürer.
    let resume = cfg.resume_locked.take();
    if resume.is_some() {
        cfg.save();
    }
    let lock_on_start = resume.unwrap_or_else(|| cfg.bundle.as_ref().map(|b| b.settings.lock_on_start).unwrap_or(true));
    let hostname = display_name(&cfg.name);
    let me: AgentRef = Arc::new(Mutex::new(Agent {
        cfg,
        hostname,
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
        welcomed: false,
        screen: (0, 0, 0),
        screen_gen: 0,
        svc: None,
        info_sent: None,
        offer_sent: None,
        drive_offer_sent: None,
        direct_seen: None,
        updating: false,
        start_lock_pending: false,
        nics: Vec::new(),
        cloud_ops: Default::default(),
    }));

    // Ağ kartları (MAC adresleri): panel bilgisayar kapalıyken uyandırabilsin.
    {
        let me = me.clone();
        thread::spawn(move || loop {
            let nics = crate::uyandirma::interfaces();
            {
                let mut a = lock(&me);
                if a.nics != nics {
                    a.nics = nics;
                    a.send_info();
                    // Kilit ekranındaki tahta QR kodu IP / MAC adresini içerir.
                    a.push_lock_state();
                }
            }
            thread::sleep(Duration::from_secs(600));
        });
    }
    if lock_on_start {
        // Servisin çevrimdışı mobil anahtarları kilit kararından önce bilinsin.
        refresh_service(&me);
        let mut a = lock(&me);
        if a.has_unlock_key() {
            a.set_locked(&me, true, None);
        } else {
            // Kilidi açacak anahtar yok: kilitlenirse bilgisayar yalnızca yönetim panelinden açılabilirdi.
            a.start_lock_pending = true;
            a.log("Kilit açma anahtarı tanımlı değil; açılışta kilitlenmedi");
            drop(a);
            spawn_popup(
                &me,
                PopupData {
                    kind: "message".into(),
                    title: "Kilit anahtarı tanımlı değil".into(),
                    body: "Bu bilgisayar için kilit açma anahtarı tanımlı değil, bu yüzden kilit ekranı devreye girmedi.\n\n\
                           Yönetim panelinde Anahtarlar bölümünden bir mobil anahtar ya da USB anahtar oluşturun. \
                           Anahtar bu bilgisayara ulaşınca kilit kendiliğinden devreye girer."
                        .into(),
                    size: None,
                    require_approval: false,
                },
                None,
            );
        }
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
    // Telefonlardan doğrudan gelen komutlar (yönetim paneli kapalıyken de)
    bulut::start(&me);

    // Bildirim alanı (sağ alt) simgesi: programın çalıştığı ve bağlantı durumu görünür.
    #[cfg(windows)]
    {
        let (tip_me, status_me) = (me.clone(), me.clone());
        crate::tray::start(crate::tray::Tray {
            tooltip: Box::new(move || status_text(&tip_me, true)),
            on_status: Box::new(move || {
                let body = status_text(&status_me, false);
                let data = PopupData {
                    kind: "message".into(),
                    title: "Lab Kilit".into(),
                    body,
                    size: None,
                    require_approval: false,
                };
                spawn_popup(&status_me, data, None);
            }),
            on_send: Box::new(|| {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = Command::new(exe).arg("gonder").spawn();
                }
            }),
        });
    }

    // Ekran görüntüsü akışı ve Lab Kilit servisi durumu
    {
        let me = me.clone();
        thread::spawn(move || screen_loop(me));
    }
    {
        let me = me.clone();
        thread::spawn(move || loop {
            refresh_service(&me);
            // Servisin doğrudan eşitlediği sınıf klasörü değiştiyse yerel kopyayı güncelle.
            let direct = crate::servis_drive::read_shared().and_then(|(l, _)| l.folder);
            let changed = {
                let mut a = lock(&me);
                let changed = a.direct_seen != direct;
                a.direct_seen = direct;
                changed
            };
            if changed {
                start_drive_sync(&me);
            }
            thread::sleep(Duration::from_secs(30));
        });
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
            bulut::start_media(&me);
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
        // Sunucu yoksa da servisin doğrudan eşitlediği sınıf klasörü kopyalanır.
        if a.cfg.bundle.is_none() && crate::servis_drive::read_shared().is_none() {
            return;
        }
        a.drive_running = true;
    }
    let me = me.clone();
    thread::spawn(move || {
        let mut retries = 0;
        loop {
            let (server, secret, folders) = {
                let a = lock(&me);
                let b = a.cfg.bundle.as_ref();
                (
                    a.server_ip.filter(|_| b.is_some()).map(|ip| ip.to_string()),
                    b.map(|b| b.lab_secret.clone()).unwrap_or_default(),
                    b.map(|b| b.drive.clone()).unwrap_or_default(),
                )
            };
            let direct = crate::servis_drive::read_shared().and_then(|(l, dir)| l.folder.map(|f| (f, dir)));
            let res = crate::drive_sync::sync(server.as_deref(), &secret, &folders, direct.as_ref());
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

/// Geniş arama (diğer IP gruplarını tek tek sorma) en fazla bu aralıkla yapılır.
const WIDE_SCAN_EVERY: Duration = Duration::from_secs(10 * 60);

/// Yönetim panelini ağda arar: önce yayın, kartların ağları ve son bilinen adres; bulunamazsa
/// (seyrek olarak) diğer IP grupları (bkz. `discovery`).
fn find_server(me: &AgentRef, next_wide: &mut Instant) -> Option<String> {
    let (local, last) = {
        let a = lock(me);
        let local: Vec<(std::net::Ipv4Addr, u8)> =
            a.nics.iter().filter_map(|n| Some((n.ipv4.parse().ok()?, n.prefix))).collect();
        (local, a.cfg.last_server.parse::<std::net::Ipv4Addr>().ok())
    };
    let mut targets: Vec<std::net::Ipv4Addr> = local.iter().filter_map(|(ip, p)| lab_common::wol::directed_broadcast(*ip, *p)).collect();
    targets.extend(last);
    if let Some(ip) = discovery::discover(Duration::from_secs(3), &targets) {
        return Some(ip.to_string());
    }
    if Instant::now() < *next_wide {
        return None;
    }
    *next_wide = Instant::now() + WIDE_SCAN_EVERY;
    let nets = discovery::wide_networks(&local);
    eprintln!("[lab-istemci] Yönetim paneli yerel ağda bulunamadı; diğer IP grupları taranıyor ({} ağ)", nets.len());
    let found = discovery::scan(&nets);
    if let Some(ip) = found {
        lock(me).log(format!("Yönetim paneli başka bir IP grubunda bulundu: {ip}"));
    }
    found.map(|ip| ip.to_string())
}

fn net_loop(me: AgentRef) {
    // İlk geniş arama biraz beklenir ve bilgisayarlar arasında dağıtılır (hepsi aynı anda taramasın).
    let spread = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_millis()).unwrap_or(0);
    let mut next_wide = Instant::now() + Duration::from_secs(20 + u64::from(spread % 60));
    loop {
        let server = lock(&me).cfg.server.clone();
        let found = server.trim().is_empty();
        let addr = if found {
            match find_server(&me, &mut next_wide) {
                Some(ip) => ip,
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
                if found {
                    let mut a = lock(&me);
                    if a.cfg.last_server != addr {
                        a.cfg.last_server = addr.clone();
                        a.cfg.save();
                    }
                }
                let _ = session(&me, stream);
                let mut a = lock(&me);
                a.to_server = None;
                a.welcomed = false;
                a.info_sent = None;
                a.offer_sent = None;
                a.drive_offer_sent = None;
                a.screen = (0, 0, 0);
                a.screen_gen += 1;
                a.desktop_fps = 0;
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
        a.welcomed = false;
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
            a.welcomed = true;
            a.apply_bundle(bundle);
            a.send_info();
            a.start_lock_if_keyed(me);
            drop(a);
            maybe_offer_keys(me);
            maybe_offer_drive(me);
            start_drive_sync(me);
            start_media_sync(me);
            bulut::start_media(me);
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
        ToClient::Message { title, body } => show_message(me, a, title, body),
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
        ToClient::SetName(n) => {
            let n = lab_common::protocol::clean_name(&n);
            if a.cfg.name != n {
                a.cfg.name = n;
                a.cfg.save();
            }
            let name = display_name(&a.cfg.name);
            if a.hostname != name {
                a.log(format!("Bilgisayarın adı: {name}"));
                a.hostname = name;
                a.push_lock_state();
            }
            a.send(ToServer::Name(a.hostname.clone()));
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
        ToClient::Screen { interval_ms, max_width, quality } => {
            a.screen = (interval_ms, max_width, quality);
            a.screen_gen += 1;
        }
        ToClient::Input(ev) => {
            drop(a);
            crate::input::send(ev);
        }
        ToClient::MobileKeys(sealed) => {
            drop(a);
            let me = me.clone();
            thread::spawn(move || install_mobile_keys(me, sealed));
        }
        ToClient::DriveCreds(sealed) => {
            drop(a);
            let me = me.clone();
            thread::spawn(move || install_drive_account(me, sealed));
        }
        ToClient::Uninstall { unix, sig } => {
            drop(a);
            let me = me.clone();
            // Servis imzayı doğrular ve kaldırmayı başlatır; sonuç panele bildirilir.
            thread::spawn(move || {
                let (ok, message) = match servis::call(&SvcReq::Uninstall { unix, sig }) {
                    Ok(SvcResp::Ok) => (true, "Lab Kilit bu bilgisayardan kaldırılıyor.".to_string()),
                    Ok(SvcResp::Error(e)) | Err(e) => (false, format!("Kaldırılamadı: {e}")),
                    Ok(_) => (false, "Kaldırılamadı: beklenmeyen servis yanıtı".to_string()),
                };
                let a = lock(&me);
                a.log(format!("🗑 {message}"));
                a.send(ToServer::UpdateStatus { done: true, ok, message });
            });
        }
        ToClient::Update { version } => {
            drop(a);
            start_update(me, version);
        }
        ToClient::Wake { macs } => wake(&a, &macs),
    }
}

/// Yönetimin / telefonun mesajı: kilitliyse kilit ekranında, değilse pencerede gösterilir.
fn show_message(me: &AgentRef, mut a: MutexGuard<'_, Agent>, title: String, body: String) {
    if a.locked {
        a.send_lock(&LockIn::AdminMessage { title, body });
    } else {
        drop(a);
        spawn_popup(me, PopupData { kind: "message".into(), title, body, size: None, require_approval: false }, None);
    }
}

/// Uyandıran (panel / telefon) başka ağdayken bu bilgisayar kendi ağına sihirli paket yayar.
fn wake(a: &Agent, macs: &[String]) {
    let macs: Vec<[u8; 6]> = macs.iter().filter_map(|m| lab_common::wol::parse_mac(m)).take(256).collect();
    let bcasts: Vec<std::net::Ipv4Addr> = a.nics.iter().filter_map(|n| n.broadcast()).collect();
    if !macs.is_empty() {
        thread::spawn(move || {
            lab_common::wol::send(&macs, &bcasts);
        });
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
                // Son ders bitince kapanma: ders programı ve ayar istemcide saklıdır, yönetim
                // bağlantısı olmadan da uygulanır.
                if settings.last_lesson_shutdown_minute(&lessons) == Some(minute) {
                    a.log("Günün son dersi bitti, bilgisayar kapatılıyor");
                    platform::scheduled_shutdown();
                }
                let ends = lessons.iter().any(|l| l.end_min == minute);
                let starts = lessons.iter().any(|l| l.start_min == minute);
                if (settings.bell_at_lesson_end && ends) || (settings.bell_at_lesson_start && starts) {
                    lab_common::bell::play();
                }
                if settings.lock_at_lesson_end && !a.locked && ends {
                    if a.can_unlock_later() {
                        a.log("Ders bitti, bilgisayar kilitlendi");
                        a.set_locked(me, true, None);
                    } else {
                        a.log("Ders bitti, ancak kilit açma anahtarı ve yönetim bağlantısı olmadığı için kilitlenmedi");
                    }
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

        let usb_keys = a.usb_keys();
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
