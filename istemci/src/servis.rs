//! Lab Kilit servisi: öğrenci bilgisayarında yönetici (Windows: SYSTEM, Linux: root) yetkisiyle
//! çalışır ve yalnızca 127.0.0.1 üzerinden istemci ajanına hizmet verir.
//!
//! - Uzaktan güncelleme: ajan, yönetim panelinin istediği sürümü servise bildirir. Servis dosyaları
//!   panelden çeker, SHA-256 listesinin resmi Lab Kilit imzasını ve dosyanın özetini doğrular, yalnızca
//!   daha yeni bir sürümse kurar. İmza denetimi sayesinde ne öğrenci ne de ağdaki sahte bir "yönetim"
//!   bu yolla bilgisayara başka bir program kurdurabilir.
//! - Çevrimdışı mobil kod: öğretmenlerin mobil kod anahtarları panelden şifreli gelir ve yalnızca
//!   servisin okuyabildiği klasörde saklanır (Linux: /var/lib/lab-kilit, Windows:
//!   %ProgramData%\LabKilit\servis). Yönetime bağlı olmayan bilgisayarda girilen kodu servis doğrular.
//!
//! Kurulum: Linux'ta `lab-kilit-servis.service` (systemd), Windows'ta "LabKilit\Servis" zamanlanmış
//! görevi (açılışta, SYSTEM). Windows'ta servis `lab-kilit-servis.exe` kopyasından çalışır; böylece
//! güncelleme sırasında asıl program dosyası kilitli kalmaz.

use std::collections::HashSet;
use std::fs;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use lab_common::net::{read_frame, write_frame};
use lab_common::protocol::{DirectDrive, KeyPackage, MobileOffer, MobileSecret, SealedKeys};
use lab_common::release::{self, UPDATE_FETCH_FOLDER};
use lab_common::sign::{self, Identity, PendingOffer};
use lab_common::{totp, transfer, SERVER_FILE_PORT, SERVICE_PORT, VERSION};
use serde::{Deserialize, Serialize};

/// Ajan -> servis
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum SvcReq {
    Status,
    MobileOffer,
    MobileInstall(SealedKeys),
    MobileVerify { code: String },
    /// Korumalı klasördeki anahtarları yeniden oku (kurulumun `anahtar-yukle` komutundan sonra).
    /// Yalnızca diskteki, yöneticinin yazdığı dosyaları okur; zararsızdır.
    Reload,
    /// `version` sürümünü yönetimden (`server` adresi, dosya portu) çekip kur.
    Update { server: String, secret: String, version: String },
    /// Sınıf Drive hesabı için teklif (panel şifreli yetkiyle yanıtlar).
    DriveOffer,
    /// Panelden gelen şifreli sınıf Drive hesabı (düz metin `DirectDrive`; boşsa hesap silinir).
    DriveInstall(SealedKeys),
    /// Panelin imzaladığı uzaktan kaldırma komutu (bkz. `sign::check_uninstall`).
    Uninstall { unix: i64, sig: Vec<u8> },
    /// Telefonun bulut kaydını (komut / işlem) servisteki mobil anahtarla doğrulayıp açar.
    /// Mobil anahtarların gizli değerleri yalnızca serviste olduğundan öğrenci komut uyduramaz.
    CloudOpen { sid: String, kind: String, id: String, rec: lab_common::bulut::Kayit },
    /// Panelin buluta yazdığı imzalı geçerli anahtar listesi (silinen anahtarlar hemen reddedilsin).
    CloudKeys { sid: String, list: lab_common::bulut::ImzaliListe },
}

/// Servis -> ajan
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum SvcResp {
    Status {
        version: String,
        mobile_rev: String,
        mobile_keys: usize,
        /// USB anahtarlarının SHA-256 özetleri (panelin imzalı paketinden ya da kurulum paketinden)
        #[serde(default)]
        usb: Vec<String>,
        /// Sınıf Drive hesabının sürümü (yoksa boş)
        #[serde(default)]
        drive_rev: String,
        /// Servisin kalıcı açık anahtarı (panel uzaktan kaldırma komutunu buna imzalar)
        #[serde(default)]
        service_pub: Vec<u8>,
        /// Ağ kartlarında uyandırmayı (Wake on LAN/WLAN) açma sonucu
        #[serde(default)]
        wake: String,
    },
    Offer(MobileOffer),
    Ok,
    Verified { teacher: Option<String>, message: String },
    /// Güncellemenin ara durumu (ardından başka yanıtlar gelir)
    Progress(String),
    /// Güncelleme bitti. `restart_agent`: ajan kendini yeni sürümle yeniden başlatmalı.
    Done { ok: bool, message: String, restart_agent: bool },
    Error(String),
    /// Doğrulanmış bulut kaydı: gönderen anahtar ve açılmış içerik (JSON)
    CloudOpened { key: u64, teacher: String, admin: bool, plain: Vec<u8> },
}

/// Bir dakikada en fazla bu kadar hatalı mobil kod denenebilir.
const MAX_FAILS: usize = 5;
const FAIL_WINDOW: Duration = Duration::from_secs(60);

// ---------------------------------------------------------------- ajan tarafı

fn connect_service(timeout: Duration) -> Result<TcpStream, String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], SERVICE_PORT));
    let s = TcpStream::connect_timeout(&addr, Duration::from_millis(800)).map_err(|_| "Lab Kilit servisi çalışmıyor".to_string())?;
    let _ = s.set_read_timeout(Some(timeout));
    Ok(s)
}

/// Servise tek bir istek gönderir.
pub fn call(req: &SvcReq) -> Result<SvcResp, String> {
    let mut s = connect_service(Duration::from_secs(15))?;
    write_frame(&mut s, req).map_err(|e| e.to_string())?;
    read_frame(&mut s).map_err(|e| format!("Servis yanıt vermedi: {e}"))
}

