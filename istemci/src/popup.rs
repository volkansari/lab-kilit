//! Bildirim / öğretmen mesajı / "dosya alındı" penceresi.

use std::io::{self, Read, Write};

use eframe::egui::{self, vec2, Align, Color32, Layout, RichText};
use lab_common::util::{incoming_dir, open_path};

use crate::ipc::PopupData;

struct PopupApp {
    data: PopupData,
    /// Kapatma düğmeyle istendi (onaylı bildirimin kapanmasına izin verilir).
    closing: bool,
}

pub fn run() {
    let mut input = String::new();
    let _ = io::stdin().read_to_string(&mut input);
    let data: PopupData = serde_json::from_str(&input).unwrap_or(PopupData {
        kind: "message".into(),
        title: "Lab Kilit".into(),
        body: input,
        size: None,
        require_approval: false,
    });

    let mut vb = egui::ViewportBuilder::default().with_title(format!("Lab Kilit - {}", data.title)).with_icon(crate::app_icon()).with_always_on_top();
    match data.size {
        Some(size) => match size.dims() {
            Some(d) => vb = vb.with_inner_size(d),
            None => vb = vb.with_maximized(true),
        },
        None => vb = vb.with_inner_size([520.0, 340.0]),
    }
    let options = eframe::NativeOptions { viewport: vb, centered: true, ..Default::default() };
    let _ = eframe::run_native(
        "Lab Kilit Bildirim",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::light());
            Ok(Box::new(PopupApp { data, closing: false }))
        }),
    );
}

impl eframe::App for PopupApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let (icon, color) = match self.data.kind.as_str() {
            "notification" => ("🔔", Color32::from_rgb(40, 100, 190)),
            "file" => ("📥", Color32::from_rgb(30, 140, 70)),
            _ => ("✉", Color32::from_rgb(200, 120, 20)),
        };
        egui::TopBottomPanel::top("head")
            .frame(egui::Frame::default().fill(color).inner_margin(14.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon).size(30.0).color(Color32::WHITE));
                    ui.label(RichText::new(&self.data.title).size(22.0).strong().color(Color32::WHITE));
                });
            });
        egui::TopBottomPanel::bottom("buttons").frame(egui::Frame::default().fill(ctx.style().visuals.panel_fill).inner_margin(12.0)).show(ctx, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.data.require_approval {
                    let b = egui::Button::new(RichText::new("✔ Okudum, onaylıyorum").size(16.0).color(Color32::WHITE))
                        .fill(Color32::from_rgb(30, 140, 60))
                        .min_size(vec2(220.0, 36.0));
                    if ui.add(b).clicked() {
                        let mut out = io::stdout();
                        let _ = writeln!(out, "ACK");
                        let _ = out.flush();
                        self.closing = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                } else if ui.add(egui::Button::new(RichText::new("Tamam").size(16.0)).min_size(vec2(110.0, 34.0))).clicked() {
                    self.closing = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if self.data.kind == "file" && ui.add(egui::Button::new(RichText::new("📁 Klasörü Aç").size(16.0)).min_size(vec2(140.0, 34.0))).clicked() {
                    open_path(&incoming_dir());
                    self.closing = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(6.0);
                ui.label(RichText::new(&self.data.body).size(17.0));
            });
        });
        // Onay gerektiren bildirim pencereden kapatılamaz.
        if self.data.require_approval && !self.closing && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
    }
}
