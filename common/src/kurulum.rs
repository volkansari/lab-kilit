//! Kurulum (setup) yardımcıları: makine geneli istemci varsayılanları ve
//! öğrenci bilgisayarlarına dağıtılacak kurulum paketinin betikleri.
//!
//! Kurulum programı (Windows'ta `LabKilit-Setup.exe`, ya da yönetim panelinin
//! oluşturduğu paketteki `kur.bat` / `kur.sh`) istemcinin yanına `kurulum.json`
//! dosyasını bırakır. Bu dosya yalnızca yöneticinin yazabildiği bir klasörde
//! durduğu için öğrenciler tarafından değiştirilemez; istemci, kullanıcının
//! kendi yapılandırmasında sunucu veya grup boşsa bu değerleri kullanır.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::util::load_json;
use crate::CLIENT_FILE_PORT;

/// Kurulum ayarları dosyasının adı.
pub const KURULUM_FILE: &str = "kurulum.json";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KurulumAyarlari {
    /// Yönetim bilgisayarının adresi; boşsa ağda otomatik aranır.
    pub server: String,
    /// Bilgisayarın sınıfı / grubu.
    pub group: String,
}

/// `kurulum.json` dosyasının aranacağı yerler (öncelik sırasıyla).
pub fn kurulum_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)) {
        out.push(dir.join(KURULUM_FILE));
    }
    #[cfg(windows)]
    if let Some(pd) = std::env::var_os("ProgramData") {
        out.push(PathBuf::from(pd).join("LabKilit").join(KURULUM_FILE));
    }
    #[cfg(not(windows))]
    out.push(PathBuf::from("/etc/lab-kilit").join(KURULUM_FILE));
    out
}

/// Bulunan ilk kurulum ayarları dosyasını okur.
pub fn load_kurulum() -> Option<KurulumAyarlari> {
    kurulum_paths().iter().find_map(|p| load_json(p))
}

