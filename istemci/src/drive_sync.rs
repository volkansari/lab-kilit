//! Google Drive klasörlerinin öğrenci bilgisayarında eşitlenmesi.
//!
//! Drive'a yalnızca yönetim bilgisayarı bağlanır. Yönetim, klasörlerin içerik listesini
//! yapılandırma paketiyle (`ClientBundle::drive`) gönderir; istemci eksik veya değişmiş
//! dosyaları yönetimden çeker (`transfer::fetch_file`), Drive'dan silinenleri kaldırır.
//! Dosyalar ~/LabKilit/Drive/<klasör adı>/ altına yazılır.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::PathBuf;

use lab_common::models::DriveFolderSync;
use lab_common::transfer::{fetch_file, sanitize_file_name};
use lab_common::util::{data_dir, drive_dir, load_json, save_json};
use lab_common::SERVER_FILE_PORT;
use serde::{Deserialize, Serialize};

/// Eşitlenen her dosyanın kaydı: "klasör_id/ad" -> (yerel yol, sürüm)
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct SyncState {
    files: BTreeMap<String, SyncedFile>,
}

#[derive(Clone, Serialize, Deserialize)]
struct SyncedFile {
    path: PathBuf,
    version: String,
}

fn state_path() -> PathBuf {
    data_dir().join("drive-durum.json")
}

#[derive(Default)]
pub struct SyncResult {
    /// (klasör adı, dosya adı) yeni veya güncellenen dosyalar
    pub updated: Vec<(String, String)>,
    pub removed: usize,
    pub errors: Vec<String>,
}

/// Klasörleri yönetimle eşitler. `server` yönetim bilgisayarının IP adresidir.
pub fn sync(server: &str, secret: &str, folders: &[DriveFolderSync]) -> SyncResult {
    let mut res = SyncResult::default();
    let mut state: SyncState = load_json(&state_path()).unwrap_or_default();
    let root = drive_dir();
    let mut wanted: HashSet<String> = HashSet::new();

    for folder in folders {
        let dir = root.join(sanitize_file_name(&folder.name));
        if let Err(e) = fs::create_dir_all(&dir) {
            res.errors.push(format!("{}: klasör oluşturulamadı: {e}", folder.name));
            continue;
        }
        for f in &folder.files {
            let key = format!("{}/{}", folder.id, f.name);
            wanted.insert(key.clone());
            let path = dir.join(sanitize_file_name(&f.name));
            let local_size = fs::metadata(&path).ok().filter(|m| m.is_file()).map(|m| m.len());
            let same_version = state.files.get(&key).is_some_and(|s| s.version == f.version && s.path == path);
            if same_version && local_size == Some(f.size) {
                continue;
            }
            match fetch_file(server, SERVER_FILE_PORT, secret, &folder.id, &f.name, &path) {
                Ok(_) => {
                    state.files.insert(key, SyncedFile { path, version: f.version.clone() });
                    res.updated.push((folder.name.clone(), f.name.clone()));
                }
                Err(e) => res.errors.push(format!("{}/{}: {e}", folder.name, f.name)),
            }
        }
    }

    // Drive'dan silinen (veya bu bilgisayarın grubundan çıkarılan) dosyalar kaldırılır.
    // Yalnızca eşitlemenin kendi yazdığı dosyalara dokunulur.
    let stale: Vec<String> = state.files.keys().filter(|k| !wanted.contains(*k)).cloned().collect();
    for key in stale {
        if let Some(s) = state.files.remove(&key) {
            if fs::remove_file(&s.path).is_ok() {
                res.removed += 1;
            }
            if let Some(parent) = s.path.parent() {
                // Boşaldıysa klasörü de kaldır (dolu klasörde başarısız olur, sorun değil).
                let _ = fs::remove_dir(parent);
            }
        }
    }

    if let Err(e) = save_json(&state_path(), &state) {
        res.errors.push(format!("Eşitleme durumu kaydedilemedi: {e}"));
    }
    res
}
