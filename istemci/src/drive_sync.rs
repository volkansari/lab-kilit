//! Google Drive klasörlerinin öğrenci bilgisayarında eşitlenmesi.
//!
//! İki kaynak vardır, ikisi birlikte de kullanılabilir:
//! - Yönetim paneli: panel Drive'a bağlanır, klasörlerin içerik listesini yapılandırma paketiyle
//!   (`ClientBundle::drive`) gönderir; istemci eksik veya değişmiş dosyaları yönetimden çeker
//!   (`transfer::fetch_file`).
//! - Sınıf hesabı (doğrudan): bilgisayardaki Lab Kilit servisi grubun Drive klasörünü kendisi indirir
//!   (`servis_drive`); ajan dosyaları servisin paylaşılan klasöründen kopyalar. Panel gerekmez.
//!
//! Aynı dosya her iki kaynakta da varsa (aynı klasör ve sürüm) yerel kopya kullanılır.
//! Sunucuya ulaşılamıyorsa paneldeki klasörlerin dosyalarına dokunulmaz (silinmez).
//! Dosyalar ~/LabKilit/Drive/<klasör adı>/ altına yazılır.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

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

/// Dosyanın nereden alınacağı
enum Source<'a> {
    /// Yönetimden çek (sunucu bağlıysa)
    Server,
    /// Servisin paylaşılan klasöründen kopyala
    Local(&'a Path),
}

