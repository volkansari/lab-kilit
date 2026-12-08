//! Google Drive ile ortak paylaşım.
//!
//! - Drive'a yalnızca yönetim bilgisayarı bağlanır (OAuth, yönetici e-postasıyla).
//!   Yetki anahtarı öğrenci bilgisayarlarına gönderilmez.
//! - Drive'da "Lab Kilit Paylaşım" klasörü ve altında sınıf klasörleri oluşturulur,
//!   öğretmenlere bu klasöre yükleme (düzenleyici) yetkisi verilir.
//! - Yönetim klasörleri düzenli aralıklarla tarar, yeni/değişen dosyaları indirir ve
//!   klasör içeriğini istemcilere yapılandırma paketiyle bildirir. İstemciler dosyaları
//!   yönetimden (TCP 7877) çeker ve ~/LabKilit/Drive/<klasör> altında eşitler.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use chrono::Local;
use lab_common::crypto::{random_token, sha256};
use lab_common::models::{targets, DriveFileInfo, DriveFolderSync};
use lab_common::transfer::sanitize_file_name;
use lab_common::util::data_dir;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::state::{lock, SharedRef};
pub use lab_common::gdrive::{export_format, plan_entries, RemoteFile};

pub const ROOT_FOLDER_NAME: &str = "Lab Kilit Paylaşım";
pub use lab_common::models::DRIVE_ALL_FOLDER as ALL_FOLDER_NAME;
pub const SCOPE: &str = "https://www.googleapis.com/auth/drive";
const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";
const FILES_URL: &str = "https://www.googleapis.com/drive/v3/files";
const UPLOAD_URL: &str = "https://www.googleapis.com/upload/drive/v3/files";
const ABOUT_URL: &str = "https://www.googleapis.com/drive/v3/about";
const FOLDER_MIME: &str = "application/vnd.google-apps.folder";

// ---------------------------------------------------------------------------
// Ayarlar (yonetim.json içinde saklanır)
// ---------------------------------------------------------------------------

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DriveConfig {
    pub enabled: bool,
    /// Google Cloud Console'da oluşturulan OAuth istemcisi (Masaüstü uygulaması)
    pub client_id: String,
    pub client_secret: String,
    /// Bağlanılacak Google hesabı
    pub email: String,
    /// Bağlanınca doldurulur
    pub refresh_token: String,
    pub account_name: String,
    pub root_id: String,
    pub folders: Vec<DriveFolder>,
    /// Klasöre yükleme yetkisi verilen öğretmen e-postaları
    pub teachers: Vec<String>,
    /// Drive'ın taranma aralığı (saniye)
    pub poll_secs: u32,
    /// Dosya sunucuya indirilince Drive'dan silinsin (çöp kutusuna). Sunucudaki kopya öğrencilere gitmeye devam eder.
    pub delete_after_download: bool,
    /// Sınıf (grup) hesapları: o gruptaki bilgisayarlar Drive klasörünü panele gerek kalmadan
    /// doğrudan eşitler (salt okuma). Aynı OAuth istemcisi kullanılır.
    pub class_accounts: Vec<ClassDrive>,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ClassDrive {
    pub group: String,
    pub email: String,
    pub refresh_token: String,
    pub folder_id: String,
    pub folder_name: String,
}

impl ClassDrive {
    pub fn ready(&self) -> bool {
        !self.refresh_token.is_empty() && !self.folder_id.is_empty()
    }
}

impl DriveConfig {
    /// Grubun doğrudan eşitleme bilgileri (servise şifreli gider); hesap yoksa `None`.
    pub fn direct_for(&self, group: &str) -> Option<lab_common::protocol::DirectDrive> {
        if group.is_empty() || self.client_id.trim().is_empty() {
            return None;
        }
        let a = self.class_accounts.iter().find(|a| a.group == group && a.ready())?;
        Some(lab_common::protocol::DirectDrive {
            client_id: self.client_id.trim().into(),
            client_secret: self.client_secret.trim().into(),
            refresh_token: a.refresh_token.clone(),
            folder_id: a.folder_id.clone(),
            folder_name: a.folder_name.clone(),
            poll_secs: self.poll_secs.max(15),
        })
    }

    /// Grubun doğrudan eşitleme sürümü (özet); hesap yoksa boş.
    pub fn direct_rev(&self, group: &str) -> String {
        match self.direct_for(group) {
            None => String::new(),
            Some(d) => lab_common::crypto::sha256_hex(&serde_json::to_vec(&d).unwrap_or_default())[..16].to_string(),
        }
    }
}

impl Default for DriveConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            client_id: String::new(),
            client_secret: String::new(),
            email: String::new(),
            refresh_token: String::new(),
            account_name: String::new(),
            root_id: String::new(),
            folders: Vec::new(),
            teachers: Vec::new(),
            poll_secs: 60,
            delete_after_download: false,
            class_accounts: Vec::new(),
        }
    }
}

