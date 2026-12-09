//! Mobil bulut köprüsünün panel tarafı (Firebase Realtime Database; bkz. [`lab_common::bulut`]).
//!
//! Öğrenci bilgisayarları telefon komutlarını panel olmadan da uygular. Panel açıkken:
//! - her mobil anahtara okulun ortak anahtarlarını yazar (`anahtarlar/{no}`),
//! - yönetici telefonları için ayarların ve listelerin anlık görüntüsünü yayınlar (`durum/yonetici`),
//! - telefonlardan gelen kalıcı işlemleri (`olay/islemler`) kendi verisine işler; böylece panel
//!   kapalıyken yapılan değişiklikler de kaybolmaz ve sonraki paketlerle tüm bilgisayarlara gider,
//! - eski komutları, işlemleri ve yarım kalan yüklemeleri temizler.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use lab_common::b64;
use lab_common::bulut::*;
use lab_common::models::*;
use lab_common::totp;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::state::{lock, Shared, SharedRef};

/// Yönetici durumu en fazla bu sıklıkla yazılır.
const STATE_MIN_INTERVAL: Duration = Duration::from_secs(15);

/// Diskte saklanan bulut ayarları (`yonetim.json`).
#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct BulutConfig {
    /// Köprü açık
    pub enabled: bool,
    /// Okul kimliği (QR kodlarına ve bilgisayarlara gider)
    pub school_id: String,
    /// Ortak anahtarlar (base64): öğretmen/okul (`kt`) ve yönetici (`ka`)
    pub teacher_key: String,
    pub admin_key: String,
    /// Önceki ortak anahtarlar (yenilemeden önce yüklenen medya parçaları için)
    pub old_teacher_keys: Vec<String>,
    /// Ortak anahtarların verildiği mobil anahtarlar: no -> yönetici mi
    pub published: BTreeMap<u64, bool>,
    /// Panelin uyguladığı son işlem kimliği
    pub son: String,
}

impl BulutConfig {
    /// Okul kimliğini ve ortak anahtarları gerekirse üretir; değişiklik olduysa `true`.
    pub fn ensure_ids(&mut self) -> bool {
        let mut changed = false;
        if self.school_id.is_empty() {
            self.school_id = new_school_id();
            changed = true;
        }
        for k in [&mut self.teacher_key, &mut self.admin_key] {
            if decode_key(k).is_none() {
                *k = b64::encode(&random_key());
                changed = true;
            }
        }
        changed
    }

    /// QR koduna yazılacak bulut bilgisi.
    pub fn cloud_ref(&self, key_id: u64, admin: bool) -> Option<totp::CloudRef<'_>> {
        (!self.school_id.is_empty()).then_some(totp::CloudRef { school_id: &self.school_id, key_id, admin })
    }

    /// Öğrenci bilgisayarına giden bulut bilgisi (köprü kapalıysa yok).
    pub fn for_bundle(&self) -> Option<BundleCloud> {
        (self.enabled && !self.school_id.is_empty()).then(|| BundleCloud {
            sid: self.school_id.clone(),
            kt: self.teacher_key.clone(),
            son: self.son.clone(),
        })
    }
}

/// Panelde gösterilen çalışma durumu.
#[derive(Clone, Default)]
pub struct Status {
    pub last_ok: Option<DateTime<Local>>,
    pub error: Option<String>,
    pub applied: u64,
    pub last_change: Option<String>,
}

static STATUS: Mutex<Status> = Mutex::new(Status { last_ok: None, error: None, applied: 0, last_change: None });

pub fn status() -> Status {
    STATUS.lock().map(|s| s.clone()).unwrap_or_default()
}

fn set_status(f: impl FnOnce(&mut Status)) {
    if let Ok(mut s) = STATUS.lock() {
        f(&mut s);
    }
}

pub fn start(sh: SharedRef) {
    {
        let sh = sh.clone();
        thread::spawn(move || {
            let mut p = Publisher::default();
            loop {
                let wait = p.step(&sh);
                thread::sleep(wait);
            }
        });
    }
    thread::spawn(move || listen_loop(sh));
}

