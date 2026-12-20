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
    KEYEVENTF_UNICODE, VK_BACK, VK_TAB,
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
    let tab = trailing_text == "\t";
    let text_suffix = if tab { "" } else { trailing_text };
    let total_utf16 = malayalam_word.encode_utf16().count() + text_suffix.encode_utf16().count()
        + usize::from(tab);
    let mut inputs = Vec::with_capacity((backspace_count + total_utf16) * 2);

    // 1. Backspaces for already-typed Manglish chars
    for _ in 0..backspace_count {
        inputs.push(vk_input(VK_BACK.0, KEYBD_EVENT_FLAGS(0)));
        inputs.push(vk_input(VK_BACK.0, KEYEVENTF_KEYUP));
    }

    // 2. Unicode UTF-16 code units for Malayalam output + trailing separator
    for unit in malayalam_word
        .encode_utf16()
        .chain(text_suffix.encode_utf16())
    {
        inputs.push(unicode_input(unit, KEYEVENTF_UNICODE));
        inputs.push(unicode_input(unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
    }

    // A Unicode U+0009 does not reliably navigate forms; use a real Tab keystroke.
    if tab {
        inputs.push(vk_input(VK_TAB.0, KEYBD_EVENT_FLAGS(0)));
        inputs.push(vk_input(VK_TAB.0, KEYEVENTF_KEYUP));
    }
    inputs
}

/// Sends backspaces + Unicode replacement in a single atomic `SendInput` call.
pub fn send_replace_word(backspace_count: usize, malayalam_word: &str, trailing_text: &str) -> bool {
    let inputs = build_replace_inputs(backspace_count, malayalam_word, trailing_text);
    send_built_inputs(&inputs)
}

pub(crate) fn send_built_inputs(inputs: &[INPUT]) -> bool {
    inputs.is_empty() || unsafe {
        SendInput(inputs, std::mem::size_of::<INPUT>() as i32) as usize == inputs.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InputTarget {
    pub foreground: usize,
    pub focus: usize,
}

/// On browser and modern UI controls focus HWND may be shared; mouse and WinEvent
/// notifications supplement this cheap native snapshot.
pub(crate) fn current_input_target() -> InputTarget {
    unsafe {
        let fg = GetForegroundWindow();
        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let focus = if !fg.0.is_null() && GetGUIThreadInfo(0, &mut gui).is_ok()
            && !gui.hwndFocus.0.is_null() {
            gui.hwndFocus.0 as usize
        } else {
            fg.0 as usize
        };
        InputTarget { foreground: fg.0 as usize, focus }
    }
}

/// Read a small range immediately before the caret, only when resuming an
/// already tracked word. Never read password controls, selection or a document.
pub(crate) fn verified_caret_prefix(max_chars: usize) -> Option<String> {
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, CoCreateInstance, COINIT_MULTITHREADED, CLSCTX_INPROC_SERVER,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomation2, IUIAutomationTextPattern,
        UIA_TextPatternId, TextPatternRangeEndpoint_Start, TextPatternRangeEndpoint_End,
        TextUnit_Character,
    };
    use windows::core::Interface;
    struct ComGuard;
    impl Drop for ComGuard {
        fn drop(&mut self) { unsafe { CoUninitialize(); } }
    }
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let _com = ComGuard;
        let automation: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let limits: IUIAutomation2 = automation.cast().ok()?;
        limits.SetConnectionTimeout(150).ok()?;
        limits.SetTransactionTimeout(150).ok()?;
        let element = automation.GetFocusedElement().ok()?;
        if element.CurrentIsPassword().ok()?.as_bool() || !element.CurrentHasKeyboardFocus().ok()?.as_bool() {
            return None;
        }
        let pattern: IUIAutomationTextPattern = element.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        let selection = pattern.GetSelection().ok()?;
        if selection.Length().ok()? != 1 { return None; }
        let range = selection.GetElement(0).ok()?;
        if range.CompareEndpoints(TextPatternRangeEndpoint_Start, &range, TextPatternRangeEndpoint_End).ok()? != 0 {
            return None;
        }
        // Move only the read-only range endpoint, not the user's caret or selection.
        range.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character,
            -(max_chars.min(129) as i32)).ok()?;
        let text = range.GetText(max_chars.min(129) as i32).ok()?;
        // BSTR dereferences to UTF-16 code units; reject invalid UTF-16.
        String::from_utf16(&text).ok()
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