impl DriveConfig {
    pub fn connected(&self) -> bool {
        !self.refresh_token.is_empty()
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DriveFolder {
    pub id: String,
    pub name: String,
    /// Boşsa tüm bilgisayarlar
    pub groups: Vec<String>,
    /// Son eşitlemedeki dosyalar
    pub files: Vec<DriveFileEntry>,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DriveFileEntry {
    pub id: String,
    /// Klasör içinde benzersiz, temizlenmiş ad (önbellekteki ve istemcideki ad)
    pub name: String,
    pub size: u64,
    pub version: String,
    /// Drive'dan silindi; yalnızca sunucuda (önbellekte) duruyor. Yönetim panelinden kaldırılana
    /// kadar öğrenci bilgisayarlarına gitmeye devam eder.
    pub kept: bool,
}

/// Arayüzde gösterilen çalışma durumu (kaydedilmez).
#[derive(Clone, Default)]
pub struct DriveStatus {
    /// Süren işlem
    pub busy: Option<String>,
    /// Son işlemin sonucu (başarılı mı, mesaj)
    pub result: Option<(bool, String)>,
    pub last_sync: Option<String>,
    pub sync_error: Option<String>,
    /// Tarayıcı açılmazsa elle açılacak yetkilendirme adresi
    pub auth_url: Option<String>,
    /// "Şimdi eşitle" istendi
    pub sync_now: bool,
}

/// Bir klasörün yönetimdeki önbellek klasörü.
pub fn cache_dir(folder_id: &str) -> PathBuf {
    data_dir().join("drive").join(sanitize_file_name(folder_id))
}

/// İstemcinin yapılandırma paketine girecek klasörler.
pub fn bundle_folders(cfg: &DriveConfig, group: &str) -> Vec<DriveFolderSync> {
    if !cfg.enabled || !cfg.connected() {
        return Vec::new();
    }
    cfg.folders
        .iter()
        .filter(|f| targets(&f.groups, group))
        .map(|f| DriveFolderSync {
            id: f.id.clone(),
            name: f.name.clone(),
            files: f
                .files
                .iter()
                .map(|e| DriveFileInfo { name: e.name.clone(), size: e.size, version: e.version.clone() })
                .collect(),
        })
        .collect()
}

/// İstemcinin çektiği dosyanın yolu (yalnızca eşitlenmiş klasörlerdeki dosyalar).
pub fn fetch_path(sh: &SharedRef, folder: &str, name: &str) -> Option<PathBuf> {
    let s = lock(sh);
    let cfg = &s.data.drive;
    if !cfg.enabled {
        return None;
    }
    let f = cfg.folders.iter().find(|f| f.id == folder)?;
    f.files.iter().find(|e| e.name == name)?;
    let p = cache_dir(&f.id).join(sanitize_file_name(name));
    p.is_file().then_some(p)
}

// ---------------------------------------------------------------------------
// Google API
// ---------------------------------------------------------------------------

fn api_err(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| {
                    v["error"]["message"]
                        .as_str()
                        .or_else(|| v["error_description"].as_str())
                        .or_else(|| v["error"].as_str())
                        .map(str::to_string)
                })
                .unwrap_or_else(|| body.chars().take(200).collect());
            if body.contains("invalid_grant") {
                "Google yetkisi geçersiz (iptal edilmiş veya süresi dolmuş). Drive penceresinden yeniden bağlanın.".into()
            } else if body.contains("accessNotConfigured") || body.contains("SERVICE_DISABLED") {
                "Google Cloud projesinde Google Drive API etkin değil. Console'da Drive API'yi etkinleştirin.".into()
            } else {
                format!("Google hatası ({code}): {msg}")
            }
        }
        ureq::Error::Transport(t) => format!("İnternet bağlantı hatası: {}", crate::http::transport_error(&t)),
    }
}

/// Drive sorgusunda tek tırnaklı metin
fn q_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