/// Windows öğrenci bilgisayarı kurulum betiği (yönetici olarak çalıştırılır).
/// Betik, kendi klasöründeki `lab-istemci.exe` ve `kurulum.json` dosyalarını kurar.
pub fn windows_install_script() -> String {
    let port = CLIENT_FILE_PORT;
    let lines = [
        "@echo off".to_string(),
        "chcp 65001 >nul".to_string(),
        "title Lab Kilit Istemci Kurulumu".to_string(),
        "net session >nul 2>&1".to_string(),
        "if errorlevel 1 (".to_string(),
        "  echo Bu dosyayi YONETICI olarak calistirin: sag tik - Yonetici olarak calistir.".to_string(),
        "  pause".to_string(),
        "  exit /b 1".to_string(),
        ")".to_string(),
        "set \"HEDEF=%ProgramFiles%\\LabKilit\"".to_string(),
        "echo Lab Kilit istemcisi kuruluyor: %HEDEF%".to_string(),
        "taskkill /f /im lab-istemci.exe >nul 2>&1".to_string(),
        "if not exist \"%HEDEF%\" mkdir \"%HEDEF%\"".to_string(),
        "copy /y \"%~dp0lab-istemci.exe\" \"%HEDEF%\\lab-istemci.exe\" >nul".to_string(),
        "if errorlevel 1 (".to_string(),
        "  echo HATA: lab-istemci.exe kopyalanamadi.".to_string(),
        "  pause".to_string(),
        "  exit /b 1".to_string(),
        ")".to_string(),
        "if exist \"%~dp0kurulum.json\" copy /y \"%~dp0kurulum.json\" \"%HEDEF%\\kurulum.json\" >nul".to_string(),
        // Lab Kilit servisi (uzaktan güncelleme, çevrimdışı mobil kod): ayrı adlı kopyadan SYSTEM olarak çalışır.
        "taskkill /f /im lab-kilit-servis.exe >nul 2>&1".to_string(),
        "copy /y \"%~dp0lab-istemci.exe\" \"%HEDEF%\\lab-kilit-servis.exe\" >nul".to_string(),
        "\"%HEDEF%\\lab-kilit-servis.exe\" servis-kur".to_string(),
        // Panel anahtarı ve (pakete eklendiyse) kilit açma anahtarları servisin korumalı klasörüne:
        // bilgisayar yönetime hiç bağlanmadan da açılabilir.
        "if exist \"%~dp0anahtarlar.lkp\" \"%HEDEF%\\lab-kilit-servis.exe\" anahtar-yukle \"%~dp0anahtarlar.lkp\"".to_string(),
        // Kilit ekranında video oynatmak için (paket hazırlanırken varsa eklenir).
        "if exist \"%~dp0ffmpeg.exe\" copy /y \"%~dp0ffmpeg.exe\" \"%HEDEF%\\ffmpeg.exe\" >nul".to_string(),
        "netsh advfirewall firewall delete rule name=\"LabKilit Dosya\" >nul 2>&1".to_string(),
        format!(
            "netsh advfirewall firewall add rule name=\"LabKilit Dosya\" dir=in action=allow protocol=TCP localport={port} >nul"
        ),
        "reg add \"HKLM\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\" /v LabKilit /t REG_SZ /d \"\\\"%HEDEF%\\lab-istemci.exe\\\"\" /f >nul".to_string(),
        "powershell -NoProfile -ExecutionPolicy Bypass -Command \"$w=New-Object -ComObject WScript.Shell; $s=$w.CreateShortcut([Environment]::GetFolderPath('CommonDesktopDirectory')+'\\Lab Kilit Dosya Gonder.lnk'); $s.TargetPath=$env:HEDEF+'\\lab-istemci.exe'; $s.Arguments='gonder'; $s.Save()\" >nul 2>&1".to_string(),
        "echo.".to_string(),
        "echo Kurulum tamamlandi. Istemci, kullanicilar oturum actiginda otomatik baslar.".to_string(),
        "echo Simdi denemek icin oturumu kapatip yeniden acin.".to_string(),
        "pause".to_string(),
    ];
    lines.join("\r\n") + "\r\n"
}

/// Windows öğrenci bilgisayarından istemciyi kaldırma betiği.
pub fn windows_uninstall_script() -> String {
    let lines = [
        "@echo off",
        "chcp 65001 >nul",
        "net session >nul 2>&1",
        "if errorlevel 1 (",
        "  echo Bu dosyayi YONETICI olarak calistirin.",
        "  pause",
        "  exit /b 1",
        ")",
        "set \"HEDEF=%ProgramFiles%\\LabKilit\"",
        "if exist \"%HEDEF%\\lab-kilit-servis.exe\" \"%HEDEF%\\lab-kilit-servis.exe\" servis-kaldir",
        "taskkill /f /im lab-kilit-servis.exe >nul 2>&1",
        "taskkill /f /im lab-istemci.exe >nul 2>&1",
        "reg delete \"HKLM\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\" /v LabKilit /f >nul 2>&1",
        "reg delete \"HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\" /v LabKilit /f >nul 2>&1",
        "reg delete \"HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Policies\\System\" /v DisableTaskMgr /f >nul 2>&1",
        "netsh advfirewall firewall delete rule name=\"LabKilit Dosya\" >nul 2>&1",
        "del /f /q \"%PUBLIC%\\Desktop\\Lab Kilit Dosya Gonder.lnk\" >nul 2>&1",
        "rmdir /s /q \"%HEDEF%\"",
        "echo Lab Kilit istemcisi kaldirildi.",
        "pause",
    ];
    lines.join("\r\n") + "\r\n"
}

