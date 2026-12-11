//! Mobil bulut köprüsü (Firebase Realtime Database).
//!
//! Öğretmen ve yönetici telefonları (Lab Kilit Mobil) internet üzerinden öğrenci bilgisayarlarını
//! yönetir. **Yönetim panelinin açık olması gerekmez:**
//!
//! - Anlık komutlar ([`Komut`]: kilitle, kilidi aç, mesaj, zil, güç, uyandır) `olay/komutlar` altına
//!   yazılır. Her öğrenci bilgisayarı bu akışı canlı dinler (SSE) ve kendi sınıfına gelen komutu uygular.
//! - Kalıcı değişiklikler ([`Islem`]: duyuru, bildirim, medya, ayarlar, okul, ders saatleri, gruplar,
//!   anahtarlar) `olay/islemler` altındaki günlüğe yazılır. Bilgisayarlar hemen uygular; yönetim paneli
//!   açılınca günlüğü okuyup kendi verisine işler ve sonraki paketlerde (`bulut.son`) bildirir.
//! - Bilgisayarlar durumlarını `bilgisayarlar/{kimlik}` altına yazar; telefonlar sınıfları buradan görür.
//!
//! Firebase yalnızca bir posta kutusudur; her kayıt ChaCha20-Poly1305 ile şifreli ve doğrulanmıştır
//! (biçim `mobil/lib/bulut_sifre.dart` ile aynı):
//!
//! - Okul kimliği (`sid`): panelin ürettiği 128 bit rastgele değer; QR kodla telefona, paketle bilgisayara geçer.
//! - Komut ve işlemler gönderen mobil anahtarın türetilmiş anahtarıyla şifrelenir:
//!   `SHA-256("labkilit-bulut-v1|" + normalize(gizli anahtar))`. Öğrenci bilgisayarında bunları mobil
//!   anahtarları saklayan Lab Kilit servisi doğrular; öğrenci komut uyduramaz.
//! - Bilgisayar durumları ve medya parçaları okulun ortak anahtarıyla (`kt`) şifrelenir. Yönetici
//!   durumu (`durum/yonetici`) yalnızca yöneticilerin bildiği `ka` ile. Ortak anahtarlar telefonlara
//!   `anahtarlar/{no}` altında kendi anahtarlarıyla şifreli verilir; anahtar silinince yenilenir.
//! - Ek doğrulanan veri (AAD): `lk1|<tür>|<sid>|<kimlik>`; bir kayıt başka bir yere taşınamaz.

use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use crate::models::{Announcement, ClientBundle, Lesson, MediaItem, Notification, PowerAction, SchoolInfo, Settings};
use crate::wol::NetIface;

/// Firebase projesi ve Realtime Database adresi (hosting `labkilit.web.app` ayrı projededir).
pub const PROJECT_ID: &str = "labkilit-bulut";
pub const DATABASE_URL: &str = "https://labkilit-bulut-default-rtdb.europe-west1.firebasedatabase.app";

/// Telefondan gönderilebilecek en büyük resim / video ve parça boyutu (şifrelemeden önce).
pub const MAX_UPLOAD: u64 = 25 * 1024 * 1024;
pub const PART_SIZE: u64 = 512 * 1024;
/// Anlık komutun telefonda oluşturulmasından sonra uygulandığı süre (saat farkı dahil).
pub const COMMAND_WINDOW_SECS: i64 = 3 * 60;
/// İşlem günlüğünün saklandığı süre.
pub const LOG_KEEP_DAYS: i64 = 30;
/// Bilgisayar durumunun "çevrimiçi" sayıldığı süre (bilgisayarlar 5 dakikada bir yeniler).
pub const ONLINE_SECS: i64 = 7 * 60;

// ---------------------------------------------------------------- Şifreleme

/// Bir mobil anahtarın gizli değerinden şifreleme anahtarı.
pub fn key_from_secret(secret: &str) -> [u8; 32] {
    let n = crate::totp::normalize_secret(secret);
    crate::crypto::sha256(format!("labkilit-bulut-v1|{n}").as_bytes())
}

/// Ek doğrulanan veri: `lk1|<tür>|<sid>|<kimlik>`
pub fn aad(kind: &str, sid: &str, id: &str) -> String {
    format!("lk1|{kind}|{sid}|{id}")
}

/// Rastgele 32 baytlık anahtar.
pub fn random_key() -> [u8; 32] {
    let mut k = [0u8; 32];
    SystemRandom::new().fill(&mut k).expect("rastgele sayı");
    k
}

/// Yeni okul kimliği: 16 rastgele bayt, base64url (dolgusuz, 22 karakter).
pub fn new_school_id() -> String {
    let mut b = [0u8; 16];
    SystemRandom::new().fill(&mut b).expect("rastgele sayı");
    crate::b64::encode(&b).trim_end_matches('=').replace('+', "-").replace('/', "_")
}

/// Şifreler; (nonce, şifreli veri + 16 bayt etiket) döndürür.
pub fn seal(key: &[u8; 32], aad: &str, plain: &[u8]) -> ([u8; 12], Vec<u8>) {
    let mut nonce = [0u8; 12];
    SystemRandom::new().fill(&mut nonce).expect("rastgele sayı");
    (nonce, seal_with_nonce(key, &nonce, aad, plain))
}