/// URL bileşeni kodlama
fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn b64url(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        let chars = chunk.len() + 1;
        for i in 0..chars {
            out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

/// Bir Drive klasör bağlantısından veya kimliğinden kimliği çıkarır.
pub fn parse_folder_id(input: &str) -> Option<String> {
    let s = input.trim();
    let id = if let Some(pos) = s.find("/folders/") {
        &s[pos + 9..]
    } else if let Some(pos) = s.find("id=") {
        &s[pos + 3..]
    } else {
        s
    };
    let id: String = id.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    (id.len() >= 10).then_some(id)
}

pub fn folder_url(id: &str) -> String {
    format!("https://drive.google.com/drive/folders/{id}")
}

pub fn open_url(url: &str) {
    #[cfg(windows)]
    let _ = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}


pub struct DriveApi {
    agent: ureq::Agent,
    client_id: String,
    client_secret: String,
    refresh_token: String,
    access: Option<(String, Instant)>,
}

impl DriveApi {
    pub fn new(cfg: &DriveConfig) -> Self {
        Self {
            agent: crate::http::builder().timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(120)).build(),
            client_id: cfg.client_id.trim().to_string(),
            client_secret: cfg.client_secret.trim().to_string(),
            refresh_token: cfg.refresh_token.clone(),
            access: None,
        }
    }

    fn token(&mut self) -> Result<String, String> {
        if let Some((t, exp)) = &self.access {
            if Instant::now() < *exp {
                return Ok(t.clone());
            }
        }
        if self.refresh_token.is_empty() {
            return Err("Google hesabı bağlı değil.".into());
        }
        let v: Value = self
            .agent
            .post(TOKEN_URL)
            .send_form(&[
                ("client_id", self.client_id.as_str()),
                ("client_secret", self.client_secret.as_str()),
                ("refresh_token", self.refresh_token.as_str()),
                ("grant_type", "refresh_token"),
            ])
            .map_err(api_err)?
            .into_json()
            .map_err(|e| e.to_string())?;
        let t = v["access_token"].as_str().ok_or("Google erişim anahtarı vermedi.")?.to_string();
        let secs = v["expires_in"].as_u64().unwrap_or(3600).saturating_sub(120);
        self.access = Some((t.clone(), Instant::now() + Duration::from_secs(secs)));
        Ok(t)
    }

    fn get(&mut self, url: &str, query: &[(&str, &str)]) -> Result<Value, String> {
        let t = self.token()?;
        let mut req = self.agent.get(url).set("Authorization", &format!("Bearer {t}"));
        for (k, v) in query {
            req = req.query(k, v);
        }
        req.call().map_err(api_err)?.into_json().map_err(|e| e.to_string())
    }

    fn post(&mut self, url: &str, query: &[(&str, &str)], body: Value) -> Result<Value, String> {
        let t = self.token()?;
        let mut req = self.agent.post(url).set("Authorization", &format!("Bearer {t}"));
        for (k, v) in query {
            req = req.query(k, v);
        }
        req.send_json(body).map_err(api_err)?.into_json().map_err(|e| e.to_string())
    }

    fn delete(&mut self, url: &str) -> Result<(), String> {
        let t = self.token()?;
        self.agent.delete(url).set("Authorization", &format!("Bearer {t}")).call().map_err(api_err)?;
        Ok(())
    }

    fn patch(&mut self, url: &str, query: &[(&str, &str)], body: Value) -> Result<(), String> {
        let t = self.token()?;
        let mut req = self.agent.request("PATCH", url).set("Authorization", &format!("Bearer {t}"));
        for (k, v) in query {
            req = req.query(k, v);
        }
        req.send_json(body).map_err(api_err)?;
        Ok(())
    }

    /// İndirilen dosyayı Drive'dan kaldırır: çöp kutusuna taşır (30 gün geri alınabilir).
    /// Dosya başka birine (ör. yükleyen öğretmene) aitse çöpe atılamaz; o zaman sınıf klasöründen çıkarılır.
    pub fn remove_from_folder(&mut self, file_id: &str, folder_id: &str) -> Result<(), String> {
        let url = format!("{FILES_URL}/{}", enc(file_id));
        match self.patch(&url, &[("supportsAllDrives", "true")], json!({ "trashed": true })) {
            Ok(()) => Ok(()),
            Err(trash_err) => self
                .patch(&url, &[("removeParents", folder_id), ("supportsAllDrives", "true")], json!({}))
                .map_err(|e| format!("Drive'dan silinemedi ({trash_err}); klasörden de çıkarılamadı ({e})")),
        }
    }

    /// Dosyayı klasöre yükler. Klasörde aynı adlı dosya varsa içeriği güncellenir (öğrenci
    /// bilgisayarlarında aynı adlı iki dosya olmasın). Dosya kimliğini döndürür.
    pub fn put_file(&mut self, folder_id: &str, name: &str, data: &[u8]) -> Result<String, String> {
        let existing = self.list_files(folder_id)?.into_iter().find(|f| f.name == name);
        let t = self.token()?;
        let auth = format!("Bearer {t}");
        let resp = match existing {
            Some(f) => self
                .agent
                .request("PATCH", &format!("{UPLOAD_URL}/{}", enc(&f.id)))
                .query("uploadType", "media")
                .query("supportsAllDrives", "true")
                .query("fields", "id")
                .set("Authorization", &auth)
                .set("Content-Type", "application/octet-stream")
                .send_bytes(data),
            None => {
                let boundary = format!("labkilit-{}", lab_common::crypto::sha256_hex(&lab_common::bulut::random_key()));
                let meta = json!({ "name": name, "parents": [folder_id] }).to_string();
                let mut body = format!(
                    "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{meta}\r\n--{boundary}\r\nContent-Type: application/octet-stream\r\n\r\n"
                )
                .into_bytes();
                body.extend_from_slice(data);
                body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
                self.agent
                    .post(UPLOAD_URL)
                    .query("uploadType", "multipart")
                    .query("supportsAllDrives", "true")
                    .query("fields", "id")
                    .set("Authorization", &auth)
                    .set("Content-Type", &format!("multipart/related; boundary={boundary}"))
                    .send_bytes(&body)
            }
        };
        let v: Value = resp.map_err(api_err)?.into_json().map_err(|e| e.to_string())?;
        Ok(v["id"].as_str().unwrap_or_default().to_string())
    }

    /// Bağlı hesabın e-postası ve adı
    pub fn about(&mut self) -> Result<(String, String), String> {
        let v = self.get(ABOUT_URL, &[("fields", "user(emailAddress,displayName)")])?;
        Ok((
            v["user"]["emailAddress"].as_str().unwrap_or_default().to_string(),
            v["user"]["displayName"].as_str().unwrap_or_default().to_string(),
        ))
    }

    /// Klasörü (ad, üst klasör) bulur; yoksa oluşturur.
    pub fn find_or_create_folder(&mut self, name: &str, parent: Option<&str>) -> Result<String, String> {
        let parent_q = parent.unwrap_or("root");
        let q = format!(
            "name = '{}' and mimeType = '{FOLDER_MIME}' and trashed = false and '{}' in parents",
            q_str(name),
            q_str(parent_q)
        );
        let v = self.get(FILES_URL, &[("q", &q), ("fields", "files(id,name)"), ("pageSize", "10")])?;
        if let Some(id) = v["files"].as_array().and_then(|a| a.first()).and_then(|f| f["id"].as_str()) {
            return Ok(id.to_string());
        }
        let mut body = json!({ "name": name, "mimeType": FOLDER_MIME });
        if let Some(p) = parent {
            body["parents"] = json!([p]);
        }
        let v = self.post(FILES_URL, &[("fields", "id")], body)?;
        v["id"].as_str().map(str::to_string).ok_or_else(|| "Klasör oluşturulamadı.".into())
    }

    /// Kimliği verilen klasörün adı
    pub fn folder_name(&mut self, id: &str) -> Result<String, String> {
        let v = self.get(
            &format!("{FILES_URL}/{}", enc(id)),
            &[("fields", "id,name,mimeType"), ("supportsAllDrives", "true")],
        )?;
        if v["mimeType"].as_str() != Some(FOLDER_MIME) {
            return Err("Bu bağlantı bir klasör değil.".into());
        }
        Ok(v["name"].as_str().unwrap_or_default().to_string())
    }

    /// Klasördeki dosyalar (alt klasörler hariç)
    pub fn list_files(&mut self, folder_id: &str) -> Result<Vec<RemoteFile>, String> {
        let q = format!("'{}' in parents and trashed = false and mimeType != '{FOLDER_MIME}'", q_str(folder_id));
        let mut out = Vec::new();
        let mut page = String::new();
        loop {
            let mut query = vec![
                ("q", q.as_str()),
                ("fields", "nextPageToken,files(id,name,mimeType,size,md5Checksum,modifiedTime)"),
                ("pageSize", "1000"),
                ("supportsAllDrives", "true"),
                ("includeItemsFromAllDrives", "true"),
            ];
            if !page.is_empty() {
                query.push(("pageToken", page.as_str()));
            }
            let v = self.get(FILES_URL, &query)?;
            for f in v["files"].as_array().into_iter().flatten() {
                out.push(RemoteFile {
                    id: f["id"].as_str().unwrap_or_default().into(),
                    name: f["name"].as_str().unwrap_or_default().into(),
                    mime: f["mimeType"].as_str().unwrap_or_default().into(),
                    md5: f["md5Checksum"].as_str().unwrap_or_default().into(),
                    modified: f["modifiedTime"].as_str().unwrap_or_default().into(),
                });
            }
            match v["nextPageToken"].as_str() {
                Some(t) if !t.is_empty() => page = t.to_string(),
                _ => break,
            }
        }
        Ok(out)
    }

    /// Dosyayı indirir (Google Dokümanlar/E-Tablolar/Slaytlar Office biçimine dönüştürülür).
    pub fn download(&mut self, f: &RemoteFile, dest: &Path) -> Result<u64, String> {
        let t = self.token()?;
        let req = match export_format(&f.mime) {
            Some((mime, _)) => self
                .agent
                .get(&format!("{FILES_URL}/{}/export", enc(&f.id)))
                .query("mimeType", mime),
            None => self
                .agent
                .get(&format!("{FILES_URL}/{}", enc(&f.id)))
                .query("alt", "media")
                .query("supportsAllDrives", "true"),
        };
        let resp = req.set("Authorization", &format!("Bearer {t}")).call().map_err(api_err)?;
        if let Some(dir) = dest.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let part = dest.with_file_name(format!("{}.part", dest.file_name().unwrap_or_default().to_string_lossy()));
        let res = (|| -> io::Result<u64> {
            let mut w = BufWriter::new(File::create(&part)?);
            let n = io::copy(&mut resp.into_reader(), &mut w)?;
            w.flush()?;
            Ok(n)
        })();
        match res {
            Ok(n) => {
                fs::rename(&part, dest).map_err(|e| e.to_string())?;
                Ok(n)
            }
            Err(e) => {
                let _ = fs::remove_file(&part);
                Err(format!("İndirme hatası: {e}"))
            }
        }
    }

    /// Öğretmene klasörde düzenleyici (yükleme) yetkisi verir.
    pub fn share(&mut self, folder_id: &str, email: &str) -> Result<(), String> {
        self.post(
            &format!("{FILES_URL}/{}/permissions", enc(folder_id)),
            &[
                ("sendNotificationEmail", "true"),
                ("emailMessage", "Lab Kilit: Bu klasöre yüklediğiniz dosyalar laboratuvardaki öğrenci bilgisayarlarına otomatik gönderilir."),
                ("supportsAllDrives", "true"),
            ],
            json!({ "role": "writer", "type": "user", "emailAddress": email }),
        )?;
        Ok(())
    }

    /// Öğretmenin klasör yetkisini kaldırır.
    pub fn unshare(&mut self, folder_id: &str, email: &str) -> Result<bool, String> {
        let v = self.get(
            &format!("{FILES_URL}/{}/permissions", enc(folder_id)),
            &[("fields", "permissions(id,emailAddress,role)"), ("supportsAllDrives", "true")],
        )?;
        let mut removed = false;
        for p in v["permissions"].as_array().into_iter().flatten() {
            let same = p["emailAddress"].as_str().is_some_and(|e| e.eq_ignore_ascii_case(email));
            if same && p["role"].as_str() != Some("owner") {
                if let Some(pid) = p["id"].as_str() {
                    self.delete(&format!("{FILES_URL}/{}/permissions/{}", enc(folder_id), enc(pid)))?;
                    removed = true;
                }
            }
        }
        Ok(removed)
    }
}

/// Google'a özgü dosyaların dışa aktarma biçimi: (MIME, uzantı)


// ---------------------------------------------------------------------------
// Yetkilendirme (OAuth, yerel geri dönüş adresiyle)
// ---------------------------------------------------------------------------

/// Tarayıcıda Google girişini açar ve yetkiyi alır. Başarılıysa (refresh_token, e-posta, ad).
pub fn authorize(sh: &SharedRef, client_id: &str, client_secret: &str, email: &str, scope: &str) -> Result<(String, String, String), String> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("Yerel port açılamadı: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://127.0.0.1:{port}");
    let verifier = random_token(32);
    let challenge = b64url(&sha256(verifier.as_bytes()));
    let state = random_token(8);
    let url = format!(
        "{AUTH_URL}?client_id={}&redirect_uri={}&response_type=code&scope={}&access_type=offline&prompt=consent&code_challenge={}&code_challenge_method=S256&state={}&login_hint={}",
        enc(client_id),
        enc(&redirect),
        enc(scope),
        enc(&challenge),
        enc(&state),
        enc(email)
    );
    lock(sh).drive_status.auth_url = Some(url.clone());
    open_url(&url);

    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(300);
    let code = loop {
        if Instant::now() > deadline {
            return Err("Süre doldu: tarayıcıda 5 dakika içinde giriş yapılmadı.".into());
        }
        let (stream, _) = match listener.accept() {
            Ok(x) => x,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(200));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let mut line = String::new();
        let _ = BufReader::new(&stream).read_line(&mut line);
        let target = line.split_whitespace().nth(1).unwrap_or("").to_string();
        let params: HashMap<String, String> = target
            .split_once('?')
            .map(|(_, q)| q)
            .unwrap_or("")
            .split('&')
            .filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.to_string(), pct_decode(v))))
            .collect();
        let (ok, page_msg) = if let Some(err) = params.get("error") {
            (Some(Err(format!("Google girişi reddedildi: {err}"))), "Yetkilendirme iptal edildi. Bu pencereyi kapatabilirsiniz.")
        } else if let Some(c) = params.get("code") {
            if params.get("state") != Some(&state) {
                (Some(Err("Güvenlik denetimi başarısız (state).".to_string())), "Geçersiz istek.")
            } else {
                (Some(Ok(c.clone())), "Lab Kilit, Google Drive hesabınıza bağlandı. Bu pencereyi kapatıp Lab Kilit Yönetim'e dönebilirsiniz.")
            }
        } else {
            (None, "")
        };
        let body = format!(
            "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Lab Kilit</title></head>\
             <body style=\"font-family:sans-serif;text-align:center;margin-top:80px\"><h2>Lab Kilit</h2><p>{page_msg}</p></body></html>"
        );
        let mut w = &stream;
        let _ = write!(
            w,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        match ok {
            Some(Ok(c)) => break c,
            Some(Err(e)) => return Err(e),
            None => continue, // favicon vb.
        }
    };
    lock(sh).drive_status.auth_url = None;

    let agent = crate::http::builder().timeout(Duration::from_secs(30)).build();
    let v: Value = agent
        .post(TOKEN_URL)
        .send_form(&[
            ("code", code.as_str()),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("redirect_uri", redirect.as_str()),
            ("grant_type", "authorization_code"),
            ("code_verifier", verifier.as_str()),
        ])
        .map_err(api_err)?
        .into_json()
        .map_err(|e| e.to_string())?;
    let refresh = v["refresh_token"].as_str().ok_or("Google kalıcı yetki anahtarı (refresh token) vermedi.")?.to_string();

    let mut api = DriveApi {
        agent,
        client_id: client_id.into(),
        client_secret: client_secret.into(),
        refresh_token: refresh.clone(),
        access: None,
    };
    let (got_email, name) = api.about()?;
    if !email.trim().is_empty() && !got_email.eq_ignore_ascii_case(email.trim()) {
        let _ = agent_revoke(&refresh);
        return Err(format!("Farklı bir hesapla giriş yapıldı ({got_email}). Lütfen {} hesabıyla giriş yapın.", email.trim()));
    }
    Ok((refresh, got_email, name))
}

