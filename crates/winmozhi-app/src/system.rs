use std::fs::{self, OpenOptions};
use std::io::Write;
use std::panic;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};
use winmozhi_core::app_data_dir;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, GetCurrentProcessId, OpenEventW, SetEvent, WaitForSingleObject,
    EVENT_MODIFY_STATE, INFINITE,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, EnumWindows, GetClassNameW, GetCursorPos, GetWindowLongPtrW,
    GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW,
    RegisterClassExW, SetWindowLongPtrW, SetWindowPos, GWL_STYLE, HWND_MESSAGE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNORMAL, WM_APP, WNDCLASSEXW,
    WS_MAXIMIZEBOX, WS_THICKFRAME,
};
use windows::core::{w, BOOL, PCWSTR};
use windows_registry::CURRENT_USER;

static EMBEDDED_ICON: &[u8] = include_bytes!("../../../assets/WindowIcon.ico");
const RUN_KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const STARTUP_VALUE_NAME: &str = "WinmozhiStartup";

// A visually blank title, shared with the settings window lookup.
pub const SETTINGS_WINDOW_TITLE: &str = "\u{200B}";

pub const WM_APP_WAKE_SETTINGS: u32 = WM_APP + 10;
pub const WM_APP_HOOK_TOGGLED: u32 = WM_APP + 11;

// Bounded local diagnostics, never uploaded. No typing content or periodic sampling.
pub fn lifecycle_log(message: std::fmt::Arguments<'_>) {
    let log_dir = app_data_dir().join("Logs");
    let _ = fs::create_dir_all(&log_dir);
    let log_file = log_dir.join("lifecycle.log");
    if fs::metadata(&log_file).is_ok_and(|m| m.len() > 128 * 1024) {
        let _ = fs::rename(&log_file, log_dir.join("lifecycle.previous.log"));
        // Windows rename may refuse to overwrite a previous file.
        if fs::metadata(&log_file).is_ok_and(|m| m.len() > 128 * 1024) {
            let _ = fs::remove_file(&log_file);
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_file) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let _ = writeln!(f, "{now} pid={} {message}", std::process::id());
    }
}

pub fn install_panic_hook() {
    panic::set_hook(Box::new(|info| {
        let log_dir = app_data_dir().join("Logs");
        let _ = fs::create_dir_all(&log_dir);
        let log_file = log_dir.join("crash.log");
        if fs::metadata(&log_file).is_ok_and(|m| m.len() > 128 * 1024) {
            let _ = fs::remove_file(&log_file);
        }
        // Location and thread name only: do not log a panic payload that might
        // contain a word being typed or other private data.
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_file) {
            let thread = thread::current();
            let _ = writeln!(f, "PANIC pid={} thread={:?} location={:?}",
                std::process::id(), thread.name(), info.location());
        }
    }));
}

/// Ensures `%LOCALAPPDATA%\Winmozhi\WindowIcon.ico` exists on disk for NotifyIcon & WindowVisuals.
pub fn ensure_icon_file() -> PathBuf {
    let target = app_data_dir().join("WindowIcon.ico");
    let needs_write = match fs::metadata(&target) {
        Ok(m) => m.len() != EMBEDDED_ICON.len() as u64,
        Err(_) => true,
    };
    if needs_write {
        let _ = fs::write(&target, EMBEDDED_ICON);
    }
    target
}

pub struct SingleInstanceGuard {
    mutex: HANDLE,
    wakeup_event: HANDLE,
    stop: Arc<AtomicBool>,
    waiter: Option<JoinHandle<()>>,
}

impl SingleInstanceGuard {
    /// Checks single instance. If already running, signals existing instance and returns `None`.
    pub fn acquire_or_wake_existing(msg_hwnd: Arc<AtomicIsize>) -> Option<Self> {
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

            let Ok(wakeup_event) =
                CreateEventW(None, false, false, w!("Local\\Winmozhi_Wakeup_Event"))
            else {
                return Some(Self {
                    mutex,
                    wakeup_event: HANDLE::default(),
                    stop: Arc::new(AtomicBool::new(false)),
                    waiter: None,
                });
            };

            let raw_ev = wakeup_event.0 as usize;
            let stop = Arc::new(AtomicBool::new(false));
            let stop_thread = Arc::clone(&stop);
            let waiter = thread::Builder::new()
                .name("winmozhi-wakeup".to_string())
                .spawn(move || {
                    let handle = HANDLE(raw_ev as *mut _);
                    loop {
                        let res = WaitForSingleObject(handle, INFINITE);
                        if res.0 != 0 || stop_thread.load(Ordering::Acquire) {
                            break;
                        }
                        let raw_hwnd = msg_hwnd.load(Ordering::SeqCst);
                        if raw_hwnd != 0 {
                            let _ = PostMessageW(
                                Some(HWND(raw_hwnd as *mut _)),
                                WM_APP_WAKE_SETTINGS,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                })
                .ok();

            Some(Self {
                mutex,
                wakeup_event,
                stop,
                waiter,
            })
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.wakeup_event.0.is_null() {
                // Closing a handle while another thread is waiting on it is undefined.
                self.stop.store(true, Ordering::Release);
                let _ = SetEvent(self.wakeup_event);
                if let Some(waiter) = self.waiter.take() { let _ = waiter.join(); }
                let _ = CloseHandle(self.wakeup_event);
            }
            if !self.mutex.0.is_null() {
                let _ = CloseHandle(self.mutex);
            }
        }
    }
}

/// Hidden message-only window created on the WinUI UI thread so background threads
/// can wake `WinmozhiApp` instantaneously via `PostMessageW`.
pub struct UiBridgeWindow {
    pub hwnd: HWND,
}

impl UiBridgeWindow {
    pub fn create(wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT) -> Self {
        unsafe {
            let hinstance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let class_name = w!("WinmozhiUiBridgeClass");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinstance,
                lpszClassName: class_name,
                ..Default::default()
            };
            RegisterClassExW(&wc);

            let hwnd = CreateWindowExW(
                Default::default(),
                class_name,
                w!("WinmozhiBridge"),
                Default::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinstance),
                None,
            )
            .expect("Failed to create UI bridge window");

            Self { hwnd }
        }
    }
}

