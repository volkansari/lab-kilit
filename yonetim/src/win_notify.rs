use std::collections::BTreeSet;

use chrono::{Duration, Local, NaiveDate};
use eframe::egui::{self, Align, Color32, Layout, RichText};
use egui_extras::DatePickerButton;
use lab_common::models::{Notification, PopupSize};

use crate::state::{lock, SharedRef};
use crate::widgets::{dialog, group_checkboxes, groups_text, section, status_line, tab_bar};

pub struct NotifWin {
    pub open: bool,
    tab: usize,
    title: String,
    body: String,
    end_date: NaiveDate,
    size: PopupSize,
    approval: bool,
    groups: BTreeSet<String>,
    show_groups: bool,
    msg: Option<(bool, String)>,
}

impl Default for NotifWin {
    fn default() -> Self {
        Self {
            open: false,
            tab: 0,
            title: String::new(),
            body: String::new(),
            end_date: Local::now().date_naive() + Duration::days(7),
            size: PopupSize::Small,
            approval: false,
            groups: BTreeSet::new(),
            show_groups: false,
            msg: None,
        }
    }
}

impl NotifWin {
    pub fn open_win(&mut self) {
        self.open = true;
        self.msg = None;
    }

    pub fn show(&mut self, ctx: &egui::Context, sh: &SharedRef) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        dialog(ctx, "Bildirimler", &mut open, [620.0, 600.0]).show(ctx, |ui| {
            tab_bar(ui, &mut self.tab, &["➕ Bildirim Ekle", "📋 Mevcut Bildirimler"]);
            if self.tab == 0 {
                self.add_tab(ui, sh);
            } else {
                self.list_tab(ui, sh);
            }
        });
        self.open = open && self.open;
    }

    fn add_tab(&mut self, ui: &mut egui::Ui, sh: &SharedRef) {
        section(ui, "Bildirim başlığı:", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.title).desired_width(f32::INFINITY));
        });
        ui.columns(2, |cols| {
            section(&mut cols[0], "Bildirimin gösterileceği son tarih:", |ui| {
                ui.horizontal(|ui| {
                    ui.label("Bitiş tarihi:");
                    ui.add(DatePickerButton::new(&mut self.end_date).id_salt("notif_end"));
                });
            });
            section(&mut cols[1], "Bildirim ekranı boyutu:", |ui| {
                egui::ComboBox::from_id_salt("notif_size").selected_text(self.size.label()).width(200.0).show_ui(ui, |ui| {
                    for s in PopupSize::ALL {
                        ui.selectable_value(&mut self.size, s, s.label());
                    }
                });
            });
        });
        section(ui, "Onay", |ui| {
            ui.checkbox(&mut self.approval, "Bildirimin sınıfa duyurulduğu ders öğretmeni tarafından onaylansın.")
                .on_hover_text("Bildirim penceresinde \"Okudum, onaylıyorum\" düğmesi çıkar; onaylar Mevcut Bildirimler sekmesinde görünür.");
        });
        let all_groups = lock(sh).all_groups();
        section(ui, "Sınıf seçimi", |ui| {
            ui.horizontal(|ui| {
                let sel: Vec<String> = self.groups.iter().cloned().collect();
                ui.label(format!("Yayınlanacak sınıflar: {}", groups_text(&sel)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Sınıf seçimi").clicked() {
                        self.show_groups = !self.show_groups;
                    }
                });
            });
            if self.show_groups {
                group_checkboxes(ui, &all_groups, &mut self.groups);
            }
        });
        section(ui, "Bildirim içeriği", |ui| {
            ui.label("Bildirim metnini aşağıdaki alana yazınız.");
            ui.add(egui::TextEdit::multiline(&mut self.body).desired_rows(7).desired_width(f32::INFINITY));
        });
        status_line(ui, &self.msg);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(RichText::new("➕ Bildirim Listesine Ekle").color(Color32::from_rgb(20, 120, 50))).clicked() {
                self.msg = Some(self.add(sh));
            }
        });
    }

    fn add(&mut self, sh: &SharedRef) -> (bool, String) {
        if self.title.trim().is_empty() {
            return (false, "Bildirim başlığını yazın.".into());
        }
        if self.end_date < Local::now().date_naive() {
            return (false, "Bitiş tarihi geçmişte olamaz.".into());
        }
        let mut s = lock(sh);
        let id = s.next_id();
        s.data.notifications.push(Notification {
            id,
            title: self.title.trim().into(),
            body: self.body.trim().into(),
            end: self.end_date,
            size: self.size,
            require_approval: self.approval,
            groups: self.groups.iter().cloned().collect(),
        });
        s.save();
        s.push_bundles();
        s.log(format!("🔔 Bildirim eklendi: {}", self.title.trim()));
        self.title.clear();
        self.body.clear();
        (true, "Bildirim eklendi. Kilidi açık bilgisayarlarda hemen, diğerlerinde kilit açılınca gösterilecek.".into())
    }

    fn list_tab(&mut self, ui: &mut egui::Ui, sh: &SharedRef) {
        let (list, acks) = {
            let s = lock(sh);
            (s.data.notifications.clone(), s.data.acks.clone())
        };
        if list.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| ui.label("Henüz bildirim yok."));
            return;
        }
        let today = Local::now().date_naive();
        let mut delete = None;
        egui::ScrollArea::vertical().max_height(460.0).show(ui, |ui| {
            egui::Grid::new("notiflist").striped(true).num_columns(6).spacing([12.0, 6.0]).show(ui, |ui| {
                for h in ["Başlık", "Bitiş", "Boyut", "Sınıflar", "Onay", ""] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for n in &list {
                    let title = if n.is_active(today) { RichText::new(&n.title) } else { RichText::new(&n.title).weak() };
                    ui.label(title).on_hover_text(&n.body);
                    ui.label(n.end.format("%d.%m.%Y").to_string());
                    ui.label(n.size.label());
                    ui.label(groups_text(&n.groups));
                    if n.require_approval {
                        let who = acks.get(&n.id).cloned().unwrap_or_default();
                        ui.label(format!("{} onay", who.len()))
                            .on_hover_text(if who.is_empty() { "Henüz onay yok".into() } else { who.join("\n") });
                    } else {
                        ui.weak("—");
                    }
                    if ui.small_button("🗑 Sil").clicked() {
                        delete = Some(n.id);
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(id) = delete {
            let mut s = lock(sh);
            s.data.notifications.retain(|n| n.id != id);
            s.data.acks.remove(&id);
            s.save();
            s.push_bundles();
        }
    }
}