fn agent_revoke(token: &str) -> Result<(), String> {
    crate::http::builder().build().post(REVOKE_URL).send_form(&[("token", token)]).map_err(api_err)?;
    Ok(())
}

/// Bir sınıfın (grubun) Google hesabını salt okuma izniyle bağlar ve eşitlenecek klasörü ayarlar.
/// O gruptaki bilgisayarların servisleri yetkiyi şifreli alır ve klasörü doğrudan eşitler.
pub fn connect_class(sh: &SharedRef, group: &str, email: &str, folder: &str) -> Result<String, String> {
    let folder_id = parse_folder_id(folder).ok_or("Geçerli bir Drive klasör bağlantısı girin.")?;
    let cfg = lock(sh).data.drive.clone();
    if cfg.client_id.trim().is_empty() || cfg.client_secret.trim().is_empty() {
        return Err("Önce 1. bölümde OAuth istemci kimliğini ve gizli anahtarı girin.".into());
    }
    let (refresh, got_email, _) =
        authorize(sh, cfg.client_id.trim(), cfg.client_secret.trim(), email, lab_common::gdrive::READONLY_SCOPE)?;
    let mut probe = cfg.clone();
    probe.refresh_token = refresh.clone();
    let folder_name = match DriveApi::new(&probe).folder_name(&folder_id) {
        Ok(n) => n,
        Err(e) => {
            let _ = agent_revoke(&refresh);
            return Err(format!("Klasör bu hesapla açılamadı: {e}"));
        }
    };
    let old = {
        let mut s = lock(sh);
        let old = s.data.drive.class_accounts.iter().position(|a| a.group == group).map(|i| s.data.drive.class_accounts.remove(i));
        s.data.drive.class_accounts.push(ClassDrive {
            group: group.into(),
            email: got_email.clone(),
            refresh_token: refresh,
            folder_id,
            folder_name: folder_name.clone(),
        });
        s.data.drive.class_accounts.sort_by(|a, b| a.group.cmp(&b.group));
        s.save();
        s.push_bundles();
        old
    };
    if let Some(o) = old.filter(|o| !o.refresh_token.is_empty()) {
        let _ = agent_revoke(&o.refresh_token);
    }
    Ok(format!("{group}: {got_email} hesabı bağlandı; \"{folder_name}\" klasörü bilgisayarlarda doğrudan eşitlenecek."))
}

