//! Yönetim paneli girişi: panel açılırken yönetici şifresi sorulur. İlk açılışta şifre belirlenir.
//! "Otomatik giriş" açıksa bu bilgisayarda şifre sorulmaz. Şifre ekranı açıkken de panel arka
//! planda öğrenci bilgisayarlarını yönetmeye devam eder; yalnızca arayüz kapalıdır.
//!
//! Şifre Argon2id ile özetlenip `yonetim.json` içinde saklanır. Unutulursa:
//! `lab-yonetim --sifre-sifirla` (bir sonraki açılışta yeni şifre belirlenir).

use std::time::{Duration, Instant};

use eframe::egui::{self, epaint, Align2, Color32, FontId, RichText, Stroke, Vec2};
use lab_common::crypto::{hash_password, verify_password};

use crate::state::{lock, SharedRef};
use crate::widgets::section;

/// Şifre en az bu kadar karakter olmalı.
pub const MIN_LEN: usize = 6;
/// Bu kadar hatalı denemeden sonra bekletilir.
const MAX_FAILS: u32 = 5;
const WAIT: Duration = Duration::from_secs(30);

/// Giriş ekranı renkleri (Lab Kilit laciverti)
const BG_TOP: Color32 = Color32::from_rgb(28, 78, 140);
const BG_BOTTOM: Color32 = Color32::from_rgb(10, 30, 62);
const ACCENT: Color32 = Color32::from_rgb(26, 92, 170);
const CARD: Color32 = Color32::from_rgb(252, 252, 254);
const INK: Color32 = Color32::from_rgb(28, 34, 46);
const MUTED: Color32 = Color32::from_rgb(110, 118, 132);
const FIELD: Color32 = Color32::from_rgb(241, 244, 249);
const ERROR: Color32 = Color32::from_rgb(196, 43, 43);

#[derive(PartialEq)]
enum Mode {
    /// Henüz şifre yok: ilk açılış
    Setup,
    Login,
    Open,
}

pub struct LoginGate {
    mode: Mode,
    pw1: String,
    pw2: String,
    auto: bool,
    show_pw: bool,
    err: Option<String>,
    fails: u32,
    wait_until: Option<Instant>,
    focus: bool,
    icon: Option<egui::TextureHandle>,
}

/// Yeni şifre için sorun açıklaması; uygunsa `None`.
pub fn password_problem(pw1: &str, pw2: &str) -> Option<String> {
    if pw1.chars().count() < MIN_LEN {
        return Some(format!("Şifre en az {MIN_LEN} karakter olmalı."));
    }
    if pw1 != pw2 {
        return Some("Şifreler aynı değil.".into());
    }
    None
}

/// Dikey degrade arka plan.
fn paint_background(painter: &egui::Painter, rect: egui::Rect) {
    let mut mesh = epaint::Mesh::default();
    mesh.colored_vertex(rect.left_top(), BG_TOP);
    mesh.colored_vertex(rect.right_top(), BG_TOP);
    mesh.colored_vertex(rect.left_bottom(), BG_BOTTOM);
    mesh.colored_vertex(rect.right_bottom(), BG_BOTTOM);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
    // Hafif süs halkaları (köşelerde, pencere boyutuyla ölçeklenir)
    let r = rect.width().max(rect.height()) * 0.28;
    let ring = Stroke::new(r * 0.08, Color32::from_white_alpha(3));
    painter.circle_stroke(rect.left_bottom() + Vec2::new(r * 0.25, -r * 0.1), r, ring);
    painter.circle_stroke(rect.right_top() + Vec2::new(-r * 0.15, r * 0.2), r * 0.7, ring);
}

/// Kart içindeki giriş kutusu (yumuşak gri zemin, büyük yazı).
fn field(ui: &mut egui::Ui, text: &mut String, hint: &str, hidden: bool, enabled: bool) -> egui::Response {
    egui::Frame::new()
        .fill(FIELD)
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(214, 220, 230)))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.add_enabled(
                enabled,
                egui::TextEdit::singleline(text)
                    .password(hidden)
                    .hint_text(RichText::new(hint).color(MUTED))
                    .font(FontId::proportional(17.0))
                    .text_color(INK)
                    .frame(false)
                    .desired_width(f32::INFINITY),
            )
        })
        .inner
}