pub fn seal_with_nonce(key: &[u8; 32], nonce: &[u8; 12], aad: &str, plain: &[u8]) -> Vec<u8> {
    let k = LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, key).expect("anahtar uzunluğu"));
    let mut data = plain.to_vec();
    k.seal_in_place_append_tag(Nonce::assume_unique_for_key(*nonce), Aad::from(aad.as_bytes()), &mut data)
        .expect("şifreleme");
    data
}

/// Şifreyi çözer; anahtar, nonce, AAD ya da veri uyuşmazsa hata.
pub fn open(key: &[u8; 32], nonce: &[u8], aad: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| "geçersiz nonce".to_string())?;
    let k = LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, key).expect("anahtar uzunluğu"));
    let mut buf = data.to_vec();
    let plain = k
        .open_in_place(nonce, Aad::from(aad.as_bytes()), &mut buf)
        .map_err(|_| "doğrulanamadı (anahtar yanlış ya da veri değiştirilmiş)".to_string())?;
    Ok(plain.to_vec())
}

/// Base64 ile saklanan 32 baytlık anahtar.
pub fn decode_key(s: &str) -> Option<[u8; 32]> {
    crate::b64::decode(s)?.try_into().ok()
}

/// Veritabanındaki şifreli kayıt: `{ k: anahtar no (ya da boş), n: nonce (base64), v: şifreli JSON (base64) }`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Kayit {
    pub k: String,
    pub n: String,
    pub v: String,
}

impl Kayit {
    pub fn seal(k: &str, key: &[u8; 32], aad: &str, value: &impl Serialize) -> Kayit {
        let plain = serde_json::to_vec(value).unwrap_or_default();
        let (n, v) = seal(key, aad, &plain);
        Kayit { k: k.to_string(), n: crate::b64::encode(&n), v: crate::b64::encode(&v) }
    }

    pub fn open_bytes(&self, key: &[u8; 32], aad: &str) -> Result<Vec<u8>, String> {
        let n = crate::b64::decode(&self.n).ok_or("bozuk kayıt")?;
        let v = crate::b64::decode(&self.v).ok_or("bozuk kayıt")?;
        open(key, &n, aad, &v)
    }

    pub fn open<T: serde::de::DeserializeOwned>(&self, key: &[u8; 32], aad: &str) -> Result<T, String> {
        serde_json::from_slice(&self.open_bytes(key, aad)?).map_err(|e| format!("geçersiz içerik: {e}"))
    }
}

/// Telefonun ürettiği kayıt kimliğinin zamanı (ms). Kimlik: 13 haneli unix ms + rastgele ek;
/// sözlük sırası zaman sırasıdır.
pub fn id_time_ms(id: &str) -> Option<i64> {
    id.get(..13)?.parse().ok()
}

// ---------------------------------------------------------------- Mesajlar

/// Ortak anahtar dağıtımı (`anahtarlar/{no}`, telefonun kendi anahtarıyla şifreli).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AnahtarKaydi {
    /// Okulun ortak anahtarı (base64): bilgisayar durumları, medya parçaları
    pub t: String,
    /// Yönetici anahtarı (yalnızca yöneticilere): `durum/yonetici`
    pub a: Option<String>,
    /// Yönetici mi
    pub y: bool,
    /// Öğretmen adı
    pub ad: String,
}

/// Bir öğrenci bilgisayarının durumu (`bilgisayarlar/{kimlik}`, ortak anahtarla şifreli).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BilgisayarDurumu {
    pub ad: String,
    pub grup: String,
    pub kilitli: bool,
    pub acan: Option<String>,
    pub surum: String,
    /// Ağ kartları (telefon "uyandır" komutuna MAC adreslerini ekler)
    pub nics: Vec<NetIface>,
    /// Yazılma zamanı (unix saniye); eskiyse bilgisayar kapalı sayılır
    pub t: i64,
}

/// Panelin imzaladığı geçerli mobil anahtar listesi (`olay/gecerli`): `(no, yönetici mi)`.
/// Panele bağlı olmayan öğrenci bilgisayarları da silinen ya da yöneticilikten çıkarılan bir
/// anahtarın komutlarını ve kodlarını hemen reddeder.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct GecerliAnahtarlar {
    /// İmza zamanı (unix saniye); servis yalnızca daha yeni listeyi kabul eder.
    pub t: i64,
    pub anahtarlar: Vec<(u64, bool)>,
}

/// Veritabanındaki imzalı liste: `v` liste (JSON metni), `s` panelin Ed25519 imzası (base64).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ImzaliListe {
    pub v: String,
    pub s: String,
}

const KEYLIST_CONTEXT: &[u8] = b"lab-kilit bulut gecerli anahtarlar v1";

fn keylist_message(sid: &str, v: &str) -> Vec<u8> {
    let mut m = KEYLIST_CONTEXT.to_vec();
    for p in [sid.as_bytes(), v.as_bytes()] {
        m.extend_from_slice(&(p.len() as u32).to_be_bytes());
        m.extend_from_slice(p);
    }
    m
}

impl ImzaliListe {
    pub fn sign(id: &crate::sign::Identity, sid: &str, list: &GecerliAnahtarlar) -> ImzaliListe {
        let v = serde_json::to_string(list).unwrap_or_default();
        let s = crate::b64::encode(&id.sign(&keylist_message(sid, &v)));
        ImzaliListe { v, s }
    }