/// Sınıf hesabını kaldırır; o gruptaki servisler hesabı ve doğrudan eşitlenen dosyaları siler.
pub fn disconnect_class(sh: &SharedRef, group: &str) {
    let token = {
        let mut s = lock(sh);
        let Some(i) = s.data.drive.class_accounts.iter().position(|a| a.group == group) else { return };
        let a = s.data.drive.class_accounts.remove(i);
        s.save();
        s.push_bundles();
        s.log(format!("☁ {group}: sınıf Drive hesabı kaldırıldı"));
        a.refresh_token
    };
    if !token.is_empty() {
        thread::spawn(move || {
            let _ = agent_revoke(&token);
        });
    }
}

/// Bağlantıyı keser ve Google'daki yetkiyi iptal eder.
pub fn disconnect(sh: &SharedRef) {
    let token = {
        let mut s = lock(sh);
        let t = std::mem::take(&mut s.data.drive.refresh_token);
        s.data.drive.account_name.clear();
        s.save();
        s.push_bundles();
        s.log("☁ Google Drive bağlantısı kesildi");
        t
    };
    if !token.is_empty() {
        thread::spawn(move || {
            let _ = agent_revoke(&token);
        });
    }
}

// ---------------------------------------------------------------------------
// Arka plan işleri
// ---------------------------------------------------------------------------

