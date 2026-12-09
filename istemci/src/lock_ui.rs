//! Tam ekran kilit ekranı. Ajan tarafından ayrı bir süreç olarak başlatılır;
//! durum bilgisini stdin'den alır, kilit açılınca stdout'a yazar.
//!
//! Düzen: üstte okul adı, ders durumu ve saat; ortada yayın alanı (medya ve duyurular sırayla,
//! bkz. [`crate::yayin`]); altta sabit "Kilidi Aç" düğmesi. Düğmeye basılınca (ya da klavyeden
//! rakam yazılınca) kod paneli açılır: 5 haneli mobil kod, rakam tuş takımı, tahta QR kodu.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Local;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, RichText, Sense, Stroke};
use lab_common::html::Block;
use lab_common::html_view::{HtmlView, Theme};
use lab_common::models::{Announcement, KeyKind};
use lab_common::util::{countdown, lesson_status, now_min, now_secs, tr_date};

use crate::ipc::{LockIn, LockOut, LockScreenData};
use crate::media_player::{MediaSlot, SlotState};
use crate::yayin::{announcement_duration, scroll_offset, Cur, Sequencer, SCROLL_HOLD};

#[derive(Default)]
struct Incoming {
    data: Option<LockScreenData>,
    admin_msg: Option<(String, String)>,
    stdin_closed: bool,
    code_rejected: Option<String>,
}

/// Çözülmüş duyuru (HTML her karede yeniden çözülmesin).
struct AnnView {
    html: String,
    title: String,
    seconds: u32,
    blocks: Vec<Block>,
}

/// Mobil kodun hane sayısı.
const CODE_LEN: usize = 5;

/// Kod paneli bu kadar işlem yapılmazsa kapanır (girilen kod silinir).
const PANEL_IDLE: Duration = Duration::from_secs(60);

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
    /// Kod paneli açık
    panel: bool,
    /// Panelde son işlem anı
    panel_touched: Instant,
    /// Yayın döngüsü
    seq: Sequencer,
    /// Oynayan medya öğesi
    slot: Option<MediaSlot>,
    /// ffmpeg bulunamadı: videolar atlanır
    no_ffmpeg: bool,
    anns: HashMap<u64, AnnView>,
    view: HtmlView,
    /// Gösterilen duyurunun ekrana sığmayan yüksekliği (kaydırma için)
    ann_overflow: (u64, f32),
    /// Tahta QR kodunun görüntüsü (içerik değişince yeniden çizilir)
    qr_tex: Option<(String, egui::TextureHandle)>,
    /// Geliştirme önizlemesi (pencere; odak ve tam ekran zorlanmaz)
    preview: bool,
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

/// Kod panelindeki rakam tuş takımının bir tuşu.
enum Pad {
    Digit(char),
    Back,
    Clear,
}

/// Silme (⌫) simgesi: sola bakan etiket ve içinde çarpı.
fn paint_backspace(p: &egui::Painter, c: egui::Pos2, h: f32, color: Color32) {
    let w = h * 1.5;
    let stroke = Stroke::new((h / 9.0).max(1.5), color);
    let pts = vec![
        pos2(c.x - w * 0.5, c.y),
        pos2(c.x - w * 0.2, c.y - h / 2.0),
        pos2(c.x + w * 0.5, c.y - h / 2.0),
        pos2(c.x + w * 0.5, c.y + h / 2.0),
        pos2(c.x - w * 0.2, c.y + h / 2.0),
    ];
    p.add(egui::Shape::closed_line(pts, stroke));
    let x = c.x + w * 0.15;
    let d = h * 0.2;
    p.line_segment([pos2(x - d, c.y - d), pos2(x + d, c.y + d)], stroke);
    p.line_segment([pos2(x - d, c.y + d), pos2(x + d, c.y - d)], stroke);
}

