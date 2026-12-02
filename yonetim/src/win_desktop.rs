use eframe::egui::{self, TextureOptions};

use lab_common::protocol::ToClient;

use crate::state::{lock, SharedRef};
use crate::widgets::dialog;

#[derive(Default)]
pub struct DesktopWin {
    pub open: bool,
    pub client_id: Option<String>,
    pub fps: u8,
    texture: Option<(String, egui::TextureHandle)>,
}

impl DesktopWin {
    pub fn open_for(&mut self, sh: &SharedRef, id: String) {
        self.client_id = Some(id.clone());
        self.open = true;
        self.fps = 2;
        lock(sh).send_to(std::iter::once(&id), ToClient::StartDesktop { fps: self.fps });
    }

    pub fn show(&mut self, ctx: &egui::Context, sh: &SharedRef) {
        if !self.open {
            return;
        }

        let mut open = self.open;
        dialog(ctx, "Uzak Masaüstü", &mut open, [960.0, 620.0]).show(ctx, |ui| {
            let id = match &self.client_id {
                Some(id) => id.clone(),
                None => {
                    ui.label("Bir istemci seçilmedi.");
                    return;
                }
            };
            let name = lock(sh)
                .clients
                .get(&id)
                .map(|c| c.hostname.clone())
                .unwrap_or_else(|| id.clone());

            ui.horizontal(|ui| {
                ui.label(format!("Ekran: {name}"));
                let mut fps_changed = false;
                fps_changed |= ui
                    .add(egui::DragValue::new(&mut self.fps).range(1..=10).suffix(" FPS"))
                    .changed();
                if fps_changed {
                    lock(sh).send_to(std::iter::once(&id), ToClient::StartDesktop { fps: self.fps });
                }
                if ui.button("Yenile").clicked() {
                    lock(sh).send_to(std::iter::once(&id), ToClient::StartDesktop { fps: self.fps });
                }
            });

            let frame = lock(sh).desktop_frames.get(&id).cloned();
            match frame {
                Some(frame) => {
                    if let Some(error) = frame.error {
                        ui.colored_label(egui::Color32::RED, error);
                        return;
                    }
                    let key = format!("{}:{}:{}", id, frame.width, frame.height);
                    if let Some((texture_key, _)) = &self.texture {
                        if *texture_key != key {
                            self.texture = None;
                        }
                    }
                    match image::load_from_memory(&frame.png) {
                        Ok(image) => {
                            let rgba = image.to_rgba8();
                            let size = [rgba.width() as usize, rgba.height() as usize];
                            let pixels = rgba.into_raw();
                            if let Some((_, texture)) = &mut self.texture {
                                texture.set(
                                    egui::ColorImage::from_rgba_unmultiplied(size, &pixels),
                                    TextureOptions::LINEAR,
                                );
                            } else {
                                let texture = ctx.load_texture(
                                    format!("desktop-{id}"),
                                    egui::ColorImage::from_rgba_unmultiplied(size, &pixels),
                                    TextureOptions::LINEAR,
                                );
                                self.texture = Some((key, texture));
                            }
                        }
                        Err(e) => {
                            ui.colored_label(
                                egui::Color32::RED,
                                format!("Ekran kareleri çözümlenemedi: {e}"),
                            );
                        }
                    }
                    if let Some((_, texture)) = &self.texture {
                        ui.add(
                            egui::Image::from_texture(texture)
                                .fit_to_exact_size(ui.available_size()),
                        );
                    }
                }
                None => {
                    ui.centered_and_justified(|ui| {
                        ui.label("İstemciden ilk ekran karesi bekleniyor...");
                    });
                }
            }
        });

        if !open {
            if let Some(id) = &self.client_id {
                lock(sh).send_to(std::iter::once(id), ToClient::StopDesktop);
            }
            self.open = false;
        }
    }
}
