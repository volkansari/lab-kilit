//! İşletim sistemine özgü işlemler: kapatma, program çalıştırma, Görev Yöneticisi,
//! klavye kancası, USB anahtar tarama, engellenen programlar, otomatik başlatma.

use std::process::Command;

use lab_common::crypto::sha256_hex;
use lab_common::models::PowerAction;
use lab_common::USB_KEY_FILE;
use sysinfo::{Disks, ProcessesToUpdate, System};

pub fn hostname() -> String {
    System::host_name().unwrap_or_else(|| "bilgisayar".into())
}

pub fn os_name() -> String {
    let os = System::long_os_version().unwrap_or_else(|| std::env::consts::OS.into());
    // Panelde görünsün: Wayland oturumunda uzak masaüstü ve kilit ekranı kısıtlıdır.
    #[cfg(all(unix, not(target_os = "macos")))]
    let os = format!("{os} ({})", if is_wayland() { "Wayland" } else { "X11" });
    os
}

/// Oturum Wayland mı? (XDG_SESSION_TYPE veya WAYLAND_DISPLAY)
#[cfg(all(unix, not(target_os = "macos")))]
pub fn is_wayland() -> bool {
    std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"))
        || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}

/// Wayland oturumunda gösterilen açıklama.
#[cfg(all(unix, not(target_os = "macos")))]
pub const WAYLAND_DESKTOP_MSG: &str = "Bu bilgisayar Wayland oturumunda çalışıyor; Wayland, programların ekran görüntüsü \
almasına izin vermediği için uzak masaüstü çalışmaz. X11'e geçmek için öğrenci bilgisayarında \
'sudo sh LabKilit-Setup-<sürüm>-amd64.run --x11' çalıştırıp yeniden başlatın \
(ya da giriş ekranında X11 / Xorg oturumunu seçin).";

/// RGBA piksellerini en fazla `max_width` genişliğe küçültüp JPEG olarak kodlar.
pub fn encode_jpeg(width: u32, height: u32, rgba: Vec<u8>, max_width: u32, quality: u8) -> Result<Vec<u8>, String> {
    let img = image::RgbaImage::from_raw(width, height, rgba).ok_or("Beklenmeyen ekran görüntüsü boyutu.")?;
    let img = if max_width > 0 && width > max_width {
        let h = ((height as u64 * max_width as u64) / width as u64).max(1) as u32;
        image::imageops::thumbnail(&img, max_width, h)
    } else {
        img
    };
    let rgb = image::DynamicImage::ImageRgba8(img).into_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(20, 95))
        .encode_image(&rgb)
        .map_err(|e| format!("JPEG hatası: {e}"))?;
    Ok(out)
}

/// RGBA piksellerini PNG olarak kodlar.
fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(|e| format!("PNG hatası: {e}"))?;
        writer.write_image_data(rgba).map_err(|e| format!("PNG hatası: {e}"))?;
    }
    Ok(out)
}

/// Ekranı PNG olarak yakalar (1.6 öncesi yönetim panelleri için).
pub fn capture_screen_png() -> Result<(u32, u32, Vec<u8>), String> {
    let (width, height, rgba) = capture_screen_rgba()?;
    Ok((width, height, encode_png(width, height, &rgba)?))
}

/// Birincil ekranın RGBA pikselleri (uzaktan kontroldeki mutlak fare konumu da birincil ekrana göredir).
#[cfg(windows)]
pub fn capture_screen_rgba() -> Result<(u32, u32, Vec<u8>), String> {
    use screenshots::Screen;

    let mut screens = Screen::all().map_err(|e| format!("Ekranlar listelenemedi: {e}"))?;
    let i = screens.iter().position(|s| s.display_info.is_primary).unwrap_or(0);
    if i >= screens.len() {
        return Err("Ekran bulunamadı.".into());
    }
    let screen = screens.swap_remove(i);
    let image = screen.capture().map_err(|e| format!("Ekran görüntüsü yakalanamadı: {e}"))?;
    let (width, height) = (image.width(), image.height());
    Ok((width, height, image.into_raw()))
}

