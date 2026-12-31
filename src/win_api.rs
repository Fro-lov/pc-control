use image::ImageEncoder;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io::Cursor;
use std::net::UdpSocket;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{GlobalFree, BOOL, HWND, LPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateBitmap, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, SRCCOPY,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};
use windows_sys::Win32::System::Shutdown::LockWorkStation;
use windows_sys::Win32::UI::Shell::{ShellExecuteW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};

#[link(name = "shell32")]
extern "system" {
    fn SHGetFileInfoW(
        pszPath: *const u16,
        dwFileAttributes: u32,
        psfi: *mut SHFILEINFOW,
        cbFileInfo: u32,
        uFlags: u32,
    ) -> usize;
}
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, EnumWindows, GetIconInfo, GetSystemMetrics,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, LoadIconW,
    PostMessageW, HICON, HWND_BROADCAST, ICONINFO, IDI_APPLICATION, SC_MONITORPOWER,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOWNORMAL,
    WM_SYSCOMMAND,
};

pub const CREATE_NO_WINDOW: u32 = 0x08000000;
const CF_UNICODETEXT: u32 = 13;

#[derive(Debug, Clone, Serialize)]
pub struct GpuInfo {
    pub name: String,
    pub temp_c: Option<i32>,
    pub load_pct: Option<i32>,
    pub vram_used_mb: Option<i32>,
    pub vram_total_mb: Option<i32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WindowItem {
    pub pid: u32,
    pub title: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct StartAppItem {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct StartTileGroup {
    pub name: String,
    pub tiles: Vec<StartAppItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StartAppsPayload {
    pub pinned: Vec<StartTileGroup>,
    pub all: Vec<StartAppItem>,
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

pub struct RouterNetInfo {
    pub lan_ip: String,
    pub gateway_ip: Option<String>,
    pub mac_addr: Option<String>,
    pub extra_ips: Vec<String>,
}

fn is_private_lan(ip: &str) -> bool {
    if ip.starts_with("192.168.") || ip.starts_with("10.") {
        return true;
    }
    if let Some(rest) = ip.strip_prefix("172.") {
        if let Some(second) = rest.split('.').next().and_then(|s| s.parse::<u8>().ok()) {
            return (16..=31).contains(&second);
        }
    }
    false
}

pub fn get_router_net_info() -> RouterNetInfo {
    let mut lan_ip = String::new();
    let mut gateway_ip = None;
    let mut mac_addr = None;
    let mut all_ips = Vec::new();

    let ps = concat!(
        "$cfgs = Get-NetIPConfiguration -ErrorAction SilentlyContinue | Where-Object { $_.IPv4DefaultGateway -and $_.IPv4Address }; ",
        "foreach ($c in $cfgs) { ",
        "  $ip = ($c.IPv4Address | Select-Object -First 1 -ExpandProperty IPAddress); ",
        "  $gw = ($c.IPv4DefaultGateway | Select-Object -First 1 -ExpandProperty NextHop); ",
        "  $mac = ($c.NetAdapter.MacAddress); ",
        "  if ($ip) { Write-Output \"GW|$ip|$gw|$mac\" } ",
        "}; ",
        "Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object { $_.IPAddress -notmatch '^(127\\.|169\\.254\\.)' } | ForEach-Object { Write-Output \"IP|$($_.IPAddress)\" }"
    );

    if let Ok(out) = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                let parts: Vec<&str> = line.trim().split('|').collect();
                if parts.first() == Some(&"GW") && parts.len() >= 4 {
                    let ip = parts[1].trim().to_string();
                    let gw = parts[2].trim().to_string();
                    let mac = parts[3].trim().to_string();
                    if is_private_lan(&ip) && lan_ip.is_empty() {
                        lan_ip = ip;
                        if !gw.is_empty() {
                            gateway_ip = Some(gw);
                        }
                        if !mac.is_empty() {
                            mac_addr = Some(mac);
                        }
                    }
                } else if parts.first() == Some(&"IP") && parts.len() >= 2 {
                    let ip = parts[1].trim().to_string();
                    if !ip.is_empty() && !all_ips.contains(&ip) {
                        all_ips.push(ip);
                    }
                }
            }
        }
    }

    if lan_ip.is_empty() {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
            if sock.connect("8.8.8.8:80").is_ok() {
                if let Ok(addr) = sock.local_addr() {
                    let s = addr.ip().to_string();
                    if !s.starts_with("127.") {
                        lan_ip = s;
                    }
                }
            }
        }
    }

    if lan_ip.is_empty() {
        lan_ip = all_ips
            .iter()
            .find(|ip| is_private_lan(ip))
            .cloned()
            .or_else(|| all_ips.first().cloned())
            .unwrap_or_else(|| "127.0.0.1".to_string());
    }

    let extra_ips: Vec<String> = all_ips.into_iter().filter(|ip| ip != &lan_ip).collect();
    RouterNetInfo {
        lan_ip,
        gateway_ip,
        mac_addr,
        extra_ips,
    }
}

pub fn enable_dpi_awareness() {
    #[link(name = "user32")]
    extern "system" {
        fn SetProcessDPIAware() -> i32;
    }
    unsafe {
        SetProcessDPIAware();
    }
}

pub fn query_nvidia_gpu() -> Option<GpuInfo> {
    static HAS_NVIDIA_SMI: OnceLock<bool> = OnceLock::new();
    if HAS_NVIDIA_SMI.get() == Some(&false) {
        return None;
    }
    let res = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,temperature.gpu,utilization.gpu,memory.used,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let out = match res {
        Ok(o) => {
            let _ = HAS_NVIDIA_SMI.set(true);
            o
        }
        Err(_) => {
            let _ = HAS_NVIDIA_SMI.set(false);
            return None;
        }
    };
    if !out.status.success() {
        return None;
    }
    let line = String::from_utf8_lossy(&out.stdout).lines().next()?.trim().to_string();
    let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
    if parts.len() < 5 {
        return None;
    }
    Some(GpuInfo {
        name: parts[0].to_string(),
        temp_c: parts[1].parse().ok(),
        load_pct: parts[2].parse().ok(),
        vram_used_mb: parts[3].parse().ok(),
        vram_total_mb: parts[4].parse().ok(),
    })
}

pub fn capture_screen(fmt: &str) -> Result<(Vec<u8>, &'static str), String> {
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if w <= 0 || h <= 0 {
            return Err("Экран недоступен (возможно, выключен монитор или экран заблокирован)".into());
        }

        let hdc_screen = GetDC(std::ptr::null_mut());
        if hdc_screen.is_null() {
            return Err("Не удалось получить контекст экрана".into());
        }
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        let hbmp = CreateCompatibleBitmap(hdc_screen, w, h);
        if hdc_mem.is_null() || hbmp.is_null() {
            if !hbmp.is_null() {
                DeleteObject(hbmp);
            }
            if !hdc_mem.is_null() {
                DeleteDC(hdc_mem);
            }
            ReleaseDC(std::ptr::null_mut(), hdc_screen);
            return Err("Ошибка создания буфера экрана".into());
        }

        let old = SelectObject(hdc_mem, hbmp);
        let ok = BitBlt(hdc_mem, 0, 0, w, h, hdc_screen, x, y, SRCCOPY);
        SelectObject(hdc_mem, old);

        let mut buf = vec![0u8; (w * h * 4) as usize];
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let lines = if ok != 0 {
            GetDIBits(hdc_mem, hbmp, 0, h as u32, buf.as_mut_ptr() as *mut _, &mut bmi, DIB_RGB_COLORS)
        } else {
            0
        };

        DeleteObject(hbmp);
        DeleteDC(hdc_mem);
        ReleaseDC(std::ptr::null_mut(), hdc_screen);

        if lines == 0 {
            return Err("Захват экрана заблокирован (экран блокировки или UAC)".into());
        }

        // Convert BGRA -> RGBA
        for px in buf.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }

