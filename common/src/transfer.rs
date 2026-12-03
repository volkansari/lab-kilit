//! Bilgisayarlar arası dosya transferi.
//!
//! Gönderen: [çerçeve FileHeader] -> alıcı [çerçeve FileReply::Accept]
//!           -> [ham dosya baytları] -> alıcı [çerçeve FileReply::Done]

use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::crypto::ct_eq;
use crate::net::{connect, read_frame, write_frame};

pub const MAX_FILE_SIZE: u64 = 8 * 1024 * 1024 * 1024; // 8 GB

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileHeader {
    pub secret: String,
    pub sender: String,
    pub file_name: String,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum FileReply {
    Accept,
    Reject(String),
    Done,
}

/// İstemcinin yönetimden eşitlenmiş bir dosyayı (ör. Drive klasörü) istemesi.
/// Gönderim isteğiyle (`FileHeader`) aynı porttan gelir; alan adları farklı olduğu için ayırt edilir.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FetchRequest {
    pub secret: String,
    pub fetch_folder: String,
    pub fetch_name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum FetchReply {
    /// Ardından `size` bayt dosya içeriği gelir.
    Ok { size: u64 },
    Err(String),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Request {
    Upload(FileHeader),
    Fetch(FetchRequest),
}

pub type SecretFn = Arc<dyn Fn() -> Option<String> + Send + Sync>;
pub type ReceivedFn = Arc<dyn Fn(PathBuf, String) + Send + Sync>;
/// (klasör, dosya adı) -> sunulacak dosyanın yolu
pub type FetchFn = Arc<dyn Fn(&str, &str) -> Option<PathBuf> + Send + Sync>;

/// Yönetimden bir dosyayı çeker ve `dest` yoluna yazar (önce .part, sonra üzerine yazarak yeniden adlandırır).
pub fn fetch_file(addr: &str, default_port: u16, secret: &str, folder: &str, name: &str, dest: &Path) -> Result<u64, String> {
    let mut stream = connect(addr, default_port, Duration::from_secs(5)).map_err(|e| format!("Bağlanılamadı ({addr}): {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    let req = FetchRequest { secret: secret.into(), fetch_folder: folder.into(), fetch_name: name.into() };
    write_frame(&mut stream, &req).map_err(|e| e.to_string())?;
    let size = match read_frame::<_, FetchReply>(&mut stream).map_err(|e| e.to_string())? {
        FetchReply::Ok { size } => size,
        FetchReply::Err(e) => return Err(e),
    };
    if size > MAX_FILE_SIZE {
        return Err("Dosya çok büyük".into());
    }
    if let Some(dir) = dest.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let part = dest.with_file_name(format!("{}.part", dest.file_name().unwrap_or_default().to_string_lossy()));
    let file = File::create(&part).map_err(|e| e.to_string())?;
    let mut w = BufWriter::new(file);
    let copied = io::copy(&mut (&mut stream).take(size), &mut w);
    let ok = matches!(copied, Ok(n) if n == size) && w.flush().is_ok();
    drop(w);
    if !ok {
        let _ = fs::remove_file(&part);
        return Err("Transfer yarıda kesildi".into());
    }
    fs::rename(&part, dest).map_err(|e| e.to_string())?;
    Ok(size)
}

/// Bir dosyayı `addr` adresine gönderir. `progress(gönderilen, toplam)` çağrılır.
pub fn send_file(
    addr: &str,
    default_port: u16,
    secret: &str,
    sender: &str,
    path: &Path,
    mut progress: impl FnMut(u64, u64),
) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|e| format!("Dosya okunamadı: {e}"))?;
    if !meta.is_file() {
        return Err("Yalnızca dosya gönderilebilir (klasör değil).".into());
    }
    let size = meta.len();
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "dosya".into());
    let mut stream = connect(addr, default_port, Duration::from_secs(5)).map_err(|e| format!("Bağlanılamadı ({addr}): {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    let header = FileHeader { secret: secret.into(), sender: sender.into(), file_name, size };
    write_frame(&mut stream, &header).map_err(|e| e.to_string())?;
    match read_frame::<_, FileReply>(&mut stream).map_err(|e| e.to_string())? {
        FileReply::Accept => {}
        FileReply::Reject(r) => return Err(format!("Alıcı reddetti: {r}")),
        FileReply::Done => return Err("Beklenmeyen yanıt".into()),
    }
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut sent = 0u64;
    progress(0, size);
    while sent < size {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("Dosya gönderim sırasında kısaldı".into());
        }
        let n = n.min((size - sent) as usize);
        stream.write_all(&buf[..n]).map_err(|e| format!("Gönderim hatası: {e}"))?;
        sent += n as u64;
        progress(sent, size);
    }
    stream.flush().map_err(|e| e.to_string())?;
    match read_frame::<_, FileReply>(&mut stream).map_err(|e| e.to_string())? {
        FileReply::Done => Ok(()),
        FileReply::Reject(r) => Err(r),
        FileReply::Accept => Err("Beklenmeyen yanıt".into()),
    }
}

/// Uzak taraftan gelen dosya adını güvenli hale getirir (dizin geçişini engeller).
pub fn sanitize_file_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .take(200)
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').trim().to_string();
    if cleaned.is_empty() {
        "dosya".into()
    } else {
        cleaned
    }
}

/// Aynı adlı dosya varsa "ad (1).uzantı" biçiminde yeni bir yol üretir.
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let path = Path::new(name);
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for i in 1.. {
        let candidate = dir.join(format!("{stem} ({i}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!()
}

/// `port` üzerinde dosya kabul eden sunucuyu arka planda başlatır.
pub fn serve_files(port: u16, secret: SecretFn, dir: PathBuf, on_received: ReceivedFn) -> io::Result<()> {
    serve_files_with_fetch(port, secret, dir, on_received, None)
}

/// `serve_files` gibi; ayrıca `fetch` verilirse istemcilerin dosya çekmesine izin verir.
pub fn serve_files_with_fetch(
    port: u16,
    secret: SecretFn,
    dir: PathBuf,
    on_received: ReceivedFn,
    fetch: Option<FetchFn>,
) -> io::Result<()> {
    let listener = TcpListener::bind(("0.0.0.0", port))?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (secret, dir, cb, fetch) = (secret.clone(), dir.clone(), on_received.clone(), fetch.clone());
            std::thread::spawn(move || {
                if let Ok(Some((path, sender))) = handle_one(stream, &secret, &dir, fetch.as_ref()) {
                    cb(path, sender);
                }
            });
        }
    });
    Ok(())
}