/// Arayüzden başlatılan bir Drive işini arka planda çalıştırır.
pub fn run_job(sh: &SharedRef, label: &str, job: impl FnOnce(&SharedRef) -> Result<String, String> + Send + 'static) {
    {
        let mut s = lock(sh);
        if s.drive_status.busy.is_some() {
            s.drive_status.result = Some((false, "Başka bir Drive işlemi sürüyor, bekleyin.".into()));
            return;
        }
        s.drive_status.busy = Some(label.to_string());
        s.drive_status.result = None;
        s.repaint();
    }
    let sh = sh.clone();
    thread::spawn(move || {
        let r = job(&sh);
        let mut s = lock(&sh);
        s.drive_status.busy = None;
        s.drive_status.auth_url = None;
        match &r {
            Ok(m) => s.log(format!("☁ {m}")),
            Err(e) => s.log(format!("☁ Drive hatası: {e}")),
        }
        s.drive_status.result = Some(match r {
            Ok(m) => (true, m),
            Err(e) => (false, e),
        });
        s.repaint();
    });
}

/// Kök klasörü, "Tüm Sınıflar" ve her grup için klasör oluşturur; öğretmenlere yetki verir.
pub fn setup_folders(sh: &SharedRef) -> Result<String, String> {
    let (cfg, groups) = {
        let s = lock(sh);
        (s.data.drive.clone(), s.data.groups.clone())
    };
    let mut api = DriveApi::new(&cfg);
    let root = api.find_or_create_folder(ROOT_FOLDER_NAME, None)?;
    let mut wanted: Vec<(String, Vec<String>)> = vec![(ALL_FOLDER_NAME.to_string(), Vec::new())];
    wanted.extend(groups.iter().map(|g| (g.clone(), vec![g.clone()])));
    let mut created = Vec::new();
    for (name, grp) in &wanted {
        let id = api.find_or_create_folder(name, Some(&root))?;
        created.push(DriveFolder { id, name: name.clone(), groups: grp.clone(), files: Vec::new() });
    }
    let mut share_errors = Vec::new();
    for t in &cfg.teachers {
        if let Err(e) = api.share(&root, t) {
            share_errors.push(format!("{t}: {e}"));
        }
    }
    let mut s = lock(sh);
    s.data.drive.root_id = root;
    let mut added = 0;
    for f in created {
        if !s.data.drive.folders.iter().any(|x| x.id == f.id) {
            s.data.drive.folders.push(f);
            added += 1;
        }
    }
    s.data.drive.enabled = true;
    s.data.drive.folders.sort_by(|a, b| (!a.groups.is_empty()).cmp(&!b.groups.is_empty()).then(a.name.cmp(&b.name)));
    s.save();
    s.drive_status.sync_now = true;
    if share_errors.is_empty() {
        Ok(format!("Drive klasörleri hazır ({added} yeni klasör). Öğretmen yetkileri güncellendi."))
    } else {
        Err(format!("Klasörler hazır, ancak bazı yetkiler verilemedi: {}", share_errors.join("; ")))
    }
}

