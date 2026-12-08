//! Wake on LAN / Wake on WLAN, istemci tarafı.
//!
//! - Ajan bilgisayarın fiziksel ağ kartlarını (MAC adresi, kablosuz mu, IPv4 ağı) panele bildirir;
//!   panel bunları saklar ve bilgisayar kapalıyken sihirli paketle uyandırır.
//! - Lab Kilit servisi (yönetici yetkisi) açılışta kartlarda "sihirli paketle uyandır" ayarını açar.
//!   Kartın ve BIOS/UEFI'nin de bunu desteklemesi gerekir (BIOS'ta "Wake on LAN / Power on by PCI-E").

use std::process::Command;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use lab_common::wol::NetIface;
#[cfg(target_os = "linux")]
use lab_common::wol::{format_mac, parse_mac};

/// Servisin son uyandırma ayarı sonucu (ajan `SvcResp::Status` ile alır).
static STATUS: Mutex<String> = Mutex::new(String::new());

pub fn status() -> String {
    STATUS.lock().map(|s| s.clone()).unwrap_or_default()
}

fn command(prog: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(prog);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// PowerShell betiğini pencere açmadan çalıştırır; standart çıktıyı döndürür.
#[cfg(windows)]
fn powershell(script: &str) -> Option<String> {
    let utf16: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let out = command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand"])
        .arg(lab_common::b64::encode(&utf16))
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Fiziksel ağ kartları (sanal, Bluetooth ve geri döngü kartları hariç), ada göre sıralı.
pub fn interfaces() -> Vec<NetIface> {
    let mut v = list();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

#[cfg(windows)]
fn list() -> Vec<NetIface> {
    // NdisPhysicalMedium: 9 = kablosuz (802.11), 10 = Bluetooth
    const SCRIPT: &str = r#"[Console]::OutputEncoding = [Text.Encoding]::UTF8
$l = @(Get-NetAdapter -Physical -ErrorAction SilentlyContinue | Where-Object { $_.NdisPhysicalMedium -ne 10 -and $_.MacAddress } | ForEach-Object {
  $ip = Get-NetIPAddress -InterfaceIndex $_.ifIndex -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object { $_.IPAddress -notlike '169.254.*' } | Select-Object -First 1
  [pscustomobject]@{ n = [string]$_.Name; m = [string]$_.MacAddress; w = [bool]($_.NdisPhysicalMedium -eq 9); i = [string]$ip.IPAddress; p = [int]$ip.PrefixLength }
})
ConvertTo-Json -InputObject $l -Compress"#;
    #[derive(serde::Deserialize)]
    struct Row {
        n: String,
        m: String,
        w: bool,
        i: String,
        p: u8,
    }
    let Some(out) = powershell(SCRIPT) else { return Vec::new() };
    let rows: Vec<Row> = serde_json::from_str(out.trim().trim_start_matches('\u{feff}')).unwrap_or_default();
    rows.into_iter()
        .filter_map(|r| {
            let mac = lab_common::wol::parse_mac(&r.m)?;
            Some(NetIface { name: r.n, mac: lab_common::wol::format_mac(&mac), wireless: r.w, ipv4: r.i, prefix: r.p })
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn list() -> Vec<NetIface> {
    use std::path::Path;
    let root = Path::new("/sys/class/net");
    let Ok(rd) = std::fs::read_dir(root) else { return Vec::new() };
    let mut v = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let p = root.join(&name);
        // `device` bağlantısı olmayan kartlar sanaldır (köprü, docker, vpn, lo ...).
        if name == "lo" || !p.join("device").exists() {
            continue;
        }
        let Some(mac) = std::fs::read_to_string(p.join("address")).ok().and_then(|m| parse_mac(m.trim())) else { continue };
        let wireless = p.join("wireless").exists() || p.join("phy80211").exists();
        let (ipv4, prefix) = linux_ipv4(&name).unwrap_or_default();
        v.push(NetIface { name, mac: format_mac(&mac), wireless, ipv4, prefix });
    }
    v
}

/// `ip -o -4 addr show dev X` çıktısından ilk IPv4 adresi ve önek.
#[cfg(target_os = "linux")]
fn linux_ipv4(dev: &str) -> Option<(String, u8)> {
    let out = command("ip").args(["-o", "-4", "addr", "show", "dev", dev]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut words = text.split_whitespace();
    words.find(|w| *w == "inet")?;
    let (ip, prefix) = words.next()?.split_once('/')?;
    Some((ip.to_string(), prefix.parse().ok()?))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn list() -> Vec<NetIface> {
    Vec::new()
}

/// Servis: açılıştan biraz sonra (ağ kartları hazır olsun) ve sonra birkaç saatte bir kartlarda
/// uyandırmayı açar.
pub fn start_service() {
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(20));
        loop {
            let s = enable();
            eprintln!("[lab-kilit-servis] Uyandırma (Wake on LAN/WLAN): {s}");
            if let Ok(mut g) = STATUS.lock() {
                *g = s;
            }
            thread::sleep(Duration::from_secs(6 * 3600));
        }
    });
}

/// Kartlarda sihirli paketle uyandırmayı açar (yönetici yetkisi gerekir). Sonucu metin olarak döndürür.
/// Kartlar yeniden başlatılmaz (`-NoRestart`): bağlantı kopmaz, bazı ayarlar sonraki açılışta etkinleşir.
#[cfg(windows)]
fn enable() -> String {
    const SCRIPT: &str = r#"[Console]::OutputEncoding = [Text.Encoding]::UTF8
$ok = @(); $bad = @()
foreach ($a in @(Get-NetAdapter -Physical -ErrorAction SilentlyContinue | Where-Object { $_.NdisPhysicalMedium -ne 10 -and $_.MacAddress })) {
  $done = $false
  try { Enable-NetAdapterPowerManagement -Name $a.Name -WakeOnMagicPacket -NoRestart -ErrorAction Stop; $done = $true } catch {}
  foreach ($k in '*WakeOnMagicPacket', 'S5WakeOnLan', 'WakeOnMagicPacketFromS5', '*ModernStandbyWoLMagicPacket', 'EnablePME') {
    $p = Get-NetAdapterAdvancedProperty -Name $a.Name -RegistryKeyword $k -ErrorAction SilentlyContinue
    if ($p) {
      if ("$($p.RegistryValue)" -ne '1') {
        try { Set-NetAdapterAdvancedProperty -Name $a.Name -RegistryKeyword $k -RegistryValue 1 -NoRestart -ErrorAction Stop; $done = $true } catch {}
      } else { $done = $true }
    }
  }
  powercfg /deviceenablewake "$($a.InterfaceDescription)" 2>$null | Out-Null
  if ($done) { $ok += $a.Name } else { $bad += $a.Name }
}
# Hızlı başlatma açıkken çoğu kart kapalı bilgisayarı uyandıramaz.
Set-ItemProperty -Path 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Power' -Name HiberbootEnabled -Value 0 -Type DWord -ErrorAction SilentlyContinue
'OK:' + ($ok -join ', ')
'YOK:' + ($bad -join ', ')"#;
    let Some(out) = powershell(SCRIPT) else { return "PowerShell çalıştırılamadı".into() };
    let field = |p: &str| out.lines().find_map(|l| l.trim().strip_prefix(p).map(|s| s.trim().to_string())).unwrap_or_default();
    summary(&field("OK:"), &field("YOK:"))
}

#[cfg(target_os = "linux")]
fn enable() -> String {
    let ok_status = |c: &mut Command| c.output().is_ok_and(|o| o.status.success());
    let mut ok = Vec::new();
    let mut bad = Vec::new();
    for nic in interfaces() {
        let mut done = false;
        if nic.wireless {
            // Wake on WLAN (yalnızca uykudan; kart ve sürücü desteklemeli)
            let phy = std::fs::read_to_string(format!("/sys/class/net/{}/phy80211/name", nic.name)).unwrap_or_default();
            if !phy.trim().is_empty() {
                done |= ok_status(command("iw").args(["phy", phy.trim(), "wowlan", "enable", "magic-packet"]));
            }
        } else {
            done |= ok_status(command("ethtool").args(["-s", &nic.name, "wol", "g"]));
        }
        // NetworkManager ayarı kalıcı yapar (bağlantı yeniden kurulduğunda da geçerli).
        let con = command("nmcli")
            .args(["-g", "GENERAL.CONNECTION", "device", "show", &nic.name])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        if !con.is_empty() && con != "--" {
            let prop = if nic.wireless { "802-11-wireless.wake-on-wlan" } else { "802-3-ethernet.wake-on-lan" };
            done |= ok_status(command("nmcli").args(["connection", "modify", &con, prop, "magic"]));
        }
        if done {
            ok.push(nic.name);
        } else {
            bad.push(nic.name);
        }
    }
    summary(&ok.join(", "), &bad.join(", "))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn enable() -> String {
    "bu işletim sisteminde desteklenmiyor".into()
}

#[cfg(any(windows, target_os = "linux"))]
fn summary(ok: &str, bad: &str) -> String {
    match (ok.is_empty(), bad.is_empty()) {
        (true, true) => "uyandırmayı destekleyen ağ kartı bulunamadı".into(),
        (false, true) => format!("açık ({ok})"),
        (false, false) => format!("açık ({ok}); desteklenmiyor: {bad}"),
        (true, false) => format!("ağ kartı desteklemiyor ({bad})"),
    }
}