/// X11 kök penceresinin görüntüsünü alır (Wayland'da çalışmaz).
#[cfg(all(unix, not(target_os = "macos")))]
pub fn capture_screen_rgba() -> Result<(u32, u32, Vec<u8>), String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, ImageFormat, ImageOrder};

    if is_wayland() {
        return Err(WAYLAND_DESKTOP_MSG.into());
    }
    let (conn, screen_num) =
        x11rb::connect(None).map_err(|e| format!("X11 ekranına bağlanılamadı (DISPLAY ayarlı mı?): {e}"))?;
    let setup = conn.setup();
    let screen = setup.roots.get(screen_num).ok_or("X11 ekranı bulunamadı.")?;
    let (w, h) = (screen.width_in_pixels, screen.height_in_pixels);
    let reply = conn
        .get_image(ImageFormat::Z_PIXMAP, screen.root, 0, 0, w, h, !0)
        .map_err(|e| format!("Ekran görüntüsü istenemedi: {e}"))?
        .reply()
        .map_err(|e| format!("Ekran görüntüsü alınamadı: {e}"))?;
    if reply.depth != 24 && reply.depth != 32 {
        return Err(format!("Desteklenmeyen renk derinliği: {} bit", reply.depth));
    }
    let (wu, hu) = (w as usize, h as usize);
    let stride = reply.data.len() / hu.max(1);
    if stride < wu * 4 {
        return Err("Beklenmeyen ekran görüntüsü biçimi.".into());
    }
    let lsb = setup.image_byte_order == ImageOrder::LSB_FIRST;
    let mut rgba = Vec::with_capacity(wu * hu * 4);
    for row in reply.data.chunks_exact(stride).take(hu) {
        for px in row[..wu * 4].chunks_exact(4) {
            // 32 bit piksel: LSB sırada B,G,R,X; MSB sırada X,R,G,B
            if lsb {
                rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
            } else {
                rgba.extend_from_slice(&[px[1], px[2], px[3], 255]);
            }
        }
    }
    Ok((w as u32, h as u32, rgba))
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
pub fn capture_screen_rgba() -> Result<(u32, u32, Vec<u8>), String> {
    Err("Bu işletim sisteminde uzak masaüstü desteklenmiyor.".into())
}

#[cfg(windows)]
fn hidden(prog: &str, args: &[&str]) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = Command::new(prog).args(args).creation_flags(CREATE_NO_WINDOW).spawn();
}

/// Programı pencere açmadan çalıştırır ve bitmesini bekler; başarılı mı?
#[cfg(windows)]
pub fn hidden_status(prog: &str, args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    Command::new(prog).args(args).creation_flags(CREATE_NO_WINDOW).status().is_ok_and(|s| s.success())
}

#[cfg(not(windows))]
fn hidden(prog: &str, args: &[&str]) {
    let _ = Command::new(prog).args(args).spawn();
}

pub fn power(a: PowerAction) {
    #[cfg(windows)]
    match a {
        PowerAction::Shutdown => hidden("shutdown", &["/s", "/f", "/t", "0"]),
        PowerAction::Restart => hidden("shutdown", &["/r", "/f", "/t", "0"]),
        PowerAction::Logoff => hidden("shutdown", &["/l", "/f"]),
    }
    #[cfg(not(windows))]
    match a {
        PowerAction::Shutdown => hidden("systemctl", &["poweroff"]),
        PowerAction::Restart => hidden("systemctl", &["reboot"]),
        PowerAction::Logoff => {
            let user = std::env::var("USER").unwrap_or_default();
            hidden("loginctl", &["terminate-user", &user]);
        }
    }
}

/// 1 dakika sonra kapanma (kullanıcıya sistem uyarısı gösterilir).
pub fn scheduled_shutdown() {
    #[cfg(windows)]
    hidden("shutdown", &["/s", "/t", "60", "/c", "Lab Kilit: Bilgisayar 1 dakika içinde kapanacak."]);
    #[cfg(not(windows))]
    hidden("shutdown", &["-h", "+1", "Lab Kilit: Bilgisayar 1 dakika içinde kapanacak."]);
}

