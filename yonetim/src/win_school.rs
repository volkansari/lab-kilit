use eframe::egui::{self, Align, Color32, Layout, RichText};
use lab_common::models::{default_lessons, generate_lessons, Lesson, SchoolInfo};
use lab_common::util::hm;

use crate::state::{lock, SharedRef};
use crate::widgets::{dialog, section, status_line, tab_bar, time_edit};

pub struct SchoolWin {
    pub open: bool,
    tab: usize,
    school: SchoolInfo,
    lessons: Vec<Lesson>,
    gen_start: u32,
    gen_len: u32,
    gen_break: u32,
    gen_count: u32,
    gen_lunch_after: u32,
    gen_lunch_len: u32,
    msg: Option<(bool, String)>,
}

impl Default for SchoolWin {
    fn default() -> Self {
        Self {
            open: false,
            tab: 0,
            school: SchoolInfo::default(),
            lessons: Vec::new(),
            gen_start: 8 * 60 + 30,
            gen_len: 40,
            gen_break: 10,
            gen_count: 8,
            gen_lunch_after: 4,
            gen_lunch_len: 40,
            msg: None,
        }
    }
}

impl SchoolWin {
    pub fn open_win(&mut self, sh: &SharedRef) {
        let s = lock(sh);
        self.school = s.data.school.clone();
        self.lessons = s.data.lessons.clone();
        self.msg = None;
        self.open = true;
    }

    pub fn show(&mut self, ctx: &egui::Context, sh: &SharedRef) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        dialog(ctx, "Okul Bilgileri", &mut open, [640.0, 600.0]).show(ctx, |ui| {
            tab_bar(ui, &mut self.tab, &["🏫 Okul Bilgileri", "🔔 Ders Saatleri"]);
            if self.tab == 0 {
                self.school_tab(ui);
            } else {
                self.lessons_tab(ui);
            }
            ui.add_space(6.0);
            status_line(ui, &self.msg);
            ui.separator();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("💾 Kaydet").clicked() {
                    self.save(sh);
                }
                if ui.button("Temizle").clicked() {
                    if self.tab == 0 {
                        self.school = SchoolInfo::default();
                    } else {
                        self.lessons.clear();
                    }
                }
            });
        });
        self.open = open && self.open;
    }

    fn school_tab(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("school").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
            let fields: [(&str, &mut String); 6] = [
                ("Okul Adı:", &mut self.school.name),
                ("İl:", &mut self.school.il),
                ("İlçe:", &mut self.school.ilce),
                ("Adres:", &mut self.school.adres),
                ("Telefon:", &mut self.school.telefon),
                ("Faks:", &mut self.school.faks),
            ];
            for (label, value) in fields {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(label));
                ui.add(egui::TextEdit::singleline(value).desired_width(480.0));
                ui.end_row();
            }
        });
        ui.add_space(6.0);
        ui.weak("Okul adı ve il/ilçe bilgisi öğrenci bilgisayarlarının kilit ekranında gösterilir.");
    }

    fn lessons_tab(&mut self, ui: &mut egui::Ui) {
        section(ui, "Otomatik oluştur", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("İlk ders:");
                time_edit(ui, &mut self.gen_start);
                ui.label("Ders süresi:");
                ui.add(egui::DragValue::new(&mut self.gen_len).range(10..=120).suffix(" dk"));
                ui.label("Teneffüs:");
                ui.add(egui::DragValue::new(&mut self.gen_break).range(0..=60).suffix(" dk"));
                ui.label("Ders sayısı:");
                ui.add(egui::DragValue::new(&mut self.gen_count).range(1..=14));
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Öğle arası:");
                ui.add(egui::DragValue::new(&mut self.gen_lunch_after).range(0..=14).suffix(". dersten sonra"));
                ui.add(egui::DragValue::new(&mut self.gen_lunch_len).range(0..=120).suffix(" dk"));
                ui.weak("(0 = yok)");
                if ui.button("Oluştur").clicked() {
                    self.lessons = generate_lessons(
                        self.gen_start,
                        self.gen_len,
                        self.gen_break,
                        self.gen_count,
                        (self.gen_lunch_after > 0).then_some(self.gen_lunch_after),
                        self.gen_lunch_len,
                    );
                }
                if ui.button("Varsayılan").clicked() {
                    self.lessons = default_lessons();
                }
            });
        });
        ui.add_space(6.0);
        let mut remove = None;
        egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            egui::Grid::new("lessons").striped(true).num_columns(5).spacing([16.0, 6.0]).show(ui, |ui| {
                for h in ["Ders", "Başlangıç", "Bitiş", "Süre", ""] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for (i, l) in self.lessons.iter_mut().enumerate() {
                    ui.label(format!("{}. Ders", i + 1));
                    time_edit(ui, &mut l.start_min);
                    time_edit(ui, &mut l.end_min);
                    if l.end_min > l.start_min {
                        ui.label(format!("{} dk", l.end_min - l.start_min));
                    } else {
                        ui.colored_label(Color32::RED, "Hatalı");
                    }
                    if ui.small_button("✖").clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(i) = remove {
            self.lessons.remove(i);
        }
        if ui.button("➕ Ders Ekle").clicked() {
            let start = self.lessons.last().map(|l| l.end_min + 10).unwrap_or(8 * 60 + 30).min(23 * 60);
            self.lessons.push(Lesson::new(start, (start + 40).min(24 * 60 - 1)));
        }
        if let (Some(f), Some(l)) = (self.lessons.first(), self.lessons.last()) {
            ui.weak(format!("Okul günü: {} - {}", hm(f.start_min), hm(l.end_min)));
        }
    }

    fn save(&mut self, sh: &SharedRef) {
        if self.lessons.iter().any(|l| l.end_min <= l.start_min) {
            self.msg = Some((false, "Bitiş saati başlangıçtan önce olan dersler var.".into()));
            return;
        }
        self.lessons.sort_by_key(|l| l.start_min);
        let mut s = lock(sh);
        s.data.school = self.school.clone();
        s.data.lessons = self.lessons.clone();
        s.save();
        s.push_bundles();
        s.log("Okul bilgileri güncellendi");
        self.msg = Some((true, "Kaydedildi ve bilgisayarlara gönderildi.".into()));
    }
}
