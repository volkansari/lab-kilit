//! Mobil bulut (bkz. [`lab_common::bulut`]): telefonların komut ve değişikliklerini yönetim paneli
//! kapalıyken de doğrudan uygular ve bu bilgisayarın durumunu telefonlara bildirir.
//!
//! - `olay` düğümü canlı dinlenir (SSE). Kayıtları Lab Kilit servisi mobil anahtarlarla doğrular.
//! - Panelin imzaladığı geçerli anahtar listesi (`olay/gecerli`) servise iletilir: panelde silinen
//!   anahtarın komutları ve kodları, bilgisayar panele bağlı olmasa da hemen reddedilir.
//! - Anlık komutlar (kilitle, kilidi aç, mesaj, zil, güç, uyandır) son birkaç dakikadansa uygulanır.
//! - Yöneticinin kalıcı değişiklikleri (duyuru, medya, ayarlar…) paketin üzerine işlenir; panel
//!   açılıp bunları kendi verisine aldığında (`bulut.son`) yeni paketle zaten gelirler.
//! - Durum (`bilgisayarlar/{kimlik}`) değişince ve 5 dakikada bir okulun ortak anahtarıyla yazılır.

use std::collections::HashSet;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use lab_common::bulut::{
    aad, apply_event, decode_key, download_upload, id_time_ms, BilgisayarDurumu, ImzaliListe, Islem, IslemKaydi, Istek, Kayit, Komut, Rtdb,
    COMMAND_WINDOW_SECS,
};
use lab_common::models::{BundleCloud, MediaItem};
use lab_common::totp::unix_now;
use lab_common::VERSION;
use serde_json::Value;

use super::{lock, show_message, wake, AgentRef};
use crate::servis::{self, SvcReq, SvcResp};

/// Durum en geç bu aralıkla yenilenir (telefon 7 dakikadır yazılmamışsa kapalı sayar).
const STATUS_EVERY: Duration = Duration::from_secs(5 * 60);

pub fn start(me: &AgentRef) {
    let m = me.clone();
    thread::spawn(move || listen_loop(m));
    let m = me.clone();
    thread::spawn(move || status_loop(m));
}

fn cloud(me: &AgentRef) -> Option<BundleCloud> {
    lock(me).cfg.bundle.as_ref().and_then(|b| b.bulut.clone()).filter(|c| !c.sid.is_empty())
}

fn listen_loop(me: AgentRef) {
    let mut seen: HashSet<String> = HashSet::new();
    let mut keylist: Option<Value> = None;
    let mut last_sid = String::new();
    loop {
        let Some(c) = cloud(&me) else {
            thread::sleep(Duration::from_secs(15));
            continue;
        };
        let sid = c.sid;
        if sid != last_sid {
            // Başka okul / köprü yeniden açıldı: eski kayıtlar geçersiz.
            seen.clear();
            keylist = None;
            lock(&me).cloud_ops.clear();
            last_sid = sid.clone();
        }
        let db = Rtdb::new(&sid);
        let mut tree = Value::Null;
        let res = db.stream("olay", |event, path, data| {
            apply_event(&mut tree, event, path, data);
            if cloud(&me).is_none_or(|c| c.sid != sid) {
                return false;
            }
            forward_keylist(&sid, &tree, &mut keylist);
            process(&me, &sid, &tree, &mut seen);
            true
        });
        if let Err(e) = res {
            eprintln!("[lab-istemci] Mobil bulut bağlantısı: {e}");
            thread::sleep(Duration::from_secs(20));
        }
    }
}

