use crate::state::CaretPoint;
use std::path::Path;
use windows::Win32::Foundation::{CloseHandle, POINT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, VK_BACK,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO,
};
use windows::core::PWSTR;

pub fn current_process_id() -> u32 {
    unsafe { GetCurrentProcessId() }
}

/// Builds the exact sequence of Win32 `INPUT` structs needed to delete `backspace_count`
/// characters and insert `malayalam_word + trailing_text` via UTF-16 Unicode events.
pub fn build_replace_inputs(
    backspace_count: usize,
    malayalam_word: &str,
    trailing_text: &str,
) -> Vec<INPUT> {
    let total_utf16 = malayalam_word.encode_utf16().count() + trailing_text.encode_utf16().count();
    let mut inputs = Vec::with_capacity((backspace_count + total_utf16) * 2);

    // 1. Backspaces for already-typed Manglish chars
    for _ in 0..backspace_count {
        inputs.push(vk_input(VK_BACK.0, KEYBD_EVENT_FLAGS(0)));
        inputs.push(vk_input(VK_BACK.0, KEYEVENTF_KEYUP));
    }

    // 2. Unicode UTF-16 code units for Malayalam output + trailing separator
    for unit in malayalam_word
        .encode_utf16()
        .chain(trailing_text.encode_utf16())
    {
        inputs.push(unicode_input(unit, KEYEVENTF_UNICODE));
        inputs.push(unicode_input(unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
    }

    inputs
}

/// Sends backspaces + Unicode replacement in a single atomic `SendInput` call.
pub fn send_replace_word(backspace_count: usize, malayalam_word: &str, trailing_text: &str) {
    let inputs = build_replace_inputs(backspace_count, malayalam_word, trailing_text);
    if inputs.is_empty() {
        return;
    }
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

fn vk_input(vk: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn unicode_input(scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(0),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Returns the active caret screen coordinates if available (None means use mouse fallback).
pub fn get_caret_position() -> Option<CaretPoint> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return None;
        }
        let thread_id = GetWindowThreadProcessId(fg, None);
        if thread_id == 0 {
            return None;
        }

        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };

        if GetGUIThreadInfo(thread_id, &mut gui).is_err() {
            return None;
        }

        if gui.hwndCaret.0.is_null()
            || (gui.rcCaret.left == 0
                && gui.rcCaret.top == 0
                && gui.rcCaret.right == 0
                && gui.rcCaret.bottom == 0)
        {
            return None;
        }

        let mut pt = POINT {
            x: gui.rcCaret.left,
            y: gui.rcCaret.bottom,
        };
        if !ClientToScreen(gui.hwndCaret, &mut pt).as_bool() {
            return None;
        }

        Some(CaretPoint { x: pt.x, y: pt.y })
    }
}

pub fn get_cursor_position() -> Option<CaretPoint> {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_ok() {
            Some(CaretPoint { x: pt.x, y: pt.y })
        } else {
            None
        }
    }
}

pub fn get_process_name_by_pid(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };

        let mut buf = [0u16; 512];
        let mut size = buf.len() as u32;
        let res = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(handle);

        if res.is_err() || size == 0 {
            return String::new();
        }

        let full_path = String::from_utf16_lossy(&buf[..size as usize]);
        Path::new(&full_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string()
    }
}

/// Mirrors PopupViewModel.GetForegroundProcessName (used to detect Photoshop for FML fallback).
pub fn get_foreground_process_name() -> String {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return String::new();
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        get_process_name_by_pid(pid)
    }
}