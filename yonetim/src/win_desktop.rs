//! Uzak masaüstü: öğrenci bilgisayarının ekranını izleme ve fare/klavye ile kontrol.
//! 1.6+ istemciler JPEG akışı gönderir ve kontrol edilebilir; daha eski istemciler yalnızca izlenir.

use std::collections::HashMap;

use eframe::egui::{self, pos2, vec2, Color32, Event, Key, PointerButton, Rect, RichText, Sense, TextureHandle, TextureOptions};
use lab_common::protocol::{MouseButton, RemoteInput, ToClient};

use crate::state::{lock, ScreenImage, SharedRef};
use crate::widgets::dialog;

/// İstemci ekran görüntülerinin dokuları (önizleme kartları ve uzak masaüstü birlikte kullanır).
#[derive(Default)]
pub struct ScreenTextures {
    map: HashMap<String, (u64, TextureHandle)>,
}

impl ScreenTextures {
    pub fn get(&mut self, ctx: &egui::Context, id: &str, shot: &ScreenImage) -> Option<TextureHandle> {
        let img = shot.image.as_ref()?;
        match self.map.get_mut(id) {
            Some((seq, tex)) => {
                if *seq != shot.seq {
                    tex.set(img.clone(), TextureOptions::LINEAR);
                    *seq = shot.seq;
                }
                Some(tex.clone())
            }
            None => {
                let tex = ctx.load_texture(format!("ekran-{id}"), img.clone(), TextureOptions::LINEAR);
                self.map.insert(id.to_string(), (shot.seq, tex.clone()));
                Some(tex)
            }
        }
    }

    /// Artık listede olmayan istemcilerin dokularını bırakır.
    pub fn retain(&mut self, ids: &std::collections::BTreeSet<String>) {
        self.map.retain(|id, _| ids.contains(id));
    }
}

pub struct DesktopWin {
    pub open: bool,
    pub client_id: Option<String>,
    pub fps: u8,
    /// Fare ve klavye öğrenci bilgisayarına gönderilsin
    control: bool,
    /// 1.6 öncesi istemci: eski PNG akışı, kontrol yok
    legacy: bool,
    pressed: Vec<MouseButton>,
    scroll: egui::Vec2,
    last_move: Option<(f32, f32)>,
}

impl Default for DesktopWin {
    fn default() -> Self {
        Self { open: false, client_id: None, fps: 8, control: true, legacy: false, pressed: Vec::new(), scroll: egui::Vec2::ZERO, last_move: None }
    }
}

/// egui tuşu -> uzaktan kontrol tuş adı (`lab_common::protocol::KEY_NAMES`). İkinci değer:
/// tuş yazı da üretir (değiştirici yoksa yazı olayıyla gönderilir).
fn key_name(key: Key) -> Option<(String, bool)> {
    let named = |s: &str| Some((s.to_string(), false));
    match key {
        Key::Enter => named("Enter"),
        Key::Tab => named("Tab"),
        Key::Backspace => named("Backspace"),
        Key::Escape => named("Escape"),
        Key::Space => Some(("Space".into(), true)),
        Key::Delete => named("Delete"),
        Key::Insert => named("Insert"),
        Key::Home => named("Home"),
        Key::End => named("End"),
        Key::PageUp => named("PageUp"),
        Key::PageDown => named("PageDown"),
        Key::ArrowLeft => named("Left"),
        Key::ArrowRight => named("Right"),
        Key::ArrowUp => named("Up"),
        Key::ArrowDown => named("Down"),
        Key::F1 => named("F1"),
        Key::F2 => named("F2"),
        Key::F3 => named("F3"),
        Key::F4 => named("F4"),
        Key::F5 => named("F5"),
        Key::F6 => named("F6"),
        Key::F7 => named("F7"),
        Key::F8 => named("F8"),
        Key::F9 => named("F9"),
        Key::F10 => named("F10"),
        Key::F11 => named("F11"),
        Key::F12 => named("F12"),
        _ => {
            // Harfler ("A".."Z") ve rakamlar ("0".."9")
            let n = key.name();
            let c = n.chars().next()?;
            (n.chars().count() == 1 && (c.is_ascii_uppercase() || c.is_ascii_digit())).then(|| (n.to_string(), true))
        }
    }
}

impl DesktopWin {
    pub fn open_for(&mut self, sh: &SharedRef, id: String) {
        let s = lock(sh);
        self.legacy = !s.clients.get(&id).is_some_and(|c| c.v2());
        self.client_id = Some(id.clone());
        self.open = true;
        self.pressed.clear();
        self.last_move = None;
        if self.legacy {
            self.fps = self.fps.min(5);
            s.send_to(std::iter::once(&id), ToClient::StartDesktop { fps: self.fps });
        }
    }

