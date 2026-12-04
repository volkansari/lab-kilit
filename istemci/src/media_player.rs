//! Kilit ekranında tam ekran resim / video gösterisi.
//!
//! Resimler (hareketli GIF dahil) arka planda çözülür ve ekrana sığdırılır. Videolar
//! ffmpeg ile ham RGBA karelere çözülüp (`-re`: gerçek hızda) okunur ve ses olmadan
//! oynatılır. ffmpeg bulunamazsa videolar atlanır; hiçbir öğe gösterilemezse
//! `has_content()` yanlış döner ve kilit ekranı normal görünümüne döner.

use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, vec2, Color32, ColorImage, Rect, TextureHandle, TextureOptions, Vec2};
use image::imageops::FilterType;
use image::AnimationDecoder;
use lab_common::models::MediaKind;

use crate::ipc::LockMedia;

/// Video karelerinin en büyük genişliği (zayıf laboratuvar bilgisayarlarında akıcı kalsın).
const VIDEO_MAX_WIDTH: f32 = 1280.0;
const VIDEO_FPS: u32 = 25;
/// Bu sürede ilk kare gelmezse video atlanır.
const VIDEO_START_TIMEOUT: Duration = Duration::from_secs(10);
/// Hareketli GIF'te en fazla bu kadar kare tutulur (bellek sınırı).
const GIF_MAX_FRAMES: usize = 300;

/// ffmpeg programı: Windows'ta önce lab-istemci.exe'nin yanındaki ffmpeg.exe, sonra PATH.
pub fn ffmpeg_path() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
            let p = dir.join("ffmpeg.exe");
            if p.is_file() {
                return p;
            }
        }
        PathBuf::from("ffmpeg.exe")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("ffmpeg")
    }
}

/// Videoyu `w`x`h` boyutunda (oran korunur, kenarlar siyah) ham RGBA karelere çözen ffmpeg argümanları.
pub fn ffmpeg_args(path: &Path, w: usize, h: usize) -> Vec<String> {
    let vf = format!(
        "scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:black,fps={VIDEO_FPS}"
    );
    [
        "-nostdin", "-hide_banner", "-loglevel", "error", "-re", "-i",
    ]
    .iter()
    .map(|s| s.to_string())
    .chain([path.to_string_lossy().to_string()])
    .chain(["-an", "-sn", "-dn", "-vf", vf.as_str(), "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"].iter().map(|s| s.to_string()))
    .collect()
}

/// Ekranın piksel boyutuna göre video karesi boyutu (çift sayılar, genişlik en fazla 1280).
pub fn video_size(screen_px: Vec2) -> (usize, usize) {
    let s = (VIDEO_MAX_WIDTH / screen_px.x.max(1.0)).min(1.0);
    let even = |v: f32| ((v.round() as usize) / 2 * 2).max(2);
    (even(screen_px.x * s), even(screen_px.y * s))
}

/// ffmpeg'den gelen kareleri okuyan video akışı. Bırakılınca ffmpeg kapatılır.
pub struct VideoStream {
    child: Child,
    rx: Receiver<ColorImage>,
    started: Instant,
    got_frame: bool,
    ended: bool,
}

impl VideoStream {
    pub fn spawn(path: &Path, w: usize, h: usize) -> io::Result<Self> {
        let mut cmd = Command::new(ffmpeg_path());
        cmd.args(ffmpeg_args(path, w, h)).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn()?;
        let Some(mut out) = child.stdout.take() else {
            let _ = child.kill();
            return Err(io::Error::other("ffmpeg çıktısı alınamadı"));
        };
        // Küçük kuyruk: kilit ekranı geride kalırsa ffmpeg bekler (bellek şişmez).
        let (tx, rx) = mpsc::sync_channel::<ColorImage>(2);
        thread::spawn(move || {
            let mut buf = vec![0u8; w * h * 4];
            while out.read_exact(&mut buf).is_ok() {
                if tx.send(ColorImage::from_rgba_unmultiplied([w, h], &buf)).is_err() {
                    break;
                }
            }
        });
        Ok(Self { child, rx, started: Instant::now(), got_frame: false, ended: false })
    }

    /// Bekleyen karelerin en yenisini döndürür.
    pub fn poll(&mut self) -> Option<ColorImage> {
        let mut latest = None;
        loop {
            match self.rx.try_recv() {
                Ok(img) => latest = Some(img),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.ended = true;
                    break;
                }
            }
        }
        if latest.is_some() {
            self.got_frame = true;
        }
        latest
    }

    /// Video bitti (veya hiç kare gelmeden sustu).
    pub fn ended(&self) -> bool {
        self.ended
    }

    /// Hiç kare gelmeden bitti ya da çok uzun süre kare gelmedi: dosya oynatılamıyor.
    pub fn failed(&self) -> bool {
        !self.got_frame && (self.ended || self.started.elapsed() > VIDEO_START_TIMEOUT)
    }
}