/// Drive'ı düzenli olarak tarayan arka plan iş parçacığı.
pub fn start(sh: SharedRef) {
    thread::spawn(move || {
        let mut api: Option<(String, DriveApi)> = None;
        let mut last: Option<Instant> = None;
        loop {
            thread::sleep(Duration::from_secs(2));
            let (enabled, token, poll, force) = {
                let mut s = lock(&sh);
                let force = std::mem::take(&mut s.drive_status.sync_now);
                (s.data.drive.enabled, s.data.drive.refresh_token.clone(), s.data.drive.poll_secs.max(15), force)
            };
            if token.is_empty() || !enabled {
                continue;
            }
            if !force && last.is_some_and(|t| t.elapsed() < Duration::from_secs(poll as u64)) {
                continue;
            }
            last = Some(Instant::now());
            if api.as_ref().is_none_or(|(t, _)| *t != token) {
                let cfg = lock(&sh).data.drive.clone();
                api = Some((token.clone(), DriveApi::new(&cfg)));
            }
            let Some((_, a)) = api.as_mut() else { continue };
            let r = sync_once(&sh, a);
            let mut s = lock(&sh);
            s.drive_status.last_sync = Some(Local::now().format("%d.%m.%Y %H:%M:%S").to_string());
            s.drive_status.sync_error = r.err();
            s.repaint();
        }
    });
}

