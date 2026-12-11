//! Duyurular: biçimli (HTML) duyuru ekleme ve düzenleme, sıralama, gösterim süresi.
//!
//! İçerik görsel editörde (tarayıcıda açılan [`crate::html_editor`]) ya da HTML kaynağı olarak
//! düzenlenir. Önizleme, öğrenci bilgisayarının kilit ekranıyla aynı çiziciyi
//! ([`lab_common::html_view`]) kullanır: kaydetmeden önce duyurunun tahtada nasıl görüneceği görülür.

use std::collections::BTreeSet;

use chrono::{Duration, Local, NaiveDate, NaiveTime};
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, FontId, Layout, Rect, RichText, Stroke};
use egui_extras::DatePickerButton;
use lab_common::html::{self, Block, MAX_HTML_BYTES};
use lab_common::html_view::{HtmlView, Theme};
use lab_common::models::{Announcement, ANNOUNCEMENT_SECONDS};

use crate::html_editor::{open_browser, EditorSession};
use crate::state::{lock, SharedRef};
use crate::widgets::{dialog, group_checkboxes, groups_text, section, status_line, tab_bar, time_edit};

pub struct AnnWin {
    pub open: bool,
    tab: usize,
    /// Düzenlenen duyuru (yoksa yeni duyuru)
    editing: Option<u64>,
    title: String,
    html: String,
    seconds: u32,
    start_date: NaiveDate,
    start_time: u32,
    end_date: NaiveDate,
    groups: BTreeSet<String>,
    show_groups: bool,
    show_source: bool,
    big_preview: bool,
    msg: Option<(bool, String)>,
    editor: Option<EditorSession>,
    /// Editöre en son verilen (başlık, içerik özeti): değişince editör güncellenir
    editor_sync: (String, usize, u64),
    view: HtmlView,
    /// Önizleme için çözülmüş içerik (HTML değişince yenilenir)
    parsed: (String, Vec<Block>),
}

impl Default for AnnWin {
    fn default() -> Self {
        let today = Local::now().date_naive();
        Self {
            open: false,
            tab: 0,
            editing: None,
            title: String::new(),
            html: String::new(),
            seconds: ANNOUNCEMENT_SECONDS,
            start_date: today,
            start_time: 0,
            end_date: today + Duration::days(7),
            groups: BTreeSet::new(),
            show_groups: false,
            show_source: false,
            big_preview: false,
            msg: None,
            editor: None,
            editor_sync: (String::new(), 0, 0),
            view: HtmlView::default(),
            parsed: (String::new(), Vec::new()),
        }
    }
}

fn quick_hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// Kilit ekranının küçültülmüş görünümü: üst şerit, beyaz duyuru kartı ve "Kilidi Aç" düğmesi.
fn paint_preview(ui: &mut egui::Ui, rect: Rect, title: &str, blocks: &[Block], bg: Color32, view: &mut HtmlView) {
    let p = ui.painter().clone();
    p.rect_filled(rect, 6.0, bg);
    let top_h = rect.height() * 0.085;
    let bot_h = rect.height() * 0.09;
    let fs = (top_h * 0.32).max(7.0);
    p.text(pos2(rect.left() + 10.0, rect.top() + top_h / 2.0), Align2::LEFT_CENTER, "Okulunuzun adı", FontId::proportional(fs), Color32::WHITE);
    p.text(
        pos2(rect.right() - 10.0, rect.top() + top_h / 2.0),
        Align2::RIGHT_CENTER,
        Local::now().format("%H:%M:%S").to_string(),
        FontId::proportional(fs * 1.2),
        Color32::WHITE,
    );
    let content = Rect::from_min_max(pos2(rect.left(), rect.top() + top_h), pos2(rect.right(), rect.bottom() - bot_h));
    let margin = (rect.width() * 0.018).max(4.0);
    let card = content.shrink2(vec2(margin, margin * 0.6));
    let radius = (card.height() * 0.025).clamp(3.0, 22.0);
    p.rect_filled(card, radius, Color32::WHITE);
    let pad = (card.width() * 0.025).max(6.0);
    let inner = card.shrink(pad);
    let head = (inner.height() * 0.05).clamp(7.0, 30.0);
    p.text(
        pos2(inner.left(), inner.top() + head / 2.0),
        Align2::LEFT_CENTER,
        format!("📰  {}", if title.trim().is_empty() { "Duyuru başlığı" } else { title.trim() }),
        FontId::proportional(head),
        bg,
    );
    let line_y = inner.top() + head * 1.5;
    p.hline(inner.x_range(), line_y, Stroke::new(1.0_f32, Color32::from_gray(225)));
    let body = Rect::from_min_max(pos2(inner.left(), line_y + head * 0.6), inner.max);
    let th = Theme::for_width(body.width(), 6.0);
    // Alt Ui: ana düzenin imlecini ilerletmez (önizlemenin altındaki satırlar onun üstüne binmesin).
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body).layout(Layout::top_down(Align::Min)));
    child.set_clip_rect(body.intersect(ui.clip_rect()));
    egui::ScrollArea::vertical().id_salt(("onizleme", rect.width() as i32)).auto_shrink([false, false]).show(&mut child, |ui| {
        ui.set_width(body.width());
        if blocks.is_empty() {
            ui.label(RichText::new("Duyuru içeriği boş.").italics().color(Color32::GRAY).size(th.base));
        }
        view.show(ui, blocks, &th);
    });
    let bottom = Rect::from_min_max(pos2(rect.left(), content.bottom()), rect.max);
    let btn = Rect::from_center_size(bottom.center(), vec2((rect.width() * 0.14).max(50.0), bot_h * 0.62));
    p.rect_filled(btn, btn.height() / 2.0, Color32::WHITE);
    p.text(btn.center(), Align2::CENTER_CENTER, "🔒 Kilidi Aç", FontId::proportional((btn.height() * 0.4).max(6.0)), bg);
}