fn handle_one(
    mut stream: TcpStream,
    secret: &SecretFn,
    dir: &Path,
    fetch: Option<&FetchFn>,
) -> Result<Option<(PathBuf, String)>, String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    match read_frame::<_, Request>(&mut stream).map_err(|e| e.to_string())? {
        Request::Upload(header) => receive_one(stream, secret, dir, header).map(Some),
        Request::Fetch(req) => {
            serve_one(stream, secret, fetch, req)?;
            Ok(None)
        }
    }
}

fn serve_one(mut stream: TcpStream, secret: &SecretFn, fetch: Option<&FetchFn>, req: FetchRequest) -> Result<(), String> {
    let deny = |stream: &mut TcpStream, why: &str| {
        let _ = write_frame(stream, &FetchReply::Err(why.into()));
        Err(why.to_string())
    };
    match secret() {
        Some(s) if !s.is_empty() && ct_eq(&s, &req.secret) => {}
        _ => return deny(&mut stream, "Yetkisiz istek"),
    }
    let Some(fetch) = fetch else {
        return deny(&mut stream, "Bu bilgisayar dosya paylaşmıyor");
    };
    let Some(path) = fetch(&req.fetch_folder, &req.fetch_name) else {
        return deny(&mut stream, "Dosya bulunamadı");
    };
    let mut f = File::open(&path).map_err(|e| e.to_string())?;
    let size = f.metadata().map_err(|e| e.to_string())?.len();
    write_frame(&mut stream, &FetchReply::Ok { size }).map_err(|e| e.to_string())?;
    let sent = io::copy(&mut (&mut f).take(size), &mut stream).map_err(|e| e.to_string())?;
    if sent != size {
        return Err("Dosya gönderim sırasında kısaldı".into());
    }
    stream.flush().map_err(|e| e.to_string())
}