/// Linux öğrenci bilgisayarı kurulum betiği (`sudo sh kur.sh`).
pub fn linux_install_script() -> String {
    format!(
        r#"#!/bin/sh
# Lab Kilit istemci kurulumu. Kullanım: sudo sh kur.sh
set -e
DIR="$(cd "$(dirname "$0")" && pwd)"
if [ "$(id -u)" -ne 0 ]; then
  echo "Bu betiği root olarak çalıştırın: sudo sh $0"
  exit 1
fi
pkill -x lab-istemci 2>/dev/null || true
install -m 755 "$DIR/lab-istemci" /usr/bin/lab-istemci
mkdir -p /etc/lab-kilit
if [ -f "$DIR/kurulum.json" ]; then
  install -m 644 "$DIR/kurulum.json" /etc/lab-kilit/kurulum.json
fi
# Lab Kilit servisi (çevrimdışı mobil kod, USB anahtar, uzaktan güncelleme). .deb paketi
# kuruluysa onun servis dosyası kullanılır.
if command -v systemctl >/dev/null 2>&1; then
  if [ ! -f /lib/systemd/system/lab-kilit-servis.service ] && [ ! -f /usr/lib/systemd/system/lab-kilit-servis.service ]; then
    cat > /etc/systemd/system/lab-kilit-servis.service <<'EOF'
[Unit]
Description=Lab Kilit servisi (uzaktan güncelleme, çevrimdışı mobil kod)
After=network.target

[Service]
ExecStart=/usr/bin/lab-istemci servis
Restart=always
RestartSec=3
KillMode=process

[Install]
WantedBy=multi-user.target
EOF
    systemctl daemon-reload
  fi
  systemctl enable lab-kilit-servis.service >/dev/null 2>&1 || true
  systemctl restart lab-kilit-servis.service >/dev/null 2>&1 || true
fi
# Panel anahtarı ve (pakete eklendiyse) kilit açma anahtarları servisin korumalı klasörüne.
if [ -f "$DIR/anahtarlar.lkp" ]; then
  sleep 1
  /usr/bin/lab-istemci anahtar-yukle "$DIR/anahtarlar.lkp" || echo "UYARI: anahtarlar aktarılamadı."
fi
mkdir -p /etc/xdg/autostart
cat > /etc/xdg/autostart/lab-kilit.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Lab Kilit
Exec=/usr/bin/lab-istemci
X-GNOME-Autostart-enabled=true
NoDisplay=true
EOF
if command -v ufw >/dev/null 2>&1; then
  ufw allow {CLIENT_FILE_PORT}/tcp >/dev/null 2>&1 || true
fi
echo "Kurulum tamamlandı. İstemci, kullanıcılar oturum açtığında otomatik başlar."
"#
    )
}

/// Linux öğrenci bilgisayarından istemciyi kaldırma betiği.
pub fn linux_uninstall_script() -> String {
    r#"#!/bin/sh
# Lab Kilit istemcisini kaldırır. Kullanım: sudo sh kaldir.sh
if [ "$(id -u)" -ne 0 ]; then
  echo "Bu betiği root olarak çalıştırın: sudo sh $0"
  exit 1
fi
pkill -x lab-istemci 2>/dev/null || true
if [ -f /etc/systemd/system/lab-kilit-servis.service ]; then
  systemctl disable --now lab-kilit-servis.service >/dev/null 2>&1 || true
  rm -f /etc/systemd/system/lab-kilit-servis.service
  systemctl daemon-reload 2>/dev/null || true
  rm -rf /var/lib/lab-kilit /var/lib/lab-kilit-drive
fi
rm -f /usr/bin/lab-istemci /etc/xdg/autostart/lab-kilit.desktop /etc/lab-kilit/kurulum.json
rmdir /etc/lab-kilit 2>/dev/null || true
echo "Lab Kilit istemcisi kaldırıldı."
"#
    .to_string()
}

// ---------------------------------------------------------------- Kurulum programıyla paket
//
// Panel başka işletim sistemi için paket hazırlarken o sistemin resmi kurulum programını (GitHub
// sürümü, imzası doğrulanmış) pakete koyar; betikler onu sessiz kurulumla çalıştırır.