/// Güncelleme ister; ara durumlar `progress` ile bildirilir. Dönen: (başarılı, mesaj, ajan yeniden başlamalı)
pub fn update(server: &str, secret: &str, version: &str, mut progress: impl FnMut(&str)) -> (bool, String, bool) {
    let mut run = || -> Result<(bool, String, bool), String> {
        let mut s = connect_service(Duration::from_secs(600))?;
        let req = SvcReq::Update { server: server.into(), secret: secret.into(), version: version.into() };
        write_frame(&mut s, &req).map_err(|e| e.to_string())?;
        loop {
            match read_frame::<_, SvcResp>(&mut s).map_err(|e| format!("Servis bağlantısı koptu: {e}"))? {
                SvcResp::Progress(m) => progress(&m),
                SvcResp::Done { ok, message, restart_agent } => return Ok((ok, message, restart_agent)),
                SvcResp::Error(e) => return Ok((false, e, false)),
                _ => return Err("Beklenmeyen servis yanıtı".into()),
            }
        }
    };
    run().unwrap_or_else(|e| (false, e, false))
}

// ---------------------------------------------------------------- servis

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    rev: String,
    keys: Vec<MobileSecret>,
    /// USB anahtarlarının SHA-256 özetleri
    usb: Vec<String>,
    /// Panelin buluttaki imzalı geçerli anahtar listesinin zamanı (daha eskisi kabul edilmez)
    cloud_t: i64,
    /// O listedeki anahtarlar `(no, yönetici mi)`: listede olmayan mobil anahtarın kodu ve komutu
    /// reddedilir. Panel yeni anahtar paketi gönderince kalkar (paket zaten günceldir).
    cloud_keys: Option<Vec<(u64, bool)>>,
}

impl Store {
    /// Mobil anahtar geçerli mi; geçerliyse yönetici mi?
    fn allowed(&self, k: &MobileSecret) -> Option<bool> {
        match &self.cloud_keys {
            None => Some(k.admin),
            Some(list) => list.iter().find(|(no, _)| *no == k.id).map(|(_, a)| *a && k.admin),
        }
    }
}

/// Kurulum paketinden aktarılan anahtarların sürümü: ilk bağlantıda panel güncellerini gönderir.
const PACKAGE_REV: &str = "kurulum";

struct State {
    dir: PathBuf,
    id: Identity,
    pending: Option<PendingOffer>,
    pending_drive: Option<PendingOffer>,
    store: Store,
    /// Sabitlenmiş yönetim paneli açık anahtarı (`panel.pub`); yalnızca onun imzaladığı paketler kabul edilir.
    panel_pub: Option<Vec<u8>>,
    fails: Vec<Instant>,
    used: HashSet<(u64, i64)>,
    updating: bool,
}

type StateRef = Arc<Mutex<State>>;

fn lock(s: &StateRef) -> MutexGuard<'_, State> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

/// Servisin gizli klasörü.
pub fn service_dir() -> PathBuf {
    #[cfg(windows)]
    {
        let base = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        base.join("LabKilit").join("servis")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/var/lib/lab-kilit")
    }
}

/// Klasörü oluşturur ve yalnızca yöneticilerin erişebileceği hale getirir.
fn prepare_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("{} oluşturulamadı (yönetici yetkisi gerekir): {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|e| format!("İzinler ayarlanamadı: {e}"))?;
        // Kök kullanıcıya ait değilse (ör. servis yanlışlıkla normal kullanıcıyla çalıştı) reddet.
        use std::os::unix::fs::MetadataExt;
        let meta = fs::metadata(dir).map_err(|e| e.to_string())?;
        if meta.uid() != 0 {
            return Err(format!("{} kök kullanıcıya ait değil; servis root olarak çalışmalı.", dir.display()));
        }
    }
    #[cfg(windows)]
    {
        // Devralınan izinler kaldırılır: yalnızca SYSTEM ve Yöneticiler (SID ile; Türkçe Windows'ta da çalışır).
        let ok = crate::platform::hidden_status(
            "icacls",
            &[&dir.to_string_lossy(), "/inheritance:r", "/grant:r", "*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F", "/q"],
        );
        if !ok {
            return Err("Servis klasörünün izinleri ayarlanamadı".into());
        }
    }
    Ok(())
}

fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("yeni");
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path)
}

fn load_identity(dir: &Path) -> Result<Identity, String> {
    let path = dir.join("kimlik.key");
    if let Ok(bytes) = fs::read(&path) {
        if let Ok(id) = Identity::from_pkcs8(&bytes) {
            return Ok(id);
        }
    }
    let bytes = Identity::generate_pkcs8()?;
    write_private(&path, &bytes).map_err(|e| format!("Kimlik kaydedilemedi: {e}"))?;
    Identity::from_pkcs8(&bytes)
}

