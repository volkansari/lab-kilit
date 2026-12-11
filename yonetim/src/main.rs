#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! Lab Kilit - Yönetim paneli (öğretmen bilgisayarı)

mod app;
mod bulut;
mod console;
mod drive;
mod html_editor;
mod http;
mod qr_resim;
mod tablo;
mod media;
mod net;
mod state;
mod update;
mod widgets;
mod win_announce;
mod win_clientupdate;
mod win_control;
mod win_desktop;
mod win_drive;
mod win_keys;
mod win_login;
mod win_notify;
mod win_school;
mod win_settings;
mod win_setup;
mod win_transfer;

use eframe::egui;

/// Geliştirme önizlemesi (yalnızca debug derlemede; sürümde derlenmez): `LABKILIT_PANEL_ONIZLEME=duyuru|liste|toplu|qr`.
/// Ağ başlatılmaz, giriş atlanır ve istenen pencere örnek verilerle açılır. `LABKILIT_DATA` ile boş bir
/// veri klasörü verilmelidir; örnek veriler oraya yazılır.
pub fn preview() -> Option<String> {
    if cfg!(debug_assertions) {
        std::env::var("LABKILIT_PANEL_ONIZLEME").ok()
    } else {
        None
    }
}

fn main() {
    let shared = state::Shared::load();

    // Unutulan panel şifresi: bir sonraki açılışta yeni şifre belirlenir.
    if std::env::args().any(|a| a == "--sifre-sifirla") {
        let mut s = state::lock(&shared);
        s.data.admin_password.clear();
        s.data.auto_login = false;
        s.save();
        println!("Yönetim paneli şifresi silindi. Panel bir sonraki açılışta yeni şifre belirlemenizi ister.");
        return;
    }

    if std::env::args().any(|a| a == "--konsol" || a == "--headless") {
        state::lock(&shared).echo_log = true;
        net::start(shared.clone());
        drive::start(shared.clone());
        bulut::start(shared.clone());
        console::run(shared);
        return;
    }

    // Geliştirme önizlemesinde (ekran görüntüleri) ağ başlatılmaz: okul ağındaki bilgisayarlar bu panele bağlanmasın.
    if preview().is_none() {
        net::start(shared.clone());
        drive::start(shared.clone());
        bulut::start(shared.clone());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Lab Kilit - Yönetim")
            .with_icon(crate::app_icon())
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([900.0, 560.0]),
        ..Default::default()
    };
    if let Err(e) = eframe::run_native(
        "Lab Kilit - Yönetim",
        options,
        Box::new(move |cc| {
            lab_common::html_view::install_fonts(&cc.egui_ctx);
            Ok(Box::new(app::App::new(cc, shared)))
        }),
    ) {
        eprintln!("Arayüz başlatılamadı: {e}");
        eprintln!("Grafik arayüz olmadan çalıştırmak için: lab-yonetim --konsol");
    }
}

/// Pencerelerin ve görev çubuğunun simgesi (Lab Kilit penguen simgesi).
pub fn app_icon() -> std::sync::Arc<eframe::egui::IconData> {
    let (rgba, width, height) = lab_common::ikon::rgba().unwrap_or_default();
    std::sync::Arc::new(eframe::egui::IconData { rgba, width, height })
}
