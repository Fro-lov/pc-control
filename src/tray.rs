use crate::config::{generate_token, save_config, SharedState};
use crate::win_api::{is_autostart_enabled, load_tray_icon_hicon, open_url_in_browser, set_autostart};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, OnceLock};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetCursorPos, GetMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    TrackPopupMenu, TranslateMessage, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, WM_APP, WM_COMMAND, WM_DESTROY, WM_LBUTTONDBLCLK,
    WM_RBUTTONUP, WNDCLASSW,
};

const WM_TRAYICON: u32 = WM_APP + 1;
const WM_POWERBROADCAST: u32 = 0x0218;
const PBT_POWERSETTINGCHANGE: usize = 0x8013;
const ID_QR: usize = 1001;
const ID_TOGGLE: usize = 1002;
const ID_AUTOSTART: usize = 1003;
const ID_ROTATE: usize = 1004;
const ID_EXIT: usize = 1005;

// GUID_CONSOLE_DISPLAY_STATE {6FE69556-704A-47A0-8F24-C28D936FDA47} in little-endian bytes
const GUID_CONSOLE_DISPLAY_STATE: [u8; 16] = [
    0x56, 0x95, 0xE6, 0x6F, 0x4A, 0x70, 0xA0, 0x47,
    0x8F, 0x24, 0xC2, 0x8D, 0x93, 0x6F, 0xDA, 0x47,
];

#[repr(C)]
struct PowerBroadcastSetting {
    power_setting: [u8; 16],
    data_length: u32,
    data: [u8; 4],
}

#[link(name = "user32")]
extern "system" {
    fn RegisterPowerSettingNotification(
        hRecipient: HWND,
        PowerSettingGuid: *const u8,
        Flags: u32,
    ) -> *mut core::ffi::c_void;
}

static TRAY_STATE: OnceLock<Arc<SharedState>> = OnceLock::new();
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_wide_slice(dst: &mut [u16], text: &str) {
    dst.fill(0);
    let w = wide(text);
    let n = w.len().min(dst.len().saturating_sub(1));
    dst[..n].copy_from_slice(&w[..n]);
}

pub fn show_balloon(title: &str, msg: &str) {
    let raw = TRAY_HWND.load(Ordering::Relaxed);
    if raw == 0 {
        return;
    }
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = raw as HWND;
        nid.uID = 1;
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = NIIF_INFO;
        copy_wide_slice(&mut nid.szInfoTitle, title);
        copy_wide_slice(&mut nid.szInfo, msg);
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAYICON => {
            let ev = (lparam & 0xFFFF) as u32;
            if ev == WM_RBUTTONUP {
                show_menu(hwnd);
            } else if ev == WM_LBUTTONDBLCLK {
                open_qr_page();
            }
            0
        }
        WM_COMMAND => {
            let id = wparam & 0xFFFF;
            match id {
                ID_QR => open_qr_page(),
                ID_TOGGLE => {
                    if let Some(st) = TRAY_STATE.get() {
                        if let Ok(mut cfg) = st.cfg.lock() {
                            cfg.enabled = !cfg.enabled;
                            save_config(&cfg);
                        }
                    }
                }
                ID_AUTOSTART => {
                    let cur = is_autostart_enabled();
                    set_autostart(!cur);
                }
                ID_ROTATE => {
                    if let Some(st) = TRAY_STATE.get() {
                        if let Ok(mut cfg) = st.cfg.lock() {
                            cfg.token = generate_token();
                            save_config(&cfg);
                        }
                        open_qr_page();
                    }
                }
                ID_EXIT => {
                    remove_tray_icon(hwnd);
                    PostQuitMessage(0);
                    std::process::exit(0);
                }
                _ => {}
            }
            0
        }
        WM_POWERBROADCAST => {
            if wparam == PBT_POWERSETTINGCHANGE && lparam != 0 {
                let pbs = &*(lparam as *const PowerBroadcastSetting);
                if pbs.power_setting == GUID_CONSOLE_DISPLAY_STATE && pbs.data_length >= 1 {
                    let is_on = pbs.data[0] != 0;
                    if let Some(st) = TRAY_STATE.get() {
                        st.monitor_on.store(is_on, Ordering::Relaxed);
                    }
                }
            }
            1
        }
        WM_DESTROY => {
            remove_tray_icon(hwnd);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn open_qr_page() {
    if let Some(st) = TRAY_STATE.get() {
        let port = st.active_port.load(Ordering::Relaxed);
        open_url_in_browser(&format!("http://127.0.0.1:{}/qr", port));
    }
}

unsafe fn show_menu(hwnd: HWND) {
    let hmenu = CreatePopupMenu();
    if hmenu.is_null() {
        return;
    }
    let enabled = TRAY_STATE
        .get()
        .and_then(|s| s.cfg.lock().ok().map(|c| c.enabled))
        .unwrap_or(true);
    let autostart = is_autostart_enabled();

    let t_qr = wide("Подключить телефон (QR-код)...");
    let t_toggle = wide("Веб-пульт включён");
    let t_autostart = wide("Автозапуск вместе с Windows");
    let t_rotate = wide("Сбросить общий токен");
    let t_exit = wide("Выход");

    AppendMenuW(hmenu, MF_STRING, ID_QR, t_qr.as_ptr());
    AppendMenuW(
        hmenu,
        MF_STRING | if enabled { MF_CHECKED } else { MF_UNCHECKED },
        ID_TOGGLE,
        t_toggle.as_ptr(),
    );
    AppendMenuW(
        hmenu,
        MF_STRING | if autostart { MF_CHECKED } else { MF_UNCHECKED },
        ID_AUTOSTART,
        t_autostart.as_ptr(),
    );
    AppendMenuW(hmenu, MF_STRING, ID_ROTATE, t_rotate.as_ptr());
    AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());
    AppendMenuW(hmenu, MF_STRING, ID_EXIT, t_exit.as_ptr());

    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    TrackPopupMenu(hmenu, TPM_LEFTALIGN | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, std::ptr::null());
    DestroyMenu(hmenu);
}

unsafe fn remove_tray_icon(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    Shell_NotifyIconW(NIM_DELETE, &nid);
}

pub fn run_tray_loop(state: Arc<SharedState>, startup_msg: &str) {
    let _ = TRAY_STATE.set(state);
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let tray_hicon = load_tray_icon_hicon();
        let cls_name = wide("PcControlTrayClass");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: tray_hicon,
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            0,
            cls_name.as_ptr(),
            wide("PC Control").as_ptr(),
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
        TRAY_HWND.store(hwnd as isize, Ordering::Relaxed);
        RegisterPowerSettingNotification(hwnd, GUID_CONSOLE_DISPLAY_STATE.as_ptr(), 0);

        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAYICON;
        nid.hIcon = tray_hicon;
        copy_wide_slice(&mut nid.szTip, "PC Control — локальный пульт");
        Shell_NotifyIconW(NIM_ADD, &nid);

        show_balloon("PC Control", startup_msg);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
