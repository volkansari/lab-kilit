//! Öğrenci bilgisayarlarını uzaktan güncelleme penceresi.
//!
//! Panel, öğrenci bilgisayarlarını kendi sürümüne getirir: gerekli dosyaları GitHub'dan indirip
//! resmi imzayla doğrular, ardından seçilen bilgisayarlara "güncelle" komutu gönderir. Dosyaları
//! istemciler panelin dosya portundan çeker (öğrenci bilgisayarlarının internete çıkması gerekmez)
//! ve istemcideki Lab Kilit servisi imzayı yeniden doğrulayarak kurar.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, Color32, RichText};
use lab_common::protocol::ToClient;
use lab_common::release::{client_files, is_newer, platform_label};
use lab_common::VERSION;

use crate::state::{lock, SharedRef};
use crate::widgets::dialog;

#[derive(Clone, Default)]
enum Prep {
    #[default]
    Idle,
    Running(String),
    Failed(String),
}

#[derive(Default)]
pub struct ClientUpdateWin {
    pub open: bool,
    selected: BTreeSet<String>,
    prep: Arc<Mutex<Prep>>,
    initialized: bool,
}

struct Row {
    id: String,
    hostname: String,
    online: bool,
    version: String,
    platform: String,
    service: bool,
    v2: bool,
    status: Option<crate::state::UpdateState>,
}

impl Row {
    fn up_to_date(&self) -> bool {
        !self.version.is_empty() && !is_newer(VERSION, &self.version)
    }

    /// Uzaktan güncellenebilir mi; değilse nedeni.
    fn blocker(&self) -> Option<&'static str> {
        if !self.online {
            Some("Çevrimdışı")
        } else if self.up_to_date() {
            Some("Güncel")
        } else if !self.v2 {
            Some("1.6 öncesi sürüm: bir kez elle kurun")
        } else if !self.service {
            Some("Lab Kilit servisi çalışmıyor")
        } else if client_files(VERSION, &self.platform).is_none() {
            Some("Bu platform için güncelleme yok")
        } else {
            None
        }
    }
}

