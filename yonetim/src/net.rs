use std::collections::HashSet;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use lab_common::models::KeyKind;
use lab_common::net::{read_frame, write_frame};
use lab_common::totp;
use lab_common::protocol::{ToClient, ToServer};
use lab_common::transfer::{self, SecretFn};
use lab_common::util::incoming_dir;
use lab_common::{discovery, SERVER_FILE_PORT, SERVER_PORT};

use crate::state::{lock, ClientConn, DesktopFrame, KnownClient, SharedRef, TStatus, TransferJob};

/// Bir bilgisayardan bu süre içinde en fazla `MOBILE_MAX_FAILS` hatalı mobil kod kabul edilir.
const MOBILE_FAIL_WINDOW: Duration = Duration::from_secs(60);
const MOBILE_MAX_FAILS: usize = 5;

/// Ağ servislerini başlatır: istemci dinleyicisi, keşif, dosya alma, ping.
pub fn start(shared: SharedRef) {
    if let Err(e) = discovery::run_responder() {
        lock(&shared).log(format!("Keşif servisi başlatılamadı: {e}"));
    }

    let sh = shared.clone();
    let secret: SecretFn = Arc::new(move || Some(lock(&sh).data.lab_secret.clone()));
    let sh = shared.clone();
    let on_recv = Arc::new(move |path: PathBuf, sender: String| {
        let mut s = lock(&sh);
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        s.log(format!("📥 Dosya alındı: {name}  ({sender})"));
        s.received.push((sender, path));
    });
    // Aynı port, istemcilerin Drive klasörlerindeki ve kilit ekranı medyasındaki dosyaları
    // çekmesine de hizmet eder.
    let sh = shared.clone();
    let fetch: transfer::FetchFn = Arc::new(move |folder: &str, name: &str| {
        if folder == lab_common::models::MEDIA_FETCH_FOLDER {
            crate::media::fetch_path(&sh, name)
        } else {
            crate::drive::fetch_path(&sh, folder, name)
        }
    });
    if let Err(e) = transfer::serve_files_with_fetch(SERVER_FILE_PORT, secret, incoming_dir(), on_recv, Some(fetch)) {
        lock(&shared).log(format!("Dosya alma servisi başlatılamadı (port {SERVER_FILE_PORT}): {e}"));
    }

    match TcpListener::bind(("0.0.0.0", SERVER_PORT)) {
        Ok(listener) => {
            lock(&shared).log(format!("Sunucu {SERVER_PORT} portunda dinliyor"));
            let sh = shared.clone();
            thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let sh = sh.clone();
                    thread::spawn(move || handle_client(sh, stream));
                }
            });
        }
        Err(e) => {
            let mut s = lock(&shared);
            s.listen_error = Some(format!("Port {SERVER_PORT} açılamadı: {e}"));
            s.log(format!("HATA: Port {SERVER_PORT} açılamadı: {e}"));
        }
    }

    // Bağlantıları canlı tutmak için düzenli ping
    let sh = shared.clone();
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(10));
        let s = lock(&sh);
        for c in s.clients.values() {
            if let Some(tx) = &c.tx {
                let _ = tx.send(ToClient::Ping);
            }
        }
    });
}

