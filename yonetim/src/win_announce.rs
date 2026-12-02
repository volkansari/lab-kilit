use std::collections::BTreeSet;

use chrono::{Duration, Local, NaiveDate, NaiveTime};
use eframe::egui::{self, Align, Color32, Layout, RichText};
use egui_extras::DatePickerButton;
use lab_common::models::Announcement;

use crate::state::{lock, SharedRef};
use crate::widgets::{dialog, group_checkboxes, groups_text, section, status_line, tab_bar, time_edit};

pub struct AnnWin {
    pub open: bool,
    tab: usize,
    title: String,
    summary: String,
    body: String,
    start_date: NaiveDate,
    start_time: u32,
    end_date: NaiveDate,
    groups: BTreeSet<String>,
    show_groups: bool,
    msg: Option<(bool, String)>,
}

impl Default for AnnWin {
    fn default() -> Self {
        let today = Local::now().date_naive();
        Self {
            open: false,
            tab: 0,
            title: String::new(),
            summary: String::new(),
            body: String::new(),
            start_date: today,
            start_time: 0,
            end_date: today + Duration::days(7),
            groups: BTreeSet::new(),
            show_groups: false,
            msg: None,
        }
    }
}

impl AnnWin {
    pub fn open_win(&mut self) {
        self.open = true;
        self.msg = None;
    }

    pub fn show(&mut self, ctx: &egui::Context, sh: &SharedRef) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        dialog(ctx, "Duyurular", &mut open, [620.0, 640.0]).show(ctx, |ui| {
            tab_bar(ui, &mut self.tab, &["➕ Duyuru Ekle", "📋 Mevcut Duyurular"]);
            if self.tab == 0 {
                self.add_tab(ui, sh);
            } else {
                self.list_tab(ui, sh);
            }
        });
        self.open = open && self.open;
    }

    fn add_tab(&mut self, ui: &mut egui::Ui, sh: &SharedRef) {
        section(ui, "Duyuru başlığı:", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.title).desired_width(f32::INFINITY));
        });
        ui.columns(2, |cols| {
            section(&mut cols[0], "Başlangıç tarihi:", |ui| {
                ui.horizontal(|ui| {
                    ui.add(DatePickerButton::new(&mut self.start_date).id_salt("ann_start"));
                    time_edit(ui, &mut self.start_time);
                });
            });
            section(&mut cols[1], "Bitiş tarihi:", |ui| {
                ui.add(DatePickerButton::new(&mut self.end_date).id_salt("ann_end"));
            });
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
                ui.weak("Hiçbiri seçilmezse duyuru tüm sınıflarda yayınlanır.");
            }
        });
        section(ui, "Duyuru içeriği", |ui| {
            ui.label("Duyuru ile ilgili kısa açıklama:");
            ui.add(egui::TextEdit::multiline(&mut self.summary).desired_rows(2).desired_width(f32::INFINITY));
            ui.label("Duyuru metnini aşağıdaki alana yazınız.");
            ui.add(egui::TextEdit::multiline(&mut self.body).desired_rows(6).desired_width(f32::INFINITY));
        });
        status_line(ui, &self.msg);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(RichText::new("➕ Duyuru Listesine Ekle").color(Color32::from_rgb(20, 120, 50))).clicked() {
                self.msg = Some(self.add(sh));
            }
        });
    }

    fn add(&mut self, sh: &SharedRef) -> (bool, String) {
        if self.title.trim().is_empty() {
            return (false, "Duyuru başlığını yazın.".into());
        }
        if self.end_date < self.start_date {
            return (false, "Bitiş tarihi başlangıçtan önce olamaz.".into());
        }
        let start = self
            .start_date
            .and_time(NaiveTime::from_hms_opt(self.start_time / 60, self.start_time % 60, 0).unwrap_or_default());
        let mut s = lock(sh);
        let id = s.next_id();
        s.data.announcements.push(Announcement {
            id,
            title: self.title.trim().to_string(),
            summary: self.summary.trim().to_string(),
            body: self.body.trim().to_string(),
            start,
            end: self.end_date,
            groups: self.groups.iter().cloned().collect(),
        });
        s.save();
        s.push_bundles();
        s.log(format!("📰 Duyuru eklendi: {}", self.title.trim()));
        self.title.clear();
        self.summary.clear();
        self.body.clear();
        (true, "Duyuru eklendi ve bilgisayarlara gönderildi.".into())
    }

    fn list_tab(&mut self, ui: &mut egui::Ui, sh: &SharedRef) {
        let list = lock(sh).data.announcements.clone();
        if list.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| ui.label("Henüz duyuru yok."));
            return;
        }
        let now = Local::now().naive_local();
        let mut delete = None;
        let mut clean = false;
        egui::ScrollArea::vertical().max_height(480.0).show(ui, |ui| {
            egui::Grid::new("annlist").striped(true).num_columns(6).spacing([12.0, 6.0]).show(ui, |ui| {
                for h in ["Başlık", "Başlangıç", "Bitiş", "Sınıflar", "Durum", ""] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for a in &list {
                    ui.label(&a.title).on_hover_text(format!("{}\n\n{}", a.summary, a.body));
                    ui.label(a.start.format("%d.%m.%Y %H:%M").to_string());
                    ui.label(a.end.format("%d.%m.%Y").to_string());
                    ui.label(groups_text(&a.groups));
                    if a.is_active(now) {
                        ui.colored_label(Color32::from_rgb(30, 140, 60), "Yayında");
                    } else if a.is_expired(now) {
                        ui.colored_label(Color32::GRAY, "Süresi doldu");
                    } else {
                        ui.colored_label(Color32::from_rgb(200, 130, 0), "Bekliyor");
                    }
                    if ui.small_button("🗑 Sil").clicked() {
                        delete = Some(a.id);
                    }
                    ui.end_row();
                }
            });
        });
        ui.separator();
        if ui.button("Süresi dolanları temizle").clicked() {
            clean = true;
        }
        if delete.is_some() || clean {
            let mut s = lock(sh);
            s.data.announcements.retain(|a| Some(a.id) != delete && !(clean && a.is_expired(now)));
            s.save();
            s.push_bundles();
        }
    }
}
