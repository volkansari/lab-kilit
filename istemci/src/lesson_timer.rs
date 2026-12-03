//! Ders sayacı: kilit açıkken ekranın sağ üst köşesinde dersin bitimine
//! (teneffüste sonraki derse) kalan süreyi gösteren küçük, her zaman üstte pencere.
//!
//! Ajan bu süreci `lab-istemci sayac` ile başlatır ve ders programını stdin'den
//! JSON satırları olarak gönderir. stdin kapanırsa (ajan kapandıysa) pencere de kapanır.

use std::io::{self, BufRead};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, pos2, vec2, Color32, RichText, Sense};
use lab_common::models::Lesson;
use lab_common::util::{countdown, fmt_remaining, now_secs};

const SIZE: [f32; 2] = [250.0, 64.0];
/// Son bu kadar saniyede sayaç turuncuya döner.
const WARN_SECS: u32 = 5 * 60;

struct TimerApp {
    lessons: Arc<Mutex<Vec<Lesson>>>,
    placed: bool,
}

pub fn run() {
    let lessons: Arc<Mutex<Vec<Lesson>>> = Arc::default();
    {
        let lessons = lessons.clone();
        std::thread::spawn(move || {
            for line in io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                if let Ok(l) = serde_json::from_str::<Vec<Lesson>>(&line) {
                    *lessons.lock().unwrap_or_else(|e| e.into_inner()) = l;
                }
            }
            std::process::exit(0);
        });
    }

    let vb = egui::ViewportBuilder::default()
        .with_title("Lab Kilit - Ders Sayacı")
        .with_icon(crate::app_icon())
        .with_inner_size(SIZE)
        .with_resizable(false)
        .with_decorations(false)
        .with_always_on_top()
        .with_taskbar(false);
    let options = eframe::NativeOptions { viewport: vb, ..Default::default() };
    let _ = eframe::run_native(
        "Lab Kilit Ders Sayacı",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            // Yazılar seçilebilir olursa pencereyi sürüklemeyi engeller.
            cc.egui_ctx.style_mut(|s| s.interaction.selectable_labels = false);
            Ok(Box::new(TimerApp { lessons, placed: false }))
        }),
    );
}

impl eframe::App for TimerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_millis(250));

        // Açılışta sağ üst köşeye yerleş (ekran boyutu ilk karelerde öğrenilir).
        if !self.placed {
            if let Some(m) = ctx.input(|i| i.viewport().monitor_size) {
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos2(m.x - SIZE[0] - 16.0, 16.0)));
                self.placed = true;
            }
        }

        let cd = {
            let l = self.lessons.lock().unwrap_or_else(|e| e.into_inner());
            countdown(&l, now_secs())
        };
        let (bg, title, label, time) = match &cd {
            Some(c) if c.in_lesson && c.remaining <= WARN_SECS => {
                (Color32::from_rgb(200, 95, 20), c.title.clone(), c.label.clone(), fmt_remaining(c.remaining))
            }
            Some(c) if c.in_lesson => (Color32::from_rgb(18, 52, 96), c.title.clone(), c.label.clone(), fmt_remaining(c.remaining)),
            Some(c) => (Color32::from_rgb(30, 120, 70), c.title.clone(), c.label.clone(), fmt_remaining(c.remaining)),
            None => (Color32::from_rgb(60, 60, 60), "Lab Kilit".into(), "Ders yok".into(), "--:--".into()),
        };

        egui::CentralPanel::default()
            .frame(egui::Frame::default().fill(bg).inner_margin(egui::Margin::symmetric(12, 6)))
            .show(ctx, |ui| {
                // Pencere kenarlıksız olduğu için sürükleyerek taşınabilir.
                let resp = ui.interact(ui.max_rect(), ui.id().with("drag"), Sense::click_and_drag());
                if resp.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new("🔔").size(22.0).color(Color32::WHITE));
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        ui.label(RichText::new(title).size(13.0).strong().color(Color32::WHITE));
                        ui.label(RichText::new(label).size(12.0).color(Color32::from_gray(225)));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(time).size(28.0).strong().monospace().color(Color32::WHITE));
                    });
                });
            });
    }
}