/// Panelin imzalı geçerli anahtar listesi değiştiyse servise iletir (servis imzayı doğrular).
/// Komutlardan önce çalışır: silinen anahtarın aynı anda gelen komutu da reddedilir.
fn forward_keylist(sid: &str, tree: &Value, last: &mut Option<Value>) {
    let Some(v) = tree.get("gecerli") else { return };
    if last.as_ref() == Some(v) {
        return;
    }
    let Ok(list) = serde_json::from_value::<ImzaliListe>(v.clone()) else {
        *last = Some(v.clone());
        return;
    };
    match servis::call(&SvcReq::CloudKeys { sid: sid.into(), list }) {
        Ok(SvcResp::Ok) => *last = Some(v.clone()),
        Ok(SvcResp::Error(e)) => {
            eprintln!("[lab-istemci] Buluttaki anahtar listesi reddedildi: {e}");
            *last = Some(v.clone());
        }
        // Servise ulaşılamadı: sonraki olayda yeniden denenir.
        _ => {}
    }
}

enum Opened {
    Ok { teacher: String, admin: bool, plain: Vec<u8> },
    Rejected(String),
    /// Servise ulaşılamadı: sonra yeniden denenir.
    NoService,
}

fn open(sid: &str, kind: &str, id: &str, v: &Value) -> Opened {
    let Ok(rec) = serde_json::from_value::<Kayit>(v.clone()) else { return Opened::Rejected("bozuk kayıt".into()) };
    let req = SvcReq::CloudOpen { sid: sid.into(), kind: kind.into(), id: id.into(), rec };
    match servis::call(&req) {
        Ok(SvcResp::CloudOpened { teacher, admin, plain, .. }) => Opened::Ok { teacher, admin, plain },
        Ok(SvcResp::Error(e)) => Opened::Rejected(e),
        Ok(_) | Err(_) => Opened::NoService,
    }
}

/// Akıştaki yeni komut ve işlemleri doğrulayıp uygular.
fn process(me: &AgentRef, sid: &str, tree: &Value, seen: &mut HashSet<String>) {
    let now = unix_now();
    let empty = serde_json::Map::new();
    let cmds = tree.get("komutlar").and_then(Value::as_object).unwrap_or(&empty);
    let ops = tree.get("islemler").and_then(Value::as_object).unwrap_or(&empty);

    let mut ids: Vec<&String> = cmds.keys().filter(|id| !seen.contains(*id)).collect();
    ids.sort();
    for id in ids {
        let fresh = id_time_ms(id).is_some_and(|t| (now * 1000 - t).abs() <= COMMAND_WINDOW_SECS * 1000);
        if !fresh {
            seen.insert(id.clone());
            continue;
        }
        match open(sid, "komut", id, &cmds[id]) {
            Opened::Ok { teacher, admin, plain } => {
                seen.insert(id.clone());
                match serde_json::from_slice::<Istek>(&plain) {
                    Ok(istek) if (now - istek.t).abs() <= COMMAND_WINDOW_SECS => run_command(me, &teacher, admin, istek.komut),
                    Ok(_) => {}
                    Err(e) => eprintln!("[lab-istemci] Telefon komutu anlaşılamadı ({teacher}): {e}"),
                }
            }
            Opened::Rejected(e) => {
                seen.insert(id.clone());
                lock(me).log(format!("📱 Telefon komutu reddedildi: {e}"));
            }
            Opened::NoService => {}
        }
    }

    let son = cloud(me).map(|c| c.son).unwrap_or_default();
    let mut ids: Vec<&String> = ops.keys().filter(|id| !seen.contains(*id)).collect();
    ids.sort();
    let mut added = Vec::new();
    for id in ids {
        if id.as_str() <= son.as_str() {
            // Panel bunu zaten uygulayıp pakete koydu.
            seen.insert(id.clone());
            continue;
        }
        match open(sid, "islem", id, &ops[id]) {
            Opened::Ok { teacher, admin, plain } => {
                seen.insert(id.clone());
                if !admin {
                    lock(me).log(format!("📱 {teacher}: yönetici olmayan anahtarın değişikliği reddedildi"));
                    continue;
                }
                match serde_json::from_slice::<IslemKaydi>(&plain) {
                    Ok(k) => added.push((id.clone(), teacher, k.islem)),
                    Err(e) => eprintln!("[lab-istemci] Telefon değişikliği anlaşılamadı ({teacher}): {e}"),
                }
            }
            Opened::Rejected(e) => {
                seen.insert(id.clone());
                eprintln!("[lab-istemci] Telefon değişikliği reddedildi: {e}");
            }
            Opened::NoService => {}
        }
    }
    // Silinen kayıtlar unutulur (bellek büyümesin).
    seen.retain(|id| cmds.contains_key(id) || ops.contains_key(id));

    if !added.is_empty() {
        let mut a = lock(me);
        for (id, teacher, islem) in added {
            a.log(format!("📱 {teacher} (telefon): {}", describe(&islem)));
            a.cloud_ops.insert(id, islem);
        }
        if let Some(b) = a.cfg.bundle.clone() {
            a.apply_bundle(b);
        }
        drop(a);
        start_media(me);
    }
}

