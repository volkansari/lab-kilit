//! Google Drive yardımcıları: dosya adlarının planlanması (panel ve istemci aynı kuralı kullanır)
//! ve `gdrive` özelliğiyle salt okunur bir Drive istemcisi (öğrenci bilgisayarındaki servis,
//! sınıfın Drive klasörünü yönetim paneline gerek kalmadan doğrudan eşitler).

use std::collections::HashSet;
use std::path::Path;

use crate::transfer::sanitize_file_name;

/// Salt okuma izni: sınıf hesapları yalnızca bununla bağlanır.
pub const READONLY_SCOPE: &str = "https://www.googleapis.com/auth/drive.readonly";
pub const FOLDER_MIME: &str = "application/vnd.google-apps.folder";

#[derive(Clone, Debug)]
pub struct RemoteFile {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub md5: String,
    pub modified: String,
}

/// Google Dokümanlar/E-Tablolar/Slaytlar/Çizimler için indirme biçimi ve uzantısı.
pub fn export_format(mime: &str) -> Option<(&'static str, &'static str)> {
    match mime {
        "application/vnd.google-apps.document" => {
            Some(("application/vnd.openxmlformats-officedocument.wordprocessingml.document", "docx"))
        }
        "application/vnd.google-apps.spreadsheet" => {
            Some(("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "xlsx"))
        }
        "application/vnd.google-apps.presentation" => {
            Some(("application/vnd.openxmlformats-officedocument.presentationml.presentation", "pptx"))
        }
        "application/vnd.google-apps.drawing" => Some(("application/pdf", "pdf")),
        _ => None,
    }
}

/// Uzak dosyalara klasör içinde benzersiz yerel ad ve sürüm etiketi verir.
/// İndirilemeyen Google türleri (form, kısayol vb.) atlanır.
pub fn plan_entries(mut remote: Vec<RemoteFile>) -> Vec<(RemoteFile, String, String)> {
    remote.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    let mut used: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for f in remote {
        let export = export_format(&f.mime);
        if f.mime.starts_with("application/vnd.google-apps.") && export.is_none() {
            continue;
        }
        let mut base = sanitize_file_name(&f.name);
        if let Some((_, ext)) = export {
            if !base.to_lowercase().ends_with(&format!(".{ext}")) {
                base = format!("{base}.{ext}");
            }
        }
        // Windows büyük/küçük harf ayırmaz: aynı adlı dosyalara (2), (3) eklenir.
        let mut name = base.clone();
        let mut i = 2;
        while used.contains(&name.to_lowercase()) {
            let p = Path::new(&base);
            let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            name = format!("{stem} ({i}){ext}");
            i += 1;
        }
        used.insert(name.to_lowercase());
        let version = if f.md5.is_empty() { f.modified.clone() } else { f.md5.clone() };
        out.push((f, name, version));
    }
    out
}

#[cfg(feature = "gdrive")]
pub use client::*;

#[cfg(feature = "gdrive")]
mod client {
    use std::fs;
    use std::io;
    use std::path::Path;
    use std::sync::{Arc, OnceLock};
    use std::time::{Duration, Instant};

    use serde_json::Value;

    use super::{export_format, RemoteFile, FOLDER_MIME};

    const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
    const FILES_URL: &str = "https://www.googleapis.com/drive/v3/files";

    /// Gömülü Mozilla köklerine ek olarak işletim sisteminin sertifika deposuna da güvenir
    /// (okul ağlarındaki HTTPS denetimi kendi sertifikasını oraya ekler).
    pub(crate) fn tls_config() -> Arc<rustls::ClientConfig> {
        static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
        CONFIG
            .get_or_init(|| {
                let mut roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
                let native = rustls_native_certs::load_native_certs();
                let _ = roots.add_parsable_certificates(native.certs);
                let provider = Arc::new(rustls::crypto::ring::default_provider());
                let config = rustls::ClientConfig::builder_with_provider(provider)
                    .with_safe_default_protocol_versions()
                    .expect("TLS sürümleri")
                    .with_root_certificates(roots)
                    .with_no_client_auth();
                Arc::new(config)
            })
            .clone()
    }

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

    fn api_err(e: ureq::Error) -> String {
        match e {
            ureq::Error::Status(code, resp) => {
                let body = resp.into_string().unwrap_or_default();
                if body.contains("invalid_grant") {
                    return "Google yetkisi geçersiz (iptal edilmiş veya süresi dolmuş); sınıf hesabını panelden yeniden bağlayın."
                        .into();
                }
                let msg = serde_json::from_str::<Value>(&body)
                    .ok()
                    .and_then(|v| v["error"]["message"].as_str().or_else(|| v["error_description"].as_str()).map(str::to_string))
                    .unwrap_or_else(|| body.chars().take(200).collect());
                format!("Google hatası ({code}): {msg}")
            }
            ureq::Error::Transport(t) => format!("İnternet bağlantı hatası: {t}"),
        }
    }

    /// Yenileme anahtarıyla çalışan salt okunur Drive istemcisi.
    pub struct ReadDrive {
        agent: ureq::Agent,
        client_id: String,
        client_secret: String,
        refresh_token: String,
        access: Option<(String, Instant)>,
    }

    impl ReadDrive {
        pub fn new(client_id: &str, client_secret: &str, refresh_token: &str) -> Self {
            Self {
                agent: ureq::AgentBuilder::new()
                    .tls_config(tls_config())
                    .timeout_connect(Duration::from_secs(15))
                    .timeout_read(Duration::from_secs(120))
                    .build(),
                client_id: client_id.trim().into(),
                client_secret: client_secret.trim().into(),
                refresh_token: refresh_token.into(),
                access: None,
            }
        }

        fn token(&mut self) -> Result<String, String> {
            if let Some((t, exp)) = &self.access {
                if Instant::now() < *exp {
                    return Ok(t.clone());
                }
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

        /// Bağlı hesabın e-postası
        pub fn email(&mut self) -> Result<String, String> {
            let v = self.get("https://www.googleapis.com/drive/v3/about", &[("fields", "user(emailAddress)")])?;
            Ok(v["user"]["emailAddress"].as_str().unwrap_or_default().to_string())
        }

        /// Kimliği verilen klasörün adı
        pub fn folder_name(&mut self, id: &str) -> Result<String, String> {
            let v = self.get(&format!("{FILES_URL}/{}", enc(id)), &[("fields", "id,name,mimeType"), ("supportsAllDrives", "true")])?;
            if v["mimeType"].as_str() != Some(FOLDER_MIME) {
                return Err("Bu bağlantı bir klasör değil.".into());
            }
            Ok(v["name"].as_str().unwrap_or_default().to_string())
        }

        /// Klasördeki dosyalar (alt klasörler hariç)
        pub fn list_files(&mut self, folder_id: &str) -> Result<Vec<RemoteFile>, String> {
            let q = format!(
                "'{}' in parents and trashed = false and mimeType != '{FOLDER_MIME}'",
                folder_id.replace('\\', "\\\\").replace('\'', "\\'")
            );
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

        /// Dosyayı indirir (Google türleri Office biçimine dönüştürülür). Önce `.part` dosyasına yazar.
        pub fn download(&mut self, f: &RemoteFile, dest: &Path) -> Result<u64, String> {
            let t = self.token()?;
            let req = match export_format(&f.mime) {
                Some((mime, _)) => self.agent.get(&format!("{FILES_URL}/{}/export", enc(&f.id))).query("mimeType", mime),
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
            let mut out = fs::File::create(&part).map_err(|e| e.to_string())?;
            let n = io::copy(&mut resp.into_reader(), &mut out).map_err(|e| e.to_string())?;
            drop(out);
            fs::rename(&part, dest).map_err(|e| e.to_string())?;
            Ok(n)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rf(id: &str, name: &str, mime: &str) -> RemoteFile {
        RemoteFile { id: id.into(), name: name.into(), mime: mime.into(), md5: format!("md5-{id}"), modified: "t".into() }
    }

    #[test]
    fn entries_unique_and_exported() {
        let plan = plan_entries(vec![
            rf("1", "Ödev.pdf", "application/pdf"),
            rf("2", "ödev.pdf", "application/pdf"),
            rf("3", "Ders Notu", "application/vnd.google-apps.document"),
            rf("4", "Anket", "application/vnd.google-apps.form"),
            rf("5", "../gizli.txt", "text/plain"),
        ]);
        let names: Vec<&str> = plan.iter().map(|(_, n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["gizli.txt", "Ders Notu.docx", "Ödev.pdf", "ödev (2).pdf"]);
        assert_eq!(plan[2].2, "md5-1");
    }
}
