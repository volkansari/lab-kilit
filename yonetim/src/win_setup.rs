//! Kurulum penceresi: öğrenci bilgisayarları için hazır kurulum paketi oluşturur,
//! sessiz kurulum komutunu gösterir ve yönetim bilgisayarının güvenlik duvarını ayarlar.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Align, Layout, RichText};
use lab_common::kurulum::{
    linux_install_script, linux_uninstall_script, windows_install_script, windows_uninstall_script,
    KurulumAyarlari, KURULUM_FILE,
};
use lab_common::protocol::{KeyPackage, KEY_PACKAGE_FILE};
use lab_common::util::{open_path, save_json};
use lab_common::{DISCOVERY_PORT, SERVER_FILE_PORT, SERVER_PORT};

use crate::state::{lock, SharedRef};
use crate::widgets::{dialog, section, status_line};

#[derive(Clone, Copy, PartialEq, Default)]
enum ServerMode {
    /// Ağda otomatik bul (sunucu adresi boş bırakılır)
    #[default]
    Auto,
    /// Bu bilgisayarın IP adresi
    ThisPc,
    /// Elle girilen adres
    Custom,
}

#[derive(Default)]
pub struct SetupWin {
    pub open: bool,
    mode: ServerMode,
    custom_server: String,
    group: String,
    groups: Vec<String>,
    client_exe: Option<PathBuf>,
    target: Option<PathBuf>,
    last_package: Option<PathBuf>,
    /// Kilit açma anahtarları pakete eklenmesin (varsayılan: eklenir)
    no_keys: bool,
    sh: Option<SharedRef>,
    msg: Option<(bool, String)>,
}

impl SetupWin {
    pub fn open_win(&mut self, sh: &SharedRef) {
        self.sh = Some(sh.clone());
        self.groups = lock(sh).data.groups.clone();
        if self.client_exe.is_none() {
            self.client_exe = find_client_exe();
        }
        self.msg = None;
        self.open = true;
    }