/// Dokunmatik ekranlar için 3x4 rakam tuş takımı; basılan tuşu döndürür.
fn keypad(ui: &mut egui::Ui, enabled: bool, key: egui::Vec2) -> Option<Pad> {
    let mut out = None;
    let rows: [[(&str, Option<Pad>); 3]; 4] = [
        [("1", None), ("2", None), ("3", None)],
        [("4", None), ("5", None), ("6", None)],
        [("7", None), ("8", None), ("9", None)],
        // Silme tuşunun simgesi (⌫) yazı tiplerinde olmayabilir; aşağıda çizilir.
        [("C", Some(Pad::Clear)), ("0", None), ("", Some(Pad::Back))],
    ];
    for row in rows {
        ui.horizontal(|ui| {
            for (label, special) in row {
                let (fill, color) = match special {
                    Some(Pad::Clear) => (Color32::from_rgb(253, 236, 234), Color32::from_rgb(180, 50, 40)),
                    Some(_) => (Color32::from_gray(228), Color32::from_gray(40)),
                    None => (Color32::from_gray(242), Color32::from_gray(25)),
                };
                let tip = match special {
                    Some(Pad::Clear) => "Temizle",
                    Some(_) => "Sil",
                    None => "",
                };
                let btn = egui::Button::new(RichText::new(label).size(key.y * 0.45).color(color))
                    .fill(fill)
                    .stroke(Stroke::new(1.0_f32, Color32::from_gray(210)))
                    .corner_radius(12.0)
                    .min_size(key);
                let r = ui.add_enabled(enabled, btn);
                if matches!(special, Some(Pad::Back)) {
                    paint_backspace(ui.painter(), r.rect.center(), key.y * 0.36, if enabled { color } else { Color32::from_gray(170) });
                }
                let r = if tip.is_empty() { r } else { r.on_hover_text(tip) };
                if r.clicked() {
                    out = Some(special.unwrap_or_else(|| Pad::Digit(label.chars().next().unwrap_or('0'))));
                }
            }
        });
    }
    out
}

