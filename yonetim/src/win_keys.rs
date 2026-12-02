use std::path::PathBuf;

use chrono::Local;
use eframe::egui::{self, Align, Color32, Layout, RichText};
use lab_common::crypto::{find_password_key, hash_password, random_token, sha256_hex};
use lab_common::models::{KeyEntry, KeyKind};
use lab_common::util::human_size;
use lab_common::USB_KEY_FILE;

use crate::state::{lock, SharedRef};
use crate::widgets::{dialog, status_line, tab_bar};

struct DiskRow {
    mount: PathBuf,
    name: String,
    fs: String,
    total: u64,
    removable: bool,
}

#[derive(Default)]
pub struct KeysWin {
    pub open: bool,
    tab: usize,
    teacher: String,
    pw1: String,
    pw2: String,
    disks: Vec<DiskRow>,
    show_all: bool,
    sel_disk: Option<PathBuf>,
    msg: Option<(bool, String)>,
}

impl KeysWin {
    pub fn open_win(&mut self) {
        self.open = true;
        self.msg = None;
        self.refresh_disks();
    }

    fn refresh_disks(&mut self) {
        let disks = sysinfo::Disks::new_with_refreshed_list();
        self.disks = disks
            .list()
            .iter()
            .map(|d| DiskRow {
                mount: d.mount_point().to_path_buf(),
                name: d.name().to_string_lossy().to_string(),
                fs: d.file_system().to_string_lossy().to_string(),
                total: d.total_space(),
                removable: d.is_removable(),
            })
            .collect();
        if let Some(sel) = &self.sel_disk {
            if !self.disks.iter().any(|d| &d.mount == sel) {
                self.sel_disk = None;
            }
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, sh: &SharedRef) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        dialog(ctx, "Anahtar Ekle", &mut open, [620.0, 500.0]).show(ctx, |ui| {
            tab_bar(ui, &mut self.tab, &["🔌 USB Anahtar", "🔑 Şifre Anahtar", "📋 Kayıtlı Anahtarlar"]);
            match self.tab {
                0 => self.usb_tab(ui, sh),
                1 => self.pw_tab(ui, sh),
                _ => self.list_tab(ui, sh),
            }
        });
        self.open = open && self.open;
    }