        let mut out = Cursor::new(Vec::new());
        if fmt == "png" {
            let enc = image::codecs::png::PngEncoder::new(&mut out);
            enc.write_image(&buf, w as u32, h as u32, image::ExtendedColorType::Rgba8)
                .map_err(|e| e.to_string())?;
            Ok((out.into_inner(), "image/png"))
        } else {
            // RGB for JPEG
            let mut rgb = Vec::with_capacity((w * h * 3) as usize);
            for px in buf.chunks_exact(4) {
                rgb.extend_from_slice(&px[..3]);
            }
            let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
            enc.write_image(&rgb, w as u32, h as u32, image::ExtendedColorType::Rgb8)
                .map_err(|e| e.to_string())?;
            Ok((out.into_inner(), "image/jpeg"))
        }
    }
}

pub fn get_clipboard_text() -> String {
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return String::new();
        }
        let mut res = String::new();
        let h = GetClipboardData(CF_UNICODETEXT);
        if !h.is_null() {
            let p = GlobalLock(h) as *const u16;
            if !p.is_null() {
                let mut len = 0usize;
                while *p.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(p, len);
                res = String::from_utf16_lossy(slice);
                GlobalUnlock(h);
            }
        }
        CloseClipboard();
        res
    }
}

pub fn set_clipboard_text(text: &str) -> bool {
    let wide = to_wide(text);
    let bytes_len = wide.len() * 2;
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes_len);
        if h.is_null() {
            return false;
        }
        let p = GlobalLock(h) as *mut u16;
        if p.is_null() {
            GlobalFree(h);
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
        GlobalUnlock(h);

        if OpenClipboard(std::ptr::null_mut()) == 0 {
            GlobalFree(h);
            return false;
        }
        EmptyClipboard();
        let res = SetClipboardData(CF_UNICODETEXT, h);
        CloseClipboard();
        if res.is_null() {
            GlobalFree(h);
            return false;
        }
        true
    }
}

