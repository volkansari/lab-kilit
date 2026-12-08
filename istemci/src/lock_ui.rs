//! Tam ekran kilit ekranı. Ajan tarafından ayrı bir süreç olarak başlatılır;
//! durum bilgisini stdin'den alır, kilit açılınca stdout'a yazar.

use std::io::{self, BufRead, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Local;
use eframe::egui::{self, vec2, Align2, Color32, FontId, RichText};
use lab_common::models::KeyKind;
use lab_common::util::{countdown, lesson_status, now_min, now_secs, tr_date};

use crate::ipc::{LockIn, LockOut, LockScreenData};
use crate::media_player::Player;

#[derive(Default)]
struct Incoming {
    data: Option<LockScreenData>,
    admin_msg: Option<(String, String)>,
    stdin_closed: bool,
    code_rejected: Option<String>,
}

struct LockApp {
    sh: Arc<Mutex<Incoming>>,
    code: String,
    /// Sunucuya gönderilen kodun yanıtı bekleniyor
    code_pending: Option<Instant>,
    error: Option<String>,
    fails: u32,
    cooldown_until: Option<Instant>,
    unlocked_at: Option<Instant>,
    last_focus: Instant,
    ann_index: usize,
    ann_switch: Instant,
    /// Kilit ekranı medyası (resim / video gösterisi)
    player: Player,
    /// Şu an medya gösteriliyor
    media_mode: bool,
    /// Kilit kartının açık kalacağı an (son tuş / tıklamadan sonra)
    card_until: Option<Instant>,
    /// Ekran klavyesinin son açıldığı an (dokunmatik ekranda kod alanına dokunulunca)
    osk_at: Option<Instant>,
    /// Kilit kartındaki rakam tuş takımı açık (kod alanına tıklanınca / dokununca)
    keypad: bool,
    /// Tahta QR kodunun görüntüsü (içerik değişince yeniden çizilir)
    qr_tex: Option<(String, egui::TextureHandle)>,
}

/// Tahta QR kodunu (`lab_common::tahta`) ekranda keskin görünecek bir görüntüye çevirir.
fn qr_texture(ctx: &egui::Context, uri: &str) -> Option<egui::TextureHandle> {
    use qrcode::{Color, EcLevel, QrCode};
    let code = QrCode::with_error_correction_level(uri, EcLevel::M).ok()?;
    let n = code.width();
    let colors = code.to_colors();
    const QUIET: usize = 2; // beyaz kenar (çerçeve de beyaz)
    const SCALE: usize = 6;
    let side = (n + 2 * QUIET) * SCALE;
    let mut img = egui::ColorImage::new([side, side], Color32::WHITE);
    for y in 0..n {
        for x in 0..n {
            if colors[y * n + x] == Color::Dark {
                for dy in 0..SCALE {
                    let row = ((y + QUIET) * SCALE + dy) * side;
                    for dx in 0..SCALE {
                        img.pixels[row + (x + QUIET) * SCALE + dx] = Color32::BLACK;
                    }
                }
            }
        }
    }
    Some(ctx.load_texture("tahta-qr", img, egui::TextureOptions::NEAREST))
}

/// Kilit kartındaki rakam tuş takımının bir tuşu.
enum Pad {
    Digit(char),
    Back,
    Clear,
}

/// Dokunmatik ekranlar için 3x4 rakam tuş takımı; basılan tuşu döndürür.
fn keypad(ui: &mut egui::Ui, color: Color32) -> Option<Pad> {
    let mut out = None;
    let size = vec2(84.0, 50.0);
    let rows: [[(&str, Option<Pad>); 3]; 4] = [
        [("1", None), ("2", None), ("3", None)],
        [("4", None), ("5", None), ("6", None)],
        [("7", None), ("8", None), ("9", None)],
        [("Temizle", Some(Pad::Clear)), ("0", None), ("Sil", Some(Pad::Back))],
    ];
    for row in rows {
        ui.horizontal(|ui| {
            // Satırı ortala: 3 tuş + 2 aralık
            let w = 3.0 * size.x + 2.0 * ui.spacing().item_spacing.x;
            ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
            for (label, special) in row {
                let text = RichText::new(label).size(if label.len() > 2 { 16.0 } else { 24.0 }).color(color);
                if ui.add(egui::Button::new(text).min_size(size)).clicked() {
                    out = Some(special.unwrap_or_else(|| Pad::Digit(label.chars().next().unwrap_or('0'))));
                }
            }
        });
    }
    out
}

/// Ekran klavyesi açıldıktan sonra kilit penceresi bu süre öne getirilmez (Linux'ta klavyeyi örtmesin).
const OSK_KEEP: Duration = Duration::from_secs(60);

/// Kilit kartı bu kadar işlem yapılmazsa medya gösterisine dönülür.
const CARD_IDLE: Duration = Duration::from_secs(30);

pub fn run() {
    #[cfg(windows)]
    crate::platform::kbhook::install();

    let sh = Arc::new(Mutex::new(Incoming::default()));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Lab Kilit")
            .with_icon(crate::app_icon())
            .with_fullscreen(true)
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false),
        ..Default::default()
    };
    let sh2 = sh.clone();
    let res = eframe::run_native(
        "Lab Kilit",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::light());
            let ctx = cc.egui_ctx.clone();
            let sh3 = sh2.clone();
            std::thread::spawn(move || {
                let stdin = io::stdin();
                for line in stdin.lock().lines() {
                    let Ok(line) = line else { break };
                    match serde_json::from_str::<LockIn>(&line) {
                        Ok(LockIn::State(d)) => sh3.lock().unwrap().data = Some(*d),
                        Ok(LockIn::AdminMessage { title, body }) => sh3.lock().unwrap().admin_msg = Some((title, body)),
                        Ok(LockIn::CodeRejected { message }) => sh3.lock().unwrap().code_rejected = Some(message),
                        Err(_) => {}
                    }
                    ctx.request_repaint();
                }
                sh3.lock().unwrap().stdin_closed = true;
                ctx.request_repaint();
            });
            Ok(Box::new(LockApp {
                sh: sh2,
                code: String::new(),
                code_pending: None,
                error: None,
                fails: 0,
                cooldown_until: None,
                unlocked_at: None,
                last_focus: Instant::now(),
                ann_index: 0,
                ann_switch: Instant::now(),
                player: Player::default(),
                media_mode: false,
                card_until: None,
                osk_at: None,
                keypad: false,
                qr_tex: None,
            }))
        }),
    );
    if let Err(e) = res {
        eprintln!("Kilit ekranı açılamadı: {e}");
    }
}

