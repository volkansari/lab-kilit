//! Duyurular için görsel HTML editörü.
//!
//! Panel bir tarayıcı motoru içermediği için editör, panelin yalnızca bu bilgisayardan
//! (127.0.0.1) erişilebilen küçük bir HTTP sunucusunda açılır ve varsayılan tarayıcıda gösterilir.
//! Adreste rastgele bir anahtar bulunur; anahtarı bilmeyen (ör. başka bir web sayfası) içeriği
//! okuyamaz ve değiştiremez. "Kaydet" ile gelen HTML [`lab_common::html::sanitize`] ile
//! temizlenir ve panele aktarılır. Editör sayfası dışarıdan hiçbir dosya yüklemez (çevrimdışı çalışır).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use lab_common::html::{sanitize, MAX_HTML_BYTES};

const PAGE: &str = include_str!("editor.html");

/// Kaydet isteğinin en büyük boyutu (JSON kaçışları dahil).
const MAX_BODY: usize = MAX_HTML_BYTES * 2;

#[derive(Default)]
struct Shared {
    title: String,
    html: String,
    /// Editörde kaydedilen, panelin henüz almadığı içerik
    saved: Option<String>,
}

/// Açık bir editör oturumu. Bırakılınca sunucu kapanır.
pub struct EditorSession {
    pub url: String,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
}

impl EditorSession {
    /// Sunucuyu başlatır; `url` tarayıcıda açılır.
    pub fn start(title: &str, html: &str, ctx: eframe::egui::Context) -> std::io::Result<EditorSession> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let token = lab_common::crypto::random_token(16);
        let shared = Arc::new(Mutex::new(Shared { title: title.to_string(), html: html.to_string(), saved: None }));
        let stop = Arc::new(AtomicBool::new(false));
        let (sh, st) = (shared.clone(), stop.clone());
        let tok = token.clone();
        thread::spawn(move || {
            while !st.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let (sh, tok, ctx) = (sh.clone(), tok.clone(), ctx.clone());
                        thread::spawn(move || {
                            let _ = handle(stream, &sh, &tok, port, &ctx);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(100)),
                    Err(_) => thread::sleep(Duration::from_millis(300)),
                }
            }
        });
        Ok(EditorSession { url: format!("http://127.0.0.1:{port}/{token}/"), shared, stop })
    }

    /// Editörde kaydedilen yeni içerik (bir kez döner).
    pub fn take_saved(&self) -> Option<String> {
        self.shared.lock().ok()?.saved.take()
    }

    /// Paneldeki başlık / içerik değişince editör yeniden yüklendiğinde bunu görür.
    pub fn set_content(&self, title: &str, html: &str) {
        if let Ok(mut s) = self.shared.lock() {
            s.title = title.to_string();
            s.html = html.to_string();
        }
    }
}