pub fn enum_visible_windows() -> (Vec<WindowItem>, HashSet<u32>) {
    struct Ctx {
        items: Vec<WindowItem>,
        pids: HashSet<u32>,
    }

    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd) != 0 {
            let len = GetWindowTextLengthW(hwnd);
            if len > 0 {
                let mut buf = vec![0u16; (len + 1) as usize];
                let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
                if copied > 0 {
                    let title = String::from_utf16_lossy(&buf[..copied as usize]).trim().to_string();
                    let low = title.to_lowercase();
                    if !title.is_empty()
                        && low != "program manager"
                        && low != "windows input experience"
                        && low != "settings"
                        && low != "параметры"
                    {
                        let mut pid: u32 = 0;
                        GetWindowThreadProcessId(hwnd, &mut pid);
                        let ctx = &mut *(lparam as *mut Ctx);
                        ctx.pids.insert(pid);
                        ctx.items.push(WindowItem { pid, title });
                    }
                }
            }
        }
        1
    }

    let mut ctx = Ctx {
        items: Vec::new(),
        pids: HashSet::new(),
    };
    unsafe {
        EnumWindows(Some(callback), &mut ctx as *mut Ctx as LPARAM);
    }
    (ctx.items, ctx.pids)
}

pub fn extract_icon_png(path: &str) -> Option<Vec<u8>> {
    if path.starts_with("\\\\") || path.starts_with("//") {
        return None;
    }
    let p = Path::new(path);
    if !p.is_absolute() {
        return None;
    }
    let ext = p.extension()?.to_string_lossy().to_lowercase();
    if !matches!(ext.as_str(), "lnk" | "url" | "exe") || !p.is_file() {
        return None;
    }

    let wide = to_wide(path);
    unsafe {
        let mut shfi: SHFILEINFOW = std::mem::zeroed();
        let res = SHGetFileInfoW(
            wide.as_ptr(),
            0,
            &mut shfi,
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if res == 0 || shfi.hIcon.is_null() {
            return None;
        }
        let hicon = shfi.hIcon;
        let mut ii: ICONINFO = std::mem::zeroed();
        let mut png = None;
        if GetIconInfo(hicon, &mut ii) != 0 {
            if !ii.hbmColor.is_null() {
                let (w, h) = (32i32, 32i32);
                let hdc = GetDC(std::ptr::null_mut());
                let mut bmi: BITMAPINFO = std::mem::zeroed();
                bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                bmi.bmiHeader.biWidth = w;
                bmi.bmiHeader.biHeight = -h;
                bmi.bmiHeader.biPlanes = 1;
                bmi.bmiHeader.biBitCount = 32;
                bmi.bmiHeader.biCompression = BI_RGB;
                let mut buf = vec![0u8; (w * h * 4) as usize];
                let lines = GetDIBits(
                    hdc,
                    ii.hbmColor,
                    0,
                    h as u32,
                    buf.as_mut_ptr() as *mut _,
                    &mut bmi,
                    DIB_RGB_COLORS,
                );
                ReleaseDC(std::ptr::null_mut(), hdc);
                if lines > 0 {
                    for px in buf.chunks_exact_mut(4) {
                        px.swap(0, 2);
                    }
                    let mut out = Cursor::new(Vec::new());
                    let enc = image::codecs::png::PngEncoder::new(&mut out);
                    if enc
                        .write_image(&buf, w as u32, h as u32, image::ExtendedColorType::Rgba8)
                        .is_ok()
                    {
                        png = Some(out.into_inner());
                    }
                }
            }
            if !ii.hbmColor.is_null() {
                DeleteObject(ii.hbmColor);
            }
            if !ii.hbmMask.is_null() {
                DeleteObject(ii.hbmMask);
            }
        }
        DestroyIcon(hicon);
        png
    }
}

pub fn start_menu_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(pd) = std::env::var("ProgramData") {
        roots.push(PathBuf::from(pd).join("Microsoft\\Windows\\Start Menu"));
    }
    if let Ok(ad) = std::env::var("AppData") {
        roots.push(PathBuf::from(ad).join("Microsoft\\Windows\\Start Menu"));
    }
    roots
}

