//! Sınıf Drive hesabının doğrudan eşitlenmesi (Lab Kilit servisi, yönetici yetkisiyle).
//!
//! Panel, bilgisayarın grubuna bağlanmış Google hesabının yetkisini (salt okuma) servise şifreli ve
//! imzalı gönderir; yetki yalnızca servisin okuyabildiği klasörde (`drive-hesap.json`) saklanır.
//! Servis klasörü düzenli aralıklarla Drive'dan indirir ve herkesin okuyabildiği, yalnızca servisin
//! yazabildiği bir klasöre koyar. Öğrenci oturumundaki ajan dosyaları oradan kendi
//! `~/LabKilit/Drive` klasörüne kopyalar (bkz. `drive_sync`). Yönetim paneli gerekmez.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use lab_common::gdrive::{plan_entries, ReadDrive};
use lab_common::models::{DriveFileInfo, DriveFolderSync};
use lab_common::protocol::DirectDrive;
use lab_common::transfer::sanitize_file_name;
use serde::{Deserialize, Serialize};

/// Ajanın okuduğu liste dosyası (paylaşılan klasörde).
pub const LIST_FILE: &str = "liste.json";
const ACCOUNT_FILE: &str = "drive-hesap.json";

/// "Şimdi eşitle" isteği (yeni hesap geldi).
static SYNC_NOW: AtomicBool = AtomicBool::new(false);

/// Servis klasöründe saklanan hesap.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Account {
    /// Panelin `drive_rev` değeri
    pub rev: String,
    pub drive: DirectDrive,
}

/// Paylaşılan klasördeki liste: ajan bundan okur.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SharedList {
    pub folder: Option<DriveFolderSync>,
    pub last_sync: String,
    pub error: Option<String>,
}

/// Herkesin okuyabildiği, yalnızca servisin yazabildiği klasör.
pub fn shared_dir() -> PathBuf {
    #[cfg(windows)]
    {
        crate::servis::service_dir().join("drive")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/var/lib/lab-kilit-drive")
    }
}

/// Ajan tarafı: servisin indirdiği klasör (yoksa `None`).
pub fn read_shared() -> Option<(SharedList, PathBuf)> {
    let dir = shared_dir();
    let list: SharedList = serde_json::from_slice(&fs::read(dir.join(LIST_FILE)).ok()?).ok()?;
    let folder = list.folder.as_ref()?;
    let files = dir.join(sanitize_file_name(&folder.id));
    Some((list, files))
}

/// Paylaşılan klasörü hazırlar: yalnızca servis yazar, kullanıcılar okur.
fn prepare_shared(dir: &Path) -> Result<(), String> {
    if fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!("{} bir bağlantı (symlink); güvenlik için kullanılmadı.", dir.display()));
    }
    fs::create_dir_all(dir).map_err(|e| format!("{} oluşturulamadı: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let meta = fs::metadata(dir).map_err(|e| e.to_string())?;
        if meta.uid() != 0 {
            return Err(format!("{} kök kullanıcıya ait değil.", dir.display()));
        }
        fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }
    #[cfg(windows)]
    {
        // SYSTEM ve Yöneticiler tam yetki, Kullanıcılar (S-1-5-32-545) yalnızca okuma.
        let ok = crate::platform::hidden_status(
            "icacls",
            &[
                &dir.to_string_lossy(),
                "/inheritance:r",
                "/grant:r",
                "*S-1-5-18:(OI)(CI)F",
                "*S-1-5-32-544:(OI)(CI)F",
                "*S-1-5-32-545:(OI)(CI)RX",
                "/q",
            ],
        );
        if !ok {
            return Err("Drive klasörünün izinleri ayarlanamadı".into());
        }
    }
    Ok(())
}

pub fn load_account(service_dir: &Path) -> Option<Account> {
    fs::read(service_dir.join(ACCOUNT_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

/// Panelden gelen hesabı kaydeder (boşsa siler) ve eşitlemeyi hemen başlatır.
pub fn save_account(service_dir: &Path, acc: &Account) -> Result<(), String> {
    let path = service_dir.join(ACCOUNT_FILE);
    if acc.drive.refresh_token.is_empty() {
        let _ = fs::remove_file(&path);
    } else {
        let data = serde_json::to_vec(acc).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("yeni");
        fs::write(&tmp, data).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    }
    SYNC_NOW.store(true, Ordering::SeqCst);
    Ok(())
}

/// Hesabın sürümü (ajan paneldekiyle karşılaştırır); hesap yoksa boş.
pub fn account_rev(service_dir: &Path) -> String {
    load_account(service_dir).map(|a| a.rev).unwrap_or_default()
}

fn write_list(dir: &Path, list: &SharedList) {
    let path = dir.join(LIST_FILE);
    let tmp = dir.join("liste.yeni");
    if fs::write(&tmp, serde_json::to_vec_pretty(list).unwrap_or_default()).is_ok() {
        let _ = fs::rename(&tmp, &path);
    }
}

/// Paylaşılan klasördeki her şeyi siler (hesap kaldırıldı).
fn clear_shared(dir: &Path) {
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                let _ = fs::remove_dir_all(&p);
            } else {
                let _ = fs::remove_file(&p);
            }
        }
    }
}