fn describe(islem: &Islem) -> String {
    match islem {
        Islem::Okul { .. } => "okul bilgileri güncellendi".into(),
        Islem::DersSaatleri { .. } => "ders saatleri güncellendi".into(),
        Islem::Ayarlar { .. } => "ayarlar güncellendi".into(),
        Islem::Gruplar { .. } => "gruplar güncellendi".into(),
        Islem::DuyuruEkle { duyuru } => format!("duyuru: {}", duyuru.title),
        Islem::DuyuruSil { .. } => "duyuru silindi".into(),
        Islem::BildirimEkle { bildirim } => format!("bildirim: {}", bildirim.title),
        Islem::BildirimSil { .. } => "bildirim silindi".into(),
        Islem::MedyaEkle { medya, .. } => format!("kilit ekranı medyası: {}", medya.title),
        Islem::MedyaDuzenle { .. } | Islem::MedyaSira { .. } => "kilit ekranı medyası düzenlendi".into(),
        Islem::MedyaSil { .. } => "kilit ekranı medyası silindi".into(),
        Islem::AnahtarEkle { .. } | Islem::AnahtarSil { .. } => "anahtar değişikliği (panel açılınca uygulanır)".into(),
    }
}

fn run_command(me: &AgentRef, teacher: &str, admin: bool, komut: Komut) {
    let mut a = lock(me);
    if !admin && !komut.teacher_allowed() {
        a.log(format!("📱 {teacher}: öğretmen anahtarı bu komutu gönderemez"));
        return;
    }
    if !komut.targets(&a.cfg.group) {
        return;
    }
    let who = format!("{teacher} (telefon)");
    match komut {
        Komut::Kilitle { .. } => {
            if !a.locked {
                if a.can_unlock_later() {
                    a.set_locked(me, true, None);
                    a.log(format!("🔒 {who} kilitledi"));
                } else {
                    a.log(format!("{who} kilitlemek istedi, ancak kilit açma anahtarı olmadığı için kilitlenmedi"));
                }
            }
        }
        Komut::KilidiAc { .. } => {
            if a.locked {
                a.set_locked(me, false, Some(who.clone()));
                a.log(format!("🔓 Kilit açıldı: {who}"));
            }
        }
        Komut::Mesaj { baslik, metin, .. } => {
            a.log(format!("💬 {who} mesaj gönderdi"));
            show_message(me, a, baslik, metin);
        }
        Komut::Zil { .. } => {
            a.log(format!("🔔 Zil çalındı ({who})"));
            lab_common::bell::play();
        }
        Komut::Guc { islem, .. } => {
            a.log(format!("{} komutu alındı ({who})", islem.label()));
            crate::platform::power(islem);
        }
        Komut::Uyandir { macs } => wake(&a, &macs),
    }
}

// ---------------------------------------------------------------- Medya

static MEDIA_RUNNING: AtomicBool = AtomicBool::new(false);
static MEDIA_AGAIN: AtomicBool = AtomicBool::new(false);