impl ClientUpdateWin {
    fn prep(&self) -> Prep {
        self.prep.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set(prep: &Arc<Mutex<Prep>>, p: Prep) {
        *prep.lock().unwrap_or_else(|e| e.into_inner()) = p;
    }

    fn rows(sh: &SharedRef) -> Vec<Row> {
        let s = lock(sh);
        s.clients
            .values()
            .map(|c| Row {
                id: c.id.clone(),
                hostname: c.hostname.clone(),
                online: c.online,
                version: c.version.clone(),
                platform: c.ext.info.platform.clone(),
                service: c.ext.info.service,
                v2: c.v2(),
                status: c.ext.update.clone(),
            })
            .collect()
    }

    /// Dosyaları hazırlar, sonra seçilen bilgisayarlara güncelleme komutunu gönderir.
    fn start(&self, ctx: &egui::Context, sh: &SharedRef, targets: Vec<(String, String)>) {
        let prep = self.prep.clone();
        let ctx = ctx.clone();
        let sh = sh.clone();
        Self::set(&prep, Prep::Running("Hazırlanıyor…".into()));
        std::thread::spawn(move || {
            let platforms: Vec<String> = targets.iter().map(|(_, p)| p.clone()).collect();
            let progress = |m: String| {
                Self::set(&prep, Prep::Running(m));
                ctx.request_repaint();
            };
            match crate::update::prepare_client_files(VERSION, &platforms, &progress) {
                Ok(()) => {
                    let mut s = lock(&sh);
                    let ids: Vec<String> = targets.into_iter().map(|(id, _)| id).collect();
                    for id in &ids {
                        if let Some(c) = s.clients.get_mut(id) {
                            c.ext.update = Some(crate::state::UpdateState {
                                done: false,
                                ok: true,
                                message: "Komut gönderildi".into(),
                            });
                        }
                    }
                    let n = s.send_to(&ids, ToClient::Update { version: VERSION.into() });
                    s.log(format!("⬆ {n} bilgisayara v{VERSION} güncellemesi gönderildi"));
                    Self::set(&prep, Prep::Idle);
                }
                Err(e) => Self::set(&prep, Prep::Failed(e)),
            }
            ctx.request_repaint();
        });
    }

    pub fn show(&mut self, ctx: &egui::Context, sh: &SharedRef) {
        if !self.open {
            self.initialized = false;
            return;
        }
        let rows = Self::rows(sh);
        if !self.initialized {
            // Açılışta güncellenebilen tüm bilgisayarlar seçili gelir.
            self.selected = rows.iter().filter(|r| r.blocker().is_none()).map(|r| r.id.clone()).collect();
            self.initialized = true;
        }
        let prep = self.prep();
        let mut open = self.open;
        dialog(ctx, "Öğrenci Bilgisayarlarını Güncelle", &mut open, [760.0, 520.0]).show(ctx, |ui| {
            ui.label(format!(
                "Seçilen öğrenci bilgisayarları bu yönetim panelinin sürümüne (v{VERSION}) güncellenir. \
                 Dosyalar GitHub'dan bir kez indirilir, resmi imzayla doğrulanır ve yerel ağdan dağıtılır."
            ));
            ui.weak(
                "Uzaktan güncelleme için öğrenci bilgisayarında 1.6.0 veya sonrası (Lab Kilit servisiyle) kurulu olmalıdır. \
                 Daha eski bilgisayarlara yeni sürümü bir kez elle kurun. Önce paneli güncelleyin: istemciler panelden yeni olamaz.",
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("☑ Güncellenebilenleri seç").clicked() {
                    self.selected = rows.iter().filter(|r| r.blocker().is_none()).map(|r| r.id.clone()).collect();
                }
                if ui.button("☐ Seçimi temizle").clicked() {
                    self.selected.clear();
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("istemci-guncelle").striped(true).num_columns(5).spacing([14.0, 6.0]).show(ui, |ui| {
                    ui.strong("Bilgisayar");
                    ui.strong("Sürüm");
                    ui.strong("Platform");
                    ui.strong("Servis");
                    ui.strong("Durum");
                    ui.end_row();
                    for r in &rows {
                        let blocker = r.blocker();
                        let mut on = self.selected.contains(&r.id);
                        if ui.add_enabled(blocker.is_none(), egui::Checkbox::new(&mut on, &r.hostname)).changed() {
                            if on {
                                self.selected.insert(r.id.clone());
                            } else {
                                self.selected.remove(&r.id);
                            }
                        }
                        ui.label(if r.version.is_empty() { "-".to_string() } else { format!("v{}", r.version) });
                        ui.label(platform_label(&r.platform));
                        ui.label(if !r.online || !r.v2 { "-" } else if r.service { "✔" } else { "✖" });
                        match (&r.status, blocker) {
                            (_, Some("Güncel")) => ui.colored_label(Color32::from_rgb(30, 130, 60), "✔ Güncel"),
                            (Some(st), _) if !st.done => ui.label(format!("⏳ {}", st.message)),
                            (Some(st), _) if !st.ok => ui.colored_label(Color32::from_rgb(190, 40, 40), format!("⚠ {}", st.message)),
                            (Some(st), _) => ui.label(format!("✔ {}", st.message)),
                            (None, Some(b)) => ui.weak(b),
                            (None, None) => ui.weak("Güncellenebilir"),
                        };
                        ui.end_row();
                    }
                });
            });
            ui.separator();
            let targets: Vec<(String, String)> = rows
                .iter()
                .filter(|r| self.selected.contains(&r.id) && r.blocker().is_none())
                .map(|r| (r.id.clone(), r.platform.clone()))
                .collect();
            match &prep {
                Prep::Running(m) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(m);
                    });
                }
                Prep::Failed(e) => {
                    ui.colored_label(Color32::from_rgb(190, 40, 40), format!("⚠ {e}"));
                }
                Prep::Idle => {}
            }
            let busy = matches!(prep, Prep::Running(_));
            if ui
                .add_enabled(!busy && !targets.is_empty(), egui::Button::new(RichText::new(format!("⬆ {} bilgisayarı güncelle", targets.len())).strong()))
                .clicked()
            {
                self.start(ctx, sh, targets);
            }
        });
        if matches!(prep, Prep::Running(_)) || rows.iter().any(|r| r.status.as_ref().is_some_and(|s| !s.done)) {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        self.open = open && self.open;
    }
}