    fn usb_tab(&mut self, ui: &mut egui::Ui, sh: &SharedRef) {
        egui::Frame::default()
            .fill(Color32::WHITE)
            .stroke(egui::Stroke::new(1.0_f32, Color32::from_gray(200)))
            .inner_margin(6.0)
            .show(ui, |ui| {
                ui.set_min_height(230.0);
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical().max_height(230.0).show(ui, |ui| {
                    egui::Grid::new("disks").striped(true).num_columns(5).min_col_width(60.0).show(ui, |ui| {
                        for h in ["Sürücü", "Disk Adı", "Dosya Sistemi", "Boyut", "Tür"] {
                            ui.label(RichText::new(h).strong());
                        }
                        ui.end_row();
                        let mut any = false;
                        for d in self.disks.iter().filter(|d| self.show_all || d.removable) {
                            any = true;
                            let sel = self.sel_disk.as_ref() == Some(&d.mount);
                            if ui.selectable_label(sel, d.mount.display().to_string()).clicked() {
                                self.sel_disk = Some(d.mount.clone());
                            }
                            ui.label(&d.name);
                            ui.label(&d.fs);
                            ui.label(human_size(d.total));
                            ui.label(if d.removable { "Çıkarılabilir" } else { "Sabit" });
                            ui.end_row();
                        }
                        if !any {
                            ui.weak("Takılı USB bellek bulunamadı. USB belleği takıp \"Yenile\"ye basın.");
                            ui.end_row();
                        }
                    });
                });
            });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Öğretmen adı:");
            ui.add(egui::TextEdit::singleline(&mut self.teacher).desired_width(f32::INFINITY));
        });
        ui.weak(format!(
            "Seçilen USB belleğin köküne \"{USB_KEY_FILE}\" dosyası yazılır. Bu USB takıldığında kilitli bilgisayarların kilidi açılır."
        ));
        status_line(ui, &self.msg);
        ui.separator();
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.show_all, "Tüm diskleri göster");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Anahtar Oluştur").clicked() {
                    self.msg = Some(self.create_usb(sh));
                }
                if ui.button("Yenile").clicked() {
                    self.refresh_disks();
                }
            });
        });
    }

    fn create_usb(&mut self, sh: &SharedRef) -> (bool, String) {
        let teacher = self.teacher.trim().to_string();
        if teacher.is_empty() {
            return (false, "Öğretmen adını girin.".into());
        }
        let Some(mount) = self.sel_disk.clone() else {
            return (false, "Listeden bir disk seçin.".into());
        };
        let path = mount.join(USB_KEY_FILE);
        let old_hash = std::fs::read_to_string(&path).ok().map(|t| sha256_hex(t.trim().as_bytes()));
        let token = random_token(32);
        if let Err(e) = std::fs::write(&path, &token) {
            return (false, format!("Anahtar dosyası yazılamadı: {e}"));
        }
        let disk = self
            .disks
            .iter()
            .find(|d| d.mount == mount)
            .map(|d| if d.name.is_empty() { d.mount.display().to_string() } else { d.name.clone() })
            .unwrap_or_default();
        let mut s = lock(sh);
        if let Some(h) = old_hash {
            s.data.keys.retain(|k| !matches!(&k.kind, KeyKind::Usb { token_hash, .. } if *token_hash == h));
        }
        let id = s.next_id();
        s.data.keys.push(KeyEntry {
            id,
            teacher: teacher.clone(),
            kind: KeyKind::Usb { token_hash: sha256_hex(token.as_bytes()), disk },
            created: Local::now().naive_local(),
        });
        s.save();
        s.push_bundles();
        s.log(format!("🔑 USB anahtar oluşturuldu: {teacher}"));
        self.teacher.clear();
        (true, format!("USB anahtar oluşturuldu ve tüm bilgisayarlara gönderildi ({teacher})."))
    }

    fn pw_tab(&mut self, ui: &mut egui::Ui, sh: &SharedRef) {
        ui.add_space(6.0);
        egui::Grid::new("pwgrid").num_columns(2).spacing([10.0, 10.0]).show(ui, |ui| {
            ui.label("Öğretmen adı:");
            ui.add(egui::TextEdit::singleline(&mut self.teacher).desired_width(320.0));
            ui.end_row();
            ui.label("Şifre:");
            ui.add(egui::TextEdit::singleline(&mut self.pw1).password(true).desired_width(320.0));
            ui.end_row();
            ui.label("Şifre (tekrar):");
            ui.add(egui::TextEdit::singleline(&mut self.pw2).password(true).desired_width(320.0));
            ui.end_row();
        });
        ui.add_space(6.0);
        ui.weak("Şifre en az 4 karakter olmalıdır. Şifreler bilgisayarlarda düz metin olarak değil, Argon2 özeti olarak saklanır.\nÖğretmen bu şifreyi kilit ekranına yazarak bilgisayarın kilidini açar.");
        status_line(ui, &self.msg);
        ui.separator();
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("Anahtar Oluştur").clicked() {
                self.msg = Some(self.create_pw(sh));
            }
        });
    }

    fn create_pw(&mut self, sh: &SharedRef) -> (bool, String) {
        let teacher = self.teacher.trim().to_string();
        if teacher.is_empty() {
            return (false, "Öğretmen adını girin.".into());
        }
        if self.pw1.chars().count() < 4 {
            return (false, "Şifre en az 4 karakter olmalı.".into());
        }
        if self.pw1 != self.pw2 {
            return (false, "Şifreler eşleşmiyor.".into());
        }
        let keys = lock(sh).data.keys.clone();
        if let Some(k) = find_password_key(&keys, &self.pw1) {
            return (false, format!("Bu şifre zaten kullanılıyor ({}). Farklı bir şifre seçin.", k.teacher));
        }
        let hash = hash_password(&self.pw1);
        let mut s = lock(sh);
        let id = s.next_id();
        s.data.keys.push(KeyEntry { id, teacher: teacher.clone(), kind: KeyKind::Password { hash }, created: Local::now().naive_local() });
        s.save();
        s.push_bundles();
        s.log(format!("🔑 Şifre anahtarı oluşturuldu: {teacher}"));
        self.teacher.clear();
        self.pw1.clear();
        self.pw2.clear();
        (true, format!("Anahtar oluşturuldu ve tüm bilgisayarlara gönderildi ({teacher})."))
    }

    fn list_tab(&mut self, ui: &mut egui::Ui, sh: &SharedRef) {
        let keys = lock(sh).data.keys.clone();
        if keys.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                ui.label("Kayıtlı anahtar yok.");
                ui.weak("Anahtar eklemeden kilitli bilgisayarlar yalnızca bu panelden açılabilir.");
            });
            return;
        }
        let mut delete = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("keylist").striped(true).num_columns(4).min_col_width(90.0).show(ui, |ui| {
                for h in ["Öğretmen", "Tür", "Oluşturulma", ""] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for k in &keys {
                    ui.label(&k.teacher);
                    ui.label(k.kind_label());
                    ui.label(k.created.format("%d.%m.%Y %H:%M").to_string());
                    if ui.button("🗑 Sil").clicked() {
                        delete = Some(k.id);
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(id) = delete {
            let mut s = lock(sh);
            s.data.keys.retain(|k| k.id != id);
            s.save();
            s.push_bundles();
            self.msg = Some((true, "Anahtar silindi.".into()));
        }
        status_line(ui, &self.msg);
    }
}