/// Tam genişlikte ana düğme.
fn primary_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> bool {
    let b = egui::Button::new(RichText::new(label).size(16.0).strong().color(Color32::WHITE))
        .fill(if enabled { ACCENT } else { Color32::from_rgb(150, 168, 196) })
        .corner_radius(8.0);
    let size = Vec2::new(ui.available_width(), 42.0);
    ui.add_enabled_ui(enabled, |ui| ui.add_sized(size, b)).inner.clicked()
}

fn label(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(13.0).color(MUTED));
}

fn error_box(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(Color32::from_rgb(253, 236, 236))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(ERROR).size(13.5));
        });
}

impl LoginGate {
    pub fn new(sh: &SharedRef) -> Self {
        let s = lock(sh);
        let mode = if s.data.admin_password.is_empty() {
            Mode::Setup
        } else if s.data.auto_login {
            Mode::Open
        } else {
            Mode::Login
        };
        Self {
            mode,
            pw1: String::new(),
            pw2: String::new(),
            auto: false,
            show_pw: false,
            err: None,
            fails: 0,
            wait_until: None,
            focus: true,
            icon: None,
        }
    }

    /// Geliştirme önizlemesi: giriş atlanır (bkz. [`crate::preview`]).
    pub fn open_for_preview(&mut self) {
        self.mode = Mode::Open;
    }

    /// Paneli şimdi kilitler (şifre tanımlıysa).
    pub fn lock_now(&mut self, sh: &SharedRef) {
        if !lock(sh).data.admin_password.is_empty() {
            self.mode = Mode::Login;
            self.pw1.clear();
            self.show_pw = false;
            self.err = None;
            self.focus = true;
        }
    }

