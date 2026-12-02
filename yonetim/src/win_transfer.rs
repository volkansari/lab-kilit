use std::collections::BTreeSet;
use std::path::PathBuf;

use eframe::egui::{self, Align, Color32, Layout, RichText};
use lab_common::util::{human_size, incoming_dir, open_path};

use crate::net::send_files;
use crate::state::{lock, SharedRef, TStatus};
use crate::widgets::{dialog, resolve, section, status_line, target_picker, Target};

#[derive(Default)]
pub struct TransferWin {
    pub open: bool,
    pub target: Target,
    files: Vec<PathBuf>,
    msg: Option<(bool, String)>,
}

impl TransferWin {
    pub fn show(&mut self, ctx: &egui::Context, sh: &SharedRef, selected: &BTreeSet<String>) {
        if !self.open {
            return;
        }
        // Pencereye sürüklenip bırakılan dosyalar
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        for p in dropped {
            if p.is_file() && !self.files.contains(&p) {
                self.files.push(p);
            }
        }
        let mut open = self.open;
        dialog(ctx, "Dosya Transferi", &mut open, [640.0, 620.0]).show(ctx, |ui| {
            let (groups, ids, jobs, received) = {
                let s = lock(sh);
                (s.all_groups(), resolve(&s, &self.target, selected), s.transfers.clone(), s.received.clone())
            };
            target_picker(ui, "tr", &mut self.target, &groups, selected.len());
            ui.label(RichText::new(format!("{} çevrimiçi bilgisayara gönderilecek", ids.len())).strong());

            section(ui, "Gönderilecek dosyalar", |ui| {
                let mut remove = None;
                if self.files.is_empty() {
                    ui.weak("Dosya eklemek için \"Dosya Ekle\"ye basın veya dosyaları bu pencereye sürükleyin.");
                }
                for (i, f) in self.files.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.small_button("✖").clicked() {
                            remove = Some(i);
                        }
                        let size = std::fs::metadata(f).map(|m| human_size(m.len())).unwrap_or_default();
                        ui.label(format!("📄 {}  ({size})", f.file_name().unwrap_or_default().to_string_lossy()))
                            .on_hover_text(f.display().to_string());
                    });
                }
                if let Some(i) = remove {
                    self.files.remove(i);
                }
                ui.horizontal(|ui| {
                    if ui.button("📂 Dosya Ekle").clicked() {
                        if let Some(paths) = rfd::FileDialog::new().set_title("Gönderilecek dosyaları seçin").pick_files() {
                            for p in paths {
                                if !self.files.contains(&p) {
                                    self.files.push(p);
                                }
                            }
                        }
                    }
                    if ui.button("Temizle").clicked() {
                        self.files.clear();
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let enabled = !ids.is_empty() && !self.files.is_empty();
                        if ui.add_enabled(enabled, egui::Button::new(RichText::new("📤 Gönder").strong())).clicked() {
                            let n = send_files(sh, ids.clone(), self.files.clone());
                            self.msg = Some((true, format!("{} dosya {n} bilgisayara gönderiliyor.", self.files.len())));
                        }
                    });
                });
            });
            status_line(ui, &self.msg);

            section(ui, "Transferler", |ui| {
                if jobs.is_empty() {
                    ui.weak("Henüz transfer yok.");
                } else {
                    egui::ScrollArea::vertical().id_salt("jobs").max_height(170.0).show(ui, |ui| {
                        egui::Grid::new("jobs").striped(true).num_columns(4).show(ui, |ui| {
                            for j in jobs.iter().rev() {
                                ui.label(&j.target);
                                ui.label(&j.file);
                                let frac = if j.total == 0 { 1.0 } else { j.sent as f32 / j.total as f32 };
                                ui.add(egui::ProgressBar::new(frac).desired_width(150.0).text(format!("{}/{}", human_size(j.sent), human_size(j.total))));
                                match &j.status {
                                    TStatus::Running => ui.label("Gönderiliyor…"),
                                    TStatus::Done => ui.colored_label(Color32::from_rgb(30, 140, 60), "✔ Tamamlandı"),
                                    TStatus::Failed(e) => ui.colored_label(Color32::RED, "✖ Hata").on_hover_text(e),
                                };
                                ui.end_row();
                            }
                        });
                    });
                    if ui.button("Tamamlananları temizle").clicked() {
                        lock(sh).transfers.retain(|j| matches!(j.status, TStatus::Running));
                    }
                }
            });

            section(ui, "Öğrencilerden gelen dosyalar", |ui| {
                if received.is_empty() {
                    ui.weak("Öğrenciler \"lab-istemci gonder\" ile öğretmen bilgisayarına dosya gönderebilir.");
                }
                egui::ScrollArea::vertical().id_salt("recv").max_height(120.0).show(ui, |ui| {
                    for (sender, path) in received.iter().rev() {
                        ui.horizontal(|ui| {
                            ui.label(format!("📄 {}", path.file_name().unwrap_or_default().to_string_lossy()));
                            ui.weak(format!("— {sender}"));
                        });
                    }
                });
                if ui.button("📥 Gelen klasörünü aç").clicked() {
                    open_path(&incoming_dir());
                }
            });
        });
        self.open = open && self.open;
    }
}