fn expand_win_env(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' {
            if let Some(end_rel) = chars[i + 1..].iter().position(|&c| c == '%') {
                let var_name: String = chars[i + 1..i + 1 + end_rel].iter().collect();
                if !var_name.is_empty() {
                    if let Ok(val) = std::env::var(&var_name) {
                        out.push_str(&val);
                        i += end_rel + 2;
                        continue;
                    }
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

pub fn collect_start_apps() -> StartAppsPayload {
    let mut pinned = Vec::new();
    let tmp = std::env::temp_dir().join("pc_ctrl_start_layout.xml");
    let tmp_str = tmp.to_string_lossy().to_string();
    if Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!("Export-StartLayout -Path '{}'", tmp_str.replace('\'', "''")),
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
    {
        if let Ok(xml) = std::fs::read_to_string(&tmp) {
            // Simple, fast tag scanner for <start:Group Name="..."> and DesktopApplicationLinkPath="..."
            let mut cur_group: Option<(String, Vec<(i32, i32, StartAppItem)>)> = None;
            for line in xml.lines() {
                let t = line.trim();
                if t.contains("Group ") && t.contains("Name=") {
                    let gname = extract_attr(t, "Name").unwrap_or_default();
                    let label = if gname.trim().is_empty() {
                        "Закреплённые".to_string()
                    } else {
                        gname
                    };
                    cur_group = Some((label, Vec::new()));
                } else if t.contains("DesktopApplicationTile") {
                    if let Some((_, ref mut tiles)) = cur_group {
                        if let Some(raw_link) = extract_attr(t, "DesktopApplicationLinkPath") {
                            let expanded = expand_win_env(&raw_link);
                            let p = Path::new(&expanded);
                            if p.is_file() {
                                let name = p
                                    .file_stem()
                                    .map(|s| s.to_string_lossy().to_string())
                                    .unwrap_or_default();
                                let row: i32 = extract_attr(t, "Row").and_then(|v| v.parse().ok()).unwrap_or(0);
                                let col: i32 = extract_attr(t, "Column").and_then(|v| v.parse().ok()).unwrap_or(0);
                                tiles.push((
                                    row,
                                    col,
                                    StartAppItem {
                                        name,
                                        path: expanded,
                                    },
                                ));
                            }
                        }
                    }
                } else if t.contains("</start:Group>") {
                    if let Some((gname, mut tiles)) = cur_group.take() {
                        if !tiles.is_empty() {
                            tiles.sort_by_key(|x| (x.0, x.1));
                            pinned.push(StartTileGroup {
                                name: gname,
                                tiles: tiles.into_iter().map(|x| x.2).collect(),
                            });
                        }
                    }
                }
            }
        }
        let _ = std::fs::remove_file(&tmp);
    }

    let mut seen: HashMap<String, StartAppItem> = HashMap::new();
    for root in start_menu_roots() {
        walk_shortcuts(&root, &mut seen);
    }
    let mut all: Vec<StartAppItem> = seen.into_values().collect();
    all.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    StartAppsPayload { pinned, all }
}

fn extract_attr(line: &str, attr: &str) -> Option<String> {
    let needle = format!("{}=\"", attr);
    let start = line.find(&needle)? + needle.len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    Some(
        rest[..end]
            .replace("&amp;", "&")
            .replace("&quot;", "\"")
            .replace("&lt;", "<")
            .replace("&gt;", ">"),
    )
}

fn walk_shortcuts(dir: &Path, seen: &mut HashMap<String, StartAppItem>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            walk_shortcuts(&p, seen);
        } else if p.is_file() {
            let fname = entry.file_name().to_string_lossy().to_string();
            let low = fname.to_lowercase();
            if !(low.ends_with(".lnk") || low.ends_with(".url")) {
                continue;
            }
            if ["uninstall", "удалить", "readme", "help", "manual", "website", "справка"]
                .iter()
                .any(|w| low.contains(w))
            {
                continue;
            }
            let title = p
                .file_stem()
                .map(|s| s.to_string_lossy().trim().to_string())
                .unwrap_or_default();
            if !title.is_empty() {
                seen.entry(title.to_lowercase()).or_insert_with(|| StartAppItem {
                    name: title,
                    path: p.to_string_lossy().to_string(),
                });
            }
        }
    }
}

pub fn launch_shortcut(path: &str) -> Result<String, String> {
    let p = Path::new(path);
    let canon = std::fs::canonicalize(p).map_err(|_| "Ярлык не найден".to_string())?;
    let canon_low = canon.to_string_lossy().to_lowercase();
    let allowed = start_menu_roots().into_iter().any(|r| {
        std::fs::canonicalize(r)
            .map(|cr| canon.starts_with(&cr))
            .unwrap_or(false)
    });
    if !allowed || !(canon_low.ends_with(".lnk") || canon_low.ends_with(".url")) {
        return Err("Запрещённый путь ярлыка".into());
    }

    let op = to_wide("open");
    let file = to_wide(&canon.to_string_lossy());
    unsafe {
        let h = ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL as i32,
        );
        if (h as isize) <= 32 {
            return Err("Не удалось запустить приложение".into());
        }
    }
    let name = p
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "приложение".into());
    Ok(format!("Запущено: {}", name))
}