    /// Giriş ekranını çizer. Arayüz açıksa `true` döner.
    pub fn show(&mut self, ctx: &egui::Context, sh: &SharedRef) -> bool {
        if self.mode == Mode::Open {
            return true;
        }
        if self.icon.is_none() {
            if let Some((rgba, w, h)) = lab_common::ikon::rgba() {
                let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                self.icon = Some(ctx.load_texture("giris-ikon", img, egui::TextureOptions::LINEAR));
            }
        }
        let screen = ctx.screen_rect();
        egui::CentralPanel::default().frame(egui::Frame::new()).show(ctx, |ui| {
            paint_background(ui.painter(), screen);
            // Alt bilgi
            ui.painter().text(
                screen.center_bottom() - Vec2::new(0.0, 18.0),
                Align2::CENTER_CENTER,
                format!("Lab Kilit {}", env!("CARGO_PKG_VERSION")),
                FontId::proportional(12.0),
                Color32::from_white_alpha(120),
            );
        });

        // Kart: pencerenin ortasında, genişliği pencereyle orantılı (dar ekranda küçülür)
        let width = (screen.width() * 0.30).clamp(320.0, 420.0).min(screen.width() - 32.0);
        // Kısa pencerede (ör. 900x560) daha sıkı yerleşim
        let compact = screen.height() < 680.0;
        egui::Area::new(egui::Id::new("panel-giris"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(CARD)
                    .corner_radius(16.0)
                    .shadow(epaint::Shadow { offset: [0, 10], blur: 40, spread: 0, color: Color32::from_black_alpha(90) })
                    .inner_margin(egui::Margin::symmetric(32, if compact { 18 } else { 28 }))
                    .show(ui, |ui| {
                        // Kart her temada açık renkli: kutu ve imleç renkleri de açık temadan
                        *ui.visuals_mut() = egui::Visuals::light();
                        ui.set_width(width - 64.0);
                        ui.spacing_mut().item_spacing.y = if compact { 5.0 } else { 8.0 };
                        ui.vertical_centered(|ui| {
                            if let Some(t) = &self.icon {
                                ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::splat(if compact { 44.0 } else { 76.0 })));
                            }
                            ui.add_space(2.0);
                            ui.label(RichText::new("Lab Kilit").size(if compact { 22.0 } else { 26.0 }).strong().color(INK));
                            ui.label(RichText::new("Yönetim Paneli").size(15.0).color(MUTED));
                        });
                        ui.add_space(if compact { 6.0 } else { 14.0 });
                        match self.mode {
                            Mode::Setup => self.setup_ui(ui, sh),
                            _ => self.login_ui(ui, sh),
                        }
                    });
            });
        false
    }

    /// Şifreyi göster/gizle bağlantısı.
    fn show_toggle(&mut self, ui: &mut egui::Ui) {
        let size = Vec2::new(ui.available_width(), 18.0);
        ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let t = if self.show_pw { "🙈 Gizle" } else { "👁 Göster" };
            if ui.add(egui::Button::new(RichText::new(t).size(12.5).color(ACCENT)).frame(false)).clicked() {
                self.show_pw = !self.show_pw;
            }
        });
    }

    fn setup_ui(&mut self, ui: &mut egui::Ui, sh: &SharedRef) {
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Yönetici şifresi belirleyin").size(18.0).strong().color(INK));
            ui.label(
                RichText::new("Panel her açılışta bu şifreyi sorar. Daha sonra Ayarlar'daki Panel sekmesinden değiştirebilirsiniz.")
                    .size(13.0)
                    .color(MUTED),
            );
        });
        ui.add_space(8.0);
        label(ui, "Şifre");
        let r1 = field(ui, &mut self.pw1, &format!("En az {MIN_LEN} karakter"), !self.show_pw, true);
        if std::mem::take(&mut self.focus) {
            r1.request_focus();
        }
        label(ui, "Şifre (tekrar)");
        let r2 = field(ui, &mut self.pw2, "Şifreyi yeniden yazın", !self.show_pw, true);
        self.show_toggle(ui);
        ui.checkbox(&mut self.auto, RichText::new("Bu bilgisayarda otomatik giriş yap").color(INK));
        if self.auto {
            ui.label(
                RichText::new("Panel açılırken şifre sorulmaz; bilgisayarınızın oturumunu kilitli tutun.")
                    .size(12.5)
                    .color(MUTED),
            );
        }
        if let Some(e) = self.err.clone() {
            error_box(ui, &e);
        }
        ui.add_space(6.0);
        let enter = r2.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if primary_button(ui, "Kaydet ve devam et", true) || enter {
            match password_problem(&self.pw1, &self.pw2) {
                Some(e) => self.err = Some(e),
                None => {
                    let mut s = lock(sh);
                    s.data.admin_password = hash_password(&self.pw1);
                    s.data.auto_login = self.auto;
                    s.save();
                    s.log("Yönetim paneli şifresi belirlendi");
                    drop(s);
                    self.pw1.clear();
                    self.pw2.clear();
                    self.show_pw = false;
                    self.err = None;
                    self.mode = Mode::Open;
                }
            }
        }
    }

    fn login_ui(&mut self, ui: &mut egui::Ui, sh: &SharedRef) {
        let waiting = self.wait_until.is_some_and(|t| Instant::now() < t);
        if waiting {
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
        label(ui, "Yönetici şifresi");
        let r = field(ui, &mut self.pw1, "Şifrenizi yazın", !self.show_pw, !waiting);
        if std::mem::take(&mut self.focus) {
            r.request_focus();
        }
        self.show_toggle(ui);
        if waiting {
            let left = self.wait_until.map(|t| t.saturating_duration_since(Instant::now()).as_secs() + 1).unwrap_or(0);
            error_box(ui, &format!("Çok fazla hatalı deneme. {left} saniye bekleyin."));
        } else if let Some(e) = self.err.clone() {
            error_box(ui, &e);
        }
        ui.add_space(6.0);
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (primary_button(ui, "Giriş yap", !waiting) || enter) && !waiting {
            let hash = lock(sh).data.admin_password.clone();
            if verify_password(&self.pw1, &hash) {
                self.fails = 0;
                self.err = None;
                self.show_pw = false;
                self.mode = Mode::Open;
            } else {
                self.fails += 1;
                self.err = Some("Şifre yanlış.".into());
                if self.fails >= MAX_FAILS {
                    self.fails = 0;
                    self.wait_until = Some(Instant::now() + WAIT);
                }
                self.focus = true;
            }
            self.pw1.clear();
        }
        ui.add_space(6.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Şifreyi unuttuysanız: lab-yonetim --sifre-sifirla").size(12.0).color(MUTED));
        });
    }
}