/// Toplu iş (bat) satırında tırnak içinde sorun çıkaracak karakterler atılır.
fn bat_value(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, '"' | '%' | '^' | '&' | '|' | '<' | '>' | '!' | '\r' | '\n')).collect::<String>().trim().to_string()
}

/// Kabuk için tek tırnaklı değer.
fn sh_value(s: &str) -> String {
    format!("'{}'", s.replace(['\r', '\n'], " ").trim().replace('\'', r"'\''"))
}

/// Windows: paketteki `LabKilit-Setup-….exe` ile öğrenci kurulumu (yönetici onayı istenir).
pub fn windows_setup_install_script(setup: &str, k: &KurulumAyarlari, key_file: &str) -> String {
    let mut args = String::from("/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /COMPONENTS=istemci");
    let server = bat_value(&k.server);
    if !server.is_empty() {
        args.push_str(&format!(" /SUNUCU={server}"));
    }
    let group = bat_value(&k.group);
    if !group.is_empty() {
        args.push_str(&format!(" /GRUP=\"{group}\""));
    }
    args.push_str(&format!(" /ANAHTARLAR=\"%~dp0{key_file}\""));
    let lines = [
        "@echo off".to_string(),
        "chcp 65001 >nul".to_string(),
        "title Lab Kilit Istemci Kurulumu".to_string(),
        "echo Lab Kilit istemcisi kuruluyor (yonetici onayi istenebilir)...".to_string(),
        format!("\"%~dp0{setup}\" {args}"),
        "if errorlevel 1 (".to_string(),
        "  echo Kurulum tamamlanamadi. Bu dosyayi yonetici olarak calistirip tekrar deneyin.".to_string(),
        "  pause".to_string(),
        "  exit /b 1".to_string(),
        ")".to_string(),
        "echo Kurulum tamamlandi. Istemci, kullanicilar oturum actiginda otomatik baslar.".to_string(),
        "pause".to_string(),
    ];
    lines.join("\r\n") + "\r\n"
}

/// Windows: kurulum programıyla kurulmuş Lab Kilit'i kaldırır.
pub fn windows_setup_uninstall_script() -> String {
    let lines = [
        "@echo off",
        "chcp 65001 >nul",
        "title Lab Kilit Kaldirma",
        "set U=%ProgramFiles%\\LabKilit\\unins000.exe",
        "if not exist \"%U%\" set U=%ProgramFiles(x86)%\\LabKilit\\unins000.exe",
        "if not exist \"%U%\" (",
        "  echo Lab Kilit bu bilgisayarda kurulu degil.",
        "  pause",
        "  exit /b 1",
        ")",
        "\"%U%\" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART",
        "echo Lab Kilit kaldirildi.",
        "pause",
    ];
    lines.join("\r\n") + "\r\n"
}

/// Linux: paketteki `LabKilit-Setup-….run` ile öğrenci kurulumu (`sudo sh kur.sh`).
pub fn linux_setup_install_script(setup: &str, k: &KurulumAyarlari, key_file: &str) -> String {
    let mut args = String::from("--ogrenci --sessiz");
    if !k.server.trim().is_empty() {
        args.push_str(&format!(" --sunucu {}", sh_value(&k.server)));
    }
    if !k.group.trim().is_empty() {
        args.push_str(&format!(" --grup {}", sh_value(&k.group)));
    }
    format!(
        r#"#!/bin/sh
# Lab Kilit öğrenci bilgisayarı kurulumu. Kullanım: sudo sh kur.sh
set -e
if [ "$(id -u)" -ne 0 ]; then
  echo "Bu betiği root olarak çalıştırın: sudo sh $0"
  exit 1
fi
DIR="$(cd "$(dirname "$0")" && pwd)"
sh "$DIR/{setup}" {args} --anahtarlar "$DIR/{key_file}"
echo "Kurulum tamamlandı. İstemci, kullanıcılar oturum açtığında otomatik başlar."
"#
    )
}