impl LockApp {
    fn fail(&mut self, msg: String) {
        self.fails += 1;
        if self.fails >= 5 {
            self.cooldown_until = Some(Instant::now() + Duration::from_secs(30));
            self.fails = 0;
            self.error = Some("Çok fazla hatalı deneme. 30 saniye bekleyin.".into());
        } else {
            self.error = Some(msg);
        }
    }

    /// 5 haneli mobil kodu ajana gönderir; doğrulamayı yönetim bilgisayarı yapar.
    fn submit_code(&mut self) {
        let code: String = self.code.chars().filter(|c| c.is_ascii_digit()).collect();
        if code.len() != 5 {
            self.error = Some("Kod 5 haneli olmalı.".into());
            return;
        }
        let line = serde_json::to_string(&LockOut::MobileCode { code }).unwrap_or_default();
        let mut out = io::stdout();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
        self.code_pending = Some(Instant::now());
        self.error = None;
        self.code.clear();
    }

    /// Medyayı tam ekran çizer; altta okul adı, saat ve kilidin nasıl açılacağı yazar.
    fn paint_media(&mut self, ctx: &egui::Context, d: &LockScreenData) {
        egui::CentralPanel::default().frame(egui::Frame::default().fill(Color32::BLACK)).show(ctx, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter();
            let next = self.player.paint(ctx, painter, rect);
            ctx.request_repaint_after(next);

            let bar = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 46.0), rect.max);
            painter.rect_filled(bar, 0.0, Color32::from_black_alpha(170));
            let name = if d.school.name.is_empty() { "Lab Kilit" } else { d.school.name.as_str() };
            painter.text(
                bar.left_center() + vec2(18.0, 0.0),
                Align2::LEFT_CENTER,
                format!("🔒  {name}   •   {}", Local::now().format("%H:%M")),
                FontId::proportional(18.0),
                Color32::WHITE,
            );
            let dot = if d.connected { Color32::from_rgb(80, 210, 120) } else { Color32::from_rgb(240, 90, 90) };
            painter.circle_filled(bar.right_center() + vec2(-14.0, 0.0), 5.0, dot);
            painter.text(
                bar.right_center() + vec2(-28.0, 0.0),
                Align2::RIGHT_CENTER,
                "Kilidi açmak için bir tuşa basın veya ekrana dokunun",
                FontId::proportional(16.0),
                Color32::from_rgb(220, 230, 245),
            );
        });
    }
}