// ---------------------------------------------------------------- Yayınlama

#[derive(Default)]
struct Publisher {
    sid: String,
    /// Anahtar kayıtları en son bu anahtar kümesi ve ortak anahtarlarla yazıldı
    keys_written: Option<(BTreeMap<u64, bool>, String, String)>,
    /// Silinecek anahtar kayıtları
    to_delete: Vec<u64>,
    /// Yönetici durumunun özeti ve yazılma zamanı
    written: Option<(String, Instant)>,
    last_cleanup: Option<Instant>,
}

impl Publisher {
    fn step(&mut self, sh: &SharedRef) -> Duration {
        let (cfg, keys, admin_state, panel_id) = {
            let mut s = lock(sh);
            if !s.data.bulut.enabled {
                drop(s);
                self.disable(sh);
                return Duration::from_secs(10);
            }
            if s.data.bulut.ensure_ids() {
                s.save();
            }
            self.rotate_if_needed(&mut s);
            let keys: BTreeMap<u64, (String, String, bool)> = s
                .data
                .keys
                .iter()
                .filter_map(|k| match &k.kind {
                    KeyKind::Mobile { secret } => Some((k.id, (k.teacher.clone(), secret.clone(), k.admin))),
                    _ => None,
                })
                .collect();
            (s.data.bulut.clone(), keys, admin_state(&s), s.panel_id.clone())
        };
        if self.sid != cfg.school_id {
            self.sid = cfg.school_id.clone();
            self.keys_written = None;
            self.written = None;
        }
        let db = Rtdb::new(&cfg.school_id);
        match self.publish(&db, &cfg, &keys, &admin_state, &panel_id) {
            Ok(()) => {
                set_status(|st| {
                    st.last_ok = Some(Local::now());
                    st.error = None;
                });
                Duration::from_secs(10)
            }
            Err(e) => {
                set_status(|st| st.error = Some(e));
                Duration::from_secs(30)
            }
        }
    }

    /// Bir mobil anahtar silindiyse ya da yöneticilikten çıktıysa ortak anahtarlar yenilenir; böylece
    /// eski anahtarın sahibi bundan sonraki durumları okuyamaz.
    fn rotate_if_needed(&mut self, s: &mut Shared) {
        let current: BTreeMap<u64, bool> =
            s.data.keys.iter().filter(|k| matches!(k.kind, KeyKind::Mobile { .. })).map(|k| (k.id, k.admin)).collect();
        let cfg = &mut s.data.bulut;
        if cfg.published == current {
            return;
        }
        let removed: Vec<u64> = cfg.published.keys().filter(|id| !current.contains_key(id)).copied().collect();
        let admin_lost = cfg.published.iter().any(|(id, a)| *a && current.get(id) != Some(&true));
        if !removed.is_empty() {
            let old = std::mem::replace(&mut cfg.teacher_key, b64::encode(&random_key()));
            cfg.old_teacher_keys.insert(0, old);
            cfg.old_teacher_keys.truncate(3);
        }
        if !removed.is_empty() || admin_lost {
            cfg.admin_key = b64::encode(&random_key());
        }
        cfg.published = current;
        self.to_delete.extend(removed);
        if cfg.enabled {
            // Bilgisayarlar yeni ortak anahtarı alsın.
            s.save();
            s.push_bundles();
        } else {
            s.save();
        }
    }

