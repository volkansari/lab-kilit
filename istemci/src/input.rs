//! Uzaktan kontrol: yönetim panelinden gelen fare ve klavye olaylarını bu bilgisayarda uygular.
//! - Windows: SendInput (yazı, klavye düzeninden bağımsız Unicode olarak gönderilir)
//! - Linux X11: XTEST eklentisi (klavye düzeninde olmayan karakterler için boş bir tuş kodu
//!   geçici olarak o karaktere atanır)
//! - Wayland: programların başka pencerelere girdi göndermesine izin verilmez.

use std::sync::mpsc;
use std::sync::OnceLock;

use lab_common::protocol::{MouseButton, RemoteInput};

static TX: OnceLock<mpsc::Sender<RemoteInput>> = OnceLock::new();

/// Olayı sıraya koyar; olaylar ayrı bir iş parçacığında sırayla uygulanır.
pub fn send(ev: RemoteInput) {
    let tx = TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<RemoteInput>();
        std::thread::spawn(move || {
            let mut inj = match imp::Injector::new() {
                Ok(i) => i,
                Err(e) => {
                    eprintln!("[lab-istemci] Uzaktan kontrol kullanılamıyor: {e}");
                    for _ in rx {}
                    return;
                }
            };
            for ev in rx {
                inj.handle(ev);
            }
        });
        tx
    });
    let _ = tx.send(ev);
}