pub fn run() {
    // Geliştirme önizlemesi: debug derlemede LABKILIT_KILIT_ONIZLEME ayarlıysa kilit ekranı
    // 1280x800 pencere olarak açılır (klavye kancası ve tam ekran zorlaması yok). Yayın
    // derlemelerinde bu dal derlenmez; öğrenci ortam değişkeniyle kilidi pencereye çeviremez.
    let preview_env = if cfg!(debug_assertions) { std::env::var("LABKILIT_KILIT_ONIZLEME").ok() } else { None };
    let preview = preview_env.is_some();
    let preview_panel = preview_env.as_deref() == Some("panel");
    #[cfg(windows)]
    if !preview {
        crate::platform::kbhook::install();
    }

    let sh = Arc::new(Mutex::new(Incoming::default()));
    let viewport = egui::ViewportBuilder::default().with_title("Lab Kilit").with_icon(crate::app_icon());
    let viewport = if preview {
        viewport.with_inner_size([1280.0, 800.0]).with_position([30.0, 30.0]).with_always_on_top()
    } else {
        viewport.with_fullscreen(true).with_decorations(false).with_always_on_top().with_taskbar(false)
    };
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    let sh2 = sh.clone();
    let res = eframe::run_native(
        "Lab Kilit",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::light());
            lab_common::html_view::install_fonts(&cc.egui_ctx);
            let ctx = cc.egui_ctx.clone();
            let sh3 = sh2.clone();
            std::thread::spawn(move || {
                let stdin = io::stdin();
                for line in stdin.lock().lines() {
                    let Ok(line) = line else { break };
                    match serde_json::from_str::<LockIn>(line.trim_start_matches('\u{feff}')) {
                        Ok(LockIn::State(d)) => sh3.lock().unwrap().data = Some(*d),
                        Ok(LockIn::AdminMessage { title, body }) => sh3.lock().unwrap().admin_msg = Some((title, body)),
                        Ok(LockIn::CodeRejected { message }) => sh3.lock().unwrap().code_rejected = Some(message),
                        Err(e) => eprintln!("[lab-istemci] Kilit ekranı durumu okunamadı: {e}"),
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
                panel: preview_panel,
                panel_touched: Instant::now(),
                seq: Sequencer::default(),
                slot: None,
                no_ffmpeg: false,
                anns: HashMap::new(),
                view: HtmlView::default(),
                ann_overflow: (0, 0.0),
                qr_tex: None,
                preview,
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

    fn open_panel(&mut self) {
        self.panel = true;
        self.panel_touched = Instant::now();
    }

    /// Paneli kapatır; girilen kod ve hata silinir.
    fn close_panel(&mut self) {
        self.panel = false;
        self.code.clear();
        if self.cooldown_until.is_none() {
            self.error = None;
        }
    }

    fn can_type(&self) -> bool {
        self.code_pending.is_none() && self.cooldown_until.is_none() && self.unlocked_at.is_none()
    }

    fn push_digit(&mut self, c: char) {
        if self.can_type() && c.is_ascii_digit() && self.code.len() < CODE_LEN {
            self.code.push(c);
            self.error = None;
        }
    }

    /// 5 haneli mobil kodu ajana gönderir; doğrulamayı yönetim bilgisayarı (çevrimdışıyken
    /// servis) yapar. Doğruysa ajan kilidi açar ve bu pencere kapanır.
    fn submit_code(&mut self) {
        if !self.can_type() {
            return;
        }
        let code: String = self.code.chars().filter(|c| c.is_ascii_digit()).collect();
        if code.len() != CODE_LEN {
            self.error = Some(format!("Kod {CODE_LEN} haneli olmalı."));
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

    /// Klavye: kod paneli açıkken rakamlar, Geri (sil), Delete (temizle), Enter (onayla) ve Esc
    /// (kapat); kapalıyken bir rakam yazılınca panel açılır.
    fn keyboard(&mut self, ctx: &egui::Context) {
        let events = ctx.input(|i| i.events.clone());
        for e in events {
            match e {
                egui::Event::Text(t) => {
                    let digits: Vec<char> = t.chars().filter(|c| c.is_ascii_digit()).collect();
                    if !digits.is_empty() && !self.panel {
                        self.open_panel();
                    }
                    if self.panel {
                        self.panel_touched = Instant::now();
                        for c in digits {
                            self.push_digit(c);
                        }
                    }
                }
                egui::Event::Key { key, pressed: true, .. } => {
                    if !self.panel {
                        continue;
                    }
                    self.panel_touched = Instant::now();
                    match key {
                        egui::Key::Backspace if self.can_type() => {
                            self.code.pop();
                            self.error = None;
                        }
                        egui::Key::Delete if self.can_type() => self.code.clear(),
                        egui::Key::Enter => self.submit_code(),
                        egui::Key::Escape => self.close_panel(),
                        _ => {}
                    }
                }
                egui::Event::PointerButton { pressed: true, .. } | egui::Event::Touch { .. } => {
                    if self.panel {
                        self.panel_touched = Instant::now();
                    }
                }
                _ => {}
            }
        }
        if self.panel && self.code_pending.is_none() && self.panel_touched.elapsed() > PANEL_IDLE {
            self.close_panel();
        }
    }

    /// Duyuruların çözülmüş hâllerini günceller (yalnızca değişen duyuru yeniden çözülür).
    fn sync_anns(&mut self, anns: &[Announcement]) {
        let before = self.anns.len();
        self.anns.retain(|id, _| anns.iter().any(|a| a.id == *id));
        let removed = self.anns.len() != before;
        for a in anns {
            let html = a.content_html();
            let stale = self.anns.get(&a.id).is_none_or(|v| v.html != html);
            if stale {
                let blocks = lab_common::html::parse(&html);
                self.anns.insert(a.id, AnnView { html, title: a.title.clone(), seconds: a.display_seconds(), blocks });
            } else if let Some(v) = self.anns.get_mut(&a.id) {
                v.title.clone_from(&a.title);
                v.seconds = a.display_seconds();
            }
        }
        if removed {
            self.view.clear(); // silinen duyuruların resimleri bellekte kalmasın
        }
    }

    /// Duyuruyu `rect` içinde beyaz bir kart olarak çizer. Ekrana sığmayan içerik yavaşça kaydırılır.
    /// Gösterim süresi dolduysa `true` döner.
    fn paint_announcement(&mut self, ui: &mut egui::Ui, rect: Rect, id: u64, pos: (usize, usize), bg: Color32) -> bool {
        let Some(a) = self.anns.get(&id) else { return true };
        let painter = ui.painter();
        let radius = (rect.height() * 0.025).clamp(8.0, 22.0);
        painter.rect_filled(rect.translate(vec2(0.0, 4.0)), radius, Color32::from_black_alpha(50));
        painter.rect_filled(rect, radius, Color32::WHITE);
        let pad = (rect.width() * 0.025).clamp(14.0, 44.0);
        let inner = rect.shrink(pad);

        // Başlık şeridi: duyurunun adı ve sırası
        let head = (inner.height() * 0.05).clamp(16.0, 30.0);
        painter.text(
            pos2(inner.left(), inner.top() + head / 2.0),
            Align2::LEFT_CENTER,
            format!("📰  {}", a.title),
            FontId::proportional(head),
            bg,
        );
        if pos.1 > 1 {
            painter.text(
                pos2(inner.right(), inner.top() + head / 2.0),
                Align2::RIGHT_CENTER,
                format!("{} / {}", pos.0 + 1, pos.1),
                FontId::proportional(head * 0.8),
                Color32::GRAY,
            );
        }
        let line_y = inner.top() + head + head * 0.5;
        painter.hline(inner.x_range(), line_y, Stroke::new(1.5_f32, Color32::from_gray(225)));
        let body = Rect::from_min_max(pos2(inner.left(), line_y + head * 0.6), inner.max);

        let th = Theme::for_width(body.width(), 18.0);
        let speed = th.base * 1.5;
        let overflow = if self.ann_overflow.0 == id { self.ann_overflow.1 } else { 0.0 };
        let elapsed = self.seq.elapsed();
        let offset = scroll_offset(elapsed, overflow, speed);
        let seconds = a.seconds;
        let blocks = &a.blocks;
        let view = &mut self.view;
        let out = ui
            .scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("duyuru", id))
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .vertical_scroll_offset(offset)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(body.width());
                        view.show(ui, blocks, &th);
                    })
            })
            .inner;
        let overflow = (out.content_size.y - out.inner_rect.height()).max(0.0);
        self.ann_overflow = (id, overflow);
        if overflow > 1.0 && elapsed > SCROLL_HOLD {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        elapsed >= announcement_duration(seconds, overflow, speed)
    }

    /// Gösterilecek içerik yokken: kilit simgesi, mesaj ve büyük saat.
    fn paint_idle(&self, ui: &mut egui::Ui, rect: Rect, d: &LockScreenData) {
        let light = Color32::from_rgb(220, 230, 245);
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.vertical_centered(|ui| {
                let h = rect.height();
                ui.add_space(h * 0.08);
                ui.label(RichText::new("🔒").size((h * 0.1).clamp(40.0, 96.0)).color(Color32::WHITE));
                ui.label(RichText::new("Bu bilgisayar kilitli").size((h * 0.05).clamp(24.0, 48.0)).strong().color(Color32::WHITE));
                if d.settings.show_clock {
                    let now = Local::now();
                    ui.add_space(h * 0.02);
                    ui.label(RichText::new(now.format("%H:%M:%S").to_string()).size((h * 0.13).clamp(48.0, 140.0)).color(Color32::WHITE));
                    ui.label(RichText::new(tr_date(now.date_naive())).size((h * 0.035).clamp(16.0, 30.0)).color(light));
                }
                ui.add_space(h * 0.03);
                ui.add(egui::Label::new(RichText::new(&d.settings.lock_message).size((h * 0.028).clamp(15.0, 24.0)).color(light)).wrap());
                ui.add_space(8.0);
                ui.label(RichText::new("Kilidi açmak için alttaki “Kilidi Aç” düğmesine dokunun.").size(15.0).color(light));
            });
        });
    }

    /// Kod paneli: 5 haneli kod (nokta olarak), rakam tuş takımı, Sil / Temizle / Onayla / Kapat
    /// ve tahta QR kodu.
    fn paint_panel(&mut self, ctx: &egui::Context, d: &LockScreenData, has_mobile: bool, has_usb: bool, bg: Color32) {
        let screen = ctx.screen_rect();
        // Arka planı karartan ve tıklamaları alan katman
        egui::Area::new(egui::Id::new("panel_dim")).fixed_pos(screen.min).order(egui::Order::Middle).show(ctx, |ui| {
            let (r, _) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(150));
        });

        let small = screen.height() < 700.0;
        let key = if small { vec2(78.0, 50.0) } else { vec2(96.0, 64.0) };
        let gap = 10.0;
        let col_w = 3.0 * key.x + 2.0 * gap;
        let show_qr = has_mobile && !d.qr.is_empty() && screen.width() >= 900.0 && self.unlocked_at.is_none();
        if show_qr && self.qr_tex.as_ref().is_none_or(|(uri, _)| *uri != d.qr) {
            self.qr_tex = qr_texture(ctx, &d.qr).map(|t| (d.qr.clone(), t));
        }
        let mut close = false;
        egui::Area::new(egui::Id::new("unlock_panel")).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::default()
                .fill(Color32::WHITE)
                .corner_radius(20.0)
                .inner_margin(if small { 16.0 } else { 26.0 })
                .shadow(egui::epaint::Shadow { offset: [0, 8], blur: 32, spread: 0, color: Color32::from_black_alpha(90) })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(gap, gap);
                    // Başlık ve kapat düğmesi
                    let total_w = col_w + if show_qr { 260.0 } else { 0.0 };
                    ui.set_width(total_w);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("🔓  Kilidi Aç").size(24.0).strong().color(Color32::from_gray(25)));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let x = egui::Button::new(RichText::new("×").size(28.0).color(Color32::from_gray(60)))
                                .fill(Color32::from_gray(240))
                                .corner_radius(20.0)
                                .min_size(vec2(40.0, 40.0));
                            if ui.add(x).on_hover_text("Kapat (Esc)").clicked() {
                                close = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(col_w);
                            self.panel_body(ui, d, has_mobile, has_usb, bg, key, col_w);
                        });
                        if show_qr {
                            if let Some((_, tex)) = &self.qr_tex {
                                ui.add_space(14.0);
                                ui.separator();
                                ui.add_space(10.0);
                                ui.vertical_centered(|ui| {
                                    ui.set_width(220.0);
                                    ui.add_space(20.0);
                                    ui.add(egui::Image::new(tex).fit_to_exact_size(vec2(200.0, 200.0)));
                                    ui.label(RichText::new("📱 Telefonla okutun").size(16.0).strong().color(Color32::from_gray(35)));
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new("Lab Kilit Mobil'de “Tahtayı okut” ile kod gösterilir ve sınıfa dosya gönderilir.")
                                                .size(13.0)
                                                .color(Color32::from_gray(100)),
                                        )
                                        .wrap(),
                                    );
                                });
                            }
                        }
                    });
                });
        });
        if close {
            self.close_panel();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn panel_body(&mut self, ui: &mut egui::Ui, d: &LockScreenData, has_mobile: bool, has_usb: bool, bg: Color32, key: egui::Vec2, col_w: f32) {
        if self.unlocked_at.is_some() {
            ui.label(RichText::new("✔ Kilit açılıyor…").size(20.0).color(Color32::from_rgb(30, 140, 60)));
            return;
        }
        if !has_mobile {
            ui.add_space(10.0);
            ui.add(
                egui::Label::new(
                    RichText::new(if has_usb {
                        "Kilidi açmak için öğretmen USB anahtarını bu bilgisayara takın."
                    } else {
                        "Kayıtlı mobil anahtar yok.\nKilit yönetim panelinden açılabilir."
                    })
                    .size(17.0)
                    .color(Color32::from_gray(50)),
                )
                .wrap(),
            );
            ui.add_space(10.0);
            return;
        }
        let waiting = self.cooldown_until.map(|t| t.saturating_duration_since(Instant::now()).as_secs() + 1);
        let pending = self.code_pending.is_some();
        let enabled = self.can_type();

        // Kod: girilen haneler nokta olarak
        let (rect, _) = ui.allocate_exact_size(vec2(col_w, 44.0), Sense::hover());
        let r = 11.0;
        let step = 44.0;
        let x0 = rect.center().x - step * (CODE_LEN as f32 - 1.0) / 2.0;
        for i in 0..CODE_LEN {
            let c = pos2(x0 + i as f32 * step, rect.center().y);
            if i < self.code.len() {
                ui.painter().circle_filled(c, r, bg);
            } else {
                ui.painter().circle_stroke(c, r, Stroke::new(2.0_f32, Color32::from_gray(170)));
            }
        }

        // Durum satırı (yüksekliği sabit: tuşlar kaymasın)
        let (text, color) = if let Some(w) = waiting {
            (format!("Çok fazla hatalı deneme. {w} sn bekleyin."), Color32::from_rgb(190, 40, 40))
        } else if pending {
            ("Doğrulanıyor…".to_string(), bg)
        } else if let Some(e) = &self.error {
            (format!("⚠ {e}"), Color32::from_rgb(190, 40, 40))
        } else {
            (format!("Öğretmenin telefonundaki {CODE_LEN} haneli kodu girin"), Color32::from_gray(110))
        };
        let (rect, _) = ui.allocate_exact_size(vec2(col_w, 24.0), Sense::hover());
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(15.0), color);

        if let Some(k) = keypad(ui, enabled, key) {
            self.panel_touched = Instant::now();
            match k {
                Pad::Digit(c) => self.push_digit(c),
                Pad::Back => {
                    self.code.pop();
                    self.error = None;
                }
                Pad::Clear => {
                    self.code.clear();
                    self.error = None;
                }
            }
        }
        let label = if pending { "Doğrulanıyor…" } else { "✔  Onayla" };
        let ok = egui::Button::new(RichText::new(label).size(20.0).color(Color32::WHITE))
            .fill(if self.code.len() == CODE_LEN { Color32::from_rgb(30, 140, 70) } else { bg })
            .corner_radius(12.0)
            .min_size(vec2(col_w, key.y * 0.85));
        if ui.add_enabled(enabled, ok).clicked() {
            self.panel_touched = Instant::now();
            self.submit_code();
        }
        let hint = if d.connected {
            "Klavyeden de yazabilirsiniz: rakamlar, Geri (sil), Enter (onayla), Esc (kapat)."
        } else {
            "Yönetim bağlantısı yok: kod bu bilgisayarda doğrulanır."
        };
        ui.add(egui::Label::new(RichText::new(hint).size(12.0).color(Color32::from_gray(120))).wrap());
        if has_usb {
            ui.label(RichText::new("veya öğretmen USB anahtarını takın").size(12.0).color(Color32::from_gray(120)));
        }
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
        let has_usb = d.has_usb || d.keys.iter().any(|k| matches!(k.kind, KeyKind::Usb { .. }));
        let has_mobile = d.mobile_unlock;
        let rejected = self.sh.lock().unwrap().code_rejected.take();
        if let Some(m) = rejected {
            self.code_pending = None;
            self.fail(m);
            if !self.panel {
                self.open_panel();
            }
        }
        if self.code_pending.is_some_and(|t| t.elapsed() > Duration::from_secs(10)) {
            self.code_pending = None;
            self.error = Some("Sunucudan yanıt alınamadı. Tekrar deneyin.".into());
        }

        // Ajan yoksa ve açacak anahtar da yoksa ekranda kalmanın anlamı yok.
        let may_close = self.unlocked_at.is_some() && (closed || self.unlocked_at.is_some_and(|t| t.elapsed() > Duration::from_secs(5)))
            || (closed && !has_usb);
        if may_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if !self.preview && self.unlocked_at.is_none() && self.last_focus.elapsed() > Duration::from_secs(2) {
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
        self.keyboard(ctx);

        // Yayın listeleri
        let s = &d.settings;
        let media = if s.show_media { d.media.clone() } else { Vec::new() };
        let now = Local::now().naive_local();
        let anns: Vec<Announcement> = if s.show_announcements { d.announcements.iter().filter(|a| a.is_active(now)).cloned().collect() } else { Vec::new() };
        self.sync_anns(&anns);
        let paths: Vec<_> = media.iter().map(|m| m.path.clone()).collect();
        let ids: Vec<u64> = anns.iter().map(|a| a.id).collect();
        let cur = self.seq.sync(&paths, &ids);
        if !matches!(&cur, Some(Cur::Media(p)) if self.slot.as_ref().is_some_and(|sl| sl.item.path == *p)) {
            self.slot = None; // medya bitti ya da sıra duyuruda: video kapanır
        }

        let [r, g, b] = s.lock_bg;
        let bg = Color32::from_rgb(r, g, b);
        let light = Color32::from_rgb(220, 230, 245);
        let screen = ctx.screen_rect();
        let top_h = (screen.height() * 0.085).clamp(52.0, 100.0);
        let bot_h = (screen.height() * 0.09).clamp(58.0, 104.0);
        let content = Rect::from_min_max(pos2(screen.left(), screen.top() + top_h), pos2(screen.right(), screen.bottom() - bot_h));
        let mut open_clicked = false;

        egui::CentralPanel::default().frame(egui::Frame::default().fill(bg)).show(ctx, |ui| {
            let painter = ui.painter().clone();

            // Üst şerit: okul, ders durumu, saat
            let top = Rect::from_min_max(screen.min, pos2(screen.right(), content.top()));
            let name = if d.school.name.is_empty() { "Lab Kilit".to_string() } else { d.school.name.clone() };
            let place = [d.school.il.as_str(), d.school.ilce.as_str()].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" / ");
            let fs = top_h * 0.32;
            if place.is_empty() {
                painter.text(pos2(top.left() + 24.0, top.center().y), Align2::LEFT_CENTER, name, FontId::proportional(fs), Color32::WHITE);
            } else {
                painter.text(pos2(top.left() + 24.0, top.center().y - fs * 0.15), Align2::LEFT_BOTTOM, name, FontId::proportional(fs), Color32::WHITE);
                painter.text(pos2(top.left() + 24.0, top.center().y + fs * 0.1), Align2::LEFT_TOP, place, FontId::proportional(fs * 0.55), light);
            }
            if s.show_lesson_status {
                let st = countdown(&d.lessons, now_secs()).map(|c| c.text()).unwrap_or_else(|| lesson_status(&d.lessons, now_min()).text());
                if !st.is_empty() {
                    painter.text(top.center(), Align2::CENTER_CENTER, st, FontId::proportional(fs * 0.85), Color32::from_rgb(255, 214, 102));
                }
            }
            if s.show_clock && cur.is_some() {
                let now = Local::now();
                painter.text(
                    pos2(top.right() - 24.0, top.center().y + fs * 0.1),
                    Align2::RIGHT_BOTTOM,
                    now.format("%H:%M:%S").to_string(),
                    FontId::proportional(fs * 1.25),
                    Color32::WHITE,
                );
                painter.text(
                    pos2(top.right() - 24.0, top.center().y + fs * 0.2),
                    Align2::RIGHT_TOP,
                    tr_date(now.date_naive()),
                    FontId::proportional(fs * 0.5),
                    light,
                );
            }

            // Yayın alanı
            match cur.clone() {
                Some(Cur::Media(p)) => {
                    if self.slot.is_none() {
                        if let Some(item) = media.iter().find(|m| m.path == p) {
                            self.slot = Some(MediaSlot::new(item.clone()));
                        }
                    }
                    let mut finished = None;
                    if let Some(slot) = &mut self.slot {
                        let next = slot.paint(ctx, &painter, content, &mut self.no_ffmpeg);
                        ctx.request_repaint_after(next);
                        finished = match slot.state() {
                            SlotState::Running => None,
                            SlotState::Done => Some(false),
                            SlotState::Failed(_) => Some(true),
                        };
                    }
                    if let Some(failed) = finished {
                        self.slot = None;
                        self.seq.advance(&paths, &ids, failed);
                        ctx.request_repaint();
                    }
                }
                Some(Cur::Ann(id)) => {
                    let margin = (screen.width() * 0.018).clamp(10.0, 36.0);
                    let card = content.shrink2(vec2(margin, margin * 0.6));
                    let pos = (ids.iter().position(|x| *x == id).unwrap_or(0), ids.len());
                    if self.paint_announcement(ui, card, id, pos, bg) {
                        self.seq.advance(&paths, &ids, false);
                        ctx.request_repaint();
                    } else {
                        // Süre dolunca geçiş için uyan
                        ctx.request_repaint_after(Duration::from_millis(250));
                    }
                }
                None => self.paint_idle(ui, content, &d),
            }

            // Alt şerit: durum ve "Kilidi Aç" düğmesi
            let bottom = Rect::from_min_max(pos2(screen.left(), content.bottom()), screen.max);
            painter.rect_filled(bottom, 0.0, bg);
            let footer = format!(
                "{}{}   •   {}",
                d.hostname,
                if d.group.is_empty() { String::new() } else { format!("  •  {}", d.group) },
                if d.connected { "Sunucuya bağlı" } else { "Sunucu bağlantısı yok" }
            );
            let dot = if d.connected { Color32::from_rgb(80, 210, 120) } else { Color32::from_rgb(240, 90, 90) };
            painter.circle_filled(pos2(bottom.left() + 22.0, bottom.center().y), 5.0, dot);
            painter.text(pos2(bottom.left() + 34.0, bottom.center().y), Align2::LEFT_CENTER, footer, FontId::proportional(14.0), light);
            painter.text(pos2(bottom.right() - 20.0, bottom.center().y), Align2::RIGHT_CENTER, "Lab Kilit", FontId::proportional(14.0), light);
            if !self.panel && self.unlocked_at.is_none() {
                let size = vec2((screen.width() * 0.14).clamp(190.0, 300.0), (bot_h * 0.62).clamp(40.0, 60.0));
                let btn_rect = Rect::from_center_size(bottom.center(), size);
                let label = if self.code_pending.is_some() { "Doğrulanıyor…" } else { "🔒  Kilidi Aç" };
                let btn = egui::Button::new(RichText::new(label).size(size.y * 0.4).strong().color(bg))
                    .fill(Color32::WHITE)
                    .stroke(Stroke::new(2.0_f32, Color32::from_white_alpha(200)))
                    .corner_radius(size.y / 2.0);
                if ui.put(btn_rect, btn).clicked() {
                    open_clicked = true;
                }
            }
        });
        if open_clicked {
            self.open_panel();
        }

        if self.panel {
            self.paint_panel(ctx, &d, has_mobile, has_usb, bg);
        }

        // Öğretmen mesajı
        if let Some((title, body)) = admin {
            egui::Area::new(egui::Id::new("admin_msg"))
                .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -(bot_h + 12.0)))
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