impl eframe::App for LockApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_millis(500));
        let (data, admin, closed) = {
            let s = self.sh.lock().unwrap();
            (s.data.clone(), s.admin_msg.clone(), s.stdin_closed)
        };
        let d = data.unwrap_or_default();
        let has_usb_keys = d.has_usb || d.keys.iter().any(|k| matches!(k.kind, KeyKind::Usb { .. }));
        let has_mobile = d.mobile_unlock;
        let rejected = self.sh.lock().unwrap().code_rejected.take();
        if let Some(m) = rejected {
            self.code_pending = None;
            self.fail(m);
        }
        if self.code_pending.is_some_and(|t| t.elapsed() > Duration::from_secs(10)) {
            self.code_pending = None;
            self.error = Some("Sunucudan yanıt alınamadı. Tekrar deneyin.".into());
        }

        // Ajan yoksa ve açacak anahtar da yoksa ekranda kalmanın anlamı yok.
        let may_close = self.unlocked_at.is_some() && (closed || self.unlocked_at.is_some_and(|t| t.elapsed() > Duration::from_secs(5)))
            || (closed && !has_usb_keys);
        if may_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let osk_open = !cfg!(windows) && self.osk_at.is_some_and(|t| t.elapsed() < OSK_KEEP);
        if self.unlocked_at.is_none() && !osk_open && self.last_focus.elapsed() > Duration::from_secs(2) {
            self.last_focus = Instant::now();
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            // Pencere yöneticisi tam ekranı uygulamadıysa pencereyi monitör boyutuna zorla.
            if let Some(mon) = ctx.input(|i| i.viewport().monitor_size) {
                let cur = ctx.screen_rect().size();
                if cur.x + 1.0 < mon.x || cur.y + 1.0 < mon.y {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(0.0, 0.0)));
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(mon));
                }
            }
        }
        if self.cooldown_until.is_some_and(|t| Instant::now() >= t) {
            self.cooldown_until = None;
            self.error = None;
        }

        // Tam ekran medya gösterisi. Tuşa basılınca / tıklanınca kilit kartı açılır;
        // CARD_IDLE boyunca işlem yapılmazsa gösteri kaldığı yerden sürer.
        self.player.set_items(if d.settings.show_media { d.media.clone() } else { Vec::new() });
        let (input, digits) = ctx.input(|i| {
            let mut any = false;
            let mut digits = String::new();
            for e in &i.events {
                match e {
                    egui::Event::Text(t) => {
                        any = true;
                        digits.extend(t.chars().filter(|c| c.is_ascii_digit()));
                    }
                    egui::Event::Key { pressed: true, .. }
                    | egui::Event::PointerButton { pressed: true, .. }
                    | egui::Event::Touch { .. } => any = true,
                    _ => {}
                }
            }
            (any, digits)
        });
        if input {
            self.card_until = Some(Instant::now() + CARD_IDLE);
        }
        let card_active = self.card_until.is_some_and(|t| Instant::now() < t);
        let media_mode = self.player.has_content()
            && !card_active
            && admin.is_none()
            && self.unlocked_at.is_none()
            && self.code_pending.is_none()
            && self.cooldown_until.is_none();
        if media_mode {
            if !self.media_mode {
                // Karttan gösteriye dönüş: yarım kalan kod silinir.
                self.media_mode = true;
                self.card_until = None;
                self.code.clear();
                self.error = None;
            }
            self.paint_media(ctx, &d);
            return;
        }
        if self.media_mode {
            // Gösteriden karta geçiş: video durur, basılan rakam kod alanına yazılır.
            self.media_mode = false;
            self.player.stop();
            self.code.push_str(&digits);
        }

        let s = &d.settings;
        let [r, g, b] = s.lock_bg;
        let bg = Color32::from_rgb(r, g, b);
        let light = Color32::from_rgb(220, 230, 245);
        let screen = ctx.screen_rect();

        egui::CentralPanel::default().frame(egui::Frame::default().fill(bg)).show(ctx, |ui| {
            let rect = ui.max_rect();
            let p = ui.painter();
            // Dekoratif ışık halkaları
            let tint = |k: f32| {
                let m = |c: u8| (c as f32 + (255.0 - c as f32) * k) as u8;
                Color32::from_rgb(m(r), m(g), m(b))
            };
            p.circle_filled(rect.left_top() + vec2(rect.width() * 0.12, rect.height() * 0.85), 260.0, tint(0.035));
            p.circle_filled(rect.right_top() + vec2(-rect.width() * 0.1, rect.height() * 0.15), 200.0, tint(0.05));

            ui.vertical_centered(|ui| {
                ui.add_space(rect.height() * 0.05);
                let name = if d.school.name.is_empty() { "Lab Kilit".to_string() } else { d.school.name.clone() };
                ui.label(RichText::new(name).size(30.0).strong().color(Color32::WHITE));
                let place = [d.school.il.as_str(), d.school.ilce.as_str()].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" / ");
                if !place.is_empty() {
                    ui.label(RichText::new(place).size(16.0).color(light));
                }
                if s.show_clock {
                    let now = Local::now();
                    ui.add_space(10.0);
                    ui.label(RichText::new(now.format("%H:%M:%S").to_string()).size(84.0).color(Color32::WHITE));
                    ui.label(RichText::new(tr_date(now.date_naive())).size(22.0).color(light));
                }
                if s.show_lesson_status {
                    let st = countdown(&d.lessons, now_secs())
                        .map(|c| c.text())
                        .unwrap_or_else(|| lesson_status(&d.lessons, now_min()).text());
                    if !st.is_empty() {
                        ui.add_space(6.0);
                        ui.label(RichText::new(st).size(20.0).color(Color32::from_rgb(255, 214, 102)));
                    }
                }
            });

            let footer = format!(
                "{}{}   •   {}",
                d.hostname,
                if d.group.is_empty() { String::new() } else { format!("  •  {}", d.group) },
                if d.connected { "Sunucuya bağlı" } else { "Sunucu bağlantısı yok" }
            );
            let dot = if d.connected { Color32::from_rgb(80, 210, 120) } else { Color32::from_rgb(240, 90, 90) };
            ui.painter().circle_filled(rect.left_bottom() + vec2(20.0, -14.0), 5.0, dot);
            ui.painter().text(rect.left_bottom() + vec2(32.0, -14.0), Align2::LEFT_CENTER, footer, FontId::proportional(13.0), light);
            ui.painter().text(rect.right_bottom() + vec2(-16.0, -14.0), Align2::RIGHT_CENTER, "Lab Kilit", FontId::proportional(13.0), light);
        });

        // Duyurular
        let now = Local::now().naive_local();
        let anns: Vec<_> = if s.show_announcements { d.announcements.iter().filter(|a| a.is_active(now)).cloned().collect() } else { Vec::new() };
        if self.ann_switch.elapsed() > Duration::from_secs(10) {
            self.ann_switch = Instant::now();
            self.ann_index += 1;
        }
        let wide = screen.width() >= 1000.0;
        let card_y = if s.show_clock { 120.0 } else { 40.0 };
        let lock_offset = if anns.is_empty() || !wide { vec2(0.0, card_y) } else { vec2(-230.0, card_y) };

        // Kilit kartı
        egui::Area::new(egui::Id::new("lock_card"))
            .anchor(Align2::CENTER_CENTER, lock_offset)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::default()
                    .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 245))
                    .corner_radius(14.0)
                    .inner_margin(24.0)
                    .shadow(ui.style().visuals.popup_shadow)
                    .show(ui, |ui| {
                        ui.set_width(380.0);
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new("🔒").size(44.0).color(bg));
                            ui.label(RichText::new("Bu bilgisayar kilitli").size(22.0).strong().color(Color32::from_gray(30)));
                            ui.add_space(4.0);
                            ui.label(RichText::new(&s.lock_message).size(14.0).color(Color32::from_gray(90)));
                            ui.add_space(14.0);
                            if self.unlocked_at.is_some() {
                                ui.label(RichText::new("✔ Kilit açılıyor…").size(18.0).color(Color32::from_rgb(30, 140, 60)));
                            } else if !has_mobile {
                                ui.label(
                                    RichText::new(if has_usb_keys {
                                        "Kilidi açmak için öğretmen USB anahtarını takın."
                                    } else {
                                        "Kayıtlı mobil anahtar yok.\nKilit yönetim panelinden açılabilir."
                                    })
                                    .size(15.0)
                                    .color(Color32::from_gray(60)),
                                );
                            } else {
                                ui.label(RichText::new("📱 Mobil Kod").size(16.0).strong().color(bg));
                                ui.add_space(6.0);
                                let waiting = self.cooldown_until.map(|t| t.saturating_duration_since(Instant::now()).as_secs());
                                let pending = self.code_pending.is_some();
                                let enabled = waiting.is_none() && !pending;
                                // Yalnızca rakam, en fazla 5 hane.
                                self.code.retain(|c| c.is_ascii_digit());
                                self.code.truncate(5);
                                let te = ui.add_enabled(
                                    enabled,
                                    egui::TextEdit::singleline(&mut self.code)
                                        .hint_text("5 haneli kod")
                                        .char_limit(5)
                                        .font(FontId::monospace(30.0))
                                        .horizontal_align(egui::Align::Center)
                                        .desired_width(200.0),
                                );
                                // Dokunmatik ekranda kod alanına dokunulunca sistemin ekran klavyesi açılır
                                // (fareyle tıklamada açılmaz).
                                let touched = ui.input(|i| {
                                    i.events.iter().any(|e| {
                                        matches!(e, egui::Event::Touch { phase: egui::TouchPhase::Start, pos, .. } if te.rect.expand(8.0).contains(*pos))
                                    })
                                });
                                if enabled && touched && self.osk_at.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
                                    self.osk_at = Some(Instant::now());
                                    std::thread::spawn(crate::platform::show_screen_keyboard);
                                }
                                // Rakam tuş takımı: sistemin ekran klavyesi açılmasa da (ör. dokunma fare
                                // tıklaması olarak geliyorsa ya da klavye kilit ekranının arkasında kalıyorsa)
                                // kod dokunarak girilebilsin.
                                if enabled && (touched || te.clicked()) {
                                    self.keypad = true;
                                }
                                if enabled && self.keypad {
                                    ui.add_space(6.0);
                                    if let Some(k) = keypad(ui, bg) {
                                        match k {
                                            Pad::Digit(c) if self.code.len() < 5 => self.code.push(c),
                                            Pad::Digit(_) => {}
                                            Pad::Back => {
                                                self.code.pop();
                                            }
                                            Pad::Clear => self.code.clear(),
                                        }
                                        self.error = None;
                                    }
                                }
                                // Enter her zaman gönderir (odak durumundan bağımsız).
                                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                                if enabled && !te.has_focus() && admin.is_none() {
                                    te.request_focus();
                                }
                                ui.add_space(8.0);
                                let label = if pending { "Doğrulanıyor…" } else { "Kilidi Aç" };
                                let btn = ui.add_enabled(
                                    enabled,
                                    egui::Button::new(RichText::new(label).size(17.0).color(Color32::WHITE))
                                        .fill(bg)
                                        .min_size(vec2(300.0, 38.0)),
                                );
                                if (enter || btn.clicked()) && enabled {
                                    self.submit_code();
                                }
                                if !d.connected {
                                    ui.label(
                                        // Bağlantı yokken kod alanı yalnızca servis anahtarları sakladığında görünür.
                                        RichText::new("Yönetim bağlantısı yok: kod bu bilgisayarda doğrulanır.")
                                            .size(12.0)
                                            .color(Color32::from_rgb(190, 110, 20)),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new("Öğretmenin telefonundaki Lab Kilit Mobil uygulamasında görünen kodu girin.")
                                            .size(12.0)
                                            .color(Color32::GRAY),
                                    );
                                }
                                if let Some(w) = waiting {
                                    ui.colored_label(Color32::from_rgb(190, 40, 40), format!("Çok fazla hatalı deneme. {w} sn bekleyin."));
                                } else if let Some(e) = &self.error {
                                    ui.colored_label(Color32::from_rgb(190, 40, 40), e);
                                }
                                if has_usb_keys {
                                    ui.add_space(4.0);
                                    ui.label(RichText::new("veya öğretmen USB anahtarını takın").size(12.0).color(Color32::GRAY));
                                }
                            }
                        });
                    });
            });

        // Tahta QR kodu: öğretmen telefonla okutunca tahtanın adı, IP / MAC adresi ve sınıfı gelir;
        // telefon 5 haneli kodu gösterir ve bu sınıfa dosya gönderebilir.
        if has_mobile && self.unlocked_at.is_none() && !d.qr.is_empty() {
            if self.qr_tex.as_ref().is_none_or(|(uri, _)| *uri != d.qr) {
                self.qr_tex = qr_texture(ctx, &d.qr).map(|t| (d.qr.clone(), t));
            }
            if let Some((_, tex)) = &self.qr_tex {
                egui::Area::new(egui::Id::new("tahta_qr"))
                    .anchor(Align2::RIGHT_BOTTOM, vec2(-20.0, -34.0))
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::default().fill(Color32::WHITE).corner_radius(10.0).inner_margin(8.0).show(ui, |ui| {
                            ui.vertical_centered(|ui| {
                                ui.add(egui::Image::new(tex).fit_to_exact_size(vec2(140.0, 140.0)));
                                ui.label(RichText::new("📱 Telefonla okutun").size(12.0).strong().color(Color32::from_gray(40)));
                                ui.label(RichText::new("kod ve dosya gönderme").size(11.0).color(Color32::from_gray(90)));
                            });
                        });
                    });
            }
        }

        // Duyuru kartı
        if !anns.is_empty() {
            let a = &anns[self.ann_index % anns.len()];
            let (anchor, offset) = if wide { (Align2::CENTER_CENTER, vec2(230.0, card_y)) } else { (Align2::CENTER_BOTTOM, vec2(0.0, -40.0)) };
            egui::Area::new(egui::Id::new("ann_card")).anchor(anchor, offset).order(egui::Order::Foreground).show(ctx, |ui| {
                egui::Frame::default()
                    .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 235))
                    .corner_radius(14.0)
                    .inner_margin(20.0)
                    .show(ui, |ui| {
                        ui.set_width(400.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("📰 Duyurular").size(15.0).strong().color(bg));
                            if anns.len() > 1 {
                                ui.label(RichText::new(format!("({}/{})", self.ann_index % anns.len() + 1, anns.len())).color(Color32::GRAY));
                            }
                        });
                        ui.separator();
                        ui.label(RichText::new(&a.title).size(19.0).strong().color(Color32::from_gray(25)));
                        if !a.summary.is_empty() {
                            ui.label(RichText::new(&a.summary).size(14.0).italics().color(Color32::from_gray(80)));
                        }
                        if !a.body.is_empty() {
                            ui.add_space(4.0);
                            egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                                ui.label(RichText::new(&a.body).size(15.0).color(Color32::from_gray(40)));
                            });
                        }
                    });
            });
        }

        // Öğretmen mesajı
        if let Some((title, body)) = admin {
            egui::Area::new(egui::Id::new("admin_msg"))
                .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -48.0))
                .order(egui::Order::Tooltip)
                .show(ctx, |ui| {
                    egui::Frame::default()
                        .fill(Color32::from_rgb(255, 243, 196))
                        .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(220, 180, 60)))
                        .corner_radius(10.0)
                        .inner_margin(16.0)
                        .show(ui, |ui| {
                            ui.set_max_width(600.0);
                            ui.label(RichText::new(format!("✉ {title}")).size(18.0).strong().color(Color32::from_gray(30)));
                            ui.label(RichText::new(body).size(16.0).color(Color32::from_gray(30)));
                            ui.add_space(6.0);
                            if ui.add(egui::Button::new(RichText::new("Tamam").size(15.0)).min_size(vec2(100.0, 30.0))).clicked() {
                                self.sh.lock().unwrap().admin_msg = None;
                            }
                        });
                });
        }
    }
}