    fn server(&self) -> String {
        match self.mode {
            ServerMode::Auto => String::new(),
            ServerMode::ThisPc => lab_common::net::local_ip().map(|i| i.to_string()).unwrap_or_default(),
            ServerMode::Custom => self.custom_server.trim().to_string(),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        if !self.open {
            return;
        }
        let mut open = self.open;
        dialog(ctx, "Kurulum", &mut open, [640.0, 620.0]).show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(560.0).show(ui, |ui| {
                self.package_section(ui);
                self.silent_section(ui);
                self.this_pc_section(ui);
            });
            status_line(ui, &self.msg);
        });
        self.open = open && self.open;
    }

    fn package_section(&mut self, ui: &mut egui::Ui) {
        section(ui, "📦 Öğrenci bilgisayarı kurulum paketi", |ui| {
            ui.weak(
                "Seçtiğiniz klasöre istemci programı, ayar dosyası ve kurulum betiği içeren bir paket oluşturur. \
                 Paketi USB belleğe kopyalayıp her öğrenci bilgisayarında kur.bat dosyasını yönetici olarak çalıştırın.",
            );
            ui.add_space(4.0);
            ui.label("Yönetim bilgisayarının adresi:");
            ui.radio_value(&mut self.mode, ServerMode::Auto, "Ağda otomatik bulunsun (aynı alt ağ için önerilir)");
            let ip = lab_common::net::local_ip().map(|i| i.to_string()).unwrap_or_else(|| "bilinmiyor".into());
            ui.radio_value(&mut self.mode, ServerMode::ThisPc, format!("Bu bilgisayarın adresi ({ip})"));
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.mode, ServerMode::Custom, "Başka adres:");
                ui.add_enabled(
                    self.mode == ServerMode::Custom,
                    egui::TextEdit::singleline(&mut self.custom_server).hint_text("192.168.1.10").desired_width(180.0),
                );
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Grup / sınıf:");
                egui::ComboBox::from_id_salt("setup_group")
                    .selected_text(if self.group.is_empty() { "(grup yok)" } else { self.group.as_str() })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.group, String::new(), "(grup yok)");
                        for g in &self.groups {
                            ui.selectable_value(&mut self.group, g.clone(), g);
                        }
                    });
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("İstemci programı:");
                match &self.client_exe {
                    Some(p) => ui.monospace(p.display().to_string()),
                    None => ui.colored_label(egui::Color32::from_rgb(190, 40, 40), "bulunamadı"),
                };
                if ui.button("Seç…").clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_title("lab-istemci programını seçin").pick_file() {
                        self.client_exe = Some(p);
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label("Hedef klasör:");
                match &self.target {
                    Some(p) => ui.monospace(p.display().to_string()),
                    None => ui.weak("seçilmedi (ör. USB bellek)"),
                };
                if ui.button("Seç…").clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_title("Paketin oluşturulacağı klasör").pick_folder() {
                        self.target = Some(p);
                    }
                }
            });
            ui.add_space(4.0);
            let mut include = !self.no_keys;
            ui.checkbox(&mut include, "Kilit açma anahtarlarını pakete ekle (ağ bağlantısı yokken de açılabilsin)");
            self.no_keys = !include;
            if include {
                ui.colored_label(
                    egui::Color32::from_rgb(190, 110, 20),
                    "⚠ Paket tüm öğretmenlerin mobil anahtarlarını içerir (anahtarlar.lkp, şifreli: açılınca okunmaz). \
                     Şifre programın içinde olduğundan kararlı birine karşı tam koruma değildir; paketi öğrencilerin \
                     erişemeyeceği bir yerde saklayın. Bilgisayar yönetime bağlanınca güncel anahtarlar panelden gelir.",
                );
            } else {
                ui.weak("Bilgisayar, yönetime ilk bağlanana kadar kilitlenmez (kilidi açacak anahtar yoktur).");
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let ready = self.client_exe.is_some() && self.target.is_some();
                if ui.add_enabled(ready, egui::Button::new("📦 Paketi oluştur")).clicked() {
                    self.create_package();
                }
                if let Some(p) = &self.last_package {
                    if ui.button("📂 Klasörü aç").clicked() {
                        open_path(p);
                    }
                }
            });
        });
    }

    fn create_package(&mut self) {
        let (Some(exe), Some(target)) = (self.client_exe.clone(), self.target.clone()) else {
            return;
        };
        if self.mode == ServerMode::Custom && self.custom_server.trim().is_empty() {
            self.msg = Some((false, "Sunucu adresini yazın veya otomatik bulmayı seçin.".into()));
            return;
        }
        let k = KurulumAyarlari { server: self.server(), group: self.group.clone() };
        let name = if k.group.is_empty() {
            "LabKilit-Istemci".to_string()
        } else {
            format!("LabKilit-Istemci-{}", safe_name(&k.group))
        };
        let Some(sh) = self.sh.clone() else { return };
        let keys = {
            let s = lock(&sh);
            let mut p = KeyPackage { panel_pub: s.panel_id.public(), ..Default::default() };
            if !self.no_keys {
                p.mobile = s.mobile_secrets();
                p.usb = s.usb_hashes();
            }
            p
        };
        match build_package(&target.join(name), &exe, &k, &keys) {
            Ok(dir) => {
                self.msg = Some((true, format!("Paket oluşturuldu: {}", dir.display())));
                self.last_package = Some(dir);
            }
            Err(e) => self.msg = Some((false, format!("Paket oluşturulamadı: {e}"))),
        }
    }

    fn silent_section(&mut self, ui: &mut egui::Ui) {
        section(ui, "⚡ Kurulum programıyla sessiz kurulum", |ui| {
            ui.weak(
                "Kurulum programıyla çok sayıda bilgisayara soru sormadan kurulum yapılabilir \
                 (ör. ağ paylaşımından veya bir dağıtım aracıyla). Yukarıdaki adres ve grup seçimine göre komutlar. \
                 Yukarıda paket oluşturduysanız, paketteki anahtarlar.lkp da komuta eklenir (panel anahtarı ve \
                 kilit açma anahtarları; dosyanın yolunu öğrenci bilgisayarından erişilecek yere göre düzeltin):",
            );
            ui.label("Windows (LabKilit-Setup.exe):");
            let mut cmd = String::from("LabKilit-Setup.exe /VERYSILENT /SUPPRESSMSGBOXES /COMPONENTS=istemci");
            let server = self.server();
            if !server.is_empty() {
                cmd.push_str(&format!(" /SUNUCU={server}"));
            }
            if !self.group.is_empty() {
                cmd.push_str(&format!(" /GRUP=\"{}\"", self.group));
            }
            let key_file = self.last_package.as_ref().map(|p| p.join(KEY_PACKAGE_FILE).display().to_string());
            if let Some(f) = &key_file {
                cmd.push_str(&format!(" /ANAHTARLAR=\"{f}\""));
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut cmd.as_str()).code_editor().desired_width(470.0));
                if ui.button("📋 Kopyala").clicked() {
                    ui.ctx().copy_text(cmd.clone());
                    self.msg = Some((true, "Komut panoya kopyalandı.".into()));
                }
            });
            ui.add_space(4.0);
            ui.label("Debian / Ubuntu (LabKilit-Setup-…-amd64.run), Pardus 23 / Debian 12 (LabKilit-Setup-…-pardus23-amd64.run):");
            let mut linux = String::from("sudo sh LabKilit-Setup-amd64.run --ogrenci --sessiz");
            if !server.is_empty() {
                linux.push_str(&format!(" --sunucu {server}"));
            }
            if !self.group.is_empty() {
                linux.push_str(&format!(" --grup \"{}\"", self.group));
            }
            if key_file.is_some() {
                linux.push_str(&format!(" --anahtarlar /media/usb/{KEY_PACKAGE_FILE}"));
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut linux.as_str()).code_editor().desired_width(470.0));
                if ui.button("📋 Kopyala").clicked() {
                    ui.ctx().copy_text(linux.clone());
                    self.msg = Some((true, "Komut panoya kopyalandı.".into()));
                }
            });
        });
    }

    fn this_pc_section(&mut self, ui: &mut egui::Ui) {
        section(ui, "🛡 Bu bilgisayar (yönetim)", |ui| {
            ui.label(format!(
                "Gelen bağlantılar için güvenlik duvarında TCP {SERVER_FILE_PORT}, {SERVER_PORT} ve UDP {DISCOVERY_PORT} portlarına izin verilmelidir."
            ));
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if ui.button("Güvenlik duvarı kurallarını ekle").clicked() {
                    self.msg = Some(match add_server_firewall_rules() {
                        Ok(()) => (true, "Yönetici onayı istendi; onaylandıysa kurallar eklendi.".into()),
                        Err(e) => (false, e),
                    });
                }
            });
            ui.label(RichText::new("Windows'ta yönetici onayı (UAC) penceresi açılır. LabKilit-Setup.exe ile kurulduysa bu kurallar zaten eklenmiştir.").weak());
        });
    }
}