fn load_store(dir: &Path) -> Store {
    fs::read(dir.join("mobil.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Sabitlenmiş panel anahtarı (`panel.pub`, base64).
fn load_panel_pub(dir: &Path) -> Option<Vec<u8>> {
    let text = fs::read_to_string(dir.join("panel.pub")).ok()?;
    lab_common::b64::decode(text.trim()).filter(|k| k.len() == 32)
}

fn save_panel_pub(dir: &Path, key: &[u8]) -> Result<(), String> {
    write_private(&dir.join("panel.pub"), lab_common::b64::encode(key).as_bytes())
        .map_err(|e| format!("Panel anahtarı kaydedilemedi: {e}"))
}

/// Yönetimden gelen anahtar paketinin panel imzasını denetler. Sabitlenmiş panel anahtarı varsa
/// paket yalnızca onunla imzalanmış olabilir. Yoksa (1.6'dan yükseltilen, kurulum paketi
/// kullanılmadan kurulan bilgisayar) ilk imzalı paketin anahtarı sabitlenir. Dönen: sabitlenecek anahtar.
/// 1.6 panelleri imza göndermez: panel anahtarı sabitlenmemişse geriye uyumluluk için kabul edilir.
fn check_panel(pinned: Option<&[u8]>, service_eph: &[u8], sealed: &SealedKeys) -> Result<Option<Vec<u8>>, String> {
    let msg = sign::panel_message(service_eph, &sealed.eph_pub, &sealed.data, &sealed.rev, &sealed.usb);
    match pinned {
        Some(pin) => {
            if sealed.panel_pub != pin {
                return Err("Anahtar paketi bu bilgisayarın bağlı olduğu yönetim panelinden gelmiyor; reddedildi. \
                            Yönetim paneli değiştiyse panelden yeni kurulum paketi oluşturup kurun."
                    .into());
            }
            if !sign::verify_panel(pin, &msg, &sealed.panel_sig) {
                return Err("Anahtar paketinin panel imzası geçersiz; reddedildi.".into());
            }
            Ok(None)
        }
        None if sealed.panel_pub.is_empty() => Ok(None),
        None => {
            if !sign::verify_panel(&sealed.panel_pub, &msg, &sealed.panel_sig) {
                return Err("Anahtar paketinin panel imzası geçersiz; reddedildi.".into());
            }
            Ok(Some(sealed.panel_pub.clone()))
        }
    }
}

/// `lab-istemci anahtar-yukle <dosya>`: kurulum paketindeki `anahtarlar.lkp` dosyasını (yönetici
/// yetkisiyle) servisin korumalı klasörüne aktarır. Panel anahtarı her zaman sabitlenir; kilit açma
/// anahtarları varsa saklanır ve bilgisayar yönetime hiç bağlanmadan da açılabilir.
pub fn import_package(args: &[String]) {
    let Some(path) = args.first() else {
        eprintln!("Kullanım: lab-istemci anahtar-yukle <anahtarlar.lkp>");
        std::process::exit(2);
    };
    let run = || -> Result<String, String> {
        let bytes = fs::read(path).map_err(|e| format!("{path} okunamadı: {e}"))?;
        // Şifreli `anahtarlar.lkp` (eski panellerin düz `anahtarlar.json` dosyası da olur).
        let pkg = KeyPackage::open(&bytes).map_err(|e| format!("{path}: {e}"))?;
        if pkg.panel_pub.len() != 32 {
            return Err("Anahtar dosyasında yönetim paneli anahtarı yok.".into());
        }
        let dir = service_dir();
        prepare_dir(&dir)?;
        save_panel_pub(&dir, &pkg.panel_pub)?;
        let mut msg = "Yönetim paneli anahtarı kaydedildi.".to_string();
        if !pkg.mobile.is_empty() || !pkg.usb.is_empty() {
            // Buluttaki imzalı anahtar listesi korunur: eski bir paketteki silinmiş anahtar geri gelmesin.
            let old = load_store(&dir);
            let store = Store { rev: PACKAGE_REV.into(), keys: pkg.mobile, usb: pkg.usb, cloud_t: old.cloud_t, cloud_keys: old.cloud_keys };
            let data = serde_json::to_vec(&store).map_err(|e| e.to_string())?;
            write_private(&dir.join("mobil.json"), &data).map_err(|e| format!("Anahtarlar kaydedilemedi: {e}"))?;
            msg = format!(
                "{msg} {} mobil, {} USB anahtar kaydedildi; bilgisayar yönetime bağlanmadan da açılabilir.",
                store.keys.len(),
                store.usb.len()
            );
        }
        // Çalışan servis yeni dosyaları okusun (çalışmıyorsa açılışta okur).
        let _ = call(&SvcReq::Reload);
        Ok(msg)
    };
    match run() {
        Ok(m) => println!("{m}"),
        Err(e) => {
            eprintln!("Anahtarlar aktarılamadı: {e}");
            std::process::exit(1);
        }
    }
}

/// `lab-istemci panel-sifirla`: sabitlenmiş yönetim paneli anahtarını siler (yönetici). Panel başka bir
/// bilgisayara taşındıysa kullanılır; bir sonraki imzalı paketin anahtarı sabitlenir.
pub fn reset_panel() {
    let dir = service_dir();
    match fs::remove_file(dir.join("panel.pub")) {
        Ok(()) => {
            let _ = call(&SvcReq::Reload);
            println!("Yönetim paneli anahtarı silindi; bir sonraki bağlantıda yeniden sabitlenir.");
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => println!("Sabitlenmiş panel anahtarı yok."),
        Err(e) => {
            eprintln!("Silinemedi (yönetici yetkisi gerekir): {e}");
            std::process::exit(1);
        }
    }
}

impl State {
    fn save_store(&self) {
        let data = serde_json::to_vec(&self.store).unwrap_or_default();
        if let Err(e) = write_private(&self.dir.join("mobil.json"), &data) {
            eprintln!("[lab-kilit-servis] Mobil anahtarlar kaydedilemedi: {e}");
        }
    }

    fn verify(&mut self, code: &str) -> SvcResp {
        self.fails.retain(|t| t.elapsed() < FAIL_WINDOW);
        if self.fails.len() >= MAX_FAILS {
            return SvcResp::Verified { teacher: None, message: "Çok fazla hatalı kod. Bir dakika sonra tekrar deneyin.".into() };
        }
        let now = totp::unix_now();
        let found = self
            .store
            .keys
            .iter()
            .filter(|k| self.store.allowed(k).is_some())
            .find_map(|k| totp::verify(&k.secret, code, now).map(|step| (k.id, step, k.teacher.clone())));
        match found {
            Some((id, step, teacher)) if self.used.insert((id, step)) => SvcResp::Verified { teacher: Some(teacher), message: String::new() },
            Some(_) => SvcResp::Verified { teacher: None, message: "Bu kod bu bilgisayarda zaten kullanıldı. Yeni kodu bekleyin.".into() },
            None => {
                self.fails.push(Instant::now());
                SvcResp::Verified { teacher: None, message: "Hatalı veya süresi geçmiş kod!".into() }
            }
        }
    }

    fn cloud_keys(&mut self, sid: &str, list: &lab_common::bulut::ImzaliListe) -> SvcResp {
        let Some(pin) = self.panel_pub.as_deref() else {
            return SvcResp::Error("Yönetim paneli anahtarı yok; anahtar listesi doğrulanamaz".into());
        };
        match list.verify(pin, sid) {
            Ok(g) if g.t > self.store.cloud_t => {
                eprintln!("[lab-kilit-servis] Buluttan geçerli anahtar listesi alındı ({} anahtar)", g.anahtarlar.len());
                self.store.cloud_t = g.t;
                self.store.cloud_keys = Some(g.anahtarlar);
                self.save_store();
                SvcResp::Ok
            }
            // Eski (ya da aynı) liste: yok sayılır.
            Ok(_) => SvcResp::Ok,
            Err(e) => SvcResp::Error(e),
        }
    }

    fn cloud_open(&self, sid: &str, kind: &str, id: &str, rec: &lab_common::bulut::Kayit) -> SvcResp {
        use lab_common::bulut::{aad, key_from_secret};
        if !matches!(kind, "komut" | "islem") {
            return SvcResp::Error("Geçersiz kayıt türü".into());
        }
        let Ok(no) = rec.k.parse::<u64>() else { return SvcResp::Error("Anahtar numarası yok".into()) };
        let Some(k) = self.store.keys.iter().find(|k| k.id == no) else {
            return SvcResp::Error(format!("Bilinmeyen mobil anahtar (#{no})"));
        };
        let Some(admin) = self.store.allowed(k) else {
            return SvcResp::Error(format!("{} anahtarı yönetim panelinde silinmiş (#{no})", k.teacher));
        };
        match rec.open_bytes(&key_from_secret(&k.secret), &aad(kind, sid, id)) {
            Ok(plain) => SvcResp::CloudOpened { key: no, teacher: k.teacher.clone(), admin, plain },
            Err(e) => SvcResp::Error(format!("Kayıt doğrulanamadı: {e}")),
        }
    }
}

pub fn run() {
    let dir = service_dir();
    if let Err(e) = prepare_dir(&dir) {
        eprintln!("[lab-kilit-servis] {e}");
        std::process::exit(1);
    }
    let id = match load_identity(&dir) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("[lab-kilit-servis] {e}");
            std::process::exit(1);
        }
    };
    let store = load_store(&dir);
    let panel_pub = load_panel_pub(&dir);

    #[cfg(windows)]
    win::after_update(&dir);

    // Güncellemeden sonra eski servis birkaç saniye daha portu tutabilir.
    let mut listener = None;
    for _ in 0..90 {
        match TcpListener::bind(("127.0.0.1", SERVICE_PORT)) {
            Ok(l) => {
                listener = Some(l);
                break;
            }
            Err(_) => thread::sleep(Duration::from_secs(1)),
        }
    }
    let Some(listener) = listener else {
        eprintln!("[lab-kilit-servis] {SERVICE_PORT} portu kullanımda (servis zaten çalışıyor olabilir).");
        std::process::exit(1);
    };
    eprintln!("[lab-kilit-servis] {VERSION} çalışıyor, {} mobil anahtar", store.keys.len());

    crate::servis_drive::start(dir.clone());
    crate::uyandirma::start_service();
    let state: StateRef = Arc::new(Mutex::new(State {
        dir,
        id,
        pending: None,
        pending_drive: None,
        store,
        panel_pub,
        fails: Vec::new(),
        used: HashSet::new(),
        updating: false,
    }));
    for stream in listener.incoming().flatten() {
        let state = state.clone();
        thread::spawn(move || handle(state, stream));
    }
}

fn handle(state: StateRef, mut stream: TcpStream) {
    if !stream.peer_addr().is_ok_and(|a| a.ip().is_loopback()) {
        return;
    }
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let Ok(req) = read_frame::<_, SvcReq>(&mut stream) else { return };
    let resp = match req {
        SvcReq::Status => {
            let s = lock(&state);
            SvcResp::Status {
                version: VERSION.into(),
                mobile_rev: s.store.rev.clone(),
                mobile_keys: s.store.keys.len(),
                usb: s.store.usb.clone(),
                drive_rev: crate::servis_drive::account_rev(&s.dir),
                service_pub: s.id.public(),
                wake: crate::uyandirma::status(),
            }
        }
        SvcReq::MobileOffer => {
            let mut s = lock(&state);
            match sign::make_offer(&s.id) {
                Ok((pending, sig)) => {
                    let offer = MobileOffer { service_pub: s.id.public(), eph_pub: pending.eph_pub.clone(), sig, rev: s.store.rev.clone() };
                    s.pending = Some(pending);
                    SvcResp::Offer(offer)
                }
                Err(e) => SvcResp::Error(e),
            }
        }
        SvcReq::MobileInstall(sealed) => {
            let mut s = lock(&state);
            match s.pending.take() {
                None => SvcResp::Error("Bekleyen anahtar teklifi yok".into()),
                Some(p) => {
                    let checked = check_panel(s.panel_pub.as_deref(), &p.eph_pub, &sealed);
                    match checked.and_then(|pin| {
                        sign::open(p, &sealed.eph_pub, &sealed.data)
                            .and_then(|plain| serde_json::from_slice::<Vec<MobileSecret>>(&plain).map_err(|e| e.to_string()))
                            .map(|keys| (pin, keys))
                    }) {
                        Ok((pin, keys)) => {
                            if let Some(pin) = pin {
                                match save_panel_pub(&s.dir, &pin) {
                                    Ok(()) => s.panel_pub = Some(pin),
                                    Err(e) => eprintln!("[lab-kilit-servis] {e}"),
                                }
                            }
                            let cloud_t = s.store.cloud_t;
                            s.store = Store { rev: sealed.rev, keys, usb: sealed.usb, cloud_t, cloud_keys: None };
                            s.used.clear();
                            s.save_store();
                            SvcResp::Ok
                        }
                        Err(e) => {
                            eprintln!("[lab-kilit-servis] {e}");
                            SvcResp::Error(e)
                        }
                    }
                }
            }
        }
        SvcReq::MobileVerify { code } => lock(&state).verify(&code),
        SvcReq::Uninstall { unix, sig } => {
            let s = lock(&state);
            match sign::check_uninstall(s.panel_pub.as_deref(), &s.id.public(), unix, totp::unix_now(), &sig).and_then(|()| uninstall()) {
                Ok(()) => {
                    eprintln!("[lab-kilit-servis] Yönetim panelinin isteğiyle Lab Kilit kaldırılıyor");
                    SvcResp::Ok
                }
                Err(e) => {
                    eprintln!("[lab-kilit-servis] Kaldırma reddedildi: {e}");
                    SvcResp::Error(e)
                }
            }
        }
        SvcReq::CloudOpen { sid, kind, id, rec } => lock(&state).cloud_open(&sid, &kind, &id, &rec),
        SvcReq::CloudKeys { sid, list } => lock(&state).cloud_keys(&sid, &list),
        SvcReq::DriveOffer => {
            let mut s = lock(&state);
            match sign::make_offer(&s.id) {
                Ok((pending, sig)) => {
                    let rev = crate::servis_drive::account_rev(&s.dir);
                    let offer = MobileOffer { service_pub: s.id.public(), eph_pub: pending.eph_pub.clone(), sig, rev };
                    s.pending_drive = Some(pending);
                    SvcResp::Offer(offer)
                }
                Err(e) => SvcResp::Error(e),
            }
        }
        SvcReq::DriveInstall(sealed) => {
            let mut s = lock(&state);
            match s.pending_drive.take() {
                None => SvcResp::Error("Bekleyen Drive teklifi yok".into()),
                Some(p) => {
                    let checked = check_panel(s.panel_pub.as_deref(), &p.eph_pub, &sealed);
                    let opened = checked.and_then(|pin| {
                        sign::open(p, &sealed.eph_pub, &sealed.data)
                            .and_then(|plain| serde_json::from_slice::<DirectDrive>(&plain).map_err(|e| e.to_string()))
                            .map(|d| (pin, d))
                    });
                    match opened {
                        Ok((pin, drive)) => {
                            if let Some(pin) = pin {
                                match save_panel_pub(&s.dir, &pin) {
                                    Ok(()) => s.panel_pub = Some(pin),
                                    Err(e) => eprintln!("[lab-kilit-servis] {e}"),
                                }
                            }
                            let acc = crate::servis_drive::Account { rev: sealed.rev, drive };
                            match crate::servis_drive::save_account(&s.dir, &acc) {
                                Ok(()) => SvcResp::Ok,
                                Err(e) => SvcResp::Error(format!("Drive hesabı kaydedilemedi: {e}")),
                            }
                        }
                        Err(e) => {
                            eprintln!("[lab-kilit-servis] {e}");
                            SvcResp::Error(e)
                        }
                    }
                }
            }
        }
        SvcReq::Reload => {
            let mut s = lock(&state);
            s.store = load_store(&s.dir);
            s.panel_pub = load_panel_pub(&s.dir);
            s.used.clear();
            SvcResp::Ok
        }
        SvcReq::Update { server, secret, version } => {
            let _ = stream.set_read_timeout(None);
            let (ok, message, restart_agent) = run_update(&state, &mut stream, &server, &secret, &version);
            let _ = write_frame(&mut stream, &SvcResp::Done { ok, message, restart_agent });
            if ok && restart_agent {
                // Linux: yeni paket kuruldu; servis çıkar, systemd yeni sürümle yeniden başlatır.
                thread::sleep(Duration::from_secs(2));
                std::process::exit(0);
            }
            return;
        }
    };
    let _ = write_frame(&mut stream, &resp);
}

fn file_sha256(path: &Path) -> Result<String, String> {
    fs::read(path).map(|b| lab_common::crypto::sha256_hex(&b)).map_err(|e| e.to_string())
}

/// İndirilen sürümü doğrular: imzalı SHA-256 listesi + dosyanın özeti.
pub fn verify_download(sums: &[u8], sig: &[u8], file_name: &str, file: &Path) -> Result<(), String> {
    if !sign::verify_release(sums, sig) {
        return Err("İmza geçersiz: dosyalar resmi bir Lab Kilit sürümüne ait değil.".into());
    }
    let list = String::from_utf8_lossy(sums);
    let want = release::sum_for(&list, file_name).ok_or_else(|| format!("{file_name} imzalı listede yok."))?;
    let got = file_sha256(file)?;
    if got != want {
        return Err(format!("{file_name} bozuk ya da değiştirilmiş (SHA-256 uyuşmuyor)."));
    }
    Ok(())
}

fn run_update(state: &StateRef, stream: &mut TcpStream, server: &str, secret: &str, version: &str) -> (bool, String, bool) {
    if !release::is_newer(version, VERSION) {
        return (false, format!("Bu bilgisayarda zaten {VERSION} sürümü var."), false);
    }
    let Some(files) = release::client_files(version, &release::platform()) else {
        return (false, format!("{} için uzaktan güncelleme yok.", release::platform()), false);
    };
    let dir = {
        let mut s = lock(state);
        if s.updating {
            return (false, "Bir güncelleme zaten sürüyor.".into(), false);
        }
        s.updating = true;
        s.dir.join("indirilen")
    };
    let mut progress = |m: String| {
        let _ = write_frame(stream, &SvcResp::Progress(m));
    };
    let result = (|| -> Result<(String, bool), String> {
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for name in [files.sums.clone(), files.sig(), files.file.clone()] {
            progress(format!("İndiriliyor: {name}"));
            transfer::fetch_file(server, SERVER_FILE_PORT, secret, UPDATE_FETCH_FOLDER, &name, &dir.join(&name))
                .map_err(|e| format!("{name} indirilemedi: {e}"))?;
        }
        let sums = fs::read(dir.join(&files.sums)).map_err(|e| e.to_string())?;
        let sig = fs::read(dir.join(files.sig())).map_err(|e| e.to_string())?;
        let file = dir.join(&files.file);
        verify_download(&sums, &sig, &files.file, &file)?;
        progress(format!("İmza doğrulandı, {version} kuruluyor…"));
        install(&dir, &file, version)
    })();
    lock(state).updating = false;
    match result {
        Ok((message, restart)) => (true, message, restart),
        Err(e) => (false, e, false),
    }
}

/// Doğrulanmış dosyayı kurar. Dönen: (mesaj, ajan yeniden başlamalı)
#[cfg(not(windows))]
fn install(_dir: &Path, file: &Path, version: &str) -> Result<(String, bool), String> {
    use std::process::Command;
    let out = Command::new("apt-get")
        .args(["install", "-y", "-o", "Dpkg::Options::=--force-confdef", "-o", "Dpkg::Options::=--force-confold"])
        .arg(file)
        .env("DEBIAN_FRONTEND", "noninteractive")
        // Paket betikleri bu servisi kurulum sırasında yeniden başlatmasın (kurulumu bu servis yürütüyor).
        .env("LABKILIT_SERVIS", "1")
        .output()
        .or_else(|_| Command::new("dpkg").arg("-i").arg(file).env("LABKILIT_SERVIS", "1").output())
        .map_err(|e| format!("Paket yöneticisi çalıştırılamadı: {e}"))?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).rev().take(4).collect();
        return Err(format!("Kurulum başarısız: {}", tail.into_iter().rev().collect::<Vec<_>>().join(" / ")));
    }
    Ok((format!("{version} sürümü kuruldu."), true))
}

