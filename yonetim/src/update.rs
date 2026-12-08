//! GitHub üzerinden yönetim paneli güncellemesi.
//!
//! Panel açılışta (ve istenince) GitHub'daki son sürümü denetler. Yeni sürüm varsa bu
//! bilgisayara uygun dosyayı indirir, yayındaki SHA-256 listesiyle doğrular ve kurar:
//! - Windows: kurulum programı (LabKilit-Setup-<sürüm>-x64/x86.exe) sessiz ve yönetici
//!   onayıyla çalışır; önceki bileşen seçimi ve istemci ayarları korunur, panel yeniden açılır.
//! - Debian / Ubuntu / Pardus: .deb paketleri `pkexec apt-get install` ile kurulur
//!   (Pardus 23 sürümü kendi `pardus23` paketlerini, 32 bit sürüm i386 paketlerini alır).
//!
//! Öğrenci bilgisayarları "İstemcileri Güncelle" penceresinden bu panelin sürümüne güncellenir:
//! panel dosyaları GitHub'dan indirip imzasını doğrular ve yerel ağda istemcilere verir; kurulumu
//! istemcideki Lab Kilit servisi, imzayı kendisi de doğrulayarak yapar (`win_clientupdate`).

use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, Color32, RichText};
use lab_common::VERSION;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::state::{lock, SharedRef};
use crate::widgets::dialog;

const API_URL: &str = "https://api.github.com/repos/volkansari/lab-kilit/releases/latest";
const TAG_API_URL: &str = "https://api.github.com/repos/volkansari/lab-kilit/releases/tags/v";
pub const RELEASES_URL: &str = "https://github.com/volkansari/lab-kilit/releases";
/// Debian derlemesinin türü: Pardus 23 / Debian 12 yapısında derleme sırasında "pardus23" verilir.
const VARIANT: Option<&str> = option_env!("LABKILIT_VARIANT");

#[derive(Clone, Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Clone, Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

#[allow(unused_imports)]
pub use lab_common::release::{is_newer, parse_version, sum_for};
use lab_common::release::ClientFiles;

/// Bu bilgisayar için indirilecek dosyalar ve doğrulama listesi.
#[derive(Debug, PartialEq)]
pub struct Plan {
    pub files: Vec<String>,
    pub sums: String,
}

/// `version` (ör. "1.4.2") için dosya adları. `with_client`: Linux'ta istemci paketi de kurulu.
pub fn plan_for(version: &str, os: &str, arch: &str, variant: Option<&str>, with_client: bool) -> Option<Plan> {
    match os {
        "windows" => {
            let (a, sums) = if arch == "x86" { ("x86", "WINDOWS-X86-SHA256SUMS.txt") } else { ("x64", "WINDOWS-SHA256SUMS.txt") };
            Some(Plan { files: vec![format!("LabKilit-Setup-{version}-{a}.exe")], sums: sums.into() })
        }
        "linux" => {
            let (deb_arch, rev, sums) = match (arch, variant) {
                ("x86", _) => ("i386", "1", "LINUX-I386-SHA256SUMS.txt"),
                (_, Some("pardus23")) => ("amd64", "1pardus23", "LINUX-PARDUS23-SHA256SUMS.txt"),
                _ => ("amd64", "1", "LINUX-SHA256SUMS.txt"),
            };
            let mut files = vec![format!("lab-yonetim_{version}-{rev}_{deb_arch}.deb")];
            if with_client {
                files.push(format!("lab-istemci_{version}-{rev}_{deb_arch}.deb"));
            }
            Some(Plan { files, sums: sums.into() })
        }
        _ => None,
    }
}

fn this_plan(version: &str) -> Option<Plan> {
    let with_client = cfg!(target_os = "linux") && Path::new("/usr/bin/lab-istemci").exists();
    plan_for(version, std::env::consts::OS, std::env::consts::ARCH, VARIANT, with_client)
}

/// Panel bir kurulumla mı kuruldu? (Taşınabilir zip / elle kopyalanmış sürümde otomatik kurulum yapılmaz.)
fn installed_copy() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    if cfg!(windows) {
        exe.parent().is_some_and(|d| d.join("unins000.exe").is_file())
    } else {
        exe.starts_with("/usr/bin")
    }
}


/// Yayımlanmış yeni bir sürüm.
#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub page: String,
    pub notes: String,
    assets: Vec<GhAsset>,
}

fn agent() -> ureq::Agent {
    crate::http::builder()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .user_agent("lab-kilit-yonetim")
        .build()
}