    /// Okulun sabitlenmiş panelinin imzasıysa listeyi döndürür.
    pub fn verify(&self, panel_pub: &[u8], sid: &str) -> Result<GecerliAnahtarlar, String> {
        let sig = crate::b64::decode(&self.s).ok_or("bozuk imza")?;
        if !crate::sign::verify_panel(panel_pub, &keylist_message(sid, &self.v), &sig) {
            return Err("anahtar listesi bu bilgisayarın yönetim panelince imzalanmamış".into());
        }
        serde_json::from_str(&self.v).map_err(|e| format!("geçersiz anahtar listesi: {e}"))
    }
}

/// Telefondan gelen anlık komut kaydı: `{ "t": unix saniye, "komut": { "tur": ..., ... } }`
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Istek {
    pub t: i64,
    pub komut: Komut,
}

/// Anlık komut. `grup`: `None` tüm bilgisayarlar, aksi halde sınıf adı (`""`: grubu olmayanlar).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "tur", rename_all = "snake_case")]
pub enum Komut {
    // Öğretmen (yalnızca tek bir sınıfa) ve yönetici
    Kilitle { grup: Option<String> },
    KilidiAc { grup: Option<String> },
    // Yalnızca yönetici
    Mesaj { grup: Option<String>, baslik: String, metin: String },
    Zil { grup: Option<String> },
    Guc { grup: Option<String>, islem: PowerAction },
    /// Açık bilgisayarlar bu MAC adreslerine kendi ağlarından sihirli paket yayar.
    Uyandir { macs: Vec<String> },
}

impl Komut {
    /// Öğretmen anahtarının da gönderebildiği komut mu? Öğretmen yalnızca giriş yaptığı tahtanın
    /// sınıfını kilitler / açar: "tüm bilgisayarlar" ve sınıfsız bilgisayarlar hedeflenemez.
    pub fn teacher_allowed(&self) -> bool {
        match self {
            Komut::Kilitle { grup } | Komut::KilidiAc { grup } => grup.as_deref().is_some_and(|g| !g.trim().is_empty()),
            _ => false,
        }
    }

    /// Komut bu gruptaki bilgisayara mı?
    pub fn targets(&self, group: &str) -> bool {
        let g = match self {
            Komut::Kilitle { grup } | Komut::KilidiAc { grup } | Komut::Zil { grup } => grup,
            Komut::Mesaj { grup, .. } | Komut::Guc { grup, .. } => grup,
            Komut::Uyandir { .. } => return true,
        };
        g.as_deref().is_none_or(|g| g.trim().eq_ignore_ascii_case(group.trim()))
    }
}

/// Kalıcı işlem kaydı: `{ "t": unix saniye, "islem": { "tur": ..., ... } }`
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct IslemKaydi {
    pub t: i64,
    pub islem: Islem,
}

/// Kalıcı değişiklik (dosya gönderme dışında yalnızca yönetici). Kimlikleri (`no`) telefon üretir; böylece bilgisayarlar ve
/// panel aynı kaydı aynı kimlikle tutar. Tüm işlemler tekrar uygulanabilir (aynı sonucu verir).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "tur", rename_all = "snake_case")]
pub enum Islem {
    Okul { okul: SchoolInfo },
    DersSaatleri { dersler: Vec<Lesson> },
    Ayarlar { ayarlar: Settings },
    Gruplar { gruplar: Vec<String> },
    DuyuruEkle { duyuru: Announcement },
    DuyuruSil { no: u64 },
    BildirimEkle { bildirim: Notification },
    BildirimSil { no: u64 },
    /// Dosya `parcalar/{yukleme}/{sıra}` altında ortak anahtarla şifreli parçalar hâlindedir.
    MedyaEkle { medya: MediaItem, yukleme: String, parca: u32, ozet: String },
    MedyaDuzenle { no: u64, etkin: Option<bool>, sure: Option<u32>, gruplar: Option<Vec<String>> },
    /// Gösterim sırası (medya kimlikleri)
    MedyaSira { sira: Vec<u64> },
    MedyaSil { no: u64 },
    /// Yeni mobil anahtar (gizli değeri telefon üretir; panel açılınca bilgisayarlara dağıtılır).
    AnahtarEkle { no: u64, ogretmen: String, anahtar: String, yonetici: bool },
    AnahtarSil { no: u64 },
    /// Telefondan sınıflara dosya (öğretmen de gönderebilir). `gruplar` boşsa tüm bilgisayarlar.
    /// Dosya `parcalar/{yukleme}` altında şifreli parçalar hâlindedir; bilgisayarlar doğrudan indirir,
    /// panel açılınca sınıfların Google Drive klasörlerine de koyar. `tahta`: okutulan tahtanın adı.
    DosyaGonder {
        ad: String,
        boyut: u64,
        gruplar: Vec<String>,
        yukleme: String,
        parca: u32,
        ozet: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tahta: Option<String>,
    },
}

impl Islem {
    /// Öğretmen anahtarının da gönderebildiği değişiklik mi? Öğretmen dosyayı yalnızca tek bir sınıfa
    /// (giriş yaptığı tahtanın sınıfına) gönderebilir.
    pub fn teacher_allowed(&self) -> bool {
        match self {
            Islem::DosyaGonder { gruplar, .. } => gruplar.len() == 1 && !gruplar[0].trim().is_empty(),
            _ => false,
        }
    }

    /// Gönderilen dosyanın diskteki adı (telefonun gönderdiğine güvenilmez).
    pub fn file_name(ad: &str) -> String {
        crate::transfer::sanitize_file_name(ad.trim())
    }