/// Lab Kilit istemcisini kaldırır (panelin imzalı isteğiyle). Kaldırma bu servisi de durdurduğu için
/// servisten bağımsız bir süreçte, birkaç saniye sonra başlar; yanıt önce panele ulaşsın.
#[cfg(not(windows))]
fn uninstall() -> Result<(), String> {
    use std::process::{Command, Stdio};
    let deb = Command::new("dpkg-query")
        .args(["-W", "-f=${Status}", "lab-istemci"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("install ok installed"));
    let script = if deb {
        "sleep 3; DEBIAN_FRONTEND=noninteractive apt-get purge -y lab-istemci || dpkg --purge lab-istemci".to_string()
    } else {
        // kur.sh ile kurulmuş: paketteki kaldir.sh'nin adımları
        let path = Path::new("/var/tmp/lab-kilit-kaldir.sh");
        fs::write(path, lab_common::kurulum::linux_uninstall_script()).map_err(|e| format!("Kaldırma betiği yazılamadı: {e}"))?;
        format!("sleep 3; sh {0}; rm -f {0}", path.display())
    };
    // systemd-run: servis durdurulunca kaldırma işlemi de sonlanmasın (servisin cgroup'u dışında çalışır).
    let ok = Command::new("systemd-run")
        .args(["--collect", "--unit=lab-kilit-kaldir", "/bin/sh", "-c", &script])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        return Ok(());
    }
    Command::new("setsid")
        .args(["/bin/sh", "-c", &script])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Kaldırma başlatılamadı: {e}"))
}

