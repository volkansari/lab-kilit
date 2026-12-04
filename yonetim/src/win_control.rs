use std::collections::BTreeSet;

use eframe::egui::{self, Color32, RichText};
use lab_common::models::PowerAction;
use lab_common::protocol::ToClient;

use crate::state::{lock, SharedRef};
use crate::widgets::{dialog, resolve, section, status_line, target_picker, Target};

#[derive(Default)]
pub struct ControlWin {
    pub open: bool,
    target: Target,
    title: String,
    body: String,
    cmd: String,
    confirm_power: Option<PowerAction>,
    msg: Option<(bool, String)>,
    /// "Ekranı İzle" ile açılması istenen bilgisayar (uzak masaüstü penceresi uygulamada)
    pub desktop_request: Option<String>,
}

impl ControlWin {
    pub fn show(&mut self, ctx: &egui::Context, sh: &SharedRef, selected: &BTreeSet<String>) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        dialog(ctx, "Kontrol", &mut open, [640.0, 680.0]).show(ctx, |ui| {
            let (groups, ids, log) = {
                let s = lock(sh);
                (s.all_groups(), resolve(&s, &self.target, selected), s.log.iter().cloned().collect::<Vec<_>>())
            };
            target_picker(ui, "ctl", &mut self.target, &groups, selected.len());
            ui.label(RichText::new(format!("{} çevrimiçi bilgisayar etkilenecek", ids.len())).strong());
            ui.add_space(4.0);
            let send = |msg: ToClient| lock(sh).send_to(&ids, msg);
            let has = !ids.is_empty();

            section(ui, "Kilit", |ui| {
                ui.horizontal(|ui| {
                    if ui.add_enabled(has, egui::Button::new("🔒 Kilitle")).clicked() {
                        let n = send(ToClient::Lock);
                        self.msg = Some((true, format!("{n} bilgisayar kilitleniyor.")));
                    }
                    if ui.add_enabled(has, egui::Button::new("🔓 Kilidi Aç")).clicked() {
                        let n = send(ToClient::Unlock);
                        self.msg = Some((true, format!("{n} bilgisayarın kilidi açılıyor.")));
                    }
                });
            });
            section(ui, "Mesaj Gönder", |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.title).hint_text("Başlık").desired_width(f32::INFINITY));
                ui.add(egui::TextEdit::multiline(&mut self.body).hint_text("Mesaj metni").desired_rows(3).desired_width(f32::INFINITY));
                if ui.add_enabled(has && !self.body.trim().is_empty(), egui::Button::new("✉ Gönder")).clicked() {
                    let title = if self.title.trim().is_empty() { "Öğretmen Mesajı".to_string() } else { self.title.clone() };
                    let n = send(ToClient::Message { title, body: self.body.clone() });
                    self.msg = Some((true, format!("Mesaj {n} bilgisayara gönderildi.")));
                    self.body.clear();
                }
            });
            section(ui, "Program / Web Sayfası Aç", |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.cmd).hint_text("ör: notepad  |  https://eba.gov.tr  |  calc").desired_width(400.0));
                    if ui.add_enabled(has && !self.cmd.trim().is_empty(), egui::Button::new("▶ Çalıştır")).clicked() {
                        let n = send(ToClient::Run(self.cmd.trim().to_string()));
                        self.msg = Some((true, format!("Komut {n} bilgisayarda çalıştırıldı.")));
                    }
                });
                ui.weak("Komut, öğrenci bilgisayarında oturum açmış kullanıcı yetkisiyle çalışır.");
            });
            section(ui, "Güç", |ui| {
                ui.horizontal(|ui| {
                    for a in [PowerAction::Shutdown, PowerAction::Restart, PowerAction::Logoff] {
                        if ui.add_enabled(has, egui::Button::new(a.label())).clicked() {
                            self.confirm_power = Some(a);
                        }
                    }
                });
                section(ui, "Uzak Masaüstü", |ui| {
                    if ui.add_enabled(ids.len() == 1, egui::Button::new("🖥 Uzak Masaüstü")).clicked() {
                        self.desktop_request = Some(ids[0].clone());
                    }
                    if ids.len() != 1 {
                        ui.weak("Uzak masaüstü için listeden tek bir çevrimiçi bilgisayar seçin.");
                    }
                });
                if let Some(a) = self.confirm_power {
                    ui.horizontal(|ui| {
                        ui.colored_label(Color32::from_rgb(190, 40, 40), format!("{} bilgisayar için \"{}\" onaylıyor musunuz?", ids.len(), a.label()));
                        if ui.button("Evet").clicked() {
                            let n = send(ToClient::Power(a));
                            self.msg = Some((true, format!("\"{}\" komutu {n} bilgisayara gönderildi.", a.label())));
                            self.confirm_power = None;
                        }
                        if ui.button("Vazgeç").clicked() {
                            self.confirm_power = None;
                        }
                    });
                }
            });
            status_line(ui, &self.msg);
            section(ui, "Olay Günlüğü", |ui| {
                egui::ScrollArea::vertical().max_height(160.0).stick_to_bottom(true).show(ui, |ui| {
                    for l in &log {
                        ui.label(RichText::new(l).monospace().size(12.0));
                    }
                });
            });
        });
        self.open = open && self.open;
    }
}