    /// Dosya gönderme işleminin boyut, parça ve ad bilgisini kontrol eder.
    pub fn check_file(ad: &str, boyut: u64, yukleme: &str, parca: u32) -> Result<(), String> {
        if ad.trim().is_empty() || ad.len() > 255 {
            return Err("Geçersiz dosya adı".into());
        }
        check_parts(boyut, yukleme, parca)
    }

    /// Medya öğesinin disk adı her yerde aynı biçimde hesaplanır (telefonun gönderdiğine güvenilmez).
    pub fn media_item(medya: &MediaItem) -> MediaItem {
        let mut m = medya.clone();
        m.file = format!("{}-{}", m.id, crate::transfer::sanitize_file_name(&m.title));
        m.seconds = m.seconds.clamp(1, 3600);
        m.groups = clean_groups(&m.groups);
        m
    }

    /// İşlemin dosya parçalarını kontrol eder.
    pub fn check_upload(medya: &MediaItem, yukleme: &str, parca: u32) -> Result<(), String> {
        if crate::models::MediaKind::of(&medya.title).is_none() {
            return Err(format!("{}: desteklenmeyen dosya türü", medya.title));
        }
        check_parts(medya.size, yukleme, parca)
    }
}

/// Dosya grubu hedefliyor mu? (`gruplar` boşsa tüm bilgisayarlar)
pub fn targets_group(gruplar: &[String], group: &str) -> bool {
    gruplar.is_empty() || gruplar.iter().any(|g| g.trim().eq_ignore_ascii_case(group.trim()))
}

fn check_parts(size: u64, yukleme: &str, parca: u32) -> Result<(), String> {
    if size == 0 || size > MAX_UPLOAD || u64::from(parca) != size.div_ceil(PART_SIZE) {
        return Err("Dosya boyutu geçersiz (en fazla 25 MB)".into());
    }
    if yukleme.is_empty() || yukleme.len() > 40 || !yukleme.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("Geçersiz yükleme".into());
    }
    Ok(())
}

pub fn clean_groups(v: &[String]) -> Vec<String> {
    let mut out: Vec<String> = v.iter().map(|g| g.trim().to_string()).filter(|g| !g.is_empty()).collect();
    out.sort();
    out.dedup();
    out
}

/// İşlemi öğrenci bilgisayarının yapılandırma paketine uygular (panel kapalıyken de değişiklik görünsün).
/// Yalnızca bu bilgisayarın grubunu ilgilendirenler eklenir. Medya dosyası ayrıca indirilir.
pub fn apply_to_bundle(b: &mut ClientBundle, islem: &Islem) {
    let now = chrono::Local::now().naive_local();
    let group = b.group.clone();
    match islem {
        Islem::Okul { okul } => b.school = okul.clone(),
        Islem::DersSaatleri { dersler } => b.lessons = dersler.clone(),
        Islem::Ayarlar { ayarlar } => b.settings = ayarlar.clone(),
        Islem::Gruplar { .. } | Islem::AnahtarEkle { .. } | Islem::AnahtarSil { .. } | Islem::DosyaGonder { .. } => {}
        Islem::DuyuruEkle { duyuru } => {
            b.announcements.retain(|a| a.id != duyuru.id);
            if duyuru.targets(&group) && !duyuru.is_expired(now) {
                b.announcements.push(duyuru.clone());
            }
        }
        Islem::DuyuruSil { no } => b.announcements.retain(|a| a.id != *no),
        Islem::BildirimEkle { bildirim } => {
            b.notifications.retain(|n| n.id != bildirim.id);
            if bildirim.targets(&group) && bildirim.is_active(now.date()) {
                b.notifications.push(bildirim.clone());
            }
        }
        Islem::BildirimSil { no } => b.notifications.retain(|n| n.id != *no),
        Islem::MedyaEkle { medya, .. } => {
            let m = Islem::media_item(medya);
            b.media.retain(|x| x.id != m.id);
            if m.enabled && m.targets(&group) {
                b.media.push(m);
            }
        }
        Islem::MedyaDuzenle { no, etkin, sure, gruplar } => {
            if let Some(m) = b.media.iter_mut().find(|m| m.id == *no) {
                if let Some(x) = sure {
                    m.seconds = (*x).clamp(1, 3600);
                }
                if let Some(g) = gruplar {
                    m.groups = clean_groups(g);
                }
            }
            let gone = |m: &MediaItem| m.id == *no && (*etkin == Some(false) || !m.targets(&group));
            b.media.retain(|m| !gone(m));
        }
        Islem::MedyaSira { sira } => {
            b.media.sort_by_key(|m| sira.iter().position(|id| *id == m.id).unwrap_or(usize::MAX));
        }
        Islem::MedyaSil { no } => b.media.retain(|m| m.id != *no),
    }
}