    fn publish(
        &mut self,
        db: &Rtdb,
        cfg: &BulutConfig,
        keys: &BTreeMap<u64, (String, String, bool)>,
        admin: &Value,
        panel_id: &lab_common::sign::Identity,
    ) -> Result<(), String> {
        let sid = &cfg.school_id;
        let akey = decode_key(&cfg.admin_key).ok_or("yönetici anahtarı bozuk")?;

        // 1. Her mobil anahtara ortak anahtarlar
        let current: BTreeMap<u64, bool> = keys.iter().map(|(id, (_, _, a))| (*id, *a)).collect();
        let mark = (current.clone(), cfg.teacher_key.clone(), cfg.admin_key.clone());
        if self.keys_written.as_ref() != Some(&mark) {
            // Önce imzalı geçerli anahtar listesi: silinen / yöneticilikten çıkarılan anahtarın komutlarını
            // ve kodlarını panele bağlı olmayan bilgisayarlar da hemen reddeder.
            let list = GecerliAnahtarlar { t: Local::now().timestamp(), anahtarlar: current.iter().map(|(k, a)| (*k, *a)).collect() };
            db.put("olay/gecerli", &ImzaliListe::sign(panel_id, sid, &list))?;
            for (id, (teacher, secret, is_admin)) in keys {
                let rec = AnahtarKaydi {
                    t: cfg.teacher_key.clone(),
                    a: is_admin.then(|| cfg.admin_key.clone()),
                    y: *is_admin,
                    ad: teacher.clone(),
                };
                let no = id.to_string();
                db.put(&format!("anahtarlar/{no}"), &Kayit::seal(&no, &key_from_secret(secret), &aad("anahtar", sid, &no), &rec))?;
            }
            self.keys_written = Some(mark);
            self.written = None;
        }
        while let Some(id) = self.to_delete.last().copied() {
            db.delete(&format!("anahtarlar/{id}"))?;
            self.to_delete.pop();
        }

        // 2. Yönetici durumu (değiştiyse, en fazla 15 saniyede bir)
        let hash = lab_common::crypto::sha256_hex(admin.to_string().as_bytes());
        let due = match &self.written {
            None => true,
            Some((h, t)) => *h != hash && t.elapsed() >= STATE_MIN_INTERVAL,
        };
        if due {
            let mut v = admin.clone();
            v["zaman"] = json!(Local::now().format("%d.%m.%Y %H:%M:%S").to_string());
            db.put("durum/yonetici", &Kayit::seal("", &akey, &aad("durum", sid, "yonetici"), &v))?;
            self.written = Some((hash, Instant::now()));
        }

        // 3. Saatte bir temizlik: eski komutlar, işlemler ve yarım kalan yüklemeler
        if self.last_cleanup.is_none_or(|t| t.elapsed() > Duration::from_secs(3600)) {
            let now_ms = Local::now().timestamp_millis();
            let old = |id: &str, max_secs: i64| id_time_ms(id).is_none_or(|t| now_ms - t > max_secs * 1000);
            for id in db.keys("olay/komutlar")? {
                if old(&id, 600) {
                    db.delete(&format!("olay/komutlar/{id}"))?;
                }
            }
            for id in db.keys("olay/islemler")? {
                if old(&id, LOG_KEEP_DAYS * 86400) {
                    db.delete(&format!("olay/islemler/{id}"))?;
                }
            }
            for id in db.keys("parcalar")? {
                if old(&id, 7 * 86400) {
                    db.delete(&format!("parcalar/{id}"))?;
                }
            }
            self.last_cleanup = Some(Instant::now());
        }
        Ok(())
    }

    /// Köprü kapatıldı: Firebase'deki anahtar ve durum kayıtları silinir.
    fn disable(&mut self, sh: &SharedRef) {
        let (sid, published) = {
            let s = lock(sh);
            (s.data.bulut.school_id.clone(), s.data.bulut.published.clone())
        };
        if published.is_empty() || sid.is_empty() {
            return;
        }
        let db = Rtdb::new(&sid);
        let mut res = Ok(());
        for id in published.keys().chain(self.to_delete.iter()) {
            res = res.and_then(|_| db.delete(&format!("anahtarlar/{id}")));
        }
        // Kurallar yalnızca tek tek kayıtların silinmesine izin verir.
        res = res.and_then(|_| db.delete("durum/yonetici"));
        match res {
            Ok(()) => {
                let mut s = lock(sh);
                s.data.bulut.published.clear();
                // Yeniden açıldığında eski telefonlar eski ortak anahtarla okuyamasın.
                s.data.bulut.teacher_key.clear();
                s.data.bulut.admin_key.clear();
                s.save();
                s.push_bundles();
                self.to_delete.clear();
                self.keys_written = None;
                self.written = None;
                set_status(|st| st.error = None);
            }
            Err(e) => set_status(|st| st.error = Some(e)),
        }
    }
}

