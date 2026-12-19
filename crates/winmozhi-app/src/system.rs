use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Write};
use std::panic;
use std::thread;
use winmozhi_core::app_data_dir;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, RECT,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_MAINWINDOW,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
    INFINITE,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, SetForegroundWindow, SetWindowPos, ShowWindow, SystemParametersInfoW,
    SPI_GETWORKAREA, SWP_FRAMECHANGED, SWP_NOZORDER, SW_HIDE, SW_MINIMIZE, SW_RESTORE,
    SW_SHOWNORMAL, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};
use windows::core::{w, PCWSTR};
use windows_registry::CURRENT_USER;

static EMBEDDED_ICON: &[u8] = include_bytes!("../../../assets/WindowIcon.ico");
const RUN_KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const STARTUP_VALUE_NAME: &str = "WinmozhiStartup";
const WM_NCLBUTTONDOWN: u32 = 0x00A1;
const HTCAPTION: usize = 2;

pub fn install_panic_hook() {
    panic::set_hook(Box::new(|info| {
        let log_dir = app_data_dir().join("Logs");
        let _ = fs::create_dir_all(&log_dir);
        let log_file = log_dir.join("crash.log");
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_file) {
            let _ = writeln!(f, "PANIC: {info}");
        }
    }));
}

pub struct SingleInstanceGuard {
    mutex: HANDLE,
    wakeup_event: HANDLE,
}

impl SingleInstanceGuard {
    /// Acquires the single-instance mutex. If another instance is already running,
    /// signals it to wake up its Settings window and returns `None`.
    pub fn acquire_or_wake_existing<F>(on_wake: F) -> Option<Self>
    where
        F: Fn() + Send + 'static,
    {
        unsafe {
            let Ok(mutex) = CreateMutexW(None, true, w!("Local\\Winmozhi_Main_Instance")) else {
                return None;
            };
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(mutex);
                if let Ok(ev) = OpenEventW(
                    EVENT_MODIFY_STATE,
                    false,
                    w!("Local\\Winmozhi_Wakeup_Event"),
                ) {
                    let _ = SetEvent(ev);
                    let _ = CloseHandle(ev);
                }
                return None;
            }

            let Ok(wakeup_event) = CreateEventW(None, false, false, w!("Local\\Winmozhi_Wakeup_Event"))
            else {
                return Some(Self {
                    mutex,
                    wakeup_event: HANDLE::default(),
                });
            };

            let raw_ev = wakeup_event.0 as usize;
            thread::Builder::new()
                .name("winmozhi-wakeup".to_string())
                .spawn(move || {
                    let handle = HANDLE(raw_ev as *mut _);
                    loop {
                        let res = WaitForSingleObject(handle, INFINITE);
                        if res.0 != 0 {
                            break;
                        }
                        on_wake();
                    }
                })
                .ok();

            Some(Self {
                mutex,
                wakeup_event,
            })
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.wakeup_event.0.is_null() {
                let _ = CloseHandle(self.wakeup_event);
            }
            if !self.mutex.0.is_null() {
                let _ = CloseHandle(self.mutex);
            }
        }
    }
}

pub fn is_run_at_startup() -> bool {
    let Ok(key) = CURRENT_USER.open(RUN_KEY_PATH) else {
        return false;
    };
    key.get_string(STARTUP_VALUE_NAME).is_ok()
}

pub fn set_run_at_startup(enable: bool) {
    let Ok(key) = CURRENT_USER.create(RUN_KEY_PATH) else {
        return;
    };
    if enable {
        if let Ok(exe) = std::env::current_exe() {
            let cmd = format!("\"{}\"", exe.display());
            let _ = key.set_string(STARTUP_VALUE_NAME, cmd);
        }
    } else {
        let _ = key.remove_value(STARTUP_VALUE_NAME);
    }
}