#[cfg(windows)]
fn uninstall() -> Result<(), String> {
    win::run_uninstall()
}

#[cfg(windows)]
fn install(dir: &Path, file: &Path, version: &str) -> Result<(String, bool), String> {
    win::run_installer(dir, file, version)?;
    Ok((format!("{version} kurulumu başladı; bilgisayar kısa süre içinde yeni sürümle yeniden bağlanacak."), false))
}

/// Windows: zamanlanmış görev kaydı (kurulum programı çağırır).
pub fn install_task() {
    #[cfg(windows)]
    {
        match win::install_task() {
            Ok(()) => println!("Lab Kilit servisi kuruldu ve başlatıldı."),
            Err(e) => {
                eprintln!("Lab Kilit servisi kurulamadı: {e}");
                std::process::exit(1);
            }
        }
    }
    #[cfg(not(windows))]
    println!("Linux'ta servis paketle gelir: systemctl enable --now lab-kilit-servis");
}

pub fn uninstall_task() {
    #[cfg(windows)]
    win::uninstall_task();
    #[cfg(not(windows))]
    println!("Linux'ta servis paketle kaldırılır.");
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const TASK: &str = r"LabKilit\Servis";
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    const MARKER: &str = "guncelleme.json";

    #[derive(Serialize, Deserialize)]
    struct Marker {
        version: String,
        unix: i64,
    }

    fn xml_escape(s: &str) -> String {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
    }

    pub fn task_xml(exe: &Path) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Lab Kilit servisi: uzaktan güncelleme ve çevrimdışı mobil kod</Description></RegistrationInfo>
  <Triggers><BootTrigger><Enabled>true</Enabled></BootTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>S-1-5-18</UserId><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
    <RestartOnFailure><Interval>PT1M</Interval><Count>999</Count></RestartOnFailure>
  </Settings>
  <Actions Context="Author"><Exec><Command>"{}"</Command><Arguments>servis</Arguments></Exec></Actions>
</Task>
"#,
            xml_escape(&exe.to_string_lossy())
        )
    }

    fn schtasks(args: &[&str]) -> Result<(), String> {
        let out = Command::new("schtasks").args(args).creation_flags(CREATE_NO_WINDOW).output().map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }

    pub fn install_task() -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        // schtasks /XML, UTF-16 (BOM'lu) dosya ister.
        let mut bytes = vec![0xff, 0xfe];
        for u in task_xml(&exe).encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        let path = std::env::temp_dir().join("lab-kilit-servis.xml");
        fs::write(&path, bytes).map_err(|e| e.to_string())?;
        let res = schtasks(&["/Create", "/TN", TASK, "/XML", &path.to_string_lossy(), "/F"]);
        let _ = fs::remove_file(&path);
        res?;
        schtasks(&["/Run", "/TN", TASK])
    }

    pub fn uninstall_task() {
        let _ = schtasks(&["/End", "/TN", TASK]);
        let _ = schtasks(&["/Delete", "/TN", TASK, "/F"]);
        let _ = fs::remove_dir_all(service_dir());
    }

    pub fn run_installer(dir: &Path, file: &Path, version: &str) -> Result<(), String> {
        let marker = Marker { version: version.into(), unix: totp::unix_now() };
        fs::write(dir.parent().unwrap_or(dir).join(MARKER), serde_json::to_vec(&marker).unwrap_or_default())
            .map_err(|e| e.to_string())?;
        // Kurulum programı bu servisi ve istemciyi kapatır; servisle birlikte sonlanmasın diye
        // zamanlanmış görevin iş nesnesinden ayrılarak başlatılır.
        // Bileşenler açıkça verilir: kur.bat ile kurulmuş (kurulum kaydı olmayan) bilgisayarda
        // varsayılan "öğretmen" türü seçilmesin. Yönetim paneli de kuruluysa o da güncellenir.
        let with_panel = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("lab-yonetim.exe").is_file())).unwrap_or(false);
        let components = if with_panel { "/COMPONENTS=istemci,yonetim" } else { "/COMPONENTS=istemci" };
        let args = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-", components];
        Command::new(file)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB)
            .spawn()
            .or_else(|_| Command::new(file).args(args).creation_flags(CREATE_NO_WINDOW).spawn())
            .map(|_| ())
            .map_err(|e| format!("Kurulum programı başlatılamadı: {e}"))
    }

    /// Uzaktan kaldırma: kurulum programıyla kurulduysa onun kaldırıcısı (Programlar listesinden de
    /// silinir), panelin kurulum paketiyle (kur.bat) kurulduysa kaldir.bat adımları çalışır.
    pub fn run_uninstall() -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let dir = exe.parent().ok_or("Program klasörü bulunamadı")?.to_path_buf();
        // Öğretmen bilgisayarında panel de kuruluysa kaldırıcı onu da siler: uzaktan yapılmaz.
        if dir.join("lab-yonetim.exe").is_file() {
            return Err("Bu bilgisayarda yönetim paneli de kurulu; uzaktan kaldırılmadı. Programlar listesinden kaldırın.".into());
        }
        let flags = CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB;
        let unins = dir.join("unins000.exe");
        let (prog, args): (PathBuf, Vec<String>) = if unins.is_file() {
            (unins, vec!["/VERYSILENT".into(), "/SUPPRESSMSGBOXES".into(), "/NORESTART".into()])
        } else {
            // kaldir.bat: yönetici denetimi ve "pause" satırları olmadan, bu klasör için.
            let script: String = lab_common::kurulum::windows_uninstall_script()
                .lines()
                .skip_while(|l| !l.starts_with("set \"HEDEF="))
                .skip(1)
                .filter(|l| l.trim() != "pause")
                .map(|l| format!("{l}\r\n"))
                .collect();
            let body = format!(
                "@echo off\r\nping -n 4 127.0.0.1 >nul\r\nset \"HEDEF={}\"\r\n{script}",
                dir.display()
            );
            let bat = std::env::temp_dir().join("lab-kilit-kaldir.bat");
            fs::write(&bat, body).map_err(|e| format!("Kaldırma betiği yazılamadı: {e}"))?;
            (PathBuf::from("cmd.exe"), vec!["/c".into(), bat.to_string_lossy().to_string()])
        };
        Command::new(&prog)
            .args(&args)
            .creation_flags(flags)
            .spawn()
            .or_else(|_| Command::new(&prog).args(&args).creation_flags(CREATE_NO_WINDOW).spawn())
            .map(|_| ())
            .map_err(|e| format!("Kaldırma başlatılamadı: {e}"))
    }

    /// Uzaktan güncellemeyle kurulduysa (işaret dosyası), kurulumun kapattığı istemciyi oturumdaki
    /// kullanıcı adına yeniden başlatır.
    pub fn after_update(dir: &Path) {
        let path = dir.join(MARKER);
        let Ok(bytes) = fs::read(&path) else { return };
        let _ = fs::remove_file(&path);
        let Ok(m) = serde_json::from_slice::<Marker>(&bytes) else { return };
        if (totp::unix_now() - m.unix).abs() > 30 * 60 {
            return;
        }
        let Some(exe) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("lab-istemci.exe"))) else { return };
        thread::spawn(move || {
            // Kurulum programının bitmesi için kısa bir bekleme.
            thread::sleep(Duration::from_secs(5));
            match launch_in_console_session(&exe) {
                Ok(()) => eprintln!("[lab-kilit-servis] İstemci yeniden başlatıldı"),
                Err(e) => eprintln!("[lab-kilit-servis] İstemci başlatılamadı: {e}"),
            }
        });
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Programı oturum açmış (konsol) kullanıcının masaüstünde, o kullanıcının yetkisiyle başlatır.
    pub fn launch_in_console_session(exe: &Path) -> Result<(), String> {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        use windows_sys::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
        use windows_sys::Win32::System::RemoteDesktop::{WTSGetActiveConsoleSessionId, WTSQueryUserToken};
        use windows_sys::Win32::System::Threading::{
            CreateProcessAsUserW, CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION, STARTUPINFOW,
        };

        unsafe {
            let session = WTSGetActiveConsoleSessionId();
            if session == u32::MAX {
                return Err("Etkin oturum yok".into());
            }
            let mut token: HANDLE = std::ptr::null_mut();
            if WTSQueryUserToken(session, &mut token) == 0 {
                return Err("Oturum açmış kullanıcı yok".into());
            }
            let mut env: *mut core::ffi::c_void = std::ptr::null_mut();
            let has_env = CreateEnvironmentBlock(&mut env, token, 0) != 0;
            let mut desktop = wide("winsta0\\default");
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
            si.lpDesktop = desktop.as_mut_ptr();
            let dir = wide(&exe.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default());
            let mut ok = 0;
            for flags in [CREATE_UNICODE_ENVIRONMENT | CREATE_BREAKAWAY_FROM_JOB, CREATE_UNICODE_ENVIRONMENT] {
                let mut cmd = wide(&format!("\"{}\"", exe.display()));
                let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
                ok = CreateProcessAsUserW(
                    token,
                    std::ptr::null(),
                    cmd.as_mut_ptr(),
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                    flags,
                    if has_env { env } else { std::ptr::null_mut() },
                    dir.as_ptr(),
                    &si,
                    &mut pi,
                );
                if ok != 0 {
                    CloseHandle(pi.hProcess);
                    CloseHandle(pi.hThread);
                    break;
                }
            }
            if has_env {
                DestroyEnvironmentBlock(env);
            }
            CloseHandle(token);
            if ok == 0 {
                return Err(format!("CreateProcessAsUser hatası: {}", std::io::Error::last_os_error()));
            }
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn xml_has_escaped_path() {
            let x = super::task_xml(std::path::Path::new(r"C:\A&B\lab-kilit-servis.exe"));
            assert!(x.contains(r#"<Command>"C:\A&amp;B\lab-kilit-servis.exe"</Command>"#));
            assert!(x.contains("<UserId>S-1-5-18</UserId>"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> Identity {
        Identity::from_pkcs8(&Identity::generate_pkcs8().unwrap()).unwrap()
    }

    fn signed(p: &Identity, service_eph: &[u8]) -> SealedKeys {
        let mut k = SealedKeys { eph_pub: vec![7; 32], data: b"sifreli".to_vec(), rev: "r".into(), usb: vec!["ab".into()], ..Default::default() };
        k.panel_pub = p.public();
        k.panel_sig = p.sign(&sign::panel_message(service_eph, &k.eph_pub, &k.data, &k.rev, &k.usb));
        k
    }

    #[test]
    fn panel_pinning() {
        let (a, b) = (panel(), panel());
        let eph = [1u8; 32];
        // Sabitlenmiş anahtar yokken ilk imzalı paketin anahtarı sabitlenir.
        assert_eq!(check_panel(None, &eph, &signed(&a, &eph)).unwrap(), Some(a.public()));
        // Sabitlenmiş panelin paketi kabul edilir, başka panelinki reddedilir.
        assert_eq!(check_panel(Some(&a.public()), &eph, &signed(&a, &eph)).unwrap(), None);
        assert!(check_panel(Some(&a.public()), &eph, &signed(&b, &eph)).is_err());
        // Başka bir teklif için atılmış imza ya da değiştirilmiş USB listesi kabul edilmez.
        assert!(check_panel(Some(&a.public()), &[2u8; 32], &signed(&a, &eph)).is_err());
        let mut k = signed(&a, &eph);
        k.usb.push("cd".into());
        assert!(check_panel(Some(&a.public()), &eph, &k).is_err());
        assert!(check_panel(None, &eph, &k).is_err());
        // İmzasız paket (1.6 paneli) yalnızca panel sabitlenmemişse kabul edilir.
        let unsigned = SealedKeys { eph_pub: vec![7; 32], data: b"x".to_vec(), rev: "r".into(), ..Default::default() };
        assert_eq!(check_panel(None, &eph, &unsigned).unwrap(), None);
        assert!(check_panel(Some(&a.public()), &eph, &unsigned).is_err());
    }

    #[test]
    fn rejects_unsigned_download() {
        let dir = std::env::temp_dir().join(format!("labkilit-servis-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("lab-istemci_9.9.9-1_amd64.deb");
        fs::write(&file, b"paket").unwrap();
        let sums = format!("{}  lab-istemci_9.9.9-1_amd64.deb\n", lab_common::crypto::sha256_hex(b"paket"));
        let err = verify_download(sums.as_bytes(), &[0u8; 64], "lab-istemci_9.9.9-1_amd64.deb", &file).unwrap_err();
        assert!(err.contains("İmza geçersiz"), "{err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mobile_codes_offline() {
        let id = Identity::from_pkcs8(&Identity::generate_pkcs8().unwrap()).unwrap();
        let secret = totp::generate_secret();
        let mut s = State {
            dir: std::env::temp_dir(),
            id,
            pending: None,
            pending_drive: None,
            store: Store {
                rev: "r".into(),
                keys: vec![MobileSecret { id: 1, teacher: "Ayşe".into(), secret: secret.clone(), admin: false }],
                usb: Vec::new(),
                ..Default::default()
            },
            panel_pub: None,
            fails: Vec::new(),
            used: HashSet::new(),
            updating: false,
        };
        let code = totp::code_at(&secret, totp::step_of(totp::unix_now()));
        assert!(matches!(s.verify(&code), SvcResp::Verified { teacher: Some(t), .. } if t == "Ayşe"));
        // Aynı kod ikinci kez kullanılamaz.
        assert!(matches!(s.verify(&code), SvcResp::Verified { teacher: None, .. }));
        for _ in 0..MAX_FAILS {
            s.verify("00000");
        }
        assert!(matches!(s.verify(&code), SvcResp::Verified { teacher: None, message } if message.contains("Çok fazla")));

        // Telefonun bulut kaydı yalnızca kendi yerinde (tür, okul, kimlik) açılır.
        use lab_common::bulut::{aad, key_from_secret, Kayit};
        let rec = Kayit::seal("1", &key_from_secret(&secret), &aad("komut", "okul", "17"), &1u8);
        assert!(matches!(s.cloud_open("okul", "komut", "17", &rec), SvcResp::CloudOpened { key: 1, admin: false, ref plain, .. } if plain == b"1"));
        assert!(matches!(s.cloud_open("okul", "komut", "18", &rec), SvcResp::Error(_)));
        assert!(matches!(s.cloud_open("okul", "islem", "17", &rec), SvcResp::Error(_)));
        let other = Kayit { k: "2".into(), ..rec.clone() };
        assert!(matches!(s.cloud_open("okul", "komut", "17", &other), SvcResp::Error(_)));

        // Panelde silinen anahtar: imzalı listeyle kodu da komutu da reddedilir.
        use lab_common::bulut::{GecerliAnahtarlar, ImzaliListe};
        let dir = std::env::temp_dir().join(format!("labkilit-servis-bulut-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        s.dir = dir.clone();
        let panel = Identity::from_pkcs8(&Identity::generate_pkcs8().unwrap()).unwrap();
        let list = |t, keys| ImzaliListe::sign(&panel, "okul", &GecerliAnahtarlar { t, anahtarlar: keys });
        // Panel anahtarı sabitlenmemişse liste kabul edilmez.
        assert!(matches!(s.cloud_keys("okul", &list(10, vec![])), SvcResp::Error(_)));
        s.panel_pub = Some(panel.public());
        assert!(matches!(s.cloud_keys("okul", &list(10, vec![])), SvcResp::Ok));
        assert!(matches!(s.cloud_open("okul", "komut", "17", &rec), SvcResp::Error(e) if e.contains("silinmiş")));
        s.fails.clear();
        s.used.clear();
        let code = totp::code_at(&secret, totp::step_of(totp::unix_now()));
        assert!(matches!(s.verify(&code), SvcResp::Verified { teacher: None, .. }));
        // Eski liste (silinmeden önceki) geri getiremez; başka okulun listesi reddedilir.
        assert!(matches!(s.cloud_keys("okul", &list(5, vec![(1, true)])), SvcResp::Ok));
        assert!(matches!(s.cloud_keys("baska", &list(20, vec![(1, true)])), SvcResp::Error(_)));
        assert!(matches!(s.cloud_open("okul", "komut", "17", &rec), SvcResp::Error(_)));
        // Yeni listede yeniden varsa kabul edilir; yöneticilik listeden ve anahtardan birlikte gelir.
        assert!(matches!(s.cloud_keys("okul", &list(11, vec![(1, true)])), SvcResp::Ok));
        assert!(matches!(s.cloud_open("okul", "komut", "17", &rec), SvcResp::CloudOpened { admin: false, .. }));
        // Kayıtlı liste diskten de okunur.
        assert_eq!(load_store(&dir).cloud_keys, Some(vec![(1, true)]));
        let _ = fs::remove_dir_all(&dir);
    }
}