fn fetch_release(url: &str) -> Result<GhRelease, String> {
    let resp = agent()
        .get(url)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(403 | 429, _) => "GitHub istek sınırı aşıldı, daha sonra tekrar deneyin.".to_string(),
            ureq::Error::Status(404, _) => "Bu sürüm GitHub'da bulunamadı.".to_string(),
            ureq::Error::Status(code, _) => format!("GitHub yanıtı: {code}"),
            ureq::Error::Transport(t) => format!("GitHub'a bağlanılamadı: {}", crate::http::transport_error(&t)),
        })?;
    resp.into_json().map_err(|e| format!("GitHub yanıtı okunamadı: {e}"))
}

/// Panelin öğrenci bilgisayarlarına dağıttığı güncelleme dosyalarının klasörü.
pub fn dist_dir() -> PathBuf {
    lab_common::util::data_dir().join("guncelleme-dagitim")
}

/// İstemcilerin çektiği güncelleme dosyası (yalnızca bu klasördeki düz dosya adları).
pub fn dist_path(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains(['/', '\\']) || name.contains("..") {
        return None;
    }
    let p = dist_dir().join(name);
    p.is_file().then_some(p)
}

fn sha256_file(path: &Path) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(format!("{:x}", h.finalize()))
}

fn download_small(asset: &GhAsset) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    agent()
        .get(&asset.browser_download_url)
        .call()
        .map_err(|e| format!("{} indirilemedi: {}", asset.name, crate::http::describe(&e)))?
        .into_reader()
        .take(1 << 20)
        .read_to_end(&mut out)
        .map_err(|e| format!("{} okunamadı: {e}", asset.name))?;
    Ok(out)
}

