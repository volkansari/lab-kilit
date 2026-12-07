//! Windows bildirim alanı (görev çubuğunun sağ altı) simgesi: Lab Kilit'in çalıştığını gösterir.
//! Üzerine gelince bağlantı durumu görünür; sağ tıklama menüsünde durum ve "öğretmene dosya gönder"
//! vardır. Öğrencinin programı kapatabileceği bir "Çıkış" seçeneği bilerek yoktur.

use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW, GetCursorPos,
    GetMessageW, GetSystemMetrics, LoadIconW, LoadImageW, PostMessageW, RegisterClassW, RegisterWindowMessageW,
    SetForegroundWindow, SetTimer, TrackPopupMenu, TranslateMessage, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR,
    MF_SEPARATOR, MF_STRING, MSG, SM_CXSMICON, SM_CYSMICON, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP,
    WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_NULL, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
};

/// Simgenin davranışı (ajan sağlar).
pub struct Tray {
    /// Üzerine gelince görünen metin (en fazla 127 karakter)
    pub tooltip: Box<dyn Fn() -> String + Send + Sync>,
    /// "Durum" (ve simgeye çift tıklama)
    pub on_status: Box<dyn Fn() + Send + Sync>,
    /// "Öğretmene dosya gönder"
    pub on_send: Box<dyn Fn() + Send + Sync>,
}

static TRAY: OnceLock<Tray> = OnceLock::new();
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

const WM_TRAY: u32 = WM_APP + 1;
const ID_STATUS: usize = 1;
const ID_SEND: usize = 2;
const TIMER_ID: usize = 1;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Üzerine gelince görünen metin (NOTIFYICONDATAW paketlenmiş bir yapı: alan değerle atanır).
fn tip_buf(text: &str) -> [u16; 128] {
    let mut buf = [0u16; 128];
    for (d, s) in buf.iter_mut().zip(text.encode_utf16().take(127)) {
        *d = s;
    }
    buf
}

unsafe fn notify(hwnd: HWND, op: u32) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    let hinst = GetModuleHandleW(std::ptr::null());
    // Programa gömülü simge (kaynak kimliği 1); yoksa Windows'un varsayılan simgesi.
    let icon = LoadImageW(hinst, 1 as *const u16, IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_DEFAULTCOLOR);
    nid.hIcon = if icon.is_null() { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) } else { icon };
    let tip = TRAY.get().map(|t| (t.tooltip)()).unwrap_or_else(|| "Lab Kilit".into());
    nid.szTip = tip_buf(&tip);
    Shell_NotifyIconW(op, &nid);
}

unsafe fn show_menu(hwnd: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let status = wide("ℹ Lab Kilit durumu");
    let send = wide("📁 Öğretmene dosya gönder");
    AppendMenuW(menu, MF_STRING, ID_STATUS, status.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    AppendMenuW(menu, MF_STRING, ID_SEND, send.as_ptr());
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    // Menü, dışına tıklanınca kapansın diye pencere öne alınır (Windows'un bilinen kuralı).
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, std::ptr::null());
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
    if let Some(t) = TRAY.get() {
        match cmd as usize {
            ID_STATUS => (t.on_status)(),
            ID_SEND => (t.on_send)(),
            _ => {}
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            match (lparam & 0xffff) as u32 {
                WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd),
                WM_LBUTTONDBLCLK => {
                    if let Some(t) = TRAY.get() {
                        (t.on_status)();
                    }
                }
                _ => {}
            }
            0
        }
        WM_TIMER => {
            notify(hwnd, NIM_MODIFY);
            0
        }
        // Explorer yeniden başladıysa simge yeniden eklenir.
        m if Some(&m) == TASKBAR_CREATED.get() => {
            notify(hwnd, NIM_ADD);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Simgeyi ayrı bir iş parçacığında oluşturur ve mesaj döngüsünü çalıştırır.
pub fn start(tray: Tray) {
    if TRAY.set(tray).is_err() {
        return;
    }
    std::thread::spawn(|| unsafe {
        let class = wide("LabKilitTray");
        let hinst = GetModuleHandleW(std::ptr::null());
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = hinst;
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        let _ = TASKBAR_CREATED.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
        // Görünmeyen pencere: yalnızca simgenin mesajlarını alır (hiç gösterilmez).
        let title = wide("Lab Kilit");
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            eprintln!("[lab-istemci] Bildirim alanı simgesi oluşturulamadı");
            return;
        }
        // Oturum açılırken görev çubuğu henüz hazır olmayabilir: birkaç kez denenir.
        for _ in 0..30 {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = 1;
            Shell_NotifyIconW(NIM_DELETE, &nid);
            notify(hwnd, NIM_ADD);
            let mut probe: NOTIFYICONDATAW = std::mem::zeroed();
            probe.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            probe.hWnd = hwnd;
            probe.uID = 1;
            if Shell_NotifyIconW(NIM_MODIFY, &probe) != 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
        // Durum metni 5 saniyede bir yenilenir.
        SetTimer(hwnd, TIMER_ID, 5000, None);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
}