pub fn lock_workstation() {
    unsafe {
        LockWorkStation();
    }
}

pub fn monitor_off() {
    unsafe {
        PostMessageW(HWND_BROADCAST, WM_SYSCOMMAND, SC_MONITORPOWER as usize, 2);
    }
}

pub fn monitor_on() {
    #[link(name = "user32")]
    extern "system" {
        fn mouse_event(dwFlags: u32, dx: i32, dy: i32, dwData: u32, dwExtraInfo: usize);
    }
    unsafe {
        PostMessageW(HWND_BROADCAST, WM_SYSCOMMAND, SC_MONITORPOWER as usize, -1);
        // MOUSEEVENTF_MOVE = 0x0001 (0-pixel move wakes display from standby)
        mouse_event(0x0001, 0, 0, 0, 0);
    }
}

pub fn open_url_in_browser(url: &str) {
    let op = to_wide("open");
    let target = to_wide(url);
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL as i32,
        );
    }
}

pub fn is_autostart_enabled() -> bool {
    let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let val_name = to_wide("PcControl");
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) != 0 {
            return false;
        }
        let res = RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        RegCloseKey(hkey);
        res == 0
    }
}

pub fn set_autostart(enable: bool) -> bool {
    let subkey = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let val_name = to_wide("PcControl");
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_SET_VALUE, &mut hkey) != 0 {
            return false;
        }
        let ok = if enable {
            let exe = std::env::current_exe()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            if exe.is_empty() {
                false
            } else {
                let cmd = format!("\"{}\" --silent", exe);
                let wide = to_wide(&cmd);
                RegSetValueExW(
                    hkey,
                    val_name.as_ptr(),
                    0,
                    REG_SZ,
                    wide.as_ptr() as *const u8,
                    (wide.len() * 2) as u32,
                ) == 0
            }
        } else {
            let res = RegDeleteValueW(hkey, val_name.as_ptr());
            res == 0 || res == 2 // ERROR_FILE_NOT_FOUND
        };
        RegCloseKey(hkey);
        ok
    }
}

pub fn default_app_icon_png() -> Vec<u8> {
    include_bytes!("../assets/icon_192.png").to_vec()
}

pub fn load_tray_icon_hicon() -> HICON {
    let bytes = include_bytes!("../assets/icon_192.png");
    if let Ok(dyn_img) = image::load_from_memory(bytes) {
        let rgba = dyn_img
            .resize_exact(32, 32, image::imageops::FilterType::Lanczos3)
            .to_rgba8();
        let (w, h) = (32i32, 32i32);
        let mut bgra = rgba.into_raw();
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        unsafe {
            let hbm_color = CreateBitmap(w, h, 1, 32, bgra.as_ptr() as *const _);
            let mask_bytes = vec![0u8; (w * h / 8) as usize];
            let hbm_mask = CreateBitmap(w, h, 1, 1, mask_bytes.as_ptr() as *const _);
            if !hbm_color.is_null() && !hbm_mask.is_null() {
                let ii = ICONINFO {
                    fIcon: 1,
                    xHotspot: 0,
                    yHotspot: 0,
                    hbmMask: hbm_mask,
                    hbmColor: hbm_color,
                };
                let hicon = CreateIconIndirect(&ii);
                DeleteObject(hbm_color);
                DeleteObject(hbm_mask);
                if !hicon.is_null() {
                    return hicon;
                }
            } else {
                if !hbm_color.is_null() {
                    DeleteObject(hbm_color);
                }
                if !hbm_mask.is_null() {
                    DeleteObject(hbm_mask);
                }
            }
        }
    }
    unsafe { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) }
}