impl Drop for VideoStream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Arka planda çözülmüş resim: tek kare veya hareketli GIF kareleri.
pub enum Decoded {
    Still(ColorImage),
    Anim(Vec<(ColorImage, Duration)>),
}

/// Resmi çözer; `max_px` boyutundan büyükse oranı koruyarak küçültür.
pub fn decode_image(path: &Path, max_px: (u32, u32)) -> Result<Decoded, String> {
    let fit = |w: u32, h: u32| -> Option<(u32, u32)> {
        let s = (max_px.0 as f32 / w as f32).min(max_px.1 as f32 / h as f32);
        (s < 1.0).then(|| (((w as f32 * s) as u32).max(1), ((h as f32 * s) as u32).max(1)))
    };
    let to_color = |img: &image::RgbaImage| {
        ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw())
    };
    let is_gif = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif"));
    if is_gif {
        let file = File::open(path).map_err(|e| e.to_string())?;
        let dec = image::codecs::gif::GifDecoder::new(BufReader::new(file)).map_err(|e| e.to_string())?;
        let mut frames = Vec::new();
        for f in dec.into_frames().take(GIF_MAX_FRAMES) {
            let f = f.map_err(|e| e.to_string())?;
            let (num, den) = f.delay().numer_denom_ms();
            // Gecikmesi 0 olan GIF'ler tarayıcılardaki gibi 100 ms gösterilir.
            let ms = if den == 0 || num / den.max(1) < 20 { 100 } else { num / den };
            let buf = f.into_buffer();
            let buf = match fit(buf.width(), buf.height()) {
                Some((w, h)) => image::imageops::resize(&buf, w, h, FilterType::Triangle),
                None => buf,
            };
            frames.push((to_color(&buf), Duration::from_millis(ms as u64)));
        }
        return match frames.len() {
            0 => Err("GIF'te kare yok".into()),
            1 => Ok(Decoded::Still(frames.remove(0).0)),
            _ => Ok(Decoded::Anim(frames)),
        };
    }
    let img = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;
    let img = match fit(img.width(), img.height()) {
        Some((w, h)) => img.resize(w, h, FilterType::Triangle),
        None => img,
    };
    Ok(Decoded::Still(to_color(&img.to_rgba8())))
}

enum Showing {
    Still { tex: TextureHandle, until: Instant },
    Anim { frames: Vec<(TextureHandle, Duration)>, cycle: Duration, start: Instant, until: Instant },
    Video { stream: VideoStream, tex: Option<TextureHandle> },
}

/// Medya listesini sırayla, döngü halinde gösterir.
#[derive(Default)]
pub struct Player {
    items: Vec<LockMedia>,
    index: usize,
    current: Option<Showing>,
    pending: Option<Receiver<Result<Decoded, String>>>,
    /// Art arda gösterilemeyen öğe sayısı; listenin tamamı başarısızsa gösteri durur.
    failures: usize,
    /// ffmpeg bulunamadı: videolar atlanır.
    no_ffmpeg: bool,
}

impl Player {
    /// Liste değiştiyse gösteriyi baştan başlatır.
    pub fn set_items(&mut self, items: Vec<LockMedia>) {
        if items != self.items {
            *self = Player { items, no_ffmpeg: self.no_ffmpeg, ..Default::default() };
        }
    }

    /// Gösterilebilecek bir şey var mı?
    pub fn has_content(&self) -> bool {
        !self.items.is_empty() && self.failures < self.items.len()
    }

    /// Gösteriyi duraklatır (video kapatılır); `paint` çağrılınca aynı öğeden sürer.
    pub fn stop(&mut self) {
        self.current = None;
        self.pending = None;
    }

    fn next(&mut self) {
        self.stop();
        if !self.items.is_empty() {
            self.index = (self.index + 1) % self.items.len();
        }
    }

    fn fail(&mut self, why: &str) {
        if let Some(m) = self.items.get(self.index) {
            eprintln!("[lab-istemci] Medya gösterilemedi ({}): {why}", m.path.display());
        }
        self.failures += 1;
        self.next();
    }

