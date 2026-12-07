//! Yönetim paneli girişi: panel açılırken yönetici şifresi sorulur. İlk açılışta şifre belirlenir.
//! "Otomatik giriş" açıksa bu bilgisayarda şifre sorulmaz. Şifre ekranı açıkken de panel arka
//! planda öğrenci bilgisayarlarını yönetmeye devam eder; yalnızca arayüz kapalıdır.
//!
//! Şifre Argon2id ile özetlenip `yonetim.json` içinde saklanır. Unutulursa:
//! `lab-yonetim --sifre-sifirla` (bir sonraki açılışta yeni şifre belirlenir).

use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Color32, Layout, RichText};
use lab_common::crypto::{hash_password, verify_password};

use crate::state::{lock, SharedRef};
use crate::widgets::section;

/// Şifre en az bu kadar karakter olmalı.
pub const MIN_LEN: usize = 6;
/// Bu kadar hatalı denemeden sonra bekletilir.
const MAX_FAILS: u32 = 5;
const WAIT: Duration = Duration::from_secs(30);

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
    err: Option<String>,
    fails: u32,
    wait_until: Option<Instant>,
    focus: bool,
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
            err: None,
            fails: 0,
            wait_until: None,
            focus: true,
        }
    }

    /// Paneli şimdi kilitler (şifre tanımlıysa).
    pub fn lock_now(&mut self, sh: &SharedRef) {
        if !lock(sh).data.admin_password.is_empty() {
            self.mode = Mode::Login;
            self.pw1.clear();
            self.err = None;
            self.focus = true;
        }
    }

    /// Giriş ekranını çizer. Arayüz açıksa `true` döner.
    pub fn show(&mut self, ctx: &egui::Context, sh: &SharedRef) -> bool {
        if self.mode == Mode::Open {
            return true;
        }
        egui::CentralPanel::default().frame(egui::Frame::default().fill(Color32::from_rgb(18, 52, 96))).show(ctx, |ui| {
            ui.add_space((ui.available_height() / 2.0 - 190.0).max(20.0));
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Lab Kilit - Yönetim").size(28.0).color(Color32::WHITE));
                ui.add_space(16.0);
                egui::Frame::default()
                    .fill(Color32::from_gray(250))
                    .corner_radius(12.0)
                    .inner_margin(24.0)
                    .show(ui, |ui| {
                        ui.set_width(380.0);
                        match self.mode {
                            Mode::Setup => self.setup_ui(ui, sh),
                            _ => self.login_ui(ui, sh),
                        }
                    });
            });
        });
        false
    }

    fn setup_ui(&mut self, ui: &mut egui::Ui, sh: &SharedRef) {
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("🔐 Yönetici şifresi belirleyin").size(18.0).strong());
        });
        ui.add_space(6.0);
        ui.label("Yönetim paneli açılırken bu şifre sorulur. Şifreyi Ayarlar → 🔐 Panel bölümünden değiştirebilirsiniz.");
        ui.add_space(8.0);
        ui.label("Şifre:");
        let r1 = ui.add(egui::TextEdit::singleline(&mut self.pw1).password(true).desired_width(f32::INFINITY));
        if std::mem::take(&mut self.focus) {
            r1.request_focus();
        }
        ui.label("Şifre (tekrar):");
        let r2 = ui.add(egui::TextEdit::singleline(&mut self.pw2).password(true).desired_width(f32::INFINITY));
        ui.add_space(6.0);
        ui.checkbox(&mut self.auto, "Bu bilgisayarda otomatik giriş yap (şifre sorma)");
        if self.auto {
            ui.weak("Panel açılırken şifre sorulmaz; bilgisayarınızın Windows/Linux oturumunu kilitli tutun.");
        }
        if let Some(e) = &self.err {
            ui.colored_label(Color32::from_rgb(190, 40, 40), e);
        }
        ui.add_space(8.0);
        let enter = r2.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(RichText::new("Kaydet ve devam et").strong()).clicked() || enter {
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
                        self.err = None;
                        self.mode = Mode::Open;
                    }
                }
            }
        });
    }

    fn login_ui(&mut self, ui: &mut egui::Ui, sh: &SharedRef) {
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("🔒 Yönetici şifresi").size(18.0).strong());
        });
        ui.add_space(8.0);
        let waiting = self.wait_until.is_some_and(|t| Instant::now() < t);
        let r = ui.add_enabled(
            !waiting,
            egui::TextEdit::singleline(&mut self.pw1).password(true).hint_text("Şifre").desired_width(f32::INFINITY),
        );
        if std::mem::take(&mut self.focus) {
            r.request_focus();
        }
        if waiting {
            let left = self.wait_until.map(|t| t.saturating_duration_since(Instant::now()).as_secs() + 1).unwrap_or(0);
            ui.colored_label(Color32::from_rgb(190, 40, 40), format!("Çok fazla hatalı deneme. {left} saniye bekleyin."));
        } else if let Some(e) = &self.err {
            ui.colored_label(Color32::from_rgb(190, 40, 40), e);
        }
        ui.add_space(8.0);
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let clicked = ui.add_enabled(!waiting, egui::Button::new(RichText::new("Giriş").strong())).clicked();
            if (clicked || enter) && !waiting {
                let hash = lock(sh).data.admin_password.clone();
                if verify_password(&self.pw1, &hash) {
                    self.fails = 0;
                    self.err = None;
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
        });
        ui.add_space(4.0);
        ui.weak("Şifreyi unuttuysanız: lab-yonetim --sifre-sifirla");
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