/// Öğretmenin gönderdiği programı / web adresini açar.
pub fn run_command(cmd: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // "start" ile açılınca program kendi penceresinde açılır, cmd penceresi görünmez.
        let _ = Command::new("cmd")
            .raw_arg(format!("/C start \"\" {cmd}"))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(not(windows))]
    {
        if cmd.starts_with("http://") || cmd.starts_with("https://") {
            let _ = Command::new("xdg-open").arg(cmd).spawn();
        } else {
            let _ = Command::new("sh").arg("-c").arg(cmd).spawn();
        }
    }
}

/// Görev Yöneticisini açar/kapatır (yalnızca Windows, kullanıcı politikası).
pub fn set_task_manager(enabled: bool) {
    #[cfg(windows)]
    {
        const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Policies\System";
        if enabled {
            hidden("reg", &["delete", KEY, "/v", "DisableTaskMgr", "/f"]);
        } else {
            hidden("reg", &["add", KEY, "/v", "DisableTaskMgr", "/t", "REG_DWORD", "/d", "1", "/f"]);
        }
    }
    #[cfg(not(windows))]
    let _ = enabled;
}

/// Takılı USB belleklerdeki anahtar dosyalarının SHA-256 özetlerini döndürür.
pub fn scan_usb_tokens() -> Vec<String> {
    let disks = Disks::new_with_refreshed_list();
    let mut out = Vec::new();
    for d in disks.list() {
        let mount = d.mount_point();
        let m = mount.to_string_lossy();
        let candidate = d.is_removable() || m.starts_with("/media") || m.starts_with("/run/media") || m.starts_with("/Volumes");
        if !candidate {
            continue;
        }
        let path = mount.join(USB_KEY_FILE);
        if let Ok(meta) = std::fs::metadata(&path) {
            if meta.len() > 4096 {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&path) {
                out.push(sha256_hex(text.trim().as_bytes()));
            }
        }
    }
    out
}

fn norm(name: &str) -> String {
    let n = name.trim().to_lowercase();
    n.strip_suffix(".exe").map(str::to_string).unwrap_or(n)
}

/// Engellenen programları kapatır, kapatılanların adlarını döndürür.
pub fn kill_blocked(sys: &mut System, blocked: &[String]) -> Vec<String> {
    if blocked.is_empty() {
        return Vec::new();
    }
    let list: Vec<String> = blocked.iter().map(|b| norm(b)).filter(|b| !b.is_empty()).collect();
    sys.refresh_processes(ProcessesToUpdate::All, true);
    let me = std::process::id();
    let mut killed = Vec::new();
    for (pid, p) in sys.processes() {
        if pid.as_u32() == me {
            continue;
        }
        let name = p.name().to_string_lossy().to_string();
        if list.contains(&norm(&name)) && p.kill() {
            killed.push(name);
        }
    }
    killed.sort();
    killed.dedup();
    killed
}

/// Oturum açılışında otomatik başlatmayı ayarlar.
pub fn install_autostart() {
    let exe = std::env::current_exe().unwrap_or_default();
    #[cfg(windows)]
    {
        let status = Command::new("reg")
            .args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "LabKilit",
                "/t",
                "REG_SZ",
                "/d",
                &format!("\"{}\"", exe.display()),
                "/f",
            ])
            .status();
        println!("Otomatik başlatma eklendi: {:?}", status.map(|s| s.success()));
    }
    #[cfg(not(windows))]
    {
        let dir = dirs_autostart();
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("lab-kilit.desktop");
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=Lab Kilit\nExec=\"{}\"\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        );
        match std::fs::write(&file, text) {
            Ok(_) => println!("Otomatik başlatma eklendi: {}", file.display()),
            Err(e) => println!("Eklenemedi: {e}"),
        }
    }
}

pub fn uninstall_autostart() {
    #[cfg(windows)]
    {
        let _ = Command::new("reg")
            .args(["delete", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "LabKilit", "/f"])
            .status();
        set_task_manager(true);
    }
    #[cfg(not(windows))]
    {
        let _ = std::fs::remove_file(dirs_autostart().join("lab-kilit.desktop"));
    }
    println!("Otomatik başlatma kaldırıldı.");
}

#[cfg(not(windows))]
fn dirs_autostart() -> std::path::PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config"))
        .join("autostart")
}