/// Arka plan eşitleme iş parçacığı.
pub fn start(service_dir: PathBuf) {
    thread::spawn(move || {
        let shared = shared_dir();
        let mut api: Option<(String, ReadDrive)> = None;
        let mut last: Option<Instant> = None;
        let mut had_account = true;
        loop {
            thread::sleep(Duration::from_secs(2));
            let force = SYNC_NOW.swap(false, Ordering::SeqCst);
            let Some(acc) = load_account(&service_dir) else {
                if had_account || force {
                    clear_shared(&shared);
                    had_account = false;
                    api = None;
                }
                continue;
            };
            had_account = true;
            let poll = u64::from(acc.drive.poll_secs.max(30));
            if !force && last.is_some_and(|t| t.elapsed() < Duration::from_secs(poll)) {
                continue;
            }
            last = Some(Instant::now());
            if let Err(e) = prepare_shared(&shared) {
                eprintln!("[lab-kilit-servis] {e}");
                continue;
            }
            if api.as_ref().is_none_or(|(t, _)| *t != acc.drive.refresh_token) {
                api = Some((acc.drive.refresh_token.clone(), ReadDrive::new(&acc.drive.client_id, &acc.drive.client_secret, &acc.drive.refresh_token)));
            }
            let Some((_, a)) = api.as_mut() else { continue };
            let old: SharedList = fs::read(shared.join(LIST_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            let list = sync_folder(a, &acc.drive, &shared, old);
            write_list(&shared, &list);
        }
    });
}

/// Klasörü indirir; listede yalnızca indirilmiş dosyalar yer alır.
fn sync_folder(api: &mut ReadDrive, d: &DirectDrive, shared: &Path, old: SharedList) -> SharedList {
    let now = chrono::Local::now().format("%d.%m.%Y %H:%M:%S").to_string();
    let dir = shared.join(sanitize_file_name(&d.folder_id));
    // Klasör değiştiyse eskisini temizle.
    if let Some(of) = &old.folder {
        if of.id != d.folder_id {
            let _ = fs::remove_dir_all(shared.join(sanitize_file_name(&of.id)));
        }
    }
    let old_files: Vec<DriveFileInfo> = old.folder.filter(|f| f.id == d.folder_id).map(|f| f.files).unwrap_or_default();
    let remote = match api.list_files(&d.folder_id) {
        Ok(r) => r,
        Err(e) => {
            // Bağlantı yokken eski liste geçerli kalır.
            let folder = (!old_files.is_empty()).then(|| DriveFolderSync { id: d.folder_id.clone(), name: d.folder_name.clone(), files: old_files });
            return SharedList { folder, last_sync: old.last_sync, error: Some(e) };
        }
    };
    if let Err(e) = fs::create_dir_all(&dir) {
        return SharedList { folder: None, last_sync: now, error: Some(e.to_string()) };
    }
    let mut files = Vec::new();
    let mut errors = Vec::new();
    for (r, name, version) in plan_entries(remote) {
        let path = dir.join(&name);
        if let Some(o) = old_files.iter().find(|o| o.name == name && o.version == version) {
            if fs::metadata(&path).is_ok_and(|m| m.len() == o.size) {
                files.push(o.clone());
                continue;
            }
        }
        match api.download(&r, &path) {
            Ok(size) => files.push(DriveFileInfo { name, size, version }),
            Err(e) => {
                errors.push(format!("{}: {e}", r.name));
                if let Some(o) = old_files.iter().find(|o| o.name == name) {
                    files.push(o.clone());
                }
            }
        }
    }
    // Drive'dan silinenler paylaşılan klasörden de silinir.
    if let Ok(rd) = fs::read_dir(&dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if !files.iter().any(|f| f.name == n) {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    SharedList {
        folder: Some(DriveFolderSync { id: d.folder_id.clone(), name: d.folder_name.clone(), files }),
        last_sync: now,
        error: (!errors.is_empty()).then(|| errors.join("\n")),
    }
}