pub fn open_url(url: &str) {
    let wide: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn decode_app_icon_rgba() -> (Vec<u8>, u32, u32) {
    if let Ok(dir) = ico::IconDir::read(Cursor::new(EMBEDDED_ICON)) {
        // Pick an entry near 32..=128 px for crisp tray + UI logo
        let chosen = dir
            .entries()
            .iter()
            .max_by_key(|e| {
                let w = e.width();
                if w == 64 {
                    1000
                } else if w == 48 {
                    900
                } else {
                    w
                }
            });

        if let Some(entry) = chosen {
            if let Ok(img) = entry.decode() {
                return (img.rgba_data().to_vec(), img.width(), img.height());
            }
        }
    }

    // Fallback 32x32 accent square if decoding fails
    let mut rgba = Vec::with_capacity(32 * 32 * 4);
    for _ in 0..(32 * 32) {
        rgba.extend_from_slice(&[0, 120, 212, 255]);
    }
    (rgba, 32, 32)
}

pub fn load_tray_icon() -> tray_icon::Icon {
    let (rgba, w, h) = decode_app_icon_rgba();
    tray_icon::Icon::from_rgba(rgba, w, h).expect("Invalid icon RGBA")
}

pub fn parse_rgb(hex: &str, fallback: (i32, i32, i32)) -> (i32, i32, i32) {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 6 {
        if let Ok(v) = u32::from_str_radix(s, 16) {
            return (
                ((v >> 16) & 0xFF) as i32,
                ((v >> 8) & 0xFF) as i32,
                (v & 0xFF) as i32,
            );
        }
    }
    fallback
}

pub fn rgb_to_hex(r: i32, g: i32, b: i32) -> String {
    format!(
        "#{:02X}{:02X}{:02X}",
        r.clamp(0, 255),
        g.clamp(0, 255),
        b.clamp(0, 255)
    )
}

pub fn is_system_dark_mode() -> bool {
    let Ok(key) =
        CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
    else {
        return true;
    };
    key.get_u32("AppsUseLightTheme").unwrap_or(0) == 0
}

/// Applies Win11 Mica, rounded corners, dark/light mode, and centers 480x760.
/// Returns `true` if Windows 11 Mica (`DWMWA_SYSTEMBACKDROP_TYPE`) is active.
pub fn configure_settings_window(window: &slint::Window) -> bool {
    let mut mica_ok = false;
    if let Ok(wh) = window.window_handle().window_handle() {
        if let RawWindowHandle::Win32(h) = wh.as_raw() {
            let hwnd = HWND(h.hwnd.get() as *mut _);
            unsafe {
                let mut work = RECT::default();
                if SystemParametersInfoW(
                    SPI_GETWORKAREA,
                    0,
                    Some(&mut work as *mut _ as *mut _),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                )
                .is_ok()
                {
                    let scale = window.scale_factor() as f32;
                    let w = (480.0 * scale).round() as i32;
                    let h = (760.0 * scale).round() as i32;
                    let x = work.left + ((work.right - work.left) - w) / 2;
                    let y = work.top + ((work.bottom - work.top) - h) / 2;
                    let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_FRAMECHANGED);
                }

                let round = DWMWCP_ROUND.0;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &round as *const _ as *const _,
                    std::mem::size_of::<i32>() as u32,
                );

                let dark: i32 = if is_system_dark_mode() { 1 } else { 0 };
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    &dark as *const _ as *const _,
                    std::mem::size_of::<i32>() as u32,
                );

                let margins = MARGINS {
                    cxLeftWidth: -1,
                    cxRightWidth: -1,
                    cyTopHeight: -1,
                    cyBottomHeight: -1,
                };
                let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

                let backdrop = DWMSBT_MAINWINDOW.0;
                mica_ok = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    &backdrop as *const _ as *const _,
                    std::mem::size_of::<i32>() as u32,
                )
                .is_ok();
            }
        }
    }
    mica_ok
}

pub fn bring_slint_window_to_front(window: &slint::Window) -> bool {
    let mica = configure_settings_window(window);
    if let Ok(wh) = window.window_handle().window_handle() {
        if let RawWindowHandle::Win32(h) = wh.as_raw() {
            let hwnd = HWND(h.hwnd.get() as *mut _);
            unsafe {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }
    mica
}

pub fn drag_window(window: &slint::Window) {
    if let Ok(wh) = window.window_handle().window_handle() {
        if let RawWindowHandle::Win32(h) = wh.as_raw() {
            let hwnd = HWND(h.hwnd.get() as *mut _);
            unsafe {
                let _ = ReleaseCapture();
                SendMessageW(
                    hwnd,
                    WM_NCLBUTTONDOWN,
                    Some(windows::Win32::Foundation::WPARAM(HTCAPTION)),
                    Some(windows::Win32::Foundation::LPARAM(0)),
                );
            }
        }
    }
}

pub fn minimize_window(window: &slint::Window) {
    if let Ok(wh) = window.window_handle().window_handle() {
        if let RawWindowHandle::Win32(h) = wh.as_raw() {
            let hwnd = HWND(h.hwnd.get() as *mut _);
            unsafe {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
            }
        }
    }
}

pub fn hide_window(window: &slint::Window) {
    if let Ok(wh) = window.window_handle().window_handle() {
        if let RawWindowHandle::Win32(h) = wh.as_raw() {
            let hwnd = HWND(h.hwnd.get() as *mut _);
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }
}

pub fn rgb_to_hsv(r: i32, g: i32, b: i32) -> (f32, f32, f32) {
    let rf = r.clamp(0, 255) as f32 / 255.0;
    let gf = g.clamp(0, 255) as f32 / 255.0;
    let bf = b.clamp(0, 255) as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let d = max - min;

    let h = if d < 1e-6 {
        0.0
    } else if (max - rf).abs() < 1e-6 {
        60.0 * (((gf - bf) / d).rem_euclid(6.0))
    } else if (max - gf).abs() < 1e-6 {
        60.0 * (((bf - rf) / d) + 2.0)
    } else {
        60.0 * (((rf - gf) / d) + 4.0)
    };
    let s = if max < 1e-6 { 0.0 } else { d / max };
    (h, s, max)
}

pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (i32, i32, i32) {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (rf, gf, bf) = match h {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (
        ((rf + m) * 255.0).round() as i32,
        ((gf + m) * 255.0).round() as i32,
        ((bf + m) * 255.0).round() as i32,
    )
}