/// İşletim sisteminin ekran klavyesini açar (dokunmatik ekranda kod alanına dokunulunca).
/// Windows: Ekran Klavyesi (osk.exe; kilit ekranının üstünde açılabilir). Linux: Onboard (açıksa
/// gösterilir), yoksa kurulu ilk ekran klavyesi; GNOME'da ekran klavyesi ayarı da açılır.
pub fn show_screen_keyboard() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
        // 32 bit program 64 bit Windows'ta System32 yerine SysWOW64'ü görür; osk.exe orada yoktur.
        let path = [format!(r"{windir}\Sysnative\osk.exe"), format!(r"{windir}\System32\osk.exe")]
            .into_iter()
            .find(|p| std::path::Path::new(p).is_file())
            .unwrap_or_else(|| "osk.exe".into());
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (verb, file) = (wide("open"), wide(&path));
        // osk.exe "uiAccess" ister: CreateProcess ile değil ShellExecute ile başlatılmalı.
        unsafe {
            ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL);
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::process::{Command, Stdio};
        let quiet = |c: &mut Command| c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
        let running = |name: &str| quiet(Command::new("pgrep").args(["-x", name]));
        let exists = |name: &str| {
            let check = format!("command -v {name}");
            quiet(Command::new("sh").args(["-c", check.as_str()]))
        };
        if std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_uppercase().contains("GNOME") {
            let _ = quiet(Command::new("gsettings").args(["set", "org.gnome.desktop.a11y.applications", "screen-keyboard-enabled", "true"]));
        }
        if exists("onboard") {
            // Kilit ekranı her zaman üstte; Onboard'un da üstte kalması istenir (ayar yoksa yok sayılır).
            let _ = quiet(Command::new("gsettings").args(["set", "org.onboard.window", "force-to-top", "true"]));
            if running("onboard") {
                let _ = quiet(Command::new("dbus-send").args([
                    "--type=method_call",
                    "--dest=org.onboard.Onboard",
                    "/org/onboard/Onboard/Keyboard",
                    "org.onboard.Onboard.Keyboard.Show",
                ]));
            } else {
                let _ = Command::new("onboard").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
            }
            return;
        }
        for k in ["eta-keyboard", "florence", "matchbox-keyboard", "xvkbd"] {
            if exists(k) {
                if !running(k) {
                    let _ = Command::new(k).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
                }
                return;
            }
        }
    }
}

/// Kilit ekranı açıkken Windows tuşu, Alt+Tab, Alt+F4, Alt+Esc, Ctrl+Esc tuşlarını engeller.
/// (Ctrl+Alt+Del işletim sistemi tarafından engellenemez; bunun için Görev Yöneticisi
/// kapatılır ve kilit ekranı kapatılırsa ajan tarafından hemen yeniden açılır.)
#[cfg(windows)]
pub mod kbhook {
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_APPS, VK_CONTROL, VK_ESCAPE, VK_F4, VK_LWIN, VK_RWIN, VK_TAB,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
        HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, MSG, WH_KEYBOARD_LL,
    };

    unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 {
            let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
            let vk = kb.vkCode;
            let alt = (kb.flags & LLKHF_ALTDOWN) != 0;
            let ctrl = GetAsyncKeyState(VK_CONTROL as i32) < 0;
            let block = vk == VK_LWIN as u32
                || vk == VK_RWIN as u32
                || vk == VK_APPS as u32
                || (alt && (vk == VK_TAB as u32 || vk == VK_ESCAPE as u32 || vk == VK_F4 as u32))
                || (ctrl && vk == VK_ESCAPE as u32);
            if block {
                return 1;
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
    }

    pub fn install() {
        std::thread::spawn(|| unsafe {
            let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), std::ptr::null_mut(), 0);
            if hook.is_null() {
                return;
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            UnhookWindowsHookEx(hook);
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn jpeg_is_scaled_down() {
        let (w, h) = (400u32, 200u32);
        let rgba = vec![128u8; (w * h * 4) as usize];
        let jpeg = super::encode_jpeg(w, h, rgba, 100, 70).unwrap();
        let img = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((img.width(), img.height()), (100, 50));
        assert!(super::encode_jpeg(w, h, vec![0; 10], 100, 70).is_err());
    }
}