    /// Hızlı ekran akışı istenecek bilgisayar (1.6+): (kimlik, FPS)
    pub fn active(&self) -> Option<(&str, u8)> {
        match (&self.client_id, self.open && !self.legacy) {
            (Some(id), true) => Some((id.as_str(), self.fps)),
            _ => None,
        }
    }

    fn send(&self, sh: &SharedRef, id: &String, ev: RemoteInput) {
        lock(sh).send_to(std::iter::once(id), ToClient::Input(ev));
    }

    pub fn show(&mut self, ctx: &egui::Context, sh: &SharedRef, textures: &mut ScreenTextures) {
        if !self.open {
            return;
        }
        let Some(id) = self.client_id.clone() else {
            self.open = false;
            return;
        };
        let (name, online, control_error, shot) = {
            let s = lock(sh);
            let c = s.clients.get(&id);
            (
                c.map(|c| c.hostname.clone()).unwrap_or_else(|| id.clone()),
                c.is_some_and(|c| c.online),
                c.and_then(|c| c.ext.info.control_error.clone()),
                s.screens.get(&id).cloned(),
            )
        };
        let can_control = !self.legacy && control_error.is_none();
        let mut open = self.open;
        dialog(ctx, &format!("Uzak Masaüstü — {name}"), &mut open, [1100.0, 720.0]).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                let max = if self.legacy { 5 } else { 15 };
                if ui.add(egui::DragValue::new(&mut self.fps).range(1..=max).suffix(" FPS")).changed() && self.legacy {
                    lock(sh).send_to(std::iter::once(&id), ToClient::StartDesktop { fps: self.fps });
                }
                ui.separator();
                ui.add_enabled(can_control, egui::Checkbox::new(&mut self.control, "🖱 Fare ve klavye ile kontrol et"));
                if can_control && self.control {
                    ui.separator();
                    let combo = |ui: &mut egui::Ui, label: &str, key: &str, ctrl: bool, alt: bool, meta: bool| {
                        if ui.small_button(label).clicked() {
                            self.send(sh, &id, RemoteInput::Key { key: key.into(), ctrl, shift: false, alt, meta });
                        }
                    };
                    combo(ui, "⊞ Başlat", "Super", false, false, false);
                    combo(ui, "Alt+Tab", "Tab", false, true, false);
                    combo(ui, "Alt+F4", "F4", false, true, false);
                    combo(ui, "Ctrl+Esc", "Escape", true, false, false);
                }
            });
            if self.legacy {
                ui.weak("Bu bilgisayarda 1.6 öncesi bir sürüm var: ekran yalnızca izlenebilir. Uzaktan kontrol için istemciyi güncelleyin.");
            } else if let Some(e) = &control_error {
                ui.colored_label(Color32::from_rgb(190, 110, 0), e);
            } else if self.control {
                ui.weak("Görüntüye tıklayınca klavye de öğrenci bilgisayarına gider. Ctrl+Alt+Del uzaktan gönderilemez.");
            }
            if !online {
                ui.colored_label(Color32::from_rgb(190, 40, 40), "Bilgisayar çevrimdışı.");
            }

            let avail = ui.available_rect_before_wrap();
            let (rect_all, _) = ui.allocate_exact_size(avail.size(), Sense::hover());
            let shot = match shot {
                Some(s) if s.error.is_some() => {
                    ui.painter().text(
                        rect_all.center(),
                        egui::Align2::CENTER_CENTER,
                        s.error.unwrap_or_default(),
                        egui::FontId::proportional(15.0),
                        Color32::from_rgb(190, 40, 40),
                    );
                    return;
                }
                Some(s) if s.image.is_some() => s,
                _ => {
                    ui.painter().text(
                        rect_all.center(),
                        egui::Align2::CENTER_CENTER,
                        "İstemciden ilk ekran görüntüsü bekleniyor…",
                        egui::FontId::proportional(15.0),
                        Color32::from_gray(100),
                    );
                    return;
                }
            };
            let Some(tex) = textures.get(ctx, &id, &shot) else { return };
            // En-boy oranı korunarak ortalanır.
            let tsize = tex.size_vec2();
            let scale = (rect_all.width() / tsize.x).min(rect_all.height() / tsize.y).max(0.01);
            let rect = Rect::from_center_size(rect_all.center(), tsize * scale);
            ui.painter().rect_filled(rect_all, 0.0, Color32::from_gray(30));
            ui.painter().image(tex.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            if !(can_control && self.control && online) {
                return;
            }
            let resp = ui.interact(rect, ui.id().with(("uzak-ekran", &id)), Sense::click_and_drag());
            if resp.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
            }
            if resp.clicked() || resp.drag_started() || resp.secondary_clicked() {
                resp.request_focus();
            }
            let focused = resp.has_focus();
            if focused {
                ui.memory_mut(|m| {
                    m.set_focus_lock_filter(
                        resp.id,
                        egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true },
                    )
                });
                ui.painter().rect_stroke(rect, 0.0, egui::Stroke::new(2.0, Color32::from_rgb(40, 110, 220)), egui::StrokeKind::Outside);
            }
            let norm = |p: egui::Pos2| {
                let v = (p - rect.min) / rect.size();
                (v.x.clamp(0.0, 1.0), v.y.clamp(0.0, 1.0))
            };
            let events = ui.input(|i| i.events.clone());
            let mut move_to = None;
            for ev in events {
                match ev {
                    Event::PointerMoved(p) if rect.contains(p) => move_to = Some(norm(p)),
                    Event::PointerButton { pos, button, pressed, .. } => {
                        let b = match button {
                            PointerButton::Primary => MouseButton::Left,
                            PointerButton::Secondary => MouseButton::Right,
                            PointerButton::Middle => MouseButton::Middle,
                            _ => continue,
                        };
                        let (x, y) = norm(pos);
                        if pressed && rect.contains(pos) {
                            self.pressed.push(b);
                            self.send(sh, &id, RemoteInput::Button { x, y, button: b, down: true });
                        } else if !pressed {
                            if let Some(i) = self.pressed.iter().position(|p| *p == b) {
                                self.pressed.remove(i);
                                self.send(sh, &id, RemoteInput::Button { x, y, button: b, down: false });
                            }
                        }
                    }
                    Event::MouseWheel { unit, delta, .. } if resp.hovered() => {
                        let per = match unit {
                            egui::MouseWheelUnit::Line => 1.0,
                            egui::MouseWheelUnit::Page => 10.0,
                            egui::MouseWheelUnit::Point => 1.0 / 50.0,
                        };
                        self.scroll += delta * per;
                        let (dx, dy) = (self.scroll.x.trunc(), self.scroll.y.trunc());
                        if dx != 0.0 || dy != 0.0 {
                            self.scroll -= vec2(dx, dy);
                            // egui: pozitif x içeriği sağa kaydırır (sola kaydırma demektir)
                            self.send(sh, &id, RemoteInput::Scroll { dx: -dx as i32, dy: dy as i32 });
                        }
                    }
                    Event::Key { key, pressed: true, modifiers, .. } if focused => {
                        let Some((name, text_key)) = key_name(key) else { continue };
                        let shortcut = modifiers.ctrl || modifiers.alt || modifiers.mac_cmd;
                        // Değiştiricisiz yazı tuşları ve AltGr (Ctrl+Alt) ile yazılanlar yazı olayıyla gelir.
                        if text_key && (!shortcut || (modifiers.ctrl && modifiers.alt)) {
                            continue;
                        }
                        self.send(
                            sh,
                            &id,
                            RemoteInput::Key { key: name, ctrl: modifiers.ctrl, shift: modifiers.shift, alt: modifiers.alt, meta: modifiers.mac_cmd },
                        );
                    }
                    Event::Text(t) if focused => self.send(sh, &id, RemoteInput::Text(t)),
                    Event::Paste(t) if focused => self.send(sh, &id, RemoteInput::Text(t)),
                    Event::Copy if focused => {
                        self.send(sh, &id, RemoteInput::Key { key: "C".into(), ctrl: true, shift: false, alt: false, meta: false })
                    }
                    Event::Cut if focused => {
                        self.send(sh, &id, RemoteInput::Key { key: "X".into(), ctrl: true, shift: false, alt: false, meta: false })
                    }
                    _ => {}
                }
            }
            if let Some((x, y)) = move_to {
                if self.last_move != Some((x, y)) {
                    self.last_move = Some((x, y));
                    self.send(sh, &id, RemoteInput::Move { x, y });
                }
            }
        });
        if !open {
            // Basılı kalan fare tuşları bırakılsın.
            for b in std::mem::take(&mut self.pressed) {
                self.send(sh, &id, RemoteInput::Button { x: 0.5, y: 0.5, button: b, down: false });
            }
            if self.legacy {
                lock(sh).send_to(std::iter::once(&id), ToClient::StopDesktop);
            }
            self.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names_are_known() {
        for k in [Key::A, Key::Z, Key::Num0, Key::Enter, Key::ArrowLeft, Key::F12, Key::Space] {
            let (name, _) = key_name(k).unwrap();
            let single = name.len() == 1 && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
            assert!(single || lab_common::protocol::KEY_NAMES.contains(&name.as_str()), "{name}");
        }
        assert_eq!(key_name(Key::A), Some(("A".into(), true)));
        assert_eq!(key_name(Key::Num5), Some(("5".into(), true)));
        assert_eq!(key_name(Key::Enter), Some(("Enter".into(), false)));
    }
}