/// Yönetici telefonlarının gördüğü durum: paneldeki ayarlar ve listeler.
fn admin_state(s: &Shared) -> Value {
    let computers: Vec<Value> = s
        .clients
        .values()
        .map(|c| json!({ "no": c.id, "ad": c.hostname, "grup": c.group, "acik": c.online, "kilitli": c.locked, "surum": c.version }))
        .collect();
    let keys: Vec<Value> = s
        .data
        .keys
        .iter()
        .map(|k| {
            json!({
                "no": k.id, "ad": k.teacher, "tur": k.kind_label(),
                "mobil": matches!(k.kind, KeyKind::Mobile { .. }), "yonetici": k.admin,
                "olusturma": k.created.format("%d.%m.%Y").to_string(),
            })
        })
        .collect();
    let acks: BTreeMap<String, &Vec<String>> = s.data.acks.iter().map(|(k, v)| (k.to_string(), v)).collect();
    json!({
        "panel": lab_common::VERSION,
        "son": s.data.bulut.son,
        "okul": s.data.school.name,
        "gruplar_hepsi": s.all_groups(),
        "bilgisayarlar": computers,
        "okul_bilgi": s.data.school,
        "dersler": s.data.lessons,
        "ayarlar": s.data.settings,
        "gruplar": s.data.groups,
        // Biçimli içerik (gömülü resimler) buluta gönderilmez; telefon başlığı ve düz metni gösterir.
        "duyurular": s.data.announcements.iter().map(|a| lab_common::models::Announcement { html: String::new(), ..a.clone() }).collect::<Vec<_>>(),
        "bildirimler": s.data.notifications,
        "onaylar": acks,
        "medya": s.data.media,
        "anahtarlar": keys,
    })
}

// ---------------------------------------------------------------- İşlem günlüğü

/// İşlem günlüğünü canlı dinler; yeni işlemleri panelin verisine işler.
fn listen_loop(sh: SharedRef) {
    loop {
        let (enabled, sid) = {
            let s = lock(&sh);
            (s.data.bulut.enabled, s.data.bulut.school_id.clone())
        };
        if !enabled || sid.is_empty() {
            thread::sleep(Duration::from_secs(10));
            continue;
        }
        let db = Rtdb::new(&sid);
        let mut tree = Value::Null;
        let res = db.stream("olay/islemler", |event, path, data| {
            apply_event(&mut tree, event, path, data);
            let still = {
                let s = lock(&sh);
                s.data.bulut.enabled && s.data.bulut.school_id == sid
            };
            if still {
                process_log(&sh, &db, &sid, &tree);
            }
            still
        });
        if let Err(e) = res {
            set_status(|st| st.error = Some(e));
            thread::sleep(Duration::from_secs(15));
        }
    }
}

/// Henüz uygulanmamış işlemleri sırayla uygular.
fn process_log(sh: &SharedRef, db: &Rtdb, sid: &str, tree: &Value) {
    let Some(entries) = tree.as_object() else { return };
    let son = lock(sh).data.bulut.son.clone();
    let mut ids: Vec<&String> = entries.keys().filter(|id| id.as_str() > son.as_str()).collect();
    ids.sort();
    if ids.is_empty() {
        return;
    }
    for id in ids {
        let rec: Option<Kayit> = serde_json::from_value(entries[id].clone()).ok();
        let msg = match rec {
            Some(rec) => apply_record(sh, db, sid, id, &rec),
            None => "geçersiz kayıt atlandı".into(),
        };
        let mut s = lock(sh);
        s.data.bulut.son = id.clone();
        s.save();
        s.log(format!("📱 {msg}"));
        set_status(|st| {
            st.applied += 1;
            st.last_change = Some(format!("{} — {msg}", Local::now().format("%H:%M")));
        });
    }
    lock(sh).push_bundles();
}

