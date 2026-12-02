use std::collections::BTreeSet;

use eframe::egui::{self, vec2, Align2, Color32, FontId, Response, Sense, Ui};

use crate::state::Shared;

/// Ekran görüntülerindeki gibi büyük simgeli araç çubuğu düğmesi.
pub fn tool_button(ui: &mut Ui, icon: &str, label: &str, color: Color32) -> Response {
    let label_w = ui
        .painter()
        .layout_no_wrap(label.to_string(), FontId::proportional(13.5), Color32::BLACK)
        .size()
        .x;
    let size = vec2((label_w + 18.0).max(62.0), 64.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if resp.hovered() {
            p.rect_filled(rect, 5.0, Color32::from_rgb(214, 228, 245));
        }
        if resp.is_pointer_button_down_on() {
            p.rect_filled(rect, 5.0, Color32::from_rgb(190, 210, 238));
        }
        p.text(rect.center_top() + vec2(0.0, 22.0), Align2::CENTER_CENTER, icon, FontId::proportional(28.0), color);
        p.text(
            rect.center_bottom() - vec2(0.0, 12.0),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(13.5),
            Color32::from_gray(30),
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Sekme çubuğu.
pub fn tab_bar(ui: &mut Ui, current: &mut usize, tabs: &[&str]) {
    ui.horizontal(|ui| {
        for (i, t) in tabs.iter().enumerate() {
            let text = if *current == i {
                egui::RichText::new(*t).strong()
            } else {
                egui::RichText::new(*t)
            };
            if ui.selectable_label(*current == i, text).clicked() {
                *current = i;
            }
        }
    });
    ui.separator();
}

/// Başlıklı grup kutusu.
pub fn section<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.label(egui::RichText::new(title).color(Color32::from_gray(40)));
    egui::Frame::group(ui.style())
        .inner_margin(8.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Saat:dakika düzenleyici (değer gece yarısından itibaren dakika).
pub fn time_edit(ui: &mut Ui, minutes: &mut u32) -> bool {
    let mut h = *minutes / 60;
    let mut m = *minutes % 60;
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        changed |= ui
            .add(egui::DragValue::new(&mut h).range(0..=23).custom_formatter(|n, _| format!("{:02}", n as i64)))
            .changed();
        ui.label(":");
        changed |= ui
            .add(egui::DragValue::new(&mut m).range(0..=59).custom_formatter(|n, _| format!("{:02}", n as i64)))
            .changed();
    });
    *minutes = h * 60 + m;
    changed
}

pub fn dialog<'a>(ctx: &egui::Context, title: &str, open: &'a mut bool, size: [f32; 2]) -> egui::Window<'a> {
    egui::Window::new(title.to_string())
        .open(open)
        .collapsible(false)
        .resizable(true)
        .default_size(size)
        .pivot(Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
}

pub fn status_line(ui: &mut Ui, msg: &Option<(bool, String)>) {
    if let Some((ok, text)) = msg {
        let color = if *ok { Color32::from_rgb(30, 130, 60) } else { Color32::from_rgb(190, 40, 40) };
        ui.colored_label(color, text);
    }
}

/// Komutların gönderileceği hedef.
#[derive(Clone, PartialEq, Default)]
pub enum Target {
    #[default]
    Selected,
    AllOnline,
    Group(String),
}

pub fn target_picker(ui: &mut Ui, id: &str, t: &mut Target, groups: &[String], n_selected: usize) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Hedef:");
        ui.radio_value(t, Target::Selected, format!("Seçili bilgisayarlar ({n_selected})"));
        ui.radio_value(t, Target::AllOnline, "Tüm çevrimiçi bilgisayarlar");
        let is_group = matches!(t, Target::Group(_));
        if ui.add_enabled(!groups.is_empty(), egui::RadioButton::new(is_group, "Grup:")).clicked() && !is_group {
            *t = Target::Group(groups.first().cloned().unwrap_or_default());
        }
        if let Target::Group(g) = t {
            egui::ComboBox::from_id_salt(format!("{id}_grp"))
                .selected_text(g.clone())
                .show_ui(ui, |ui| {
                    for gr in groups {
                        ui.selectable_value(g, gr.clone(), gr);
                    }
                });
        }
    });
}

/// Hedefi çevrimiçi istemci kimliklerine çözer.
pub fn resolve(s: &Shared, t: &Target, selected: &BTreeSet<String>) -> Vec<String> {
    s.clients
        .values()
        .filter(|c| c.online)
        .filter(|c| match t {
            Target::Selected => selected.contains(&c.id),
            Target::AllOnline => true,
            Target::Group(g) => c.group.eq_ignore_ascii_case(g),
        })
        .map(|c| c.id.clone())
        .collect()
}

/// Grup seçimi (duyuru/bildirim hedefleri için).
pub fn group_checkboxes(ui: &mut Ui, all: &[String], sel: &mut BTreeSet<String>) {
    if all.is_empty() {
        ui.weak("Henüz grup yok. Ayarlar → Gruplar bölümünden ekleyebilir veya bilgisayarlara grup atayabilirsiniz.");
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for g in all {
            let mut on = sel.contains(g);
            if ui.checkbox(&mut on, g).changed() {
                if on {
                    sel.insert(g.clone());
                } else {
                    sel.remove(g);
                }
            }
        }
    });
}

pub fn groups_text(groups: &[String]) -> String {
    if groups.is_empty() {
        "Tüm sınıflar".into()
    } else {
        groups.join(", ")
    }
}