    fn start(&mut self, screen_px: Vec2) {
        let Some(item) = self.items.get(self.index).cloned() else { return };
        match item.kind {
            MediaKind::Image => {
                let (tx, rx) = mpsc::channel();
                let max = (screen_px.x.max(64.0) as u32, screen_px.y.max(64.0) as u32);
                thread::spawn(move || {
                    let _ = tx.send(decode_image(&item.path, max));
                });
                self.pending = Some(rx);
            }
            MediaKind::Video if self.no_ffmpeg => self.fail("ffmpeg bulunamadı"),
            MediaKind::Video => {
                let (w, h) = video_size(screen_px);
                match VideoStream::spawn(&item.path, w, h) {
                    Ok(stream) => self.current = Some(Showing::Video { stream, tex: None }),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        self.no_ffmpeg = true;
                        self.fail("ffmpeg bulunamadı; videolar atlanıyor");
                    }
                    Err(e) => self.fail(&e.to_string()),
                }
            }
        }
    }

    /// Geçerli öğeyi `rect` alanına çizer; bir sonraki yeniden çizimin ne zaman gerektiğini döndürür.
    pub fn paint(&mut self, ctx: &egui::Context, painter: &egui::Painter, rect: Rect) -> Duration {
        painter.rect_filled(rect, 0.0, Color32::BLACK);
        // Ardışık hatalarda (ör. tüm dosyalar bozuk) döngüye girmemek için en fazla liste boyu kadar dene.
        for _ in 0..=self.items.len() {
            if !self.has_content() {
                return Duration::from_secs(1);
            }
            let now = Instant::now();
            let done = match &self.current {
                Some(Showing::Still { until, .. }) | Some(Showing::Anim { until, .. }) => now >= *until,
                Some(Showing::Video { stream, .. }) => stream.ended() && !stream.failed(),
                None => false,
            };
            if done {
                self.next();
            }
            if self.current.is_none() && self.pending.is_none() {
                self.start(rect.size() * ctx.pixels_per_point());
            }
            if let Some(rx) = &self.pending {
                match rx.try_recv() {
                    Ok(Ok(dec)) => {
                        self.pending = None;
                        self.failures = 0;
                        let secs = self.items.get(self.index).map(|m| m.seconds.max(1)).unwrap_or(10);
                        let until = Instant::now() + Duration::from_secs(secs as u64);
                        self.current = Some(match dec {
                            Decoded::Still(img) => Showing::Still { tex: ctx.load_texture("medya", img, TextureOptions::LINEAR), until },
                            Decoded::Anim(frames) => {
                                let cycle = frames.iter().map(|(_, d)| *d).sum();
                                let frames = frames
                                    .into_iter()
                                    .enumerate()
                                    .map(|(i, (img, d))| (ctx.load_texture(format!("medya{i}"), img, TextureOptions::LINEAR), d))
                                    .collect();
                                Showing::Anim { frames, cycle, start: Instant::now(), until }
                            }
                        });
                    }
                    Ok(Err(e)) => {
                        self.fail(&e);
                        continue;
                    }
                    Err(TryRecvError::Empty) => return Duration::from_millis(50),
                    Err(TryRecvError::Disconnected) => {
                        self.fail("çözme yarıda kaldı");
                        continue;
                    }
                }
            }
            if let Some(Showing::Video { stream, .. }) = &self.current {
                if stream.failed() {
                    self.fail("video oynatılamadı");
                    continue;
                }
            }
            break;
        }

        let now = Instant::now();
        match &mut self.current {
            Some(Showing::Still { tex, until }) => {
                painter.image(tex.id(), fit(rect, tex.size()), full_uv(), Color32::WHITE);
                until.saturating_duration_since(now).max(Duration::from_millis(50))
            }
            Some(Showing::Anim { frames, cycle, start, until }) => {
                let mut t = Duration::from_nanos((now - *start).as_nanos() as u64 % cycle.as_nanos().max(1) as u64);
                let mut pick = 0;
                for (i, (_, d)) in frames.iter().enumerate() {
                    if t < *d {
                        pick = i;
                        break;
                    }
                    t -= *d;
                }
                let tex = &frames[pick].0;
                painter.image(tex.id(), fit(rect, tex.size()), full_uv(), Color32::WHITE);
                until.saturating_duration_since(now).min(Duration::from_millis(40)).max(Duration::from_millis(10))
            }
            Some(Showing::Video { stream, tex }) => {
                if let Some(img) = stream.poll() {
                    self.failures = 0;
                    match tex {
                        Some(t) => t.set(img, TextureOptions::LINEAR),
                        None => *tex = Some(ctx.load_texture("video", img, TextureOptions::LINEAR)),
                    }
                }
                if let Some(t) = tex {
                    painter.image(t.id(), fit(rect, t.size()), full_uv(), Color32::WHITE);
                }
                Duration::from_millis(1000 / VIDEO_FPS as u64 / 2)
            }
            None => Duration::from_millis(50),
        }
    }
}