/// Yönetim programının yanında (veya `dagitim` alt klasöründe) istemci programını arar.
fn find_client_exe() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let names = ["lab-istemci.exe", "lab-istemci"];
    [dir.clone(), dir.join("dagitim")]
        .iter()
        .flat_map(|d| names.iter().map(move |n| d.join(n)))
        .find(|p| p.is_file())
}

/// Dosya/klasör adında sorun çıkaracak karakterleri değiştirir.
fn safe_name(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect()
}

/// Kurulum paketini `dir` klasörüne yazar ve klasörün yolunu döndürür.
/// İstemci programının uzantısına göre Windows (.bat) veya Linux (.sh) betikleri eklenir.
pub fn build_package(dir: &Path, client_exe: &Path, k: &KurulumAyarlari, keys: &KeyPackage) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let windows = client_exe.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    let exe_name = if windows { "lab-istemci.exe" } else { "lab-istemci" };
    fs::copy(client_exe, dir.join(exe_name))?;
    save_json(&dir.join(KURULUM_FILE), k)?;
    // Panelin açık anahtarı (her zaman) ve istenirse kilit açma anahtarları; kurulum servise aktarır.
    // Dosya şifrelidir: bilgisayarda ya da tahtada açılınca içindeki anahtarlar okunmaz.
    let sealed = keys.seal().map_err(io::Error::other)?;
    fs::write(dir.join(KEY_PACKAGE_FILE), sealed)?;
    if windows {
        // Kilit ekranında video için: istemcinin yanında ffmpeg.exe varsa pakete eklenir.
        if let Some(ff) = client_exe.parent().map(|d| d.join("ffmpeg.exe")).filter(|p| p.is_file()) {
            fs::copy(ff, dir.join("ffmpeg.exe"))?;
        }
        fs::write(dir.join("kur.bat"), windows_install_script())?;
        fs::write(dir.join("kaldir.bat"), windows_uninstall_script())?;
    } else {
        fs::write(dir.join("kur.sh"), linux_install_script())?;
        fs::write(dir.join("kaldir.sh"), linux_uninstall_script())?;
    }
    let server = if k.server.is_empty() { "ağda otomatik bulunur".to_string() } else { k.server.clone() };
    let group = if k.group.is_empty() { "-".to_string() } else { k.group.clone() };
    let how = if windows {
        "Her öğrenci bilgisayarında kur.bat dosyasına sağ tıklayıp \"Yönetici olarak çalıştır\" seçin.\r\n\
         Kaldırmak için kaldir.bat dosyasını aynı şekilde çalıştırın."
    } else {
        "Her öğrenci bilgisayarında: sudo sh kur.sh\nKaldırmak için: sudo sh kaldir.sh"
    };
    let nl = if windows { "\r\n" } else { "\n" };
    let readme = format!(
        "Lab Kilit - Öğrenci bilgisayarı kurulum paketi{nl}{nl}Sunucu: {server}{nl}Grup: {group}{nl}{nl}{how}{nl}"
    );
    fs::write(dir.join("BENIOKU.txt"), readme)?;
    Ok(dir.to_path_buf())
}