impl AnnWin {
    pub fn open_win(&mut self) {
        self.open = true;
        self.msg = None;
    }

    pub fn show(&mut self, ctx: &egui::Context, sh: &SharedRef) {
        if !self.open {
            self.editor = None; // pencere kapanınca editör sunucusu da kapanır
            return;
        }
        // Görsel editörde kaydedilen içerik
        if let Some(h) = self.editor.as_ref().and_then(|e| e.take_saved()) {
            self.html = h;
            self.msg = Some((true, "Görsel editördeki içerik alındı. Yayınlamak için “Kaydet”e basın.".into()));
        }
        let mut open = self.open;
        let tabs = [if self.editing.is_some() { "✏ Duyuruyu Düzenle" } else { "➕ Duyuru Ekle" }, "📋 Duyurular ve Sıra"];
        dialog(ctx, "Duyurular", &mut open, [980.0, 720.0]).show(ctx, |ui| {
            tab_bar(ui, &mut self.tab, &tabs);
            if self.tab == 0 {
                self.form(ui, sh);
            } else {
                self.list_tab(ui, sh);
            }
        });
        self.open = open && self.open;
        if self.big_preview {
            let bg = {
                let [r, g, b] = lock(sh).data.settings.lock_bg;
                Color32::from_rgb(r, g, b)
            };
            let mut big = true;
            egui::Window::new("Kilit ekranında önizleme")
                .open(&mut big)
                .default_size([1100.0, 690.0])
                .resizable(true)
                .collapsible(false)
                .show(ctx, |ui| {
                    let avail = ui.available_size();
                    // Ekran oranı 16:10
                    let w = avail.x.min(avail.y * 1.6).max(200.0);
                    let (rect, _) = ui.allocate_exact_size(vec2(w, w / 1.6), egui::Sense::hover());
                    self.refresh_parsed();
                    let blocks = self.parsed.1.clone();
                    paint_preview(ui, rect, &self.title, &blocks, bg, &mut self.view);
                });
            self.big_preview = big;
        }
    }