/// `version` sürümünün öğrenci bilgisayarı dosyalarını (verilen platformlar için) GitHub'dan
/// indirir ve imzasıyla doğrular. Dosyalar istemcilere bu panelin dosya portundan verilir.
pub fn prepare_client_files(version: &str, platforms: &[String], progress: &dyn Fn(String)) -> Result<(), String> {
    progress(format!("GitHub'da v{version} aranıyor…"));
    let rel = fetch_release(&format!("{TAG_API_URL}{version}"))?;
    let dir = dist_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Eski sürümlerin büyük dosyaları silinir (listeler ve imzalar her seferinde yeniden indirilir).
    if let Ok(entries) = fs::read_dir(&dir) {
        for e in entries.flatten() {
            if !e.file_name().to_string_lossy().contains(version) {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for platform in platforms {
        let Some(files) = lab_common::release::client_files(version, platform) else { continue };
        if seen.insert(files.file.clone()) {
            fetch_verified(&rel, &files, &dir, progress)?;
        }
    }
    Ok(())
}

/// `files.file` dosyasını sürümden `dir` klasörüne indirir (zaten doğruysa indirmez) ve imzalı
/// SHA-256 listesiyle doğrular; liste ve imzası da yanına yazılır.
fn fetch_verified(rel: &GhRelease, files: &ClientFiles, dir: &Path, progress: &dyn Fn(String)) -> Result<PathBuf, String> {
    let find = |name: &str| rel.assets.iter().find(|a| a.name == name).ok_or_else(|| format!("Sürümde {name} dosyası yok."));
    let sums = download_small(find(&files.sums)?)?;
    let sig = download_small(find(&files.sig())?).map_err(|e| format!("{e} (imzalı sürümler 1.6.0 ile başlar)"))?;
    if !lab_common::sign::verify_release(&sums, &sig) {
        return Err(format!("{} imzası doğrulanamadı.", files.sums));
    }
    let want = sum_for(&String::from_utf8_lossy(&sums), &files.file).ok_or_else(|| format!("{} doğrulama listesinde yok.", files.file))?;
    let path = dir.join(&files.file);
    if sha256_file(&path).as_deref() != Some(want.as_str()) {
        let asset = find(&files.file)?;
        progress(format!("{} indiriliyor ({})…", files.file, lab_common::util::human_size(asset.size)));
        let resp = agent().get(&asset.browser_download_url).call().map_err(|e| format!("{} indirilemedi: {}", files.file, crate::http::describe(&e)))?;
        let part = dir.join(format!("{}.part", files.file));
        let mut w = BufWriter::new(File::create(&part).map_err(|e| e.to_string())?);
        std::io::copy(&mut resp.into_reader(), &mut w).map_err(|e| format!("{} indirilirken bağlantı kesildi: {e}", files.file))?;
        w.flush().map_err(|e| e.to_string())?;
        drop(w);
        if sha256_file(&part).as_deref() != Some(want.as_str()) {
            let _ = fs::remove_file(&part);
            return Err(format!("{} doğrulanamadı (SHA-256 uyuşmuyor).", files.file));
        }
        fs::rename(&part, &path).map_err(|e| e.to_string())?;
    }
    fs::write(dir.join(&files.sums), &sums).map_err(|e| e.to_string())?;
    fs::write(dir.join(files.sig()), &sig).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Kurulum paketi için `platform`a uygun tam kurulum programını (bu panelin sürümü) GitHub'dan
/// indirir ve doğrular. İndirilenler saklanır; aynı dosya bir daha indirilmez.
pub fn download_setup(platform: &str, progress: &dyn Fn(String)) -> Result<PathBuf, String> {
    let files = lab_common::release::setup_files(VERSION, platform).ok_or("Bu işletim sistemi için kurulum yok.")?;
    let dir = lab_common::util::data_dir().join("kurulum-indirilen");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Başka sürümlerin dosyaları silinir.
    if let Ok(entries) = fs::read_dir(&dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("LabKilit-Setup-") && !name.contains(VERSION) {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    progress(format!("GitHub'da v{VERSION} aranıyor…"));
    let rel = fetch_release(&format!("{TAG_API_URL}{VERSION}"))?;
    fetch_verified(&rel, &files, &dir, progress)
}

/// GitHub'daki son sürümü denetler; bu sürümden yeniyse döndürür.
pub fn check() -> Result<Option<Release>, String> {
    let rel = fetch_release(API_URL)?;
    if !is_newer(&rel.tag_name, VERSION) {
        return Ok(None);
    }
    Ok(Some(Release {
        version: rel.tag_name.trim_start_matches(['v', 'V']).to_string(),
        page: rel.html_url,
        notes: rel.body,
        assets: rel.assets,
    }))
}

fn download_dir(version: &str) -> PathBuf {
    std::env::temp_dir().join("lab-kilit-guncelleme").join(version)
}

/// Dosyaları indirir ve doğrular. `progress(indirilen, toplam)` çağrılır.
fn download(rel: &Release, progress: &dyn Fn(u64, u64)) -> Result<Vec<PathBuf>, String> {
    let plan = this_plan(&rel.version).ok_or("Bu işletim sistemi için otomatik güncelleme yok.")?;
    let find = |name: &str| {
        rel.assets.iter().find(|a| a.name == name).ok_or_else(|| format!("Sürümde {name} dosyası yok."))
    };
    let sums_asset = find(&plan.sums)?;
    let mut sums = String::new();
    agent()
        .get(&sums_asset.browser_download_url)
        .call()
        .map_err(|e| format!("Doğrulama listesi indirilemedi: {}", crate::http::describe(&e)))?
        .into_reader()
        .take(1 << 20)
        .read_to_string(&mut sums)
        .map_err(|e| format!("Doğrulama listesi okunamadı: {e}"))?;
    let assets: Vec<&GhAsset> = plan.files.iter().map(|f| find(f)).collect::<Result<_, _>>()?;
    let total: u64 = assets.iter().map(|a| a.size).sum();
    let dir = download_dir(&rel.version);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut done = 0u64;
    let mut out = Vec::new();
    for a in assets {
        let want = sum_for(&sums, &a.name).ok_or_else(|| format!("{} doğrulama listesinde yok.", a.name))?;
        let path = dir.join(&a.name);
        let resp = agent().get(&a.browser_download_url).call().map_err(|e| format!("{} indirilemedi: {}", a.name, crate::http::describe(&e)))?;
        let mut reader = resp.into_reader();
        let mut w = BufWriter::new(File::create(&path).map_err(|e| e.to_string())?);
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = reader.read(&mut buf).map_err(|e| format!("{} indirilirken bağlantı kesildi: {e}", a.name))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            w.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            done += n as u64;
            progress(done, total.max(done));
        }
        w.flush().map_err(|e| e.to_string())?;
        drop(w);
        let got = format!("{:x}", hasher.finalize());
        if got != want {
            let _ = fs::remove_file(&path);
            return Err(format!("{} doğrulanamadı (SHA-256 uyuşmuyor). Dosya silindi.", a.name));
        }
        out.push(path);
    }
    Ok(out)
}

/// İndirilen dosyaları kurar. Başarılıysa panel kapanmalıdır (Windows'ta kurulum yeniden açar).
fn install(files: &[PathBuf]) -> Result<(), String> {
    #[cfg(windows)]
    {
        let exe = files.first().ok_or("Kurulum dosyası yok.")?;
        // Sessiz kurulum: önceki bileşen seçimi ve istemci ayarları korunur; bitince panel
        // normal kullanıcı olarak yeniden açılır. Yönetici onayını kurulum programı kendisi ister.
        // Onaylanırsa kurulum bu paneli kapatır (PrepareToInstall), yani buraya ancak
        // onay verilmezse veya kurulum başarısız olursa dönülür.
        const ARGS: [&str; 4] = ["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/PANELIBASLAT=1"];
        let status = match std::process::Command::new(exe).args(ARGS).status() {
            Ok(s) => s,
            // ERROR_ELEVATION_REQUIRED: yükseltmeyi PowerShell ile iste.
            Err(e) if e.raw_os_error() == Some(740) => {
                let ps = format!(
                    "$p = Start-Process -FilePath '{}' -ArgumentList '{}' -Verb RunAs -Wait -PassThru; exit $p.ExitCode",
                    exe.display().to_string().replace('\'', "''"),
                    ARGS.join("','")
                );
                std::process::Command::new("powershell")
                    .args(["-NoProfile", "-Command", &ps])
                    .status()
                    .map_err(|e| format!("PowerShell çalıştırılamadı: {e}"))?
            }
            Err(e) => return Err(format!("Kurulum başlatılamadı: {e}")),
        };
        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "Kurulum tamamlanmadı (yönetici onayı verilmemiş olabilir, kod {}).",
                status.code().unwrap_or(-1)
            ))
        }
    }
    #[cfg(not(windows))]
    {
        let manual = format!(
            "Terminalde elle kurabilirsiniz: sudo apt install {}",
            files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>().join(" ")
        );
        let status = std::process::Command::new("pkexec")
            .args(["env", "DEBIAN_FRONTEND=noninteractive", "apt-get", "install", "-y", "--allow-downgrades"])
            .args(files)
            .status()
            .map_err(|e| format!("pkexec çalıştırılamadı: {e}. {manual}"))?;
        if !status.success() {
            return Err(format!("Paketler kurulamadı (yetki verilmemiş olabilir). {manual}"));
        }
        // Yeni paneli başlat; bu süreç ardından kapanır.
        let _ = std::process::Command::new("/usr/bin/lab-yonetim").spawn();
        Ok(())
    }
}

#[derive(Clone, Debug, Default)]
enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading { done: u64, total: u64, version: String },
    /// Kuruluyor; panel birazdan kapanacak
    Installing,
    Failed(String),
}

/// Güncelleme penceresi ve arka plan denetimi.
#[derive(Default)]
pub struct UpdateWin {
    pub open: bool,
    status: Arc<Mutex<Status>>,
    auto_checked: bool,
}

impl UpdateWin {
    fn status(&self) -> Status {
        self.status.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set(status: &Arc<Mutex<Status>>, s: Status) {
        *status.lock().unwrap_or_else(|e| e.into_inner()) = s;
    }

    /// Açılışta bir kez, ayar kapalı değilse sessizce denetler.
    pub fn auto_check(&mut self, ctx: &egui::Context, sh: &SharedRef) {
        if self.auto_checked {
            return;
        }
        self.auto_checked = true;
        if !lock(sh).data.skip_update_check {
            self.start_check(ctx);
        }
    }

    pub fn open_win(&mut self, ctx: &egui::Context) {
        self.open = true;
        if matches!(self.status(), Status::Idle | Status::UpToDate | Status::Failed(_)) {
            self.start_check(ctx);
        }
    }

    fn start_check(&self, ctx: &egui::Context) {
        let status = self.status.clone();
        Self::set(&status, Status::Checking);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let s = match check() {
                Ok(Some(rel)) => Status::Available(rel),
                Ok(None) => Status::UpToDate,
                Err(e) => Status::Failed(e),
            };
            Self::set(&status, s);
            ctx.request_repaint();
        });
    }

    fn start_install(&self, ctx: &egui::Context, sh: &SharedRef, rel: Release) {
        let status = self.status.clone();
        let ctx = ctx.clone();
        let sh = sh.clone();
        Self::set(&status, Status::Downloading { done: 0, total: 0, version: rel.version.clone() });
        std::thread::spawn(move || {
            let progress = |done, total| {
                Self::set(&status, Status::Downloading { done, total, version: rel.version.clone() });
                ctx.request_repaint();
            };
            let res = download(&rel, &progress).and_then(|files| {
                Self::set(&status, Status::Installing);
                ctx.request_repaint();
                install(&files)
            });
            match res {
                Ok(()) => {
                    {
                        let s = lock(&sh);
                        s.save();
                    }
                    lock(&sh).log(format!("⬆ Lab Kilit {} kuruluyor, panel yeniden başlatılacak", rel.version));
                    // Kurulum programının dosyaları değiştirebilmesi için panel kapanır.
                    std::thread::sleep(Duration::from_millis(1500));
                    std::process::exit(0);
                }
                Err(e) => {
                    Self::set(&status, Status::Failed(e));
                    ctx.request_repaint();
                }
            }
        });
    }

    /// Durum çubuğu için kısa bilgi: yeni sürüm varsa tıklanabilir bağlantı.
    pub fn status_link(&mut self, ui: &mut egui::Ui) {
        if let Status::Available(rel) = self.status() {
            let link = ui.link(RichText::new(format!("🆕 Yeni sürüm: v{}", rel.version)).strong().color(Color32::from_rgb(20, 120, 50)));
            if link.clicked() {
                self.open = true;
            }
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, sh: &SharedRef) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        let status = self.status();
        dialog(ctx, "Güncelleme", &mut open, [560.0, 440.0]).show(ctx, |ui| {
            ui.label(format!("Kurulu sürüm: v{VERSION}"));
            ui.add_space(6.0);
            match &status {
                Status::Idle | Status::Checking => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("GitHub'da yeni sürüm denetleniyor…");
                    });
                }
                Status::UpToDate => {
                    ui.colored_label(Color32::from_rgb(30, 130, 60), "✔ Lab Kilit güncel.");
                    if ui.button("🔄 Yeniden denetle").clicked() {
                        self.start_check(ctx);
                    }
                }
                Status::Available(rel) => {
                    ui.label(RichText::new(format!("🆕 Yeni sürüm: v{}", rel.version)).size(18.0).strong());
                    if !rel.notes.trim().is_empty() {
                        egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                            ui.label(rel.notes.trim());
                        });
                    }
                    ui.add_space(6.0);
                    let can_install = installed_copy() && this_plan(&rel.version).is_some();
                    ui.horizontal(|ui| {
                        if can_install && ui.button(RichText::new("⬇ İndir ve Kur").strong()).clicked() {
                            self.start_install(ctx, sh, rel.clone());
                        }
                        if ui.button("🌐 Sürüm sayfasını aç").clicked() {
                            open_url(&rel.page);
                        }
                    });
                    if can_install {
                        ui.weak(if cfg!(windows) {
                            "Kurulum yönetici onayı ister. Onaylayınca panel kapanır, kurulum bitince \
                             yeniden açılır. Öğrenci bilgisayarlarını sonra araç çubuğundaki ⬆ Güncelle düğmesiyle güncelleyin."
                        } else {
                            "Paketler yönetici parolasıyla (pkexec) kurulur ve panel yeniden açılır. \
                             Öğrenci bilgisayarlarını sonra araç çubuğundaki ⬆ Güncelle düğmesiyle güncelleyin."
                        });
                    } else {
                        ui.weak("Bu panel bir kurulum programıyla kurulmamış. Yeni sürümü sürüm sayfasından indirin.");
                    }
                }
                Status::Downloading { done, total, version } => {
                    ui.label(format!("v{version} indiriliyor…"));
                    let frac = if *total > 0 { *done as f32 / *total as f32 } else { 0.0 };
                    ui.add(egui::ProgressBar::new(frac).show_percentage());
                    ui.weak(format!("{} / {}", lab_common::util::human_size(*done), lab_common::util::human_size(*total)));
                }
                Status::Installing => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Kuruluyor… Panel birazdan kapanıp yeniden açılacak.");
                    });
                }
                Status::Failed(e) => {
                    ui.colored_label(Color32::from_rgb(190, 40, 40), format!("⚠ {e}"));
                    ui.horizontal(|ui| {
                        if ui.button("🔄 Yeniden dene").clicked() {
                            self.start_check(ctx);
                        }
                        if ui.button("🌐 Sürüm sayfasını aç").clicked() {
                            open_url(RELEASES_URL);
                        }
                    });
                }
            }
            ui.separator();
            let mut auto = !lock(sh).data.skip_update_check;
            if ui.checkbox(&mut auto, "Panel açılışında güncellemeleri denetle").changed() {
                let mut s = lock(sh);
                s.data.skip_update_check = !auto;
                s.save();
            }
        });
        if matches!(status, Status::Checking | Status::Downloading { .. } | Status::Installing) {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        self.open = open && self.open;
    }
}