/// Yönetim bilgisayarı için güvenlik duvarı kurallarını yönetici onayıyla ekler.
fn add_server_firewall_rules() -> Result<(), String> {
    #[cfg(windows)]
    {
        let inner = format!(
            "/c netsh advfirewall firewall delete rule name=\"LabKilit TCP\" & \
             netsh advfirewall firewall delete rule name=\"LabKilit UDP\" & \
             netsh advfirewall firewall add rule name=\"LabKilit TCP\" dir=in action=allow protocol=TCP localport={SERVER_FILE_PORT},{SERVER_PORT} & \
             netsh advfirewall firewall add rule name=\"LabKilit UDP\" dir=in action=allow protocol=UDP localport={DISCOVERY_PORT}"
        );
        // PowerShell tek tırnaklı dizesinde tek tırnak iki kez yazılır.
        let ps = format!(
            "Start-Process cmd -Verb RunAs -WindowStyle Hidden -ArgumentList '{}'",
            inner.replace('\'', "''")
        );
        std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &ps])
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("PowerShell çalıştırılamadı: {e}"))
    }
    #[cfg(not(windows))]
    {
        Err(format!(
            "Linux'ta elle ekleyin: sudo ufw allow {SERVER_FILE_PORT}/tcp; sudo ufw allow {SERVER_PORT}/tcp; sudo ufw allow {DISCOVERY_PORT}/udp"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_contents() {
        let base = std::env::temp_dir().join(format!("labkilit-paket-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let exe = base.join("kaynak.exe");
        fs::write(&exe, b"MZ-test").unwrap();
        let k = KurulumAyarlari { server: "10.0.0.5".into(), group: "10-A".into() };
        let keys = KeyPackage { panel_pub: vec![9; 32], usb: vec!["ab".into()], ..Default::default() };
        let out = build_package(&base.join("paket"), &exe, &k, &keys).unwrap();
        let raw = fs::read(out.join(KEY_PACKAGE_FILE)).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("panel_pub"));
        let back_keys = KeyPackage::open(&raw).unwrap();
        assert_eq!(back_keys, keys);
        assert_eq!(fs::read(out.join("lab-istemci.exe")).unwrap(), b"MZ-test");
        assert!(!out.join("ffmpeg.exe").exists());
        // İstemcinin yanında ffmpeg.exe varsa pakete eklenir (kilit ekranı videoları için).
        fs::write(base.join("ffmpeg.exe"), b"MZ-ffmpeg").unwrap();
        let out = build_package(&base.join("paket2"), &exe, &k, &keys).unwrap();
        assert_eq!(fs::read(out.join("ffmpeg.exe")).unwrap(), b"MZ-ffmpeg");
        assert!(out.join("kur.bat").is_file());
        assert!(out.join("kaldir.bat").is_file());
        let back: KurulumAyarlari = lab_common::util::load_json(&out.join(KURULUM_FILE)).unwrap();
        assert_eq!(back, k);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_name("10-A"), "10-A");
        assert_eq!(safe_name("Bilişim Lab/1"), "Bilişim_Lab_1");
    }
}