/// Bir işlem kaydını doğrular ve uygular; günlüğe yazılacak metni döndürür.
fn apply_record(sh: &SharedRef, db: &Rtdb, sid: &str, id: &str, rec: &Kayit) -> String {
    let Ok(key_id) = rec.k.parse::<u64>() else { return "anahtar numarası olmayan işlem atlandı".into() };
    let found = {
        let s = lock(sh);
        s.data.keys.iter().find(|k| k.id == key_id).and_then(|k| match &k.kind {
            KeyKind::Mobile { secret } => Some((k.teacher.clone(), secret.clone(), k.admin)),
            _ => None,
        })
    };
    let Some((who, secret, admin)) = found else { return format!("bilinmeyen anahtardan (#{key_id}) işlem atlandı") };
    let kayit: IslemKaydi = match rec.open(&key_from_secret(&secret), &aad("islem", sid, id)) {
        Ok(k) => k,
        Err(e) => return format!("{who}: işlem doğrulanamadı ({e})"),
    };
    if !admin && !kayit.islem.teacher_allowed() {
        return format!("{who}: yönetici olmayan anahtarın işlemi reddedildi");
    }
    match apply_islem(sh, db, sid, key_id, kayit.islem) {
        Ok(what) => format!("{who} (telefon): {what}"),
        Err(e) => format!("{who} (telefon): uygulanamadı — {e}"),
    }
}

fn apply_islem(sh: &SharedRef, db: &Rtdb, sid: &str, sender: u64, islem: Islem) -> Result<String, String> {
    if let Islem::MedyaEkle { medya, yukleme, parca, ozet } = &islem {
        return add_media(sh, db, sid, medya, yukleme, *parca, ozet);
    }
    if let Islem::DosyaGonder { ad, boyut, gruplar, yukleme, parca, ozet, tahta } = &islem {
        let file = SentFile { ad, boyut: *boyut, gruplar, yukleme, parca: *parca, ozet, tahta: tahta.as_deref() };
        return send_file(sh, db, sid, &file);
    }
    if let Islem::MedyaSil { no } = islem {
        let title = lock(sh).data.media.iter().find(|m| m.id == no).map(|m| m.title.clone());
        crate::media::remove(sh, no);
        return Ok(format!("medya silindi: {}", title.unwrap_or_default()));
    }
    let mut s = lock(sh);
    let what = match islem {
        Islem::Okul { okul } => {
            s.data.school = okul;
            "okul bilgileri güncellendi".to_string()
        }
        Islem::DersSaatleri { mut dersler } => {
            if dersler.iter().any(|l| l.start_min >= l.end_min || l.end_min >= 24 * 60) {
                return Err("ders saatleri geçersiz".into());
            }
            dersler.sort_by_key(|l| l.start_min);
            s.data.lessons = dersler;
            s.data.lessons_initialized = true;
            "ders saatleri güncellendi".into()
        }
        Islem::Ayarlar { ayarlar } => {
            s.data.settings = ayarlar;
            "ayarlar güncellendi".into()
        }
        Islem::Gruplar { gruplar } => {
            s.data.groups = clean_groups(&gruplar);
            "gruplar güncellendi".into()
        }
        Islem::DuyuruEkle { mut duyuru } => {
            duyuru.groups = clean_groups(&duyuru.groups);
            // Biçimli içerik yalnızca süzülmüş hâliyle saklanır (istemci de ayrıca süzer).
            if !duyuru.html.is_empty() {
                duyuru.html = lab_common::html::sanitize(&duyuru.html);
                if duyuru.html.len() > lab_common::html::MAX_HTML_BYTES {
                    duyuru.html.clear();
                }
            }
            let t = duyuru.title.clone();
            // Aynı numaralı duyuru varsa sırası korunarak güncellenir.
            match s.data.announcements.iter_mut().find(|a| a.id == duyuru.id) {
                Some(a) => *a = duyuru,
                None => s.data.announcements.push(duyuru),
            }
            format!("duyuru eklendi: {t}")
        }
        Islem::DuyuruSil { no } => {
            s.data.announcements.retain(|a| a.id != no);
            "duyuru silindi".into()
        }
        Islem::BildirimEkle { mut bildirim } => {
            bildirim.groups = clean_groups(&bildirim.groups);
            s.data.notifications.retain(|n| n.id != bildirim.id);
            let t = bildirim.title.clone();
            s.data.notifications.push(bildirim);
            format!("bildirim eklendi: {t}")
        }
        Islem::BildirimSil { no } => {
            s.data.notifications.retain(|n| n.id != no);
            s.data.acks.remove(&no);
            "bildirim silindi".into()
        }
        Islem::MedyaDuzenle { no, etkin, sure, gruplar } => {
            let Some(m) = s.data.media.iter_mut().find(|m| m.id == no) else { return Err("medya bulunamadı".into()) };
            if let Some(e) = etkin {
                m.enabled = e;
            }
            if let Some(x) = sure {
                m.seconds = x.clamp(1, 3600);
            }
            if let Some(g) = gruplar {
                m.groups = clean_groups(&g);
            }
            format!("medya güncellendi: {}", m.title)
        }
        Islem::MedyaSira { sira } => {
            s.data.media.sort_by_key(|m| sira.iter().position(|id| *id == m.id).unwrap_or(usize::MAX));
            "medya sırası değişti".into()
        }
        Islem::AnahtarEkle { no, ogretmen, anahtar, yonetici } => {
            // Telefondan yalnızca öğretmen anahtarı eklenebilir; yönetici anahtarını panel oluşturur.
            if yonetici {
                return Err("yönetici anahtarı telefondan eklenemez (yalnızca yönetim panelinden)".into());
            }
            let secret = totp::normalize_secret(&anahtar);
            if secret.len() != 16 || s.data.keys.iter().any(|k| k.id == no) {
                return Err("anahtar geçersiz ya da zaten var".into());
            }
            s.data.keys.push(KeyEntry {
                id: no,
                teacher: ogretmen.trim().into(),
                kind: KeyKind::Mobile { secret: totp::format_secret(&secret) },
                created: Local::now().naive_local(),
                admin: false,
            });
            format!("öğretmen anahtarı eklendi: {}", ogretmen.trim())
        }
        Islem::AnahtarSil { no } => {
            if no == sender {
                return Err("kendi anahtarını silemez".into());
            }
            // Telefondan yalnızca öğretmen anahtarları silinebilir.
            if s.data.keys.iter().any(|k| k.id == no && k.admin) {
                return Err("yönetici anahtarı telefondan silinemez (yalnızca yönetim panelinden)".into());
            }
            s.data.keys.retain(|k| k.id != no);
            "anahtar silindi".into()
        }
        Islem::MedyaEkle { .. } | Islem::MedyaSil { .. } | Islem::DosyaGonder { .. } => unreachable!(),
    };
    s.save();
    Ok(what)
}