impl Drop for UiBridgeWindow {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.0.is_null() {
                let _ = DestroyWindow(self.hwnd);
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
            let cmd = format!("\"{}\" --background", exe.display());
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

pub fn parse_color_hex(hex: &str, fallback: (u8, u8, u8)) -> (u8, u8, u8) {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 6 {
        if let Ok(v) = u32::from_str_radix(s, 16) {
            return (
                ((v >> 16) & 0xFF) as u8,
                ((v >> 8) & 0xFF) as u8,
                (v & 0xFF) as u8,
            );
        }
    }
    fallback
}

pub fn color_to_hex(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

#[derive(Clone, Copy, PartialEq)]
pub struct WindowMetrics {
    pub client_width: f64,
    pub client_height: f64,
    pub content_width: f64,
    pub compact: bool,
}

/// Computes DPI-aware client & content dimensions fitted inside the active monitor's
/// work area (excluding taskbar), adapting cleanly from 768p / 150% DPI laptops up to 4K.
pub fn compute_settings_window_metrics() -> WindowMetrics {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);

        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let scale = (dpi_x.max(96) as f64) / 96.0;

        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (work_w_dip, work_h_dip) = if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            (
                (mi.rcWork.right - mi.rcWork.left) as f64 / scale,
                (mi.rcWork.bottom - mi.rcWork.top) as f64 / scale,
            )
        } else {
            (1280.0, 720.0)
        };

        let max_client_w = (work_w_dip - 32.0).max(360.0);
        let client_width = 500.0_f64.min(max_client_w);
        let content_width = (client_width - 56.0).max(316.0);

        let compact = work_h_dip < 760.0;
        let ideal_height: f64 = if compact { 700.0 } else { 835.0 };
        let max_client_h = (work_h_dip - 64.0).max(460.0);
        let client_height = ideal_height.min(max_client_h);

        WindowMetrics {
            client_width,
            client_height,
            content_width,
            compact,
        }
    }
}

struct FindSettingsSearch {
    pid: u32,
    found: HWND,
}

unsafe extern "system" fn find_settings_hwnd_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = unsafe { &mut *(lparam.0 as *mut FindSettingsSearch) };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid != search.pid || !unsafe { IsWindowVisible(hwnd).as_bool() } {
        return BOOL(1);
    }

    let mut cls = [0u16; 64];
    let cls_len = unsafe { GetClassNameW(hwnd, &mut cls) };
    if cls_len > 0 {
        let cls_name = String::from_utf16_lossy(&cls[..cls_len as usize]);
        if cls_name == "WinmozhiPopupClass" || cls_name == "WinmozhiUiBridgeClass" {
            return BOOL(1);
        }
    }

    let mut title = [0u16; 64];
    let title_len = unsafe { GetWindowTextW(hwnd, &mut title) };
    if title_len > 0 && String::from_utf16_lossy(&title[..title_len as usize]) == SETTINGS_WINDOW_TITLE
    {
        search.found = hwnd;
        return BOOL(0);
    }

    BOOL(1)
}

/// Removes the resize border (`WS_THICKFRAME`) and maximize box, then centers the
/// Settings window inside its monitor's work area. Returns `true` once applied.
pub fn lock_and_center_settings_window() -> bool {
    unsafe {
        let mut search = FindSettingsSearch {
            pid: GetCurrentProcessId(),
            found: HWND::default(),
        };
        let _ = EnumWindows(
            Some(find_settings_hwnd_proc),
            LPARAM(&mut search as *mut _ as isize),
        );

        let hwnd = search.found;
        if hwnd.0.is_null() {
            return false;
        }

        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let fixed_style = style & !((WS_THICKFRAME.0 | WS_MAXIMIZEBOX.0) as isize);
        if fixed_style != style {
            SetWindowLongPtrW(hwnd, GWL_STYLE, fixed_style);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }

        let mut wr = RECT::default();
        if GetWindowRect(hwnd, &mut wr).is_ok() {
            let outer_w = wr.right - wr.left;
            let outer_h = wr.bottom - wr.top;
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                let work_w = mi.rcWork.right - mi.rcWork.left;
                let work_h = mi.rcWork.bottom - mi.rcWork.top;
                let x = (mi.rcWork.left + (work_w - outer_w) / 2)
                    .clamp(mi.rcWork.left, (mi.rcWork.right - outer_w).max(mi.rcWork.left));
                let y = (mi.rcWork.top + (work_h - outer_h) / 2)
                    .clamp(mi.rcWork.top, (mi.rcWork.bottom - outer_h).max(mi.rcWork.top));
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }

        true
    }
}
