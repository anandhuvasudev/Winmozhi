use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::panic;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Arc;
use std::thread;
use winmozhi_core::app_data_dir;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
    INFINITE,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, PostMessageW, RegisterClassExW,
    HWND_MESSAGE, SW_SHOWNORMAL, WM_APP, WNDCLASSEXW,
};
use windows::core::{w, PCWSTR};
use windows_registry::CURRENT_USER;

static EMBEDDED_ICON: &[u8] = include_bytes!("../../../assets/WindowIcon.ico");
const RUN_KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const STARTUP_VALUE_NAME: &str = "WinmozhiStartup";

pub const WM_APP_WAKE_SETTINGS: u32 = WM_APP + 10;
pub const WM_APP_HOOK_TOGGLED: u32 = WM_APP + 11;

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