fn receive_one(mut stream: TcpStream, secret: &SecretFn, dir: &Path, header: FileHeader) -> Result<(PathBuf, String), String> {
    let reject = |stream: &mut TcpStream, why: &str| {
        let _ = write_frame(stream, &FileReply::Reject(why.into()));
        Err(why.to_string())
    };
    match secret() {
        Some(s) if !s.is_empty() && ct_eq(&s, &header.secret) => {}
        _ => return reject(&mut stream, "Yetkisiz gönderim"),
    }
    if header.size > MAX_FILE_SIZE {
        return reject(&mut stream, "Dosya çok büyük");
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let name = sanitize_file_name(&header.file_name);
    let final_path = unique_path(dir, &name);
    let part_path = final_path.with_file_name(format!(
        "{}.part",
        final_path.file_name().unwrap_or_default().to_string_lossy()
    ));
    let file = File::create(&part_path).map_err(|e| e.to_string())?;
    write_frame(&mut stream, &FileReply::Accept).map_err(|e| e.to_string())?;
    let mut w = BufWriter::new(file);
    let copied = io::copy(&mut (&mut stream).take(header.size), &mut w);
    let ok = matches!(copied, Ok(n) if n == header.size) && w.flush().is_ok();
    drop(w);
    if !ok {
        let _ = fs::remove_file(&part_path);
        return Err("Transfer yarıda kesildi".into());
    }
    fs::rename(&part_path, &final_path).map_err(|e| e.to_string())?;
    let _ = write_frame(&mut stream, &FileReply::Done);
    Ok((final_path, header.sender))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize() {
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("C:\\Windows\\system32\\a.dll"), "a.dll");
        assert_eq!(sanitize_file_name(".."), "dosya");
        assert_eq!(sanitize_file_name("ödev:1?.docx"), "ödev1.docx");
    }

    #[test]
    fn roundtrip() {
        let dir = std::env::temp_dir().join(format!("labkilit-test-{}", crate::crypto::random_token(4)));
        let src = dir.join("kaynak");
        let dst = dir.join("hedef");
        fs::create_dir_all(&src).unwrap();
        let file = src.join("ödev.txt");
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(&file, &data).unwrap();

        let port = 47_000 + (std::process::id() % 1000) as u16;
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        serve_files(
            port,
            Arc::new(|| Some("gizli".to_string())),
            dst.clone(),
            Arc::new(move |p: PathBuf, s: String| {
                let _ = tx.lock().unwrap().send((p, s));
            }),
        )
        .unwrap();

        // Yanlış anahtar reddedilmeli
        let err = send_file(&format!("127.0.0.1:{port}"), port, "yanlis", "test", &file, |_, _| {});
        assert!(err.is_err());

        send_file(&format!("127.0.0.1:{port}"), port, "gizli", "PC-01", &file, |_, _| {}).unwrap();
        let (p, s) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(s, "PC-01");
        assert_eq!(p.file_name().unwrap(), "ödev.txt");
        assert_eq!(fs::read(&p).unwrap(), data);

        // İkinci gönderim üzerine yazmamalı
        send_file(&format!("127.0.0.1:{port}"), port, "gizli", "PC-01", &file, |_, _| {}).unwrap();
        let (p2, _) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(p2.file_name().unwrap(), "ödev (1).txt");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fetch_roundtrip() {
        let dir = std::env::temp_dir().join(format!("labkilit-fetch-{}", crate::crypto::random_token(4)));
        let shared = dir.join("paylasim");
        fs::create_dir_all(&shared).unwrap();
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 253) as u8).collect();
        fs::write(shared.join("ders.pdf"), &data).unwrap();

        let port = 48_000 + (std::process::id() % 1000) as u16;
        let base = shared.clone();
        serve_files_with_fetch(
            port,
            Arc::new(|| Some("gizli".to_string())),
            dir.join("gelen"),
            Arc::new(|_: PathBuf, _: String| {}),
            Some(Arc::new(move |folder: &str, name: &str| {
                (folder == "klasor1").then(|| base.join(sanitize_file_name(name))).filter(|p| p.is_file())
            })),
        )
        .unwrap();
        let addr = format!("127.0.0.1:{port}");
        let dest = dir.join("istemci").join("ders.pdf");

        assert!(fetch_file(&addr, port, "yanlis", "klasor1", "ders.pdf", &dest).is_err());
        assert!(fetch_file(&addr, port, "gizli", "klasor1", "yok.pdf", &dest).is_err());
        assert_eq!(fetch_file(&addr, port, "gizli", "klasor1", "ders.pdf", &dest).unwrap(), data.len() as u64);
        assert_eq!(fs::read(&dest).unwrap(), data);
        // Güncel sürüm var olan dosyanın üzerine yazılır.
        fs::write(shared.join("ders.pdf"), b"yeni").unwrap();
        fetch_file(&addr, port, "gizli", "klasor1", "ders.pdf", &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"yeni");
        // Eski gönderim isteği aynı portta çalışmaya devam eder.
        send_file(&addr, port, "gizli", "PC-02", &dest, |_, _| {}).unwrap();
        assert!(dir.join("gelen").join("ders.pdf").is_file());
        let _ = fs::remove_dir_all(&dir);
    }
}
