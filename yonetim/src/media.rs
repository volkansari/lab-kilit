//! Kilit ekranı medyası: öğretmenin eklediği resim ve videolar.
//!
//! Dosyalar yönetim bilgisayarında `media_source_dir()` altında `<kimlik>-<ad>` adıyla
//! saklanır. Liste yapılandırma paketiyle (`ClientBundle::media`) istemcilere gider;
//! istemciler dosyaları yönetimin dosya portundan çeker ve kilit ekranında tam ekran,
//! sırayla gösterir.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Align, Color32, Layout, RichText};
use lab_common::models::{MediaItem, MediaKind};
use lab_common::transfer::sanitize_file_name;
use lab_common::util::{human_size, media_source_dir};

use crate::state::{lock, SharedRef};
use crate::widgets::{dialog, group_checkboxes, groups_text, section, status_line};

/// Resimlerin varsayılan gösterim süresi (saniye).
pub const DEFAULT_IMAGE_SECONDS: u32 = 10;
const SECONDS_CHOICES: [u32; 8] = [5, 10, 15, 20, 30, 45, 60, 120];
/// Bundan büyük dosyalarda öğrenci bilgisayarlarına dağıtımın uzun süreceği hatırlatılır.
const LARGE_FILE: u64 = 300 * 1024 * 1024;

/// İstemcinin istediği medya dosyasının yolu. Yalnızca listedeki etkin dosyalar verilir.
pub fn fetch_path(sh: &SharedRef, name: &str) -> Option<PathBuf> {
    let known = lock(sh).data.media.iter().any(|m| m.enabled && m.file == name);
    if !known {
        return None;
    }
    let p = media_source_dir().join(name);
    p.is_file().then_some(p)
}

/// Dosyayı medya klasörüne kopyalar ve listeye ekler; eklenen öğenin adını döndürür.
pub fn add_file(sh: &SharedRef, src: &Path, groups: &[String], seconds: u32) -> Result<String, String> {
    let original = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let kind = MediaKind::of(&original).ok_or_else(|| format!("{original}: desteklenmeyen dosya türü"))?;
    let id = {
        let mut s = lock(sh);
        let id = s.next_id();
        s.save();
        id
    };
    let file = format!("{id}-{}", sanitize_file_name(&original));
    let dir = media_source_dir();
    let tmp = dir.join(format!("{file}.kopyalaniyor"));
    let size = fs::copy(src, &tmp).map_err(|e| format!("{original}: kopyalanamadı: {e}"))?;
    fs::rename(&tmp, dir.join(&file)).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("{original}: kaydedilemedi: {e}")
    })?;
    let mut s = lock(sh);
    s.data.media.push(MediaItem {
        id,
        file,
        title: original.clone(),
        kind,
        size,
        seconds: seconds.max(1),
        groups: groups.to_vec(),
        enabled: true,
    });
    s.save();
    s.push_bundles();
    s.log(format!("🖼 Kilit ekranı medyası eklendi: {original} ({})", human_size(size)));
    Ok(original)
}

/// Öğeyi listeden ve diskten siler.
pub fn remove(sh: &SharedRef, id: u64) {
    let mut s = lock(sh);
    let Some(pos) = s.data.media.iter().position(|m| m.id == id) else { return };
    let m = s.data.media.remove(pos);
    let _ = fs::remove_file(media_source_dir().join(&m.file));
    s.save();
    s.push_bundles();
    s.log(format!("🖼 Kilit ekranı medyası silindi: {}", m.title));
}

/// Gösterim sırasında öğeyi `delta` kadar kaydırır (-1 yukarı, +1 aşağı).
pub fn move_item(sh: &SharedRef, id: u64, delta: isize) {
    let mut s = lock(sh);
    let list = &mut s.data.media;
    let Some(pos) = list.iter().position(|m| m.id == id) else { return };
    let to = pos as isize + delta;
    if to < 0 || to as usize >= list.len() {
        return;
    }
    list.swap(pos, to as usize);
    s.save();
    s.push_bundles();
}

/// Bir öğenin ayarını değiştirir, kaydeder ve istemcilere gönderir.
fn update(sh: &SharedRef, id: u64, f: impl FnOnce(&mut MediaItem)) {
    let mut s = lock(sh);
    if let Some(m) = s.data.media.iter_mut().find(|m| m.id == id) {
        f(m);
        s.save();
        s.push_bundles();
    }
}

#[derive(Default)]
struct CopyJob {
    total: usize,
    done: usize,
    current: String,
    errors: Vec<String>,
    finished: bool,
}