fn open_url(url: &str) {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(url).spawn();
    #[cfg(not(windows))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("v1.4.2"), Some((1, 4, 2)));
        assert_eq!(parse_version("1.10"), Some((1, 10, 0)));
        assert_eq!(parse_version("v2.0.0-beta"), Some((2, 0, 0)));
        assert_eq!(parse_version("sürüm"), None);
        assert!(is_newer("v1.4.2", "1.4.1"));
        assert!(is_newer("v1.10.0", "1.9.9"));
        assert!(!is_newer("v1.4.1", "1.4.1"));
        assert!(!is_newer("v1.3.9", "1.4.1"));
        assert!(!is_newer("garip", "1.4.1"));
    }

    #[test]
    fn plans() {
        let p = plan_for("1.5.0", "windows", "x86_64", None, false).unwrap();
        assert_eq!(p.files, ["LabKilit-Setup-1.5.0-x64.exe"]);
        assert_eq!(p.sums, "WINDOWS-SHA256SUMS.txt");
        assert_eq!(plan_for("1.5.0", "windows", "x86", None, false).unwrap().files, ["LabKilit-Setup-1.5.0-x86.exe"]);
        let p = plan_for("1.5.0", "linux", "x86_64", None, true).unwrap();
        assert_eq!(p.files, ["lab-yonetim_1.5.0-1_amd64.deb", "lab-istemci_1.5.0-1_amd64.deb"]);
        assert_eq!(p.sums, "LINUX-SHA256SUMS.txt");
        let p = plan_for("1.5.0", "linux", "x86_64", Some("pardus23"), false).unwrap();
        assert_eq!(p.files, ["lab-yonetim_1.5.0-1pardus23_amd64.deb"]);
        assert_eq!(p.sums, "LINUX-PARDUS23-SHA256SUMS.txt");
        let p = plan_for("1.5.0", "linux", "x86", None, false).unwrap();
        assert_eq!(p.files, ["lab-yonetim_1.5.0-1_i386.deb"]);
        assert_eq!(p.sums, "LINUX-I386-SHA256SUMS.txt");
        assert_eq!(plan_for("1.5.0", "macos", "aarch64", None, false), None);
    }

    #[test]
    fn checksum_lines() {
        let h = "a".repeat(64);
        let list = format!("{h}  dist/lab-yonetim_1.5.0-1_amd64.deb\n{}  LabKilit-Setup-1.5.0-x64.exe\n", "B".repeat(64));
        assert_eq!(sum_for(&list, "lab-yonetim_1.5.0-1_amd64.deb"), Some(h));
        assert_eq!(sum_for(&list, "LabKilit-Setup-1.5.0-x64.exe"), Some("b".repeat(64)));
        assert_eq!(sum_for(&list, "lab-istemci_1.5.0-1_amd64.deb"), None);
    }

    /// Gerçek GitHub sürümünün beklenen dosyaları içerdiğini denetler (ağ gerekir; CI'da çalışır).
    #[test]
    #[ignore]
    fn latest_release_has_assets() {
        let rel: GhRelease = agent().get(API_URL).call().unwrap().into_json().unwrap();
        let v = rel.tag_name.trim_start_matches('v');
        let names: Vec<&str> = rel.assets.iter().map(|a| a.name.as_str()).collect();
        for (os, arch, variant) in [("windows", "x86_64", None), ("windows", "x86", None), ("linux", "x86_64", None), ("linux", "x86", None), ("linux", "x86_64", Some("pardus23"))] {
            let p = plan_for(v, os, arch, variant, true).unwrap();
            for f in p.files.iter().chain([&p.sums]) {
                assert!(names.contains(&f.as_str()), "{f} yok ({os}/{arch}/{variant:?})");
            }
        }
        // Kurulum paketi penceresinin indirdiği tam kurulum programları da sürümde (imzalı listelerle).
        for p in lab_common::release::PACKAGE_PLATFORMS {
            let f = lab_common::release::setup_files(v, p).unwrap();
            for n in [f.file.clone(), f.sums.clone(), f.sig()] {
                assert!(names.contains(&n.as_str()), "{n} yok ({p})");
            }
        }
    }
}