/// Telefondan sınıflara gönderilen dosya.
struct SentFile<'a> {
    ad: &'a str,
    boyut: u64,
    gruplar: &'a [String],
    yukleme: &'a str,
    parca: u32,
    ozet: &'a str,
    tahta: Option<&'a str>,
}

/// Drive'da dosyanın konacağı klasörler: tüm sınıflara gidiyorsa "Tüm Sınıflar", değilse her
/// sınıfın kendi klasörü. Klasörü olmayan sınıflar ikinci listede döner.
fn file_folders<'a>(folders: &'a [crate::drive::DriveFolder], gruplar: &[String]) -> (Vec<&'a crate::drive::DriveFolder>, Vec<String>) {
    if gruplar.is_empty() {
        return (folders.iter().filter(|f| f.groups.is_empty()).take(1).collect(), Vec::new());
    }
    let mut found: Vec<&crate::drive::DriveFolder> = Vec::new();
    let mut missing = Vec::new();
    for g in gruplar {
        let f = folders.iter().find(|f| f.groups.iter().any(|x| x.trim().eq_ignore_ascii_case(g.trim())));
        match f {
            Some(f) if !found.iter().any(|x| x.id == f.id) => found.push(f),
            Some(_) => {}
            None => missing.push(g.clone()),
        }
    }
    (found, missing)
}