pub struct MediaWin {
    pub open: bool,
    groups: BTreeSet<String>,
    show_groups: bool,
    seconds: u32,
    job: Option<Arc<Mutex<CopyJob>>>,
    msg: Option<(bool, String)>,
}

impl Default for MediaWin {
    fn default() -> Self {
        Self {
            open: false,
            groups: BTreeSet::new(),
            show_groups: false,
            seconds: DEFAULT_IMAGE_SECONDS,
            job: None,
            msg: None,
        }
    }
}

impl MediaWin {
    pub fn open_win(&mut self) {
        self.open = true;
        self.msg = None;
    }

    pub fn show(&mut self, ctx: &egui::Context, sh: &SharedRef) {
        if !self.open {
            return;
        }
        self.poll_job(ctx);
        let mut open = self.open;
        dialog(ctx, "Kilit Ekranı Medyası", &mut open, [720.0, 600.0]).show(ctx, |ui| {
            self.settings_part(ui, sh);
            self.add_part(ui, sh);
            status_line(ui, &self.msg);
            ui.add_space(4.0);
            self.list_part(ui, sh);
        });
        self.open = open && self.open;
    }

    fn poll_job(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        let j = job.lock().unwrap_or_else(|e| e.into_inner());
        if !j.finished {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
            return;
        }
        let added = j.done - j.errors.len();
        self.msg = Some(if j.errors.is_empty() {
            (true, format!("{added} dosya eklendi ve bilgisayarlara gönderildi."))
        } else {
            (false, format!("{added} dosya eklendi. Hatalar: {}", j.errors.join("; ")))
        });
        drop(j);
        self.job = None;
    }

    fn settings_part(&mut self, ui: &mut egui::Ui, sh: &SharedRef) {
        let mut on = lock(sh).data.settings.show_media;
        if ui.checkbox(&mut on, RichText::new("Kilit ekranında tam ekran resim / video göster").strong()).changed() {
            let mut s = lock(sh);
            s.data.settings.show_media = on;
            s.save();
            s.push_bundles();
        }
        ui.label(
            RichText::new(
                "Bilgisayar kilitliyken medya sırayla tam ekran gösterilir. Öğrenci bir tuşa basınca veya \
                 tıklayınca kilit kartı (mobil kod alanı) açılır; 30 saniye işlem yapılmazsa gösteri sürer.",
            )
            .weak(),
        );
        ui.add_space(4.0);
    }