/// Telefonun yüklediği, henüz önbellekte olmayan kilit ekranı medyasını buluttan indirir.
pub fn start_media(me: &AgentRef) {
    if MEDIA_RUNNING.swap(true, Ordering::SeqCst) {
        MEDIA_AGAIN.store(true, Ordering::SeqCst);
        return;
    }
    let me = me.clone();
    thread::spawn(move || {
        loop {
            MEDIA_AGAIN.store(false, Ordering::SeqCst);
            for (item, upload, parts, digest, sid, kt) in media_jobs(&me) {
                let dir = lab_common::util::media_cache_dir();
                let res = Rtdb::new(&sid);
                let res = download_upload(&res, &sid, &[kt], &item, &upload, parts, &digest).and_then(|data| {
                    let path = crate::media_sync::local_path(&dir, &item);
                    let tmp = path.with_extension("bulut-part");
                    fs::write(&tmp, &data).and_then(|_| fs::rename(&tmp, &path)).map_err(|e| {
                        let _ = fs::remove_file(&tmp);
                        e.to_string()
                    })
                });
                let mut a = lock(&me);
                match res {
                    Ok(()) => {
                        a.log(format!("🖼 Kilit ekranı medyası buluttan indirildi: {}", item.title));
                        a.push_lock_state();
                    }
                    Err(e) => a.log(format!("🖼 Buluttan medya indirilemedi ({}): {e}", item.title)),
                }
            }
            if !MEDIA_AGAIN.load(Ordering::SeqCst) {
                break;
            }
        }
        MEDIA_RUNNING.store(false, Ordering::SeqCst);
    });
}

type MediaJob = (MediaItem, String, u32, String, String, [u8; 32]);

fn media_jobs(me: &AgentRef) -> Vec<MediaJob> {
    let a = lock(me);
    let Some(b) = a.cfg.bundle.as_ref() else { return Vec::new() };
    let Some(c) = b.bulut.as_ref() else { return Vec::new() };
    let Some(kt) = decode_key(&c.kt) else { return Vec::new() };
    if !b.settings.show_media {
        return Vec::new();
    }
    let dir = lab_common::util::media_cache_dir();
    a.cloud_ops
        .values()
        .filter_map(|op| match op {
            Islem::MedyaEkle { medya, yukleme, parca, ozet } => {
                let item = b.media.iter().find(|m| m.id == medya.id)?;
                (!crate::media_sync::is_ready(&dir, item))
                    .then(|| (item.clone(), yukleme.clone(), *parca, ozet.clone(), c.sid.clone(), kt))
            }
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------- Durum

fn status_loop(me: AgentRef) {
    // (okul, ortak anahtar, durum, zaman)
    let mut last: Option<(String, String, BilgisayarDurumu, Instant)> = None;
    loop {
        thread::sleep(Duration::from_secs(5));
        let Some(c) = cloud(&me) else {
            last = None;
            continue;
        };
        let Some(kt) = decode_key(&c.kt) else { continue };
        let (cid, durum) = {
            let a = lock(&me);
            let durum = BilgisayarDurumu {
                ad: a.hostname.clone(),
                grup: a.cfg.group.clone(),
                kilitli: a.locked,
                acan: if a.locked { None } else { a.unlocked_by.clone() },
                surum: VERSION.into(),
                nics: a.nics.clone(),
                t: 0,
            };
            (a.cfg.id.clone(), durum)
        };
        let due = last.as_ref().is_none_or(|(sid, k, d, at)| *sid != c.sid || *k != c.kt || *d != durum || at.elapsed() >= STATUS_EVERY);
        if !due {
            continue;
        }
        let rec = BilgisayarDurumu { t: unix_now(), ..durum.clone() };
        let kayit = Kayit::seal("", &kt, &aad("bilgisayar", &c.sid, &cid), &rec);
        match Rtdb::new(&c.sid).put(&format!("bilgisayarlar/{cid}"), &kayit) {
            Ok(()) => last = Some((c.sid, c.kt, durum, Instant::now())),
            Err(e) => {
                eprintln!("[lab-istemci] Mobil bulut durumu yazılamadı: {e}");
                thread::sleep(Duration::from_secs(30));
            }
        }
    }
}