    /// Geliştirme önizlemesi (ekran görüntüleri): örnek duyurular (bkz. [`crate::preview`]).
    pub fn preview(&mut self, sh: &SharedRef, list: bool) {
        let today = Local::now().date_naive();
        let sample = |id: u64, title: &str, html: &str, seconds: u32, groups: &[&str]| Announcement {
            id,
            title: title.into(),
            summary: String::new(),
            body: html::to_text(html),
            start: today.and_hms_opt(8, 0, 0).unwrap_or_default(),
            end: today + Duration::days(10),
            groups: groups.iter().map(|g| g.to_string()).collect(),
            html: html.into(),
            seconds,
        };
        let fuar = r##"<h1 style="text-align:center"><span style="color:#c0392b">Bilim Fuarı</span> Başvuruları Başladı</h1>
<p style="text-align:center">Projelerinizi <b>20 Aralık</b> Cuma gününe kadar <span style="background-color:#fff3a0">fen bilimleri zümresine</span> teslim edin.</p>
<ul><li>Takımlar en fazla <b>3 kişi</b> olabilir.</li><li>Poster boyutu <i>70 × 100 cm</i>.</li><li>Sunum süresi <u>5 dakika</u>.</li></ul>
<table style="border-collapse:collapse" border="1"><tr><th style="background-color:#dbe8f7">Tarih</th><th style="background-color:#dbe8f7">Etkinlik</th></tr><tr><td>20 Aralık</td><td>Son başvuru</td></tr><tr><td>27 Aralık</td><td>Fuar günü (konferans salonu)</td></tr></table>
<p style="text-align:right"><i>Okul Müdürlüğü</i></p>"##;
        let mut s = lock(sh);
        if s.data.announcements.is_empty() {
            s.data.announcements = vec![
                sample(1, "Bilim Fuarı", fuar, 20, &[]),
                sample(2, "Kütüphane Haftası", "<h2>Kütüphane Haftası</h2><p>Okuduğunuz kitabı <b>öneri kutusuna</b> yazın.</p>", 15, &["9-A", "10-B"]),
                sample(3, "Servis Saatleri", r#"<p>Kış döneminde servisler <span style="color:#1e6eb4"><b>16:10</b></span>'da kalkar.</p>"#, 10, &[]),
            ];
        }
        let first = s.data.announcements[0].clone();
        drop(s);
        self.open = true;
        if list {
            self.tab = 1;
        } else {
            self.load(&first);
        }
    }

    fn refresh_parsed(&mut self) {
        if self.parsed.0 != self.html {
            self.parsed = (self.html.clone(), html::parse(&self.html));
        }
    }

    fn clear_form(&mut self) {
        let today = Local::now().date_naive();
        self.editing = None;
        self.title.clear();
        self.html.clear();
        self.seconds = ANNOUNCEMENT_SECONDS;
        self.start_date = today;
        self.start_time = 0;
        self.end_date = today + Duration::days(7);
        self.groups.clear();
        self.show_source = false;
        self.editor = None;
    }

    fn load(&mut self, a: &Announcement) {
        self.clear_form();
        self.editing = Some(a.id);
        self.title = a.title.clone();
        self.html = a.content_html();
        self.seconds = a.display_seconds();
        self.start_date = a.start.date();
        self.start_time = a.start.time().format("%H").to_string().parse::<u32>().unwrap_or(0) * 60
            + a.start.time().format("%M").to_string().parse::<u32>().unwrap_or(0);
        self.end_date = a.end;
        self.groups = a.groups.iter().cloned().collect();
        self.show_groups = !a.groups.is_empty();
        self.tab = 0;
        self.msg = None;
    }

    fn open_editor(&mut self, ctx: &egui::Context) {
        if self.editor.is_none() {
            match EditorSession::start(&self.title, &self.html, ctx.clone()) {
                Ok(e) => self.editor = Some(e),
                Err(e) => {
                    self.msg = Some((false, format!("Editör başlatılamadı: {e}")));
                    return;
                }
            }
        }
        if let Some(e) = &self.editor {
            e.set_content(&self.title, &self.html);
            self.editor_sync = (self.title.clone(), self.html.len(), quick_hash(&self.html));
            open_browser(&e.url);
            self.msg = Some((true, "Görsel editör tarayıcıda açıldı. Orada “Kaydet”e basınca içerik buraya gelir.".into()));
        }
    }

    fn form(&mut self, ui: &mut egui::Ui, sh: &SharedRef) {
        let bg = {
            let [r, g, b] = lock(sh).data.settings.lock_bg;
            Color32::from_rgb(r, g, b)
        };
        ui.columns(2, |cols| {
            // Sol: duyuru bilgileri
            let ui = &mut cols[0];
            section(ui, "Duyuru başlığı (listede ve kartın üstünde görünür):", |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.title).hint_text("ör: Bilim Fuarı").desired_width(f32::INFINITY));
            });
            section(ui, "Yayın tarihleri:", |ui| {
                egui::Grid::new("ann_dates").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                    ui.label("Başlangıç:");
                    ui.horizontal(|ui| {
                        ui.add(DatePickerButton::new(&mut self.start_date).id_salt("ann_start"));
                        time_edit(ui, &mut self.start_time);
                    });
                    ui.end_row();
                    ui.label("Bitiş:");
                    ui.add(DatePickerButton::new(&mut self.end_date).id_salt("ann_end"));
                    ui.end_row();
                });
            });
            section(ui, "Gösterim süresi:", |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut self.seconds).range(3..=600).suffix(" sn"));
                    ui.weak("Sığmayan uzun içerikte süre, kaydırma bitene kadar uzar.");
                });
            });
            let all_groups = lock(sh).all_groups();
            section(ui, "Sınıflar:", |ui| {
                ui.horizontal(|ui| {
                    let sel: Vec<String> = self.groups.iter().cloned().collect();
                    ui.label(groups_text(&sel));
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

            // Sağ: içerik ve önizleme
            let ui = &mut cols[1];
            ui.label(RichText::new("Duyuru içeriği").color(Color32::from_gray(40)));
            ui.horizontal_wrapped(|ui| {
                let edit = egui::Button::new(RichText::new("✏ Görsel Editörde Düzenle").strong().color(Color32::WHITE)).fill(Color32::from_rgb(30, 110, 190));
                if ui.add(edit).on_hover_text("Tarayıcıda biçimli duyuru editörünü açar (başlık, renk, tablo, görsel…).").clicked() {
                    self.open_editor(ui.ctx());
                }
                ui.toggle_value(&mut self.show_source, "</> HTML kaynağı");
                if ui.button("🔍 Büyük önizleme").clicked() {
                    self.big_preview = true;
                }
            });
            if let Some(e) = &self.editor {
                ui.horizontal(|ui| {
                    ui.weak("Editör açık:");
                    if ui.link(&e.url).on_hover_text("Tarayıcıda yeniden aç").clicked() {
                        open_browser(&e.url);
                    }
                });
            }
            if self.show_source {
                egui::ScrollArea::vertical().id_salt("ann_src").max_height(170.0).show(ui, |ui| {
                    ui.add(egui::TextEdit::multiline(&mut self.html).code_editor().desired_rows(8).desired_width(f32::INFINITY));
                });
            }
            // Başlık ya da içerik panelde değiştiyse tarayıcıdaki editör yeniden yüklenince görsün.
            if let Some(e) = &self.editor {
                let now = (self.title.clone(), self.html.len(), 0);
                if now.0 != self.editor_sync.0 || now.1 != self.editor_sync.1 {
                    e.set_content(&self.title, &self.html);
                    self.editor_sync = (self.title.clone(), self.html.len(), quick_hash(&self.html));
                }
            }
            ui.add_space(4.0);
            ui.label(RichText::new("Öğrenci bilgisayarındaki görünüm:").color(Color32::from_gray(40)));
            let w = ui.available_width();
            let (rect, _) = ui.allocate_exact_size(vec2(w, w / 1.6), egui::Sense::hover());
            self.refresh_parsed();
            let blocks = self.parsed.1.clone();
            paint_preview(ui, rect, &self.title, &blocks, bg, &mut self.view);
            let size = self.html.len();
            ui.weak(format!(
                "İçerik boyutu: {} / {} MB (görseller dahil)",
                if size < 1024 * 1024 { format!("{} KB", size / 1024) } else { format!("{:.1} MB", size as f64 / 1048576.0) },
                MAX_HTML_BYTES / (1024 * 1024)
            ));
        });
        ui.separator();
        status_line(ui, &self.msg);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let label = if self.editing.is_some() { "💾 Değişiklikleri Kaydet" } else { "➕ Duyuruyu Yayınla" };
            if ui.button(RichText::new(label).strong().color(Color32::from_rgb(20, 120, 50))).clicked() {
                self.msg = Some(self.save(sh));
            }
            if ui.button("Temizle / Vazgeç").clicked() {
                self.clear_form();
                self.msg = None;
            }
        });
    }

    fn save(&mut self, sh: &SharedRef) -> (bool, String) {
        if self.title.trim().is_empty() {
            return (false, "Duyuru başlığını yazın.".into());
        }
        if self.end_date < self.start_date {
            return (false, "Bitiş tarihi başlangıçtan önce olamaz.".into());
        }
        let clean = html::sanitize(&self.html);
        if clean.len() > MAX_HTML_BYTES {
            return (false, format!("İçerik çok büyük (en fazla {} MB). Görselleri küçültün ya da azaltın.", MAX_HTML_BYTES / (1024 * 1024)));
        }
        let text = html::to_text(&clean);
        if text.trim().is_empty() && !clean.contains("<img") {
            return (false, "Duyuru içeriği boş. “Görsel Editörde Düzenle” ile içerik ekleyin.".into());
        }
        let start = self
            .start_date
            .and_time(NaiveTime::from_hms_opt(self.start_time / 60, self.start_time % 60, 0).unwrap_or_default());
        let mut s = lock(sh);
        let title = self.title.trim().to_string();
        let groups: Vec<String> = self.groups.iter().cloned().collect();
        let seconds = self.seconds.clamp(3, 600);
        let editing = self.editing.filter(|id| s.data.announcements.iter().any(|a| a.id == *id));
        let id = match editing {
            Some(id) => id,
            None => s.next_id(),
        };
        let a = Announcement {
            id,
            title: title.clone(),
            summary: String::new(),
            // Eski istemciler ve mobil uygulama düz metni gösterir.
            body: text,
            start,
            end: self.end_date,
            groups,
            html: clean,
            seconds,
        };
        let verb = match s.data.announcements.iter_mut().find(|x| x.id == id) {
            Some(x) => {
                *x = a;
                "güncellendi"
            }
            None => {
                s.data.announcements.push(a);
                "eklendi"
            }
        };
        s.save();
        s.push_bundles();
        s.log(format!("📰 Duyuru {verb}: {title}"));
        drop(s);
        self.clear_form();
        (true, format!("Duyuru {verb} ve bilgisayarlara gönderildi."))
    }

    fn list_tab(&mut self, ui: &mut egui::Ui, sh: &SharedRef) {
        let list = lock(sh).data.announcements.clone();
        if list.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| ui.label("Henüz duyuru yok."));
            return;
        }
        ui.weak("Kilit ekranında duyurular bu sırayla, her biri kendi süresince gösterilir; medya (resim / video) varsa her medyadan sonra tüm duyurular döner.");
        ui.add_space(4.0);
        let now = Local::now().naive_local();
        let mut delete = None;
        let mut edit = None;
        let mut swap = None;
        let mut clean = false;
        egui::ScrollArea::vertical().max_height(560.0).show(ui, |ui| {
            egui::Grid::new("annlist").striped(true).num_columns(8).spacing([12.0, 6.0]).show(ui, |ui| {
                for h in ["Sıra", "Başlık", "Başlangıç", "Bitiş", "Sınıflar", "Süre", "Durum", ""] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for (i, a) in list.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.add_enabled(i > 0, egui::Button::new("⬆").small()).on_hover_text("Yukarı taşı").clicked() {
                            swap = Some((i, i - 1));
                        }
                        if ui.add_enabled(i + 1 < list.len(), egui::Button::new("⬇").small()).on_hover_text("Aşağı taşı").clicked() {
                            swap = Some((i, i + 1));
                        }
                    });
                    let kind = if a.html.is_empty() { "" } else { " (biçimli)" };
                    ui.label(format!("{}{kind}", a.title)).on_hover_text(lab_common::html::to_text(&a.content_html()));
                    ui.label(a.start.format("%d.%m.%Y %H:%M").to_string());
                    ui.label(a.end.format("%d.%m.%Y").to_string());
                    ui.label(groups_text(&a.groups));
                    ui.label(format!("{} sn", a.display_seconds()));
                    if a.is_active(now) {
                        ui.colored_label(Color32::from_rgb(30, 140, 60), "Yayında");
                    } else if a.is_expired(now) {
                        ui.colored_label(Color32::GRAY, "Süresi doldu");
                    } else {
                        ui.colored_label(Color32::from_rgb(200, 130, 0), "Bekliyor");
                    }
                    ui.horizontal(|ui| {
                        if ui.small_button("✏ Düzenle").clicked() {
                            edit = Some(a.clone());
                        }
                        if ui.small_button("🗑 Sil").clicked() {
                            delete = Some(a.id);
                        }
                    });
                    ui.end_row();
                }
            });
        });
        ui.separator();
        if ui.button("Süresi dolanları temizle").clicked() {
            clean = true;
        }
        if let Some(a) = edit {
            self.load(&a);
        }
        if delete.is_some() || clean || swap.is_some() {
            let mut s = lock(sh);
            if let Some((a, b)) = swap {
                if a < s.data.announcements.len() && b < s.data.announcements.len() {
                    s.data.announcements.swap(a, b);
                }
            }
            s.data.announcements.retain(|a| Some(a.id) != delete && !(clean && a.is_expired(now)));
            s.save();
            s.push_bundles();
            if delete == self.editing {
                drop(s);
                if delete.is_some() {
                    self.clear_form();
                }
            }
        }
    }
}
