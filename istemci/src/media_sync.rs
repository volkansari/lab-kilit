//! Kilit ekranı medyasının (resim / video) öğrenci bilgisayarına çekilmesi.
//!
//! Liste yapılandırma paketiyle (`ClientBundle::media`) gelir; eksik dosyalar yönetimin
//! dosya portundan çekilir (`transfer::fetch_file`) ve `media_cache_dir()` altında saklanır.
//! Listeden çıkarılan dosyalar silinir. Sunucuya ulaşılamasa da önbellekteki dosyalar
//! kilit ekranında gösterilmeye devam eder.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use lab_common::models::{MediaItem, MEDIA_FETCH_FOLDER};
use lab_common::transfer::{fetch_file, sanitize_file_name};
use lab_common::util::media_cache_dir;
use lab_common::SERVER_FILE_PORT;

/// Öğenin önbellekteki yolu.
pub fn local_path(dir: &Path, m: &MediaItem) -> PathBuf {
    dir.join(sanitize_file_name(&m.file))
}

/// Dosya önbellekte ve tam boyutta mı?
pub fn is_ready(dir: &Path, m: &MediaItem) -> bool {
    fs::metadata(local_path(dir, m)).map(|md| md.is_file() && md.len() == m.size).unwrap_or(false)
}

#[derive(Default)]
pub struct SyncResult {
    pub downloaded: usize,
    pub removed: usize,
    pub errors: Vec<String>,
}

/// Önbelleği listeyle eşitler. `server` yönetim bilgisayarının adresidir.
pub fn sync(server: &str, secret: &str, items: &[MediaItem]) -> SyncResult {
    sync_into(&media_cache_dir(), server, SERVER_FILE_PORT, secret, items)
}

fn sync_into(dir: &Path, server: &str, port: u16, secret: &str, items: &[MediaItem]) -> SyncResult {
    let mut res = SyncResult::default();
    let mut wanted: HashSet<PathBuf> = HashSet::new();
    for m in items {
        let path = local_path(dir, m);
        wanted.insert(path.clone());
        if is_ready(dir, m) {
            continue;
        }
        match fetch_file(server, port, secret, MEDIA_FETCH_FOLDER, &m.file, &path) {
            Ok(n) if n == m.size => res.downloaded += 1,
            Ok(n) => {
                let _ = fs::remove_file(&path);
                res.errors.push(format!("{}: boyut uyuşmuyor ({n} / {})", m.title, m.size));
            }
            Err(e) => res.errors.push(format!("{}: {e}", m.title)),
        }
    }
    // Listeden çıkarılan dosyalar (ve yarım kalmış .part dosyaları) silinir.
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_file() && !wanted.contains(&p) && fs::remove_file(&p).is_ok() {
                res.removed += 1;
            }
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use lab_common::models::MediaKind;
    use lab_common::transfer::{serve_files_with_fetch, FetchFn, SecretFn};
    use std::sync::Arc;

    #[test]
    fn sync_downloads_and_removes() {
        let base = std::env::temp_dir().join(format!("labkilit-medya-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (src, cache, inbox) = (base.join("kaynak"), base.join("onbellek"), base.join("gelen"));
        for d in [&src, &cache, &inbox] {
            fs::create_dir_all(d).unwrap();
        }
        let data = vec![7u8; 70_000];
        fs::write(src.join("3-afis.png"), &data).unwrap();
        fs::write(cache.join("eski-video.mp4"), b"eski").unwrap();

        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let secret: SecretFn = Arc::new(|| Some("gizli".to_string()));
        let src2 = src.clone();
        let fetch: FetchFn = Arc::new(move |folder: &str, name: &str| {
            (folder == MEDIA_FETCH_FOLDER).then(|| src2.join(name)).filter(|p| p.is_file())
        });
        serve_files_with_fetch(port, secret, inbox, Arc::new(|_: PathBuf, _: String| {}), Some(fetch)).unwrap();

        let item = MediaItem {
            id: 3,
            file: "3-afis.png".into(),
            title: "afis.png".into(),
            kind: MediaKind::Image,
            size: data.len() as u64,
            seconds: 10,
            groups: vec![],
            enabled: true,
        };
        let addr = format!("127.0.0.1:{port}");
        let r = sync_into(&cache, &addr, port, "gizli", std::slice::from_ref(&item));
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert_eq!(r.downloaded, 1);
        assert_eq!(r.removed, 1);
        assert!(is_ready(&cache, &item));
        assert!(!cache.join("eski-video.mp4").exists());

        // İkinci eşitlemede indirilecek bir şey kalmaz.
        let r = sync_into(&cache, &addr, port, "gizli", std::slice::from_ref(&item));
        assert_eq!((r.downloaded, r.removed, r.errors.len()), (0, 0, 0));

        // Listeden çıkarılınca silinir.
        let r = sync_into(&cache, &addr, port, "gizli", &[]);
        assert_eq!(r.removed, 1);
        assert!(!is_ready(&cache, &item));
        let _ = fs::remove_dir_all(&base);
    }
}