impl Drop for EditorSession {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn respond(stream: &mut TcpStream, status: &str, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\n\
         Content-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; \
         img-src data: blob:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn handle(mut stream: TcpStream, sh: &Arc<Mutex<Shared>>, token: &str, port: u16, ctx: &eframe::egui::Context) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
    let mut len = 0usize;
    let mut host_ok = false;
    let mut origin_ok = true;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 || h == "\r\n" || h == "\n" {
            break;
        }
        let (k, v) = h.split_once(':').map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).unwrap_or_default();
        match k.as_str() {
            "content-length" => len = v.parse().unwrap_or(usize::MAX),
            // DNS yeniden bağlama saldırılarına karşı yalnızca 127.0.0.1 adı kabul edilir.
            "host" => host_ok = v == format!("127.0.0.1:{port}"),
            "origin" => origin_ok = v == format!("http://127.0.0.1:{port}"),
            _ => {}
        }
    }
    let base = format!("/{token}/");
    if !host_ok || !path.starts_with(&base) {
        return respond(&mut stream, "404 Not Found", "text/plain; charset=utf-8", b"Bulunamadi");
    }
    let route = &path[base.len()..];
    match (method.as_str(), route) {
        ("GET", "") => respond(&mut stream, "200 OK", "text/html; charset=utf-8", PAGE.as_bytes()),
        ("GET", "icerik") => {
            let body = {
                let s = sh.lock().map_err(|_| std::io::Error::other("kilit"))?;
                serde_json::json!({ "title": s.title, "html": s.html, "max": MAX_HTML_BYTES }).to_string()
            };
            respond(&mut stream, "200 OK", "application/json; charset=utf-8", body.as_bytes())
        }
        ("POST", "kaydet") => {
            if !origin_ok {
                return respond(&mut stream, "403 Forbidden", "text/plain; charset=utf-8", b"Yasak");
            }
            if len > MAX_BODY {
                let msg = serde_json::json!({ "ok": false, "error": format!("İçerik çok büyük (en fazla {} MB). Resimleri küçültün ya da azaltın.", MAX_HTML_BYTES / (1024 * 1024)) });
                return respond(&mut stream, "413 Payload Too Large", "application/json; charset=utf-8", msg.to_string().as_bytes());
            }
            let mut body = vec![0u8; len];
            reader.read_exact(&mut body)?;
            let html = serde_json::from_slice::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v.get("html").and_then(|h| h.as_str()).map(str::to_string))
                .unwrap_or_default();
            let clean = sanitize(&html);
            let reply = if clean.len() > MAX_HTML_BYTES {
                serde_json::json!({ "ok": false, "error": format!("İçerik çok büyük ({:.1} MB; en fazla {} MB). Resimleri küçültün ya da azaltın.", clean.len() as f64 / 1048576.0, MAX_HTML_BYTES / (1024 * 1024)) })
            } else {
                if let Ok(mut s) = sh.lock() {
                    s.html = clean.clone();
                    s.saved = Some(clean.clone());
                }
                ctx.request_repaint();
                serde_json::json!({ "ok": true, "bytes": clean.len() })
            };
            respond(&mut stream, "200 OK", "application/json; charset=utf-8", reply.to_string().as_bytes())
        }
        _ => respond(&mut stream, "404 Not Found", "text/plain; charset=utf-8", b"Bulunamadi"),
    }
}

/// Adresi varsayılan tarayıcıda açar.
pub fn open_browser(url: &str) {
    #[cfg(windows)]
    {
        // Varsayılan tarayıcıda açar (drive::open_url ile aynı yöntem; cmd kullanılmaz).
        let _ = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    }
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(url: &str, method: &str, path_suffix: &str, body: &str, host: Option<&str>) -> String {
        let rest = url.strip_prefix("http://").unwrap();
        let (addr, path) = rest.split_once('/').unwrap();
        let mut s = TcpStream::connect(addr).unwrap();
        let host = host.unwrap_or(addr);
        let req = format!(
            "{method} /{path}{path_suffix} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{addr}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        s.write_all(req.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn editor_server_saves_sanitized_html() {
        let ctx = eframe::egui::Context::default();
        let ed = EditorSession::start("Deneme", "<p>ilk</p>", ctx).unwrap();
        let page = request(&ed.url, "GET", "", "", None);
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        assert!(page.contains("Content-Security-Policy"));
        let content = request(&ed.url, "GET", "icerik", "", None);
        assert!(content.contains("<p>ilk</p>") && content.contains("Deneme"), "{content}");

        let body = serde_json::json!({ "html": "<p onclick=\"x()\">yeni <b>metin</b></p><script>alert(1)</script>" }).to_string();
        let r = request(&ed.url, "POST", "kaydet", &body, None);
        assert!(r.contains("\"ok\":true"), "{r}");
        assert_eq!(ed.take_saved().as_deref(), Some("<p>yeni <b>metin</b></p>"));
        assert_eq!(ed.take_saved(), None);

        // Yanlış anahtar ya da başka bir ana bilgisayar adı reddedilir.
        let wrong = ed.url.replace(&ed.url[ed.url.len() - 10..], "xxxxxxxxx/");
        assert!(request(&wrong, "GET", "icerik", "", None).starts_with("HTTP/1.1 404"));
        let addr = ed.url.strip_prefix("http://").unwrap().split('/').next().unwrap().to_string();
        let port = addr.split(':').nth(1).unwrap();
        assert!(request(&ed.url, "GET", "icerik", "", Some(&format!("kotu.example:{port}"))).starts_with("HTTP/1.1 404"));
    }
}