fn handle_client(shared: SharedRef, stream: TcpStream) {
    let ip = match stream.peer_addr() {
        Ok(a) => a.ip().to_string(),
        Err(_) => return,
    };
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let mut reader = match stream.try_clone() {
        Ok(r) => r,
        Err(_) => return,
    };
    let mut writer = stream;

    let (id, hostname, os, version, file_port, client_group, locked) = match read_frame::<_, ToServer>(&mut reader) {
        Ok(ToServer::Hello { id, hostname, os, version, file_port, group, locked }) => {
            (id, hostname, os, version, file_port, group, locked)
        }
        _ => return,
    };
    if id.is_empty() || id.len() > 64 {
        return;
    }
    let _ = reader.set_read_timeout(Some(Duration::from_secs(45)));

    let (tx, rx) = mpsc::channel::<ToClient>();
    let conn_no;
    {
        let mut s = lock(&shared);
        conn_no = s.next_conn();
        // Yöneticinin atadığı grup, istemcinin kendi bildirdiğinden önceliklidir.
        let group = s.data.client_groups.get(&id).cloned().unwrap_or(client_group.clone());
        if group != client_group {
            let _ = tx.send(ToClient::SetGroup(group.clone()));
        }
        let bundle = s.bundle_for(&group);
        let _ = tx.send(ToClient::Welcome { bundle });
        s.clients.insert(
            id.clone(),
            ClientConn {
                id: id.clone(),
                hostname: hostname.clone(),
                ip: ip.clone(),
                os: os.clone(),
                version,
                group: group.clone(),
                file_port,
                locked,
                unlocked_by: None,
                online: true,
                tx: Some(tx),
                conn_no,
            },
        );
        s.data.known.insert(id.clone(), KnownClient { hostname: hostname.clone(), ip: ip.clone(), os, group });
        s.save();
        s.log(format!("{hostname} ({ip}) bağlandı"));
        s.push_peers();
    }

    thread::spawn(move || {
        for msg in rx {
            if write_frame(&mut writer, &msg).is_err() {
                break;
            }
        }
        let _ = writer.shutdown(Shutdown::Both);
    });

    // Aynı kod bu bilgisayarda yalnızca bir kez kullanılabilir (ekrandan görülüp tekrar girilmesin).
    let mut used_codes: HashSet<(u64, i64)> = HashSet::new();

    while let Ok(msg) = read_frame::<_, ToServer>(&mut reader) {
        let mut s = lock(&shared);
        match msg {
            ToServer::MobileCode { code } => {
                // Hatalı denemeler IP adresine göre tutulur; yeniden bağlanmak sınırı sıfırlamaz.
                let fails = {
                    let list = s.mobile_fails.entry(ip.clone()).or_default();
                    list.retain(|t| t.elapsed() < MOBILE_FAIL_WINDOW);
                    list.len()
                };
                let reply = if fails >= MOBILE_MAX_FAILS {
                    ToClient::MobileCodeResult {
                        ok: false,
                        teacher: None,
                        message: "Çok fazla hatalı kod. Bir dakika sonra tekrar deneyin.".into(),
                    }
                } else {
                    let now = totp::unix_now();
                    let found = s.data.keys.iter().find_map(|k| match &k.kind {
                        KeyKind::Mobile { secret } => totp::verify(secret, &code, now).map(|step| (k.id, step, k.teacher.clone())),
                        _ => None,
                    });
                    match found {
                        Some((kid, step, teacher)) if used_codes.insert((kid, step)) => {
                            s.log(format!("📱 {hostname}: mobil kod kabul edildi — {teacher}"));
                            ToClient::MobileCodeResult { ok: true, teacher: Some(teacher), message: String::new() }
                        }
                        Some(_) => ToClient::MobileCodeResult {
                            ok: false,
                            teacher: None,
                            message: "Bu kod bu bilgisayarda zaten kullanıldı. Yeni kodu bekleyin.".into(),
                        },
                        None => {
                            s.mobile_fails.entry(ip.clone()).or_default().push(Instant::now());
                            s.log(format!("📱 {hostname}: hatalı mobil kod"));
                            ToClient::MobileCodeResult { ok: false, teacher: None, message: "Hatalı veya süresi geçmiş kod!".into() }
                        }
                    }
                };
                if let Some(tx) = s.clients.get(&id).and_then(|c| c.tx.clone()) {
                    let _ = tx.send(reply);
                }
            }
            ToServer::Status { locked, unlocked_by } => {
                let mut changed = None;
                if let Some(c) = s.clients.get_mut(&id) {
                    if c.locked != locked {
                        changed = Some(locked);
                    }
                    c.locked = locked;
                    c.unlocked_by = unlocked_by.clone();
                }
                match changed {
                    Some(true) => s.log(format!("🔒 {hostname} kilitlendi")),
                    Some(false) => s.log(format!(
                        "🔓 {hostname} kilidi açıldı{}",
                        unlocked_by.map(|t| format!(" — {t}")).unwrap_or_default()
                    )),
                    None => s.repaint(),
                }
            }
            ToServer::NotificationAck { id: nid } => {
                let list = s.data.acks.entry(nid).or_default();
                if !list.contains(&hostname) {
                    list.push(hostname.clone());
                }
                s.save();
                s.log(format!("✔ {hostname} bildirimi onayladı (#{nid})"));
            }
            ToServer::Log(text) => s.log(format!("{hostname}: {text}")),
            ToServer::DesktopFrame { width, height, png } => {
                s.desktop_frames.insert(
                    id.clone(),
                    DesktopFrame { width, height, png, error: None },
                );
                s.repaint();
            }
            ToServer::DesktopError(text) => {
                s.desktop_frames.insert(
                    id.clone(),
                    DesktopFrame { error: Some(text), ..DesktopFrame::default() },
                );
                s.log(format!("🖥 {hostname}: ekran yakalama hatası"));
                s.repaint();
            }
            ToServer::Pong | ToServer::Hello { .. } => {}
        }
    }

    let mut s = lock(&shared);
    let mut gone = false;
    if let Some(c) = s.clients.get_mut(&id) {
        if c.conn_no == conn_no {
            c.online = false;
            c.tx = None;
            gone = true;
        }
    }
    if gone {
        s.log(format!("{hostname} bağlantısı koptu"));
        s.push_peers();
    }
}

/// Seçilen dosyaları seçilen istemcilere arka planda gönderir.
pub fn send_files(shared: &SharedRef, targets: Vec<String>, files: Vec<PathBuf>) -> usize {
    let mut started = 0;
    let (secret, jobs) = {
        let mut s = lock(shared);
        let secret = s.data.lab_secret.clone();
        let mut jobs = Vec::new();
        for id in &targets {
            let Some(c) = s.clients.get(id) else { continue };
            if !c.online {
                continue;
            }
            let addr = format!("{}:{}", c.ip, c.file_port);
            let host = c.hostname.clone();
            let mut idxs = Vec::new();
            for f in &files {
                let total = std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
                s.transfers.push(TransferJob {
                    target: host.clone(),
                    file: f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                    sent: 0,
                    total,
                    status: TStatus::Running,
                });
                idxs.push((s.transfers.len() - 1, f.clone()));
            }
            jobs.push((addr, idxs));
        }
        (secret, jobs)
    };
    for (addr, idxs) in jobs {
        started += 1;
        let sh = shared.clone();
        let secret = secret.clone();
        thread::spawn(move || {
            for (idx, path) in idxs {
                let mut last = std::time::Instant::now();
                let res = transfer::send_file(&addr, lab_common::CLIENT_FILE_PORT, &secret, "Öğretmen", &path, |sent, total| {
                    if last.elapsed() > Duration::from_millis(100) || sent == total {
                        last = std::time::Instant::now();
                        let mut s = lock(&sh);
                        if let Some(j) = s.transfers.get_mut(idx) {
                            j.sent = sent;
                            j.total = total;
                        }
                        s.repaint();
                    }
                });
                let mut s = lock(&sh);
                if let Some(j) = s.transfers.get_mut(idx) {
                    j.status = match res {
                        Ok(()) => TStatus::Done,
                        Err(e) => TStatus::Failed(e),
                    };
                }
                s.repaint();
            }
        });
    }
    started
}
