//! Öğrencinin başka bir öğrenciye veya öğretmene dosya gönderdiği pencere.
//! Çalıştırma: lab-istemci gonder

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, Align, Color32, Layout, RichText};
use lab_common::net::{connect, read_frame, write_frame};
use lab_common::transfer::send_file;
use lab_common::util::{human_size, incoming_dir, open_path};
use lab_common::{CLIENT_FILE_PORT, LOCAL_CTRL_PORT};

use crate::ipc::{CtrlReq, CtrlResp};

#[derive(Default)]
struct Progress {
    running: bool,
    current: String,
    sent: u64,
    total: u64,
    results: Vec<(String, Result<(), String>)>,
}

struct TransferApp {
    info: Result<CtrlResp, String>,
    selected: Option<String>,
    files: Vec<PathBuf>,
    progress: Arc<Mutex<Progress>>,
}

fn fetch() -> Result<CtrlResp, String> {
    let mut s = connect(&format!("127.0.0.1:{LOCAL_CTRL_PORT}"), LOCAL_CTRL_PORT, Duration::from_secs(2))
        .map_err(|_| "Lab Kilit istemcisi çalışmıyor. Önce lab-istemci programını başlatın.".to_string())?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    write_frame(&mut s, &CtrlReq::Peers).map_err(|e| e.to_string())?;
    read_frame(&mut s).map_err(|e| e.to_string())
}

pub fn run(files: Vec<PathBuf>) {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("Lab Kilit - Dosya Gönder").with_icon(crate::app_icon()).with_inner_size([560.0, 600.0]),
        centered: true,
        ..Default::default()
    };
    let _ = eframe::run_native(
        "Lab Kilit - Dosya Gönder",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::light());
            let files = files.into_iter().filter(|p| p.is_file()).collect();
            Ok(Box::new(TransferApp { info: fetch(), selected: None, files, progress: Default::default() }))
        }),
    );
}

impl eframe::App for TransferApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        for f in ctx.input(|i| i.raw.dropped_files.clone()) {
            if let Some(p) = f.path {
                if p.is_file() && !self.files.contains(&p) {
                    self.files.push(p);
                }
            }
        }
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("📤 Dosya Gönder");
            ui.separator();
            let info = match &self.info {
                Ok(i) => i.clone(),
                Err(e) => {
                    ui.colored_label(Color32::RED, e);
                    if ui.button("🔄 Yeniden dene").clicked() {
                        self.info = fetch();
                    }
                    return;
                }
            };
            if info.secret.is_empty() {
                ui.colored_label(Color32::from_rgb(200, 120, 0), "Bu bilgisayar henüz yönetim paneline hiç bağlanmadı; dosya gönderilemez.");
            }
            ui.label(format!("Gönderen: {}", info.hostname));

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Kime?").strong());
                if ui.small_button("🔄 Yenile").clicked() {
                    self.info = fetch();
                }
            });
            let peers: Vec<_> = info.peers.iter().filter(|p| p.is_teacher || info.allow_peer_transfer).cloned().collect();
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical().id_salt("peers").max_height(200.0).show(ui, |ui| {
                    if peers.is_empty() {
                        ui.weak(if info.connected { "Çevrimiçi bilgisayar yok." } else { "Sunucu bağlantısı yok." });
                    }
                    for p in &peers {
                        let label = if p.is_teacher {
                            "🏫 Öğretmen Bilgisayarı".to_string()
                        } else if p.group.is_empty() {
                            format!("🖥 {}", p.name)
                        } else {
                            format!("🖥 {}  ({})", p.name, p.group)
                        };
                        ui.radio_value(&mut self.selected, Some(p.id.clone()), label);
                    }
                });
            });
            if !info.allow_peer_transfer {
                ui.weak("Öğretmen, öğrenciler arası dosya gönderimini kapatmış; yalnızca öğretmene gönderebilirsiniz.");
            }

            ui.add_space(6.0);
            ui.label(RichText::new("Dosyalar").strong());
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if self.files.is_empty() {
                    ui.weak("Dosya seçin veya bu pencereye sürükleyip bırakın.");
                }
                let mut remove = None;
                for (i, f) in self.files.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.small_button("✖").clicked() {
                            remove = Some(i);
                        }
                        let size = std::fs::metadata(f).map(|m| human_size(m.len())).unwrap_or_default();
                        ui.label(format!("📄 {} ({size})", f.file_name().unwrap_or_default().to_string_lossy()));
                    });
                }
                if let Some(i) = remove {
                    self.files.remove(i);
                }
                if ui.button("📂 Dosya Seç").clicked() {
                    if let Some(paths) = rfd::FileDialog::new().pick_files() {
                        for p in paths {
                            if !self.files.contains(&p) {
                                self.files.push(p);
                            }
                        }
                    }
                }
            });

            let running = self.progress.lock().unwrap().running;
            let target = self.selected.as_ref().and_then(|id| peers.iter().find(|p| &p.id == id)).cloned();
            ui.add_space(8.0);
            let can = target.is_some() && !self.files.is_empty() && !running && !info.secret.is_empty();
            if ui.add_enabled(can, egui::Button::new(RichText::new("📤 Gönder").size(16.0)).min_size(egui::vec2(140.0, 34.0))).clicked() {
                let target = target.unwrap();
                let files = std::mem::take(&mut self.files);
                let progress = self.progress.clone();
                let ctx2 = ctx.clone();
                let (secret, me) = (info.secret.clone(), info.hostname.clone());
                {
                    let mut p = progress.lock().unwrap();
                    p.running = true;
                    p.results.clear();
                }
                std::thread::spawn(move || {
                    for f in files {
                        let name = f.file_name().unwrap_or_default().to_string_lossy().to_string();
                        progress.lock().unwrap().current = name.clone();
                        let res = send_file(&target.addr, CLIENT_FILE_PORT, &secret, &me, &f, |sent, total| {
                            let mut p = progress.lock().unwrap();
                            p.sent = sent;
                            p.total = total;
                            ctx2.request_repaint();
                        });
                        progress.lock().unwrap().results.push((format!("{name}  ({})", target.name), res));
                        ctx2.request_repaint();
                    }
                    progress.lock().unwrap().running = false;
                    ctx2.request_repaint();
                });
            }

            let p = self.progress.lock().unwrap();
            if p.running {
                let frac = if p.total == 0 { 1.0 } else { p.sent as f32 / p.total as f32 };
                ui.label(format!("Gönderiliyor: {}", p.current));
                ui.add(egui::ProgressBar::new(frac).show_percentage());
            }
            for (name, r) in &p.results {
                match r {
                    Ok(()) => ui.colored_label(Color32::from_rgb(30, 140, 60), format!("✔ {name}")),
                    Err(e) => ui.colored_label(Color32::RED, format!("✖ {name}: {e}")),
                };
            }
            drop(p);

            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                if ui.button("📥 Gelen dosyalar klasörünü aç").clicked() {
                    open_path(&incoming_dir());
                }
            });
        });
    }
}