/// Bu oturumda uzaktan kontrol kullanılamıyorsa nedeni.
#[cfg(windows)]
pub fn unavailable() -> Option<String> {
    None
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn unavailable() -> Option<String> {
    crate::platform::is_wayland()
        .then(|| "Wayland oturumunda uzaktan kontrol yapılamaz; öğrenci bilgisayarını X11 oturumuna geçirin.".to_string())
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
pub fn unavailable() -> Option<String> {
    Some("Bu işletim sisteminde uzaktan kontrol desteklenmiyor.".into())
}

/// Değiştirici tuşlar (basılış sırası; bırakılırken ters sırada).
fn modifiers(ctrl: bool, shift: bool, alt: bool, meta: bool) -> Vec<&'static str> {
    let mut m = Vec::new();
    if ctrl {
        m.push("Control");
    }
    if shift {
        m.push("Shift");
    }
    if alt {
        m.push("Alt");
    }
    if meta {
        m.push("Super");
    }
    m
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    pub struct Injector;

    fn mouse(flags: u32, dx: i32, dy: i32, data: i32) -> INPUT {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
        }
    }

    fn key(vk: u16, scan: u16, flags: u32) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
        }
    }

    fn send(inputs: &[INPUT]) {
        if inputs.is_empty() {
            return;
        }
        unsafe {
            SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);
        }
    }

    /// Tuş adı -> (sanal tuş kodu, genişletilmiş tuş mu)
    fn vk_of(name: &str) -> Option<(u16, bool)> {
        let n = name.as_bytes();
        if n.len() == 1 && (n[0].is_ascii_uppercase() || n[0].is_ascii_digit()) {
            return Some((n[0] as u16, false));
        }
        if let Some(f) = name.strip_prefix('F').and_then(|f| f.parse::<u16>().ok()) {
            if (1..=12).contains(&f) {
                return Some((VK_F1 + f - 1, false));
            }
        }
        Some(match name {
            "Enter" => (VK_RETURN, false),
            "Tab" => (VK_TAB, false),
            "Backspace" => (VK_BACK, false),
            "Escape" => (VK_ESCAPE, false),
            "Space" => (VK_SPACE, false),
            "Delete" => (VK_DELETE, true),
            "Insert" => (VK_INSERT, true),
            "Home" => (VK_HOME, true),
            "End" => (VK_END, true),
            "PageUp" => (VK_PRIOR, true),
            "PageDown" => (VK_NEXT, true),
            "Left" => (VK_LEFT, true),
            "Right" => (VK_RIGHT, true),
            "Up" => (VK_UP, true),
            "Down" => (VK_DOWN, true),
            "Super" => (VK_LWIN, true),
            "Menu" => (VK_APPS, true),
            "Control" => (VK_CONTROL, false),
            "Shift" => (VK_SHIFT, false),
            "Alt" => (VK_MENU, false),
            _ => return None,
        })
    }

    impl Injector {
        pub fn new() -> Result<Self, String> {
            Ok(Self)
        }

        pub fn handle(&mut self, ev: RemoteInput) {
            // Mutlak konum: birincil ekran 0..65535
            let abs = |x: f32, y: f32| ((x.clamp(0.0, 1.0) * 65535.0) as i32, (y.clamp(0.0, 1.0) * 65535.0) as i32);
            match ev {
                RemoteInput::Move { x, y } => {
                    let (dx, dy) = abs(x, y);
                    send(&[mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE, dx, dy, 0)]);
                }
                RemoteInput::Button { x, y, button, down } => {
                    let (dx, dy) = abs(x, y);
                    let flag = match (button, down) {
                        (MouseButton::Left, true) => MOUSEEVENTF_LEFTDOWN,
                        (MouseButton::Left, false) => MOUSEEVENTF_LEFTUP,
                        (MouseButton::Right, true) => MOUSEEVENTF_RIGHTDOWN,
                        (MouseButton::Right, false) => MOUSEEVENTF_RIGHTUP,
                        (MouseButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
                        (MouseButton::Middle, false) => MOUSEEVENTF_MIDDLEUP,
                    };
                    send(&[mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE, dx, dy, 0), mouse(flag, 0, 0, 0)]);
                }
                RemoteInput::Scroll { dx, dy } => {
                    let mut v = Vec::new();
                    if dy != 0 {
                        v.push(mouse(MOUSEEVENTF_WHEEL, 0, 0, dy * 120));
                    }
                    if dx != 0 {
                        v.push(mouse(MOUSEEVENTF_HWHEEL, 0, 0, dx * 120));
                    }
                    send(&v);
                }
                RemoteInput::Key { key: name, ctrl, shift, alt, meta } => {
                    let Some((vk, ext)) = vk_of(&name) else { return };
                    let mods: Vec<(u16, bool)> = modifiers(ctrl, shift, alt, meta).into_iter().filter_map(vk_of).collect();
                    let flag = |e: bool| if e { KEYEVENTF_EXTENDEDKEY } else { 0 };
                    let mut v = Vec::new();
                    for &(m, e) in &mods {
                        v.push(key(m, 0, flag(e)));
                    }
                    v.push(key(vk, 0, flag(ext)));
                    v.push(key(vk, 0, flag(ext) | KEYEVENTF_KEYUP));
                    for &(m, e) in mods.iter().rev() {
                        v.push(key(m, 0, flag(e) | KEYEVENTF_KEYUP));
                    }
                    send(&v);
                }
                RemoteInput::Text(text) => {
                    let mut v = Vec::new();
                    for unit in text.encode_utf16() {
                        if unit == '\n' as u16 || unit == '\r' as u16 {
                            v.push(key(VK_RETURN, 0, 0));
                            v.push(key(VK_RETURN, 0, KEYEVENTF_KEYUP));
                            continue;
                        }
                        v.push(key(0, unit, KEYEVENTF_UNICODE));
                        v.push(key(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
                    }
                    send(&v);
                }
            }
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod imp {
    use super::*;
    use std::collections::HashMap;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{self, ConnectionExt as _};
    use x11rb::protocol::xtest::ConnectionExt as _;
    use x11rb::rust_connection::RustConnection;

    pub struct Injector {
        conn: RustConnection,
        root: xproto::Window,
        width: u16,
        height: u16,
        min_keycode: u8,
        max_keycode: u8,
        /// Klavye düzeninde olmayan karakterler için atanmış boş tuş kodları
        spare: HashMap<u32, u8>,
        spare_order: Vec<u8>,
    }

    /// Tuş adı -> X11 tuş simgesi (keysym)
    fn keysym_of(name: &str) -> Option<u32> {
        let n = name.as_bytes();
        if n.len() == 1 && n[0].is_ascii_uppercase() {
            return Some(n[0].to_ascii_lowercase() as u32);
        }
        if n.len() == 1 && n[0].is_ascii_digit() {
            return Some(n[0] as u32);
        }
        if let Some(f) = name.strip_prefix('F').and_then(|f| f.parse::<u32>().ok()) {
            if (1..=12).contains(&f) {
                return Some(0xffbe + f - 1);
            }
        }
        Some(match name {
            "Enter" => 0xff0d,
            "Tab" => 0xff09,
            "Backspace" => 0xff08,
            "Escape" => 0xff1b,
            "Space" => 0x20,
            "Delete" => 0xffff,
            "Insert" => 0xff63,
            "Home" => 0xff50,
            "End" => 0xff57,
            "PageUp" => 0xff55,
            "PageDown" => 0xff56,
            "Left" => 0xff51,
            "Up" => 0xff52,
            "Right" => 0xff53,
            "Down" => 0xff54,
            "Super" => 0xffeb,
            "Menu" => 0xff67,
            "Control" => 0xffe3,
            "Shift" => 0xffe1,
            "Alt" => 0xffe9,
            _ => return None,
        })
    }

    /// Karakter -> X11 tuş simgesi (Latin-1 doğrudan, Türkçe harflerin eski simgeleri, diğerleri Unicode)
    pub(super) fn keysym_of_char(c: char) -> u32 {
        let cp = c as u32;
        match c {
            '\n' | '\r' => 0xff0d,
            '\t' => 0xff09,
            _ if (0x20..=0x7e).contains(&cp) || (0xa0..=0xff).contains(&cp) => cp,
            _ => 0x0100_0000 + cp,
        }
    }

    /// Türkçe klavye düzenlerinde bu harfler eski (Latin-2/3) simgelerle tanımlıdır.
    fn legacy_keysym(c: char) -> Option<u32> {
        Some(match c {
            'ı' => 0x2b9,
            'İ' => 0x2a9,
            'ğ' => 0x2bb,
            'Ğ' => 0x2ab,
            'ş' => 0x1ba,
            'Ş' => 0x1aa,
            _ => return None,
        })
    }

    impl Injector {
        pub fn new() -> Result<Self, String> {
            if crate::platform::is_wayland() {
                return Err("Wayland oturumu".into());
            }
            let (conn, screen_num) = x11rb::connect(None).map_err(|e| format!("X11 ekranına bağlanılamadı: {e}"))?;
            conn.xtest_get_version(2, 2)
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| format!("XTEST eklentisi yok: {e}"))?;
            let setup = conn.setup();
            let screen = setup.roots.get(screen_num).ok_or("X11 ekranı bulunamadı")?;
            let (root, width, height) = (screen.root, screen.width_in_pixels, screen.height_in_pixels);
            let (min_keycode, max_keycode) = (setup.min_keycode, setup.max_keycode);
            Ok(Self { conn, root, width, height, min_keycode, max_keycode, spare: HashMap::new(), spare_order: Vec::new() })
        }

        fn fake(&self, kind: u8, detail: u8, x: i16, y: i16) {
            let _ = self.conn.xtest_fake_input(kind, detail, 0, self.root, x, y, 0);
        }

        fn flush(&self) {
            let _ = self.conn.flush();
            // Sunucunun olayları işlediğinden emin ol (tuş eşlemesi değişikliklerinden önce).
            let _ = self.conn.get_input_focus().map(|c| c.reply());
        }

        fn pos(&self, x: f32, y: f32) -> (i16, i16) {
            ((x.clamp(0.0, 1.0) * (self.width.saturating_sub(1)) as f32) as i16, (y.clamp(0.0, 1.0) * (self.height.saturating_sub(1)) as f32) as i16)
        }

        /// Geçerli tuş eşlemesi: (simgeler, tuş başına simge sayısı)
        fn mapping(&self) -> Option<(Vec<u32>, usize)> {
            let count = self.max_keycode.saturating_sub(self.min_keycode).saturating_add(1);
            let r = self.conn.get_keyboard_mapping(self.min_keycode, count).ok()?.reply().ok()?;
            Some((r.keysyms, r.keysyms_per_keycode.max(1) as usize))
        }

        /// Simge için (tuş kodu, Shift gerekir mi). Yalnızca ilk iki sütun (düz / Shift) aranır.
        fn find(&self, map: &(Vec<u32>, usize), sym: u32) -> Option<(u8, bool)> {
            let (syms, per) = map;
            for (i, chunk) in syms.chunks(*per).enumerate() {
                let code = self.min_keycode as usize + i;
                if code > 255 {
                    break;
                }
                if chunk.first() == Some(&sym) {
                    return Some((code as u8, false));
                }
                if chunk.get(1) == Some(&sym) {
                    return Some((code as u8, true));
                }
            }
            None
        }

        /// Klavye düzeninde olmayan simgeyi boş bir tuş koduna atar.
        fn spare_for(&mut self, map: &(Vec<u32>, usize), sym: u32) -> Option<u8> {
            if let Some(&code) = self.spare.get(&sym) {
                return Some(code);
            }
            let (syms, per) = map;
            let mine: Vec<u8> = self.spare.values().copied().collect();
            let free = syms
                .chunks(*per)
                .enumerate()
                .rev()
                .map(|(i, c)| (self.min_keycode as usize + i, c))
                .find(|(code, c)| *code <= 255 && !mine.contains(&(*code as u8)) && c.iter().all(|&s| s == 0))
                .map(|(code, _)| code as u8);
            let code = match free {
                Some(c) => c,
                None => {
                    // Boş tuş kalmadıysa en eski atanmışı yeniden kullan.
                    let c = *self.spare_order.first()?;
                    self.spare_order.remove(0);
                    self.spare.retain(|_, v| *v != c);
                    c
                }
            };
            let list = vec![sym; *per];
            let _ = self.conn.change_keyboard_mapping(1, code, *per as u8, &list);
            self.flush();
            self.spare.insert(sym, code);
            self.spare_order.push(code);
            Some(code)
        }

        fn tap(&self, code: u8, shift: Option<u8>) {
            if let Some(s) = shift {
                self.fake(xproto::KEY_PRESS_EVENT, s, 0, 0);
            }
            self.fake(xproto::KEY_PRESS_EVENT, code, 0, 0);
            self.fake(xproto::KEY_RELEASE_EVENT, code, 0, 0);
            if let Some(s) = shift {
                self.fake(xproto::KEY_RELEASE_EVENT, s, 0, 0);
            }
        }

        fn type_char(&mut self, map: &(Vec<u32>, usize), c: char) {
            let shift = self.find(map, 0xffe1).map(|(k, _)| k);
            let sym = keysym_of_char(c);
            let found = self.find(map, sym).or_else(|| legacy_keysym(c).and_then(|s| self.find(map, s)));
            match found {
                Some((code, needs_shift)) => self.tap(code, if needs_shift { shift } else { None }),
                None => {
                    if let Some(code) = self.spare_for(map, sym) {
                        self.tap(code, None);
                    }
                }
            }
        }

        pub fn handle(&mut self, ev: RemoteInput) {
            match ev {
                RemoteInput::Move { x, y } => {
                    let (px, py) = self.pos(x, y);
                    self.fake(xproto::MOTION_NOTIFY_EVENT, 0, px, py);
                }
                RemoteInput::Button { x, y, button, down } => {
                    let (px, py) = self.pos(x, y);
                    self.fake(xproto::MOTION_NOTIFY_EVENT, 0, px, py);
                    let b = match button {
                        MouseButton::Left => 1,
                        MouseButton::Middle => 2,
                        MouseButton::Right => 3,
                    };
                    let kind = if down { xproto::BUTTON_PRESS_EVENT } else { xproto::BUTTON_RELEASE_EVENT };
                    self.fake(kind, b, 0, 0);
                }
                RemoteInput::Scroll { dx, dy } => {
                    // 4/5: yukarı/aşağı, 6/7: sol/sağ
                    let mut clicks = Vec::new();
                    let b = if dy > 0 { 4 } else { 5 };
                    clicks.extend(std::iter::repeat_n(b, dy.unsigned_abs().min(20) as usize));
                    let b = if dx > 0 { 7 } else { 6 };
                    clicks.extend(std::iter::repeat_n(b, dx.unsigned_abs().min(20) as usize));
                    for b in clicks {
                        self.fake(xproto::BUTTON_PRESS_EVENT, b, 0, 0);
                        self.fake(xproto::BUTTON_RELEASE_EVENT, b, 0, 0);
                    }
                }
                RemoteInput::Key { key, ctrl, shift, alt, meta } => {
                    let Some(map) = self.mapping() else { return };
                    let Some((code, _)) = keysym_of(&key).and_then(|s| self.find(&map, s)) else { return };
                    let mods: Vec<u8> = modifiers(ctrl, shift, alt, meta)
                        .into_iter()
                        .filter_map(|m| keysym_of(m).and_then(|s| self.find(&map, s)).map(|(k, _)| k))
                        .collect();
                    for &m in &mods {
                        self.fake(xproto::KEY_PRESS_EVENT, m, 0, 0);
                    }
                    self.tap(code, None);
                    for &m in mods.iter().rev() {
                        self.fake(xproto::KEY_RELEASE_EVENT, m, 0, 0);
                    }
                }
                RemoteInput::Text(text) => {
                    let Some(map) = self.mapping() else { return };
                    for c in text.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')) {
                        self.type_char(&map, c);
                        // Atanan tuş kodunun uygulamalara ulaşması için olayları sırayla gönder.
                        self.flush();
                    }
                }
            }
            let _ = self.conn.flush();
        }
    }
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
mod imp {
    use super::*;
    pub struct Injector;
    impl Injector {
        pub fn new() -> Result<Self, String> {
            Err("Bu işletim sisteminde uzaktan kontrol desteklenmiyor.".into())
        }
        pub fn handle(&mut self, _ev: RemoteInput) {}
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn modifier_order() {
        assert_eq!(super::modifiers(true, true, false, false), vec!["Control", "Shift"]);
        assert!(super::modifiers(false, false, false, false).is_empty());
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn keysyms() {
        assert_eq!(super::imp::keysym_of_char('a'), 0x61);
        assert_eq!(super::imp::keysym_of_char('ö'), 0xf6);
        assert_eq!(super::imp::keysym_of_char('ş'), 0x0100_015f);
        assert_eq!(super::imp::keysym_of_char('\n'), 0xff0d);
    }
}