/// Ayarlar penceresindeki "🔐 Panel" sekmesi: şifre değiştirme ve otomatik giriş.
#[derive(Default)]
pub struct PasswordForm {
    current: String,
    new1: String,
    new2: String,
    /// Kullanıcı "Paneli şimdi kilitle"ye bastı
    pub lock_request: bool,
}

impl PasswordForm {
    pub fn ui(&mut self, ui: &mut egui::Ui, sh: &SharedRef, msg: &mut Option<(bool, String)>) {
        let (has_pw, mut auto) = {
            let s = lock(sh);
            (!s.data.admin_password.is_empty(), s.data.auto_login)
        };
        section(ui, "Otomatik giriş", |ui| {
            if ui.checkbox(&mut auto, "Bu bilgisayarda panel açılırken şifre sorma").changed() {
                let mut s = lock(sh);
                s.data.auto_login = auto;
                s.save();
                *msg = Some((true, if auto { "Otomatik giriş açıldı." } else { "Otomatik giriş kapatıldı; panel açılırken şifre sorulur." }.into()));
            }
            ui.weak("Açıkken bilgisayarınızın Windows/Linux oturumunu kilitli tutun: oturumu açık bulan herkes paneli kullanabilir.");
            if has_pw && ui.button("🔒 Paneli şimdi kilitle").clicked() {
                self.lock_request = true;
            }
        });
        section(ui, if has_pw { "Şifreyi değiştir" } else { "Şifre belirle" }, |ui| {
            egui::Grid::new("pw_form").num_columns(2).show(ui, |ui| {
                if has_pw {
                    ui.label("Mevcut şifre:");
                    ui.add(egui::TextEdit::singleline(&mut self.current).password(true).desired_width(240.0));
                    ui.end_row();
                }
                ui.label("Yeni şifre:");
                ui.add(egui::TextEdit::singleline(&mut self.new1).password(true).desired_width(240.0));
                ui.end_row();
                ui.label("Yeni şifre (tekrar):");
                ui.add(egui::TextEdit::singleline(&mut self.new2).password(true).desired_width(240.0));
                ui.end_row();
            });
            if ui.button("Şifreyi kaydet").clicked() {
                let hash = lock(sh).data.admin_password.clone();
                if has_pw && !verify_password(&self.current, &hash) {
                    *msg = Some((false, "Mevcut şifre yanlış.".into()));
                } else if let Some(e) = password_problem(&self.new1, &self.new2) {
                    *msg = Some((false, e));
                } else {
                    let mut s = lock(sh);
                    s.data.admin_password = hash_password(&self.new1);
                    s.save();
                    s.log("Yönetim paneli şifresi değiştirildi");
                    *msg = Some((true, "Şifre değiştirildi.".into()));
                    self.current.clear();
                    self.new1.clear();
                    self.new2.clear();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_rules() {
        assert!(password_problem("12345", "12345").is_some());
        assert!(password_problem("123456", "123457").is_some());
        assert!(password_problem("öğretmen", "öğretmen").is_none());
        // Uzunluk karakter sayısıyla ölçülür (Türkçe harfler iki bayt olsa da).
        assert!(password_problem("şşşşşş", "şşşşşş").is_none());
    }
}