/// Canlı akıştaki (SSE) `put` / `patch` olayını yerel kopyaya işler. `path`: "/" ya da "/a/b".
pub fn apply_event(tree: &mut serde_json::Value, event: &str, path: &str, data: serde_json::Value) {
    use serde_json::{Map, Value};
    fn object<'a>(node: &'a mut Value, parts: &[&str]) -> &'a mut Map<String, Value> {
        let mut node = node;
        for p in parts {
            if !node.is_object() {
                *node = Value::Object(Map::new());
            }
            node = node.as_object_mut().expect("nesne").entry(p.to_string()).or_insert(Value::Null);
        }
        if !node.is_object() {
            *node = Value::Object(Map::new());
        }
        node.as_object_mut().expect("nesne")
    }
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let set = |obj: &mut Map<String, Value>, k: String, v: Value| {
        if v.is_null() {
            obj.remove(&k);
        } else {
            obj.insert(k, v);
        }
    };
    match (event, data) {
        ("patch", Value::Object(map)) => {
            let obj = object(tree, &parts);
            for (k, v) in map {
                set(obj, k, v);
            }
        }
        (_, data) => match parts.split_last() {
            None => *tree = data,
            Some((last, parent)) => set(object(tree, parent), last.to_string(), data),
        },
    }
}

#[cfg(feature = "gdrive")]
pub use rtdb::Rtdb;

/// Telefonun yüklediği dosyanın parçalarını indirir, birleştirir ve doğrular (boyut ve SHA-256
/// özeti; özet işlem kaydıyla imzalı geldiği için parçalar değiştirilemez). `keys`: ortak
/// anahtarlar (eskiler de denenir).
#[cfg(feature = "gdrive")]
pub fn download_upload(
    db: &Rtdb,
    sid: &str,
    keys: &[[u8; 32]],
    medya: &MediaItem,
    upload: &str,
    parts: u32,
    digest: &str,
) -> Result<Vec<u8>, String> {
    Islem::check_upload(medya, upload, parts)?;
    download_parts(db, sid, keys, medya.size, upload, parts, digest)
}

/// Yüklenen parçaları indirir, birleştirir ve boyut ile SHA-256 özetini doğrular (`download_upload`).
#[cfg(feature = "gdrive")]
pub fn download_parts(db: &Rtdb, sid: &str, keys: &[[u8; 32]], size: u64, upload: &str, parts: u32, digest: &str) -> Result<Vec<u8>, String> {
    check_parts(size, upload, parts)?;
    let mut data = Vec::with_capacity(size as usize);
    for i in 0..parts {
        let rec: Kayit = db.get(&format!("parcalar/{upload}/{i}"))?.ok_or_else(|| format!("parça {i} bulunamadı"))?;
        let a = aad("parca", sid, &format!("{upload}-{i}"));
        let plain = keys.iter().find_map(|k| rec.open_bytes(k, &a).ok()).ok_or_else(|| format!("parça {i} doğrulanamadı"))?;
        data.extend_from_slice(&plain);
        if data.len() as u64 > size {
            return Err("dosya bozuk geldi".into());
        }
    }
    if data.len() as u64 != size || crate::crypto::sha256_hex(&data) != digest.to_ascii_lowercase() {
        return Err("dosya bozuk geldi".into());
    }
    Ok(data)
}

#[cfg(feature = "gdrive")]
mod rtdb {
    use std::io::{BufRead, BufReader};
    use std::time::Duration;

    use serde::{de::DeserializeOwned, Serialize};
    use serde_json::Value;

    use super::DATABASE_URL;

    fn err(e: ureq::Error) -> String {
        match e {
            ureq::Error::Status(code, resp) => {
                let body = resp.into_string().unwrap_or_default();
                let msg = serde_json::from_str::<Value>(&body)
                    .ok()
                    .and_then(|v| v["error"].as_str().map(str::to_string))
                    .unwrap_or_else(|| body.chars().take(200).collect());
                format!("Firebase {code}: {msg}")
            }
            ureq::Error::Transport(t) => format!("İnternet bağlantı hatası: {t}"),
        }
    }

    /// Bir okulun Realtime Database düğümüne REST erişimi (`okullar/{sid}`).
    pub struct Rtdb {
        agent: ureq::Agent,
        base: String,
    }

    impl Rtdb {
        pub fn new(sid: &str) -> Rtdb {
            Rtdb {
                agent: ureq::AgentBuilder::new()
                    .tls_config(crate::gdrive::tls_config())
                    .timeout_connect(Duration::from_secs(15))
                    // Canlı akışta Firebase ~30 sn'de bir "keep-alive" gönderir.
                    .timeout_read(Duration::from_secs(90))
                    .timeout_write(Duration::from_secs(60))
                    .build(),
                base: format!("{DATABASE_URL}/okullar/{sid}"),
            }
        }

        fn url(&self, path: &str) -> String {
            format!("{}/{}.json", self.base, path.trim_matches('/'))
        }

        pub fn get<T: DeserializeOwned>(&self, path: &str) -> Result<Option<T>, String> {
            let v: Value = self.agent.get(&self.url(path)).call().map_err(err)?.into_json().map_err(|e| e.to_string())?;
            if v.is_null() {
                return Ok(None);
            }
            serde_json::from_value(v).map(Some).map_err(|e| e.to_string())
        }

        /// Yalnızca alt düğüm adları.
        pub fn keys(&self, path: &str) -> Result<Vec<String>, String> {
            let v: Value = self
                .agent
                .get(&self.url(path))
                .query("shallow", "true")
                .call()
                .map_err(err)?
                .into_json()
                .map_err(|e| e.to_string())?;
            Ok(v.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default())
        }

        pub fn put(&self, path: &str, value: &impl Serialize) -> Result<(), String> {
            self.agent
                .put(&self.url(path))
                .query("print", "silent")
                .send_json(serde_json::to_value(value).map_err(|e| e.to_string())?)
                .map_err(err)?;
            Ok(())
        }