    fn add_part(&mut self, ui: &mut egui::Ui, sh: &SharedRef) {
        let all_groups = lock(sh).all_groups();
        section(ui, "Resim / video ekle", |ui| {
            ui.horizontal(|ui| {
                let sel: Vec<String> = self.groups.iter().cloned().collect();
                ui.label(format!("Gösterilecek sınıflar: {}", groups_text(&sel)));
                if ui.button("Sınıf seçimi").clicked() {
                    self.show_groups = !self.show_groups;
                }
            });
            if self.show_groups {
                group_checkboxes(ui, &all_groups, &mut self.groups);
                ui.weak("Hiçbiri seçilmezse tüm sınıflarda gösterilir.");
            }
            ui.horizontal(|ui| {
                ui.label("Resim süresi:");
                seconds_combo(ui, "new_secs", &mut self.seconds);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let busy = self.job.is_some();
                    let btn = ui.add_enabled(
                        !busy,
                        egui::Button::new(RichText::new("➕ Resim / Video Ekle…").color(Color32::from_rgb(20, 120, 50))),
                    );
                    if btn.clicked() {
                        self.pick_and_add(sh);
                    }
                });
            });
            if let Some(job) = &self.job {
                let j = job.lock().unwrap_or_else(|e| e.into_inner());
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("Kopyalanıyor ({}/{}): {}", j.done + 1, j.total, j.current));
                });
            }
            ui.weak(
                "Resim: PNG, JPG, GIF (hareketli), BMP, WEBP. Video: MP4, WEBM, MKV, AVI, MOV, WMV, MPG. \
                 Videolar sessiz ve sonuna kadar oynatılır; öğrenci bilgisayarında ffmpeg gerekir \
                 (Windows kurulumunda gelir, Debian/Pardus paketiyle birlikte kurulur).",
            );
        });
    }

    fn pick_and_add(&mut self, sh: &SharedRef) {
        let Some(paths) = rfd::FileDialog::new()
            .set_title("Kilit ekranında gösterilecek resim veya videoları seçin")
            .add_filter(
                "Resim ve video",
                &["png", "jpg", "jpeg", "gif", "bmp", "webp", "mp4", "m4v", "webm", "mkv", "avi", "mov", "mpg", "mpeg", "wmv", "ogv", "flv"],
            )
            .pick_files()
        else {
            return;
        };
        if paths.is_empty() {
            return;
        }
        let large: Vec<String> = paths
            .iter()
            .filter(|p| fs::metadata(p).map(|m| m.len() > LARGE_FILE).unwrap_or(false))
            .map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
            .collect();
        let job = Arc::new(Mutex::new(CopyJob { total: paths.len(), ..Default::default() }));
        self.job = Some(job.clone());
        self.msg = (!large.is_empty()).then(|| {
            (true, format!("Büyük dosya: {}. Öğrenci bilgisayarlarına inmesi biraz sürebilir.", large.join(", ")))
        });
        let groups: Vec<String> = self.groups.iter().cloned().collect();
        let seconds = self.seconds;
        let sh = sh.clone();
        std::thread::spawn(move || {
            for p in paths {
                job.lock().unwrap_or_else(|e| e.into_inner()).current =
                    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let res = add_file(&sh, &p, &groups, seconds);
                let mut j = job.lock().unwrap_or_else(|e| e.into_inner());
                if let Err(e) = res {
                    j.errors.push(e);
                }
                j.done += 1;
            }
            job.lock().unwrap_or_else(|e| e.into_inner()).finished = true;
            lock(&sh).repaint();
        });
    }

    fn list_part(&mut self, ui: &mut egui::Ui, sh: &SharedRef) {
        let list = lock(sh).data.media.clone();
        ui.label(RichText::new(format!("Gösterim sırası ({} öğe)", list.len())).strong());
        if list.is_empty() {
            ui.add_space(12.0);
            ui.vertical_centered(|ui| ui.weak("Henüz resim veya video eklenmedi."));
            return;
        }
        let missing_dir = media_source_dir();
        let mut action: Option<(u64, &'static str)> = None;
        let mut new_secs: Option<(u64, u32)> = None;
        let mut toggled: Option<(u64, bool)> = None;
        egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
            egui::Grid::new("medialist").striped(true).num_columns(7).spacing([10.0, 6.0]).show(ui, |ui| {
                for h in ["#", "Dosya", "Tür", "Süre", "Sınıflar", "Göster", ""] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for (i, m) in list.iter().enumerate() {
                    ui.label(format!("{}", i + 1));
                    let exists = missing_dir.join(&m.file).is_file();
                    let name = if exists {
                        RichText::new(&m.title)
                    } else {
                        RichText::new(format!("⚠ {}", m.title)).color(Color32::from_rgb(190, 40, 40))
                    };
                    ui.label(name).on_hover_text(if exists {
                        human_size(m.size)
                    } else {
                        "Dosya medya klasöründe bulunamadı; silip yeniden ekleyin.".into()
                    });
                    ui.label(m.kind.label());
                    match m.kind {
                        MediaKind::Image => {
                            let mut s = m.seconds;
                            if seconds_combo(ui, &format!("secs{}", m.id), &mut s) {
                                new_secs = Some((m.id, s));
                            }
                        }
                        MediaKind::Video => {
                            ui.weak("sonuna kadar");
                        }
                    }
                    ui.label(groups_text(&m.groups));
                    let mut en = m.enabled;
                    if ui.checkbox(&mut en, "").changed() {
                        toggled = Some((m.id, en));
                    }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(i > 0, egui::Button::new("▲").small()).on_hover_text("Yukarı").clicked() {
                            action = Some((m.id, "up"));
                        }
                        if ui.add_enabled(i + 1 < list.len(), egui::Button::new("▼").small()).on_hover_text("Aşağı").clicked() {
                            action = Some((m.id, "down"));
                        }
                        if ui.small_button("🗑 Sil").clicked() {
                            action = Some((m.id, "delete"));
                        }
                    });
                    ui.end_row();
                }
            });
        });
        if let Some((id, s)) = new_secs {
            update(sh, id, |m| m.seconds = s);
        }
        if let Some((id, en)) = toggled {
            update(sh, id, |m| m.enabled = en);
        }
        match action {
            Some((id, "up")) => move_item(sh, id, -1),
            Some((id, "down")) => move_item(sh, id, 1),
            Some((id, "delete")) => remove(sh, id),
            _ => {}
        }
    }
}

/// Resim süresi seçimi; değiştiyse `true`.
fn seconds_combo(ui: &mut egui::Ui, id: &str, secs: &mut u32) -> bool {
    let mut changed = false;
    egui::ComboBox::from_id_salt(id).selected_text(format!("{secs} sn")).width(70.0).show_ui(ui, |ui| {
        for s in SECONDS_CHOICES {
            changed |= ui.selectable_value(secs, s, format!("{s} sn")).changed();
        }
    });
    changed
}