/// Tüm klasörleri bir kez eşitler.
fn sync_once(sh: &SharedRef, api: &mut DriveApi) -> Result<(), String> {
    let (folders, delete_after) = {
        let s = lock(sh);
        (s.data.drive.folders.clone(), s.data.drive.delete_after_download)
    };
    let mut results: Vec<(String, Vec<DriveFileEntry>)> = Vec::new();
    let mut changed = 0usize;
    let mut errors = Vec::new();
    for f in &folders {
        match sync_folder(api, f, delete_after) {
            Ok((files, n, errs)) => {
                changed += n;
                errors.extend(errs.into_iter().map(|e| format!("{}: {e}", f.name)));
                results.push((f.id.clone(), files));
            }
            Err(e) => errors.push(format!("{}: {e}", f.name)),
        }
    }
    let mut s = lock(sh);
    for (id, mut files) in results {
        let snapshot = folders.iter().find(|f| f.id == id);
        if let Some(f) = s.data.drive.folders.iter_mut().find(|f| f.id == id) {
            // Eşitleme sürerken panelden kaldırılan "yalnızca sunucuda" dosyalar geri gelmesin.
            files.retain(|e| {
                let was_kept = snapshot.is_some_and(|sn| sn.files.iter().any(|o| o.kept && o.id == e.id));
                !was_kept || f.files.iter().any(|o| o.id == e.id)
            });
            f.files = files;
        }
    }
    if changed > 0 {
        s.save();
        s.push_bundles();
        s.log(format!("☁ Drive: {changed} dosya değişikliği bilgisayarlara gönderildi"));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

/// Bir klasörü önbellekle eşitler: (güncel liste, değişiklik sayısı, dosya hataları)
fn sync_folder(api: &mut DriveApi, f: &DriveFolder, delete_after: bool) -> Result<(Vec<DriveFileEntry>, usize, Vec<String>), String> {
    let dir = cache_dir(&f.id);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let remote = api.list_files(&f.id)?;
    let old: HashMap<&str, &DriveFileEntry> = f.files.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut out = Vec::new();
    let mut changed = 0;
    let mut errors = Vec::new();
    for (r, name, version) in plan_entries(remote) {
        let path = dir.join(&name);
        let same = old
            .get(r.id.as_str())
            .filter(|o| o.version == version && o.name == name && path.is_file())
            .map(|o| (*o).clone());
        let mut entry = match same {
            // Drive'da hâlâ duruyor (ör. çöpten geri alındı): artık "yalnızca sunucuda" değil
            Some(o) => DriveFileEntry { kept: false, ..o },
            None => match api.download(&r, &path) {
                Ok(size) => {
                    changed += 1;
                    DriveFileEntry { id: r.id.clone(), name, size, version, kept: false }
                }
                Err(e) => {
                    errors.push(format!("{}: {e}", r.name));
                    // Eski sürüm varsa istemcilerde kalsın.
                    if let Some(o) = old.get(r.id.as_str()) {
                        out.push((*o).clone());
                    }
                    continue;
                }
            },
        };
        // İndirildi: istenirse Drive'dan silinir; sunucudaki kopya öğrencilere gitmeye devam eder.
        if delete_after {
            match api.remove_from_folder(&r.id, &f.id) {
                Ok(()) => {
                    entry.kept = true;
                    changed += 1;
                }
                Err(e) => errors.push(format!("{}: {e}", r.name)),
            }
        }
        out.push(entry);
    }
    // Drive'dan silinmiş ama sunucuda tutulan dosyalar kalır (aynı adla yenisi yüklenmediyse).
    let retained = retained_copies(&f.files, &out);
    out.extend(retained);
    // Drive'dan silinenler önbellekten de silinir.
    for o in &f.files {
        if !out.iter().any(|n| n.name.to_lowercase() == o.name.to_lowercase()) {
            let _ = fs::remove_file(dir.join(&o.name));
            changed += 1;
        }
    }
    Ok((out, changed, errors))
}

/// Önceki listede "yalnızca sunucuda" olan ve yeni listede (kimlik ya da adla) yer almayan dosyalar.
fn retained_copies(old: &[DriveFileEntry], current: &[DriveFileEntry]) -> Vec<DriveFileEntry> {
    old.iter()
        .filter(|o| o.kept && !current.iter().any(|n| n.id == o.id || n.name.to_lowercase() == o.name.to_lowercase()))
        .cloned()
        .collect()
}

/// "Yalnızca sunucuda" duran bir dosyayı kaldırır: öğrenci bilgisayarlarından da silinir.
pub fn remove_server_copy(sh: &SharedRef, folder_id: &str, name: &str) -> bool {
    let mut s = lock(sh);
    let Some(f) = s.data.drive.folders.iter_mut().find(|f| f.id == folder_id) else { return false };
    let before = f.files.len();
    f.files.retain(|e| !(e.kept && e.name == name));
    if f.files.len() == before {
        return false;
    }
    let _ = fs::remove_file(cache_dir(folder_id).join(sanitize_file_name(name)));
    s.save();
    s.push_bundles();
    s.log(format!("☁ Drive: \"{name}\" sunucudan ve öğrenci bilgisayarlarından kaldırıldı"));
    true
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn b64url_rfc7636() {
        // RFC 7636 Ek B örneği
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(b64url(&sha256(verifier.as_bytes())), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!(b64url(b"f"), "Zg");
        assert_eq!(b64url(b"fo"), "Zm8");
        assert_eq!(b64url(b"foo"), "Zm9v");
    }

    #[test]
    fn url_coding() {
        assert_eq!(enc("a b/ç"), "a%20b%2F%C3%A7");
        assert_eq!(pct_decode("4%2F0Ab_x%3D"), "4/0Ab_x=");
        assert_eq!(pct_decode("%C3%A7%"), "ç%");
    }

    #[test]
    fn folder_ids() {
        assert_eq!(
            parse_folder_id("https://drive.google.com/drive/folders/1AbCdEfGhIjKlMnOp?usp=sharing").as_deref(),
            Some("1AbCdEfGhIjKlMnOp")
        );
        assert_eq!(parse_folder_id("https://drive.google.com/open?id=1AbCdEfGhIjKlMnOp").as_deref(), Some("1AbCdEfGhIjKlMnOp"));
        assert_eq!(parse_folder_id("1AbCdEfGhIjKlMnOp").as_deref(), Some("1AbCdEfGhIjKlMnOp"));
        assert_eq!(parse_folder_id("kısa"), None);
    }

    #[test]
    fn server_copies_retained() {
        let e = |id: &str, name: &str, kept: bool| DriveFileEntry { id: id.into(), name: name.into(), size: 1, version: "v".into(), kept };
        let old = vec![e("1", "Ödev.pdf", true), e("2", "Notlar.pdf", true), e("3", "Liste.xlsx", false), e("4", "Sunum.pptx", true)];
        // 1 aynı adla yeniden yüklendi (yenisi geçerli), 4 çöpten geri alındı (Drive'da), 2 yalnızca sunucuda kalır,
        // 3 Drive'dan silinmiş ama "yalnızca sunucuda" değildi: kaldırılır.
        let current = vec![e("9", "ödev.pdf", false), e("4", "Sunum.pptx", false)];
        let kept: Vec<String> = retained_copies(&old, &current).into_iter().map(|x| x.id).collect();
        assert_eq!(kept, vec!["2"]);
    }

}