/// Linux: kurulum programıyla kurulmuş Lab Kilit'i kaldırır (`sudo sh kaldir.sh`).
pub fn linux_setup_uninstall_script(setup: &str) -> String {
    format!(
        r#"#!/bin/sh
# Lab Kilit'i kaldırır. Kullanım: sudo sh kaldir.sh
if [ "$(id -u)" -ne 0 ]; then
  echo "Bu betiği root olarak çalıştırın: sudo sh $0"
  exit 1
fi
DIR="$(cd "$(dirname "$0")" && pwd)"
sh "$DIR/{setup}" --kaldir --sessiz
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_scripts_pass_settings() {
        let k = KurulumAyarlari { server: "192.168.7.252".into(), group: "Bilişim \"1\" & 2".into() };
        let w = windows_setup_install_script("LabKilit-Setup-1.10.0-x64.exe", &k, "anahtarlar.lkp");
        assert!(w.contains("\"%~dp0LabKilit-Setup-1.10.0-x64.exe\" /VERYSILENT"));
        assert!(w.contains("/SUNUCU=192.168.7.252"));
        // Tırnak ve & toplu iş dosyasını bozmasın diye atılır.
        assert!(w.contains("/GRUP=\"Bilişim 1  2\""));
        assert!(w.contains("/ANAHTARLAR=\"%~dp0anahtarlar.lkp\""));
        assert!(w.contains("\r\n"));
        let l = linux_setup_install_script("LabKilit-Setup-1.10.0-amd64.run", &KurulumAyarlari { server: String::new(), group: "it's".into() }, "anahtarlar.lkp");
        assert!(l.contains(r#"sh "$DIR/LabKilit-Setup-1.10.0-amd64.run" --ogrenci --sessiz --grup 'it'\''s' --anahtarlar "$DIR/anahtarlar.lkp""#));
        assert!(!l.contains("--sunucu"));
        assert!(linux_setup_uninstall_script("x.run").contains("--kaldir"));
        assert!(windows_setup_uninstall_script().contains("unins000.exe"));
    }

    #[test]
    fn scripts_contain_essentials() {
        let w = windows_install_script();
        assert!(w.contains("lab-istemci.exe"));
        assert!(w.contains(&CLIENT_FILE_PORT.to_string()));
        assert!(w.contains("\r\n"));
        assert!(linux_install_script().contains("/etc/lab-kilit/kurulum.json"));
        // Anahtarlar servise aktarılır; Linux paketi servisi de kurar.
        assert!(w.contains("anahtar-yukle"));
        assert!(linux_install_script().contains("anahtar-yukle"));
        assert!(linux_install_script().contains("lab-kilit-servis.service"));
    }

    #[test]
    fn kurulum_json_roundtrip() {
        let k = KurulumAyarlari { server: "192.168.1.10".into(), group: "10-A".into() };
        let text = serde_json::to_string(&k).unwrap();
        let back: KurulumAyarlari = serde_json::from_str(&text).unwrap();
        assert_eq!(k, back);
        let partial: KurulumAyarlari = serde_json::from_str(r#"{"group":"9-B"}"#).unwrap();
        assert_eq!(partial.server, "");
    }

    #[test]
    fn reads_utf8_bom_file() {
        // Inno Setup kurulum.json dosyasını BOM'lu UTF-8 olarak yazar.
        let p = std::env::temp_dir().join(format!("labkilit-bom-{}.json", std::process::id()));
        std::fs::write(&p, "\u{feff}{\"server\": \"\", \"group\": \"Bilişim-1\"}\r\n").unwrap();
        let k: KurulumAyarlari = load_json(&p).unwrap();
        assert_eq!(k.group, "Bilişim-1");
        let _ = std::fs::remove_file(p);
    }
}