        pub fn delete(&self, path: &str) -> Result<(), String> {
            self.agent.delete(&self.url(path)).query("print", "silent").call().map_err(err)?;
            Ok(())
        }

        /// Canlı akış (SSE): her `put` / `patch` olayında `on_event(olay, yol, veri)` çağrılır.
        /// Bağlantı kopunca ya da `on_event` `false` döndürünce biter.
        pub fn stream(&self, path: &str, mut on_event: impl FnMut(&str, &str, Value) -> bool) -> Result<(), String> {
            let resp = self.agent.get(&self.url(path)).set("Accept", "text/event-stream").call().map_err(err)?;
            let mut event = String::new();
            for line in BufReader::new(resp.into_reader()).lines() {
                let line = line.map_err(|e| format!("Bağlantı koptu: {e}"))?;
                if let Some(e) = line.strip_prefix("event:") {
                    event = e.trim().to_string();
                } else if let Some(d) = line.strip_prefix("data:") {
                    match event.as_str() {
                        "put" | "patch" => {
                            let v: Value = serde_json::from_str(d.trim()).map_err(|e| e.to_string())?;
                            let p = v["path"].as_str().unwrap_or("/").to_string();
                            if !on_event(&event, &p, v["data"].clone()) {
                                return Ok(());
                            }
                        }
                        "cancel" => return Err("Firebase erişimi reddetti".into()),
                        "auth_revoked" => return Err("Firebase oturumu geçersiz".into()),
                        _ => {}
                    }
                }
            }
            Err("Bağlantı kapandı".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mobil uygulamanın testindeki (`mobil/test/bulut_test.dart`) sabit vektör.
    #[test]
    fn vector_matches_mobile() {
        let key = key_from_secret("abcd-efgh-jklm-npqr");
        assert_eq!(hex::encode(key), VECTOR_KEY);
        let nonce: [u8; 12] = core::array::from_fn(|i| i as u8);
        let a = aad("komut", "OKUL1234567890abcdefgh", "7");
        let c = seal_with_nonce(&key, &nonce, &a, "{\"t\":1}".as_bytes());
        assert_eq!(hex::encode(&c), VECTOR_CIPHER);
        assert_eq!(open(&key, &nonce, &a, &c).unwrap(), b"{\"t\":1}");
        // Başka AAD ile açılmaz.
        assert!(open(&key, &nonce, &aad("komut", "OKUL1234567890abcdefgh", "8"), &c).is_err());
    }

    #[test]
    fn school_id_shape() {
        let s = new_school_id();
        assert_eq!(s.len(), 22);
        assert!(s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    }

    #[test]
    fn record_roundtrip() {
        let key = random_key();
        let r = Kayit::seal("3", &key, "lk1|islem|s|i", &Istek { t: 5, komut: Komut::KilidiAc { grup: Some("10-A".into()) } });
        let back: Istek = r.open(&key, "lk1|islem|s|i").unwrap();
        assert_eq!(back.komut, Komut::KilidiAc { grup: Some("10-A".into()) });
        assert!(r.open::<Istek>(&key, "lk1|islem|s|j").is_err());
    }

    #[test]
    fn command_json_from_phone() {
        let i: Istek = serde_json::from_str(r#"{"t":1,"komut":{"tur":"kilidi_ac","grup":"10-a"}}"#).unwrap();
        assert!(i.komut.targets("10-A") && !i.komut.targets("11-B") && i.komut.teacher_allowed());
        let i: Istek = serde_json::from_str(r#"{"t":1,"komut":{"tur":"kilitle","grup":null}}"#).unwrap();
        assert!(i.komut.targets("herhangi"));
        let i: Istek = serde_json::from_str(r#"{"t":1,"komut":{"tur":"guc","grup":"10-A","islem":"Shutdown"}}"#).unwrap();
        assert!(!i.komut.teacher_allowed());
        let i: Istek = serde_json::from_str(r#"{"t":1,"komut":{"tur":"mesaj","grup":null,"baslik":"B","metin":"M"}}"#).unwrap();
        assert!(matches!(i.komut, Komut::Mesaj { .. }));
        let i: Istek = serde_json::from_str(r#"{"t":1,"komut":{"tur":"uyandir","macs":["aa:bb:cc:dd:ee:ff"]}}"#).unwrap();
        assert!(i.komut.targets("x") && !i.komut.teacher_allowed());
    }

    #[test]
    fn signed_key_list() {
        let pk = crate::sign::Identity::generate_pkcs8().unwrap();
        let panel = crate::sign::Identity::from_pkcs8(&pk).unwrap();
        let other = crate::sign::Identity::from_pkcs8(&crate::sign::Identity::generate_pkcs8().unwrap()).unwrap();
        let list = GecerliAnahtarlar { t: 5, anahtarlar: vec![(1, true), (1765180000000999, false)] };
        let s = ImzaliListe::sign(&panel, "okul", &list);
        assert_eq!(s.verify(&panel.public(), "okul").unwrap(), list);
        // Başka okul, başka panel ya da değiştirilmiş liste reddedilir.
        assert!(s.verify(&panel.public(), "baska").is_err());
        assert!(s.verify(&other.public(), "okul").is_err());
        let forged = ImzaliListe { v: s.v.replace("true", "false"), ..s.clone() };
        assert!(forged.verify(&panel.public(), "okul").is_err());
    }

    /// Telefonun formlarının ürettiği işlemler (mobil/lib/yonetim.dart) burada da okunmalı.
    #[test]
    fn change_json_from_phone() {
        let samples = [
            r#"{"tur":"duyuru_ekle","duyuru":{"id":1765180000000123,"title":"T","summary":"S","body":"B","start":"2026-12-08T09:05:07","end":"2026-12-15","groups":["10-A"]}}"#,
            r#"{"tur":"duyuru_sil","no":1765180000000123}"#,
            r#"{"tur":"bildirim_ekle","bildirim":{"id":5,"title":"T","body":"B","end":"2026-12-15","size":"Medium","require_approval":true,"groups":[]}}"#,
            r#"{"tur":"medya_ekle","medya":{"id":9,"file":"","title":"afiş.png","kind":"Image","size":10,"seconds":10,"groups":[],"enabled":true},"yukleme":"1765180000000abcdef","parca":1,"ozet":"ab"}"#,
            r#"{"tur":"medya_duzenle","no":9,"etkin":false,"sure":null,"gruplar":null}"#,
            r#"{"tur":"dosya_gonder","ad":"ödev 1.pdf","boyut":600000,"gruplar":["10-A","11-B"],"yukleme":"1765180000000abcdef","parca":2,"ozet":"ab","tahta":"Tahta 10-A"}"#,
            r#"{"tur":"medya_sil","no":9}"#,
            r#"{"tur":"okul","okul":{"name":"O","il":"","ilce":"","adres":"","telefon":"","faks":""}}"#,
            r#"{"tur":"ders_saatleri","dersler":[{"start_min":510,"end_min":550}]}"#,
            r#"{"tur":"ayarlar","ayarlar":{"idle_minutes":15,"idle_action":"Shutdown","shutdown_times":[{"enabled":true,"hour":17,"minute":0}],"lock_bg":[1,2,3],"show_media":false}}"#,
            r#"{"tur":"gruplar","gruplar":["10-A","10-B"]}"#,
            r#"{"tur":"anahtar_ekle","no":1765180000000999,"ogretmen":"Ali","anahtar":"ABCD-EFGH-JKLM-NPQR","yonetici":true}"#,
            r#"{"tur":"anahtar_sil","no":3}"#,
        ];
        for s in samples {
            let k: IslemKaydi = serde_json::from_str(&format!(r#"{{"t":1,"islem":{s}}}"#)).unwrap_or_else(|e| panic!("{s}: {e}"));
            let mut b = ClientBundle { group: "10-A".into(), ..Default::default() };
            apply_to_bundle(&mut b, &k.islem);
        }
        let k: IslemKaydi = serde_json::from_str(&format!(r#"{{"t":1,"islem":{}}}"#, samples[3])).unwrap();
        let Islem::MedyaEkle { medya, .. } = k.islem else { panic!() };
        assert_eq!(Islem::media_item(&medya).file, "9-afiş.png");
    }

    #[test]
    fn file_sending_rules() {
        let k: IslemKaydi = serde_json::from_str(
            r#"{"t":1,"islem":{"tur":"dosya_gonder","ad":"../ödev 1.pdf","boyut":600000,"gruplar":["10-A"],"yukleme":"1765180000000abcdef","parca":2,"ozet":"ab"}}"#,
        )
        .unwrap();
        assert!(k.islem.teacher_allowed());
        assert!(!Islem::DuyuruSil { no: 1 }.teacher_allowed());
        // Öğretmen: tek sınıf; tüm sınıflar, birden çok sınıf ya da sınıfsız olmaz.
        let to = |g: &[&str]| Islem::DosyaGonder {
            ad: "a".into(),
            boyut: 1,
            gruplar: g.iter().map(|s| s.to_string()).collect(),
            yukleme: String::new(),
            parca: 1,
            ozet: String::new(),
            tahta: None,
        };
        assert!(!to(&[]).teacher_allowed());
        assert!(!to(&["10-A", "11-B"]).teacher_allowed());
        assert!(!to(&[" "]).teacher_allowed());
        assert!(Komut::KilidiAc { grup: Some("10-A".into()) }.teacher_allowed());
        assert!(Komut::Kilitle { grup: Some("10-A".into()) }.teacher_allowed());
        assert!(!Komut::KilidiAc { grup: None }.teacher_allowed());
        assert!(!Komut::Kilitle { grup: Some(String::new()) }.teacher_allowed());
        assert!(!Komut::Zil { grup: Some("10-A".into()) }.teacher_allowed());
        let Islem::DosyaGonder { ad, boyut, gruplar, yukleme, parca, tahta, .. } = k.islem else { panic!() };
        assert_eq!(tahta, None);
        assert!(Islem::check_file(&ad, boyut, &yukleme, parca).is_ok());
        // Yol bileşenleri atılır: dosya yalnızca hedef klasöre yazılır.
        assert!(!Islem::file_name(&ad).contains(['/', '\\']));
        assert!(Islem::check_file(&ad, boyut, &yukleme, 3).is_err());
        assert!(Islem::check_file("", 10, &yukleme, 1).is_err());
        assert!(Islem::check_file("a.pdf", MAX_UPLOAD + 1, &yukleme, (MAX_UPLOAD + 1).div_ceil(PART_SIZE) as u32).is_err());
        assert!(targets_group(&gruplar, "10-a"));
        assert!(!targets_group(&gruplar, "11-B"));
        assert!(targets_group(&[], ""));
    }

    #[test]
    fn bundle_overlay() {
        let mut b = ClientBundle { group: "10-A".into(), ..Default::default() };
        let m = MediaItem { id: 9, title: "afiş 1.png".into(), size: 10, seconds: 0, enabled: true, ..Default::default() };
        apply_to_bundle(&mut b, &Islem::MedyaEkle { medya: m.clone(), yukleme: "u".into(), parca: 1, ozet: String::new() });
        // Tekrar uygulamak aynı sonucu verir.
        apply_to_bundle(&mut b, &Islem::MedyaEkle { medya: m, yukleme: "u".into(), parca: 1, ozet: String::new() });
        assert_eq!(b.media.len(), 1);
        assert_eq!(b.media[0].file, format!("9-{}", crate::transfer::sanitize_file_name("afiş 1.png")));
        assert_eq!(b.media[0].seconds, 1);
        apply_to_bundle(&mut b, &Islem::MedyaDuzenle { no: 9, etkin: None, sure: None, gruplar: Some(vec!["11-B".into()]) });
        assert!(b.media.is_empty());
        let s: IslemKaydi = serde_json::from_str(r#"{"t":1,"islem":{"tur":"duyuru_sil","no":4}}"#).unwrap();
        assert_eq!(s.islem, Islem::DuyuruSil { no: 4 });
    }

    #[test]
    fn sse_events() {
        let mut t = serde_json::Value::Null;
        apply_event(&mut t, "put", "/", serde_json::json!({"komutlar": {"a": 1}}));
        apply_event(&mut t, "put", "/islemler/x", serde_json::json!(2));
        apply_event(&mut t, "patch", "/komutlar", serde_json::json!({"b": 3, "a": null}));
        assert_eq!(t, serde_json::json!({"komutlar": {"b": 3}, "islemler": {"x": 2}}));
        apply_event(&mut t, "put", "/komutlar/b", serde_json::Value::Null);
        assert_eq!(t["komutlar"], serde_json::json!({}));
    }

    /// Gerçek veritabanıyla uçtan uca deneme (internet gerekir):
    /// `cargo test -p lab-common --features gdrive -- --ignored canli`
    #[cfg(feature = "gdrive")]
    #[test]
    #[ignore]
    fn canli_veritabani() {
        let sid = new_school_id();
        let db = Rtdb::new(&sid);
        let key = random_key();
        let id = "1765180000000deneme";
        let rec = Kayit::seal("1", &key, &aad("komut", &sid, id), &Istek { t: 1, komut: Komut::Zil { grup: None } });

        // Canlı akış kaydı görmeli (ilk olay boş ağaç, sonra yazılan kayıt).
        let (tx, rx) = std::sync::mpsc::channel();
        let sid2 = sid.clone();
        std::thread::spawn(move || {
            let mut tree = serde_json::Value::Null;
            let _ = Rtdb::new(&sid2).stream("olay", |e, p, d| {
                apply_event(&mut tree, e, p, d);
                let _ = tx.send(tree.clone());
                true
            });
        });
        rx.recv_timeout(std::time::Duration::from_secs(30)).expect("akış başlamadı");
        db.put(&format!("olay/komutlar/{id}"), &rec).unwrap();
        let tree = loop {
            let t = rx.recv_timeout(std::time::Duration::from_secs(30)).expect("olay gelmedi");
            if !t["komutlar"][id].is_null() {
                break t;
            }
        };
        let got: Kayit = serde_json::from_value(tree["komutlar"][id].clone()).unwrap();
        let back: Istek = got.open(&key, &aad("komut", &sid, id)).unwrap();
        assert_eq!(back.komut, Komut::Zil { grup: None });
        assert_eq!(db.keys("olay/komutlar").unwrap(), vec![id.to_string()]);
        // Kurallar fazladan alanı reddeder; okul düğümünün tamamı okunamaz.
        assert!(db.put("olay/komutlar/x", &serde_json::json!({"k": "1", "n": rec.n, "v": "a", "z": 1})).is_err());
        assert!(Rtdb::new(&sid).get::<serde_json::Value>("").is_err());
        db.delete(&format!("olay/komutlar/{id}")).unwrap();
        assert_eq!(db.get::<Kayit>(&format!("olay/komutlar/{id}")).unwrap(), None);
        // Medya parçaları yükleme yükleme silinir (panelin temizliği).
        let part = Kayit::seal("", &key, &aad("parca", &sid, "u-0"), &1);
        db.put("parcalar/u/0", &part).unwrap();
        db.delete("parcalar/u").unwrap();
        assert!(db.keys("parcalar").unwrap().is_empty());
        // Panelin imzalı anahtar listesi yazılır ve geri okunup doğrulanır.
        let panel = crate::sign::Identity::from_pkcs8(&crate::sign::Identity::generate_pkcs8().unwrap()).unwrap();
        let list = GecerliAnahtarlar { t: 7, anahtarlar: vec![(1765180000000999, true)] };
        db.put("olay/gecerli", &ImzaliListe::sign(&panel, &sid, &list)).unwrap();
        let back: ImzaliListe = db.get("olay/gecerli").unwrap().unwrap();
        assert_eq!(back.verify(&panel.public(), &sid).unwrap(), list);
        db.delete("olay/gecerli").unwrap();
    }

    const VECTOR_KEY: &str = "4b4eed38df2864546d3025fdf32efbf560cfa220b724317b73c377ede271f9c3";
    const VECTOR_CIPHER: &str = "9eeee041aa0d68d35d850659f86238ff9241e765f1eb9b";
}