fn full_uv() -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
}

/// `size` boyutundaki görüntüyü oranını koruyarak `rect` içine ortalar.
fn fit(rect: Rect, size: [usize; 2]) -> Rect {
    let (w, h) = (size[0].max(1) as f32, size[1].max(1) as f32);
    let s = (rect.width() / w).min(rect.height() / h);
    Rect::from_center_size(rect.center(), vec2(w * s, h * s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("labkilit-oynatici-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn sizes() {
        assert_eq!(video_size(vec2(1920.0, 1080.0)), (1280, 720));
        assert_eq!(video_size(vec2(1024.0, 768.0)), (1024, 768));
        assert_eq!(video_size(vec2(1367.0, 769.0)), (1280, 720));
        let r = fit(Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 500.0)), [200, 200]);
        assert_eq!(r, Rect::from_min_size(pos2(250.0, 0.0), vec2(500.0, 500.0)));
        let a = ffmpeg_args(Path::new("/tmp/a b.mp4"), 640, 360);
        assert!(a.contains(&"/tmp/a b.mp4".to_string()));
        assert!(a.iter().any(|x| x.starts_with("scale=640:360:")));
        assert_eq!(a.last().unwrap(), "pipe:1");
    }

    #[test]
    fn decode_png_scaled_and_gif_frames() {
        let d = temp("resim");
        let png = d.join("buyuk.png");
        image::RgbaImage::from_pixel(400, 200, image::Rgba([10, 20, 30, 255])).save(&png).unwrap();
        match decode_image(&png, (100, 100)).unwrap() {
            Decoded::Still(img) => assert_eq!(img.size, [100, 50]),
            Decoded::Anim(_) => panic!("tek kare beklendi"),
        }

        let gif = d.join("anim.gif");
        {
            let f = File::create(&gif).unwrap();
            let mut enc = image::codecs::gif::GifEncoder::new(f);
            let frames = [[255, 0, 0, 255], [0, 0, 255, 255]].map(|c| {
                image::Frame::from_parts(
                    image::RgbaImage::from_pixel(8, 8, image::Rgba(c)),
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(200, 1),
                )
            });
            enc.encode_frames(frames).unwrap();
        }
        match decode_image(&gif, (100, 100)).unwrap() {
            Decoded::Anim(frames) => {
                assert_eq!(frames.len(), 2);
                assert_eq!(frames[0].1, Duration::from_millis(200));
            }
            Decoded::Still(_) => panic!("hareketli GIF beklendi"),
        }
        assert!(decode_image(&d.join("yok.png"), (10, 10)).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// ffmpeg kuruluysa gerçek bir video üretip kareleri okur (CI'da ffmpeg kurulur).
    #[test]
    fn video_frames_via_ffmpeg() {
        let ok = Command::new(ffmpeg_path()).arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status();
        if !ok.is_ok_and(|s| s.success()) {
            // CI ffmpeg kurar ve bunu ayarlar: test sessizce atlanmasın.
            assert!(std::env::var_os("LABKILIT_REQUIRE_FFMPEG").is_none(), "ffmpeg bulunamadı");
            eprintln!("ffmpeg yok, video testi atlandı");
            return;
        }
        let d = temp("video");
        let clip = d.join("deneme.mp4");
        let made = Command::new(ffmpeg_path())
            .args(["-nostdin", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=duration=1:size=320x240:rate=10", "-pix_fmt", "yuv420p"])
            .arg(&clip)
            .status()
            .unwrap();
        assert!(made.success());
        let mut s = VideoStream::spawn(&clip, 160, 90).unwrap();
        let mut frames = 0;
        let t = Instant::now();
        while !s.ended() && t.elapsed() < Duration::from_secs(15) {
            if let Some(img) = s.poll() {
                assert_eq!(img.size, [160, 90]);
                frames += 1;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(s.ended(), "video bitmedi");
        assert!(frames >= 5, "yalnızca {frames} kare geldi");
        assert!(!s.failed());

        // Bozuk dosya: hiç kare gelmeden biter ve başarısız sayılır.
        let bad = d.join("bozuk.mp4");
        std::fs::write(&bad, b"video degil").unwrap();
        let mut s = VideoStream::spawn(&bad, 160, 90).unwrap();
        let t = Instant::now();
        while !s.ended() && t.elapsed() < Duration::from_secs(10) {
            let _ = s.poll();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(s.failed());
        drop(s);
        let _ = std::fs::remove_dir_all(&d);
    }
}