/// Telefonun gönderdiği dosya: öğrenci bilgisayarları buluttan zaten indirir; panel dosyayı
/// sınıfların Google Drive klasörlerine de koyar (sonradan açılan bilgisayarlar ve öğretmenler için).
fn send_file(sh: &SharedRef, db: &Rtdb, sid: &str, f: &SentFile<'_>) -> Result<String, String> {
    Islem::check_file(f.ad, f.boyut, f.yukleme, f.parca)?;
    let name = Islem::file_name(f.ad);
    let target = if f.gruplar.is_empty() { "tüm sınıflar".to_string() } else { f.gruplar.join(", ") };
    let from = f.tahta.filter(|t| !t.is_empty()).map(|t| format!(" ({t} tahtasından)")).unwrap_or_default();
    let cfg = lock(sh).data.drive.clone();
    if !(cfg.enabled && cfg.connected()) {
        return Ok(format!("dosya gönderildi{from}: {name} → {target} (Google Drive bağlı değil; bilgisayarlar buluttan indirir)"));
    }
    let (folders, missing) = file_folders(&cfg.folders, f.gruplar);
    if folders.is_empty() {
        return Ok(format!("dosya gönderildi{from}: {name} → {target} (Drive'da bu sınıfların klasörü yok)"));
    }
    let keys: Vec<[u8; 32]> = {
        let s = lock(sh);
        std::iter::once(&s.data.bulut.teacher_key).chain(&s.data.bulut.old_teacher_keys).filter_map(|k| decode_key(k)).collect()
    };
    let data = download_parts(db, sid, &keys, f.boyut, f.yukleme, f.parca, f.ozet)?;
    let mut api = crate::drive::DriveApi::new(&cfg);
    let mut put = Vec::new();
    for folder in folders {
        api.put_file(&folder.id, &name, &data).map_err(|e| format!("{} klasörüne konamadı: {e}", folder.name))?;
        put.push(folder.name.clone());
    }
    lock(sh).drive_status.sync_now = true;
    let mut msg = format!("dosya gönderildi{from}: {name} → Drive: {}", put.join(", "));
    if !missing.is_empty() {
        msg.push_str(&format!(" (Drive klasörü olmayan sınıflar: {})", missing.join(", ")));
    }
    Ok(msg)
}

/// Telefonun parça parça yüklediği resim / videoyu indirir, doğrular ve kilit ekranı medyasına ekler.
fn add_media(sh: &SharedRef, db: &Rtdb, sid: &str, medya: &MediaItem, upload: &str, parts: u32, digest: &str) -> Result<String, String> {
    let item = Islem::media_item(medya);
    if lock(sh).data.media.iter().any(|m| m.id == item.id) {
        return Ok(format!("medya zaten var: {}", item.title));
    }
    let keys: Vec<[u8; 32]> = {
        let s = lock(sh);
        std::iter::once(&s.data.bulut.teacher_key).chain(&s.data.bulut.old_teacher_keys).filter_map(|k| decode_key(k)).collect()
    };
    let data = download_upload(db, sid, &keys, &item, upload, parts, digest)?;
    let dir = lab_common::util::media_source_dir();
    let tmp = dir.join(format!("{}.yaziliyor", item.file));
    std::fs::write(&tmp, &data).and_then(|_| std::fs::rename(&tmp, dir.join(&item.file))).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("kaydedilemedi: {e}")
    })?;
    let title = item.title.clone();
    let mut s = lock(sh);
    s.data.media.retain(|m| m.id != item.id);
    s.data.media.push(item);
    s.save();
    Ok(format!("kilit ekranı medyası eklendi: {title}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::DriveFolder;

    fn folder(id: &str, groups: &[&str]) -> DriveFolder {
        DriveFolder { id: id.into(), name: id.into(), groups: groups.iter().map(|g| g.to_string()).collect(), files: Vec::new() }
    }

    #[test]
    fn file_goes_to_class_folders() {
        let folders = [folder("tum", &[]), folder("10a", &["10-A"]), folder("11b", &["11-B"])];
        let (f, missing) = file_folders(&folders, &[]);
        assert_eq!(f.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["tum"]);
        assert!(missing.is_empty());
        let (f, missing) = file_folders(&folders, &["10-a".into(), "11-B".into(), "12-C".into()]);
        assert_eq!(f.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["10a", "11b"]);
        assert_eq!(missing, ["12-C"]);
    }
}