/// Klasörleri eşitler.
/// - `server`: yönetim bilgisayarının IP adresi (bağlı değilse `None`; o zaman panel klasörleri olduğu gibi kalır)
/// - `folders`: yönetimin gönderdiği klasörler
/// - `direct`: servisin doğrudan eşitlediği sınıf klasörü ve dosyalarının bulunduğu paylaşılan klasör
pub fn sync(server: Option<&str>, secret: &str, folders: &[DriveFolderSync], direct: Option<&(DriveFolderSync, PathBuf)>) -> SyncResult {
    let mut res = SyncResult::default();
    let mut state: SyncState = load_json(&state_path()).unwrap_or_default();
    let root = drive_dir();
    let mut wanted: HashSet<String> = HashSet::new();

    let plan = plan(folders, direct);
    for (folder, dir_name, files) in plan {
        let dir = root.join(sanitize_file_name(&dir_name));
        for (f, src) in files {
            let key = format!("{}/{}", folder.id, f.name);
            wanted.insert(key.clone());
            let path = dir.join(sanitize_file_name(&f.name));
            let local_size = fs::metadata(&path).ok().filter(|m| m.is_file()).map(|m| m.len());
            let same_version = state.files.get(&key).is_some_and(|s| s.version == f.version && s.path == path);
            if same_version && local_size == Some(f.size) {
                continue;
            }
            if let Err(e) = fs::create_dir_all(&dir) {
                res.errors.push(format!("{dir_name}: klasör oluşturulamadı: {e}"));
                continue;
            }
            let got = match src {
                Source::Local(shared) => copy_file(&shared.join(sanitize_file_name(&f.name)), &path),
                Source::Server => match server {
                    Some(server) => fetch_file(server, SERVER_FILE_PORT, secret, &folder.id, &f.name, &path).map(|_| ()),
                    // Sunucu yok: dosya olduğu gibi kalır, sonra yeniden denenir.
                    None => continue,
                },
            };
            match got {
                Ok(()) => {
                    state.files.insert(key, SyncedFile { path, version: f.version.clone() });
                    res.updated.push((dir_name.clone(), f.name.clone()));
                }
                Err(e) => res.errors.push(format!("{dir_name}/{}: {e}", f.name)),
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

/// Hangi klasörün hangi dosyasının nereden alınacağı: (klasör, yerel klasör adı, [(dosya, kaynak)])
#[allow(clippy::type_complexity)]
fn plan<'a>(
    folders: &'a [DriveFolderSync],
    direct: Option<&'a (DriveFolderSync, PathBuf)>,
) -> Vec<(&'a DriveFolderSync, String, Vec<(&'a lab_common::models::DriveFileInfo, Source<'a>)>)> {
    let mut out = Vec::new();
    for folder in folders {
        let files: Vec<(&lab_common::models::DriveFileInfo, Source)> = folder
            .files
            .iter()
            .map(|f| {
                // Aynı klasör servis tarafından da eşitleniyorsa ve sürüm aynıysa yerelden kopyala.
                let local = direct
                    .filter(|(d, _)| d.id == folder.id)
                    .filter(|(d, _)| d.files.iter().any(|x| x.name == f.name && x.version == f.version))
                    .map(|(_, dir)| Source::Local(dir.as_path()));
                (f, local.unwrap_or(Source::Server))
            })
            .collect();
        out.push((folder, folder.name.clone(), files));
    }
    if let Some((d, dir)) = direct {
        // Panel aynı klasörü zaten gönderiyorsa yalnızca onda olmayan dosyalar eklenir.
        let same = folders.iter().find(|f| f.id == d.id);
        let mut name = d.name.clone();
        if same.is_none() && folders.iter().any(|f| f.name.to_lowercase() == name.to_lowercase()) {
            name = format!("{name} (sınıf hesabı)");
        }
        let files: Vec<_> = d
            .files
            .iter()
            .filter(|f| same.is_none_or(|s| !s.files.iter().any(|x| x.name == f.name)))
            .map(|f| (f, Source::Local(dir.as_path())))
            .collect();
        match same {
            Some(_) => {
                if let Some(entry) = out.iter_mut().find(|(f, _, _)| f.id == d.id) {
                    entry.2.extend(files);
                }
            }
            None => out.push((d, name, files)),
        }
    }
    out
}

/// Servisin paylaşılan klasöründen kopyalar (önce geçici dosyaya).
fn copy_file(from: &Path, to: &Path) -> Result<(), String> {
    let part = to.with_file_name(format!("{}.part", to.file_name().unwrap_or_default().to_string_lossy()));
    fs::copy(from, &part).map_err(|e| format!("kopyalanamadı: {e}"))?;
    fs::rename(&part, to).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lab_common::models::DriveFileInfo;

    fn folder(id: &str, name: &str, files: &[(&str, &str)]) -> DriveFolderSync {
        DriveFolderSync {
            id: id.into(),
            name: name.into(),
            files: files.iter().map(|(n, v)| DriveFileInfo { name: (*n).into(), size: 1, version: (*v).into() }).collect(),
        }
    }

    fn sources(p: &[(&DriveFolderSync, String, Vec<(&DriveFileInfo, Source)>)]) -> Vec<(String, String, bool)> {
        p.iter()
            .flat_map(|(_, dir, files)| files.iter().map(move |(f, s)| (dir.clone(), f.name.clone(), matches!(s, Source::Local(_)))))
            .collect()
    }

    #[test]
    fn merge_server_and_direct() {
        let shared = PathBuf::from("paylasim");
        // Farklı klasörler, aynı ad: sınıf hesabının klasörü ayrı adla eklenir.
        let server = vec![folder("A", "10-A", &[("odev.pdf", "1")])];
        let direct = (folder("B", "10-A", &[("not.pdf", "2")]), shared.clone());
        let p = plan(&server, Some(&direct));
        assert_eq!(
            sources(&p),
            vec![("10-A".into(), "odev.pdf".into(), false), ("10-A (sınıf hesabı)".into(), "not.pdf".into(), true)]
        );

        // Aynı klasör iki kaynakta: aynı sürüm yerelden, farklı sürüm sunucudan, yalnız servistekiler eklenir.
        let server = vec![folder("A", "10-A", &[("a.pdf", "1"), ("b.pdf", "1")])];
        let direct = (folder("A", "10-A", &[("a.pdf", "1"), ("b.pdf", "2"), ("c.pdf", "1")]), shared);
        let p = plan(&server, Some(&direct));
        assert_eq!(
            sources(&p),
            vec![
                ("10-A".into(), "a.pdf".into(), true),
                ("10-A".into(), "b.pdf".into(), false),
                ("10-A".into(), "c.pdf".into(), true),
            ]
        );
    }
}
