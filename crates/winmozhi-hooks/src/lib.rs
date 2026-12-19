pub mod state;
pub mod win32_ops;

pub use state::{CaretPoint, HookEvent, HookStateMachine, KeyDecision};
pub use win32_ops::{
    current_process_id, get_caret_position, get_cursor_position, get_foreground_process_name,
    send_replace_word,
};

use arc_swap::ArcSwapOption;
use crossbeam_channel::{unbounded, Receiver, Sender};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, VK_CAPITAL, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, PostThreadMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
    MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN,
};

struct HookRuntime {
    state: Mutex<HookStateMachine>,
    tx: Sender<HookEvent>,
    injecting: AtomicBool,
}

static HOOK_RUNTIME: OnceLock<ArcSwapOption<HookRuntime>> = OnceLock::new();

fn runtime_slot() -> &'static ArcSwapOption<HookRuntime> {
    HOOK_RUNTIME.get_or_init(ArcSwapOption::empty)
}

pub struct KeyboardHookService {
    runtime: Arc<HookRuntime>,
    rx: Receiver<HookEvent>,
    hook_thread_id: Arc<AtomicU32>,
    thread_handle: Option<JoinHandle<()>>,
}

impl KeyboardHookService {
    pub fn new(initial_enabled: bool) -> Self {
        let (tx, rx) = unbounded();
        let runtime = Arc::new(HookRuntime {
            state: Mutex::new(HookStateMachine::new(initial_enabled)),
            tx,
            injecting: AtomicBool::new(false),
        });

        Self {
            runtime,
            rx,
            hook_thread_id: Arc::new(AtomicU32::new(0)),
            thread_handle: None,
        }
    }

    pub fn receiver(&self) -> &Receiver<HookEvent> {
        &self.rx
    }

    pub fn set_enabled(&self, enabled: bool) {
        if let Ok(mut st) = self.runtime.state.lock() {
            st.enabled = enabled;
            if !enabled {
                let mut events = Vec::new();
                st.clear_buffer(&mut events);
                for ev in events {
                    let _ = self.runtime.tx.send(ev);
                }
            }
        }
    }

    pub fn set_popup_visible(&self, visible: bool) {
        if let Ok(mut st) = self.runtime.state.lock() {
            st.popup_visible = visible;
        }
    }

    pub fn clear_buffer(&self) {
        if let Ok(mut st) = self.runtime.state.lock() {
            let mut events = Vec::new();
            st.clear_buffer(&mut events);
            for ev in events {
                let _ = self.runtime.tx.send(ev);
            }
        }
    }

    /// Replaces `manglish_char_len` typed characters with `malayalam_word + trailing_text`.
    pub fn replace_word(&self, manglish_char_len: usize, malayalam_word: &str, trailing_text: &str) {
        self.runtime.injecting.store(true, Ordering::SeqCst);
        send_replace_word(manglish_char_len, malayalam_word, trailing_text);
        self.runtime.injecting.store(false, Ordering::SeqCst);
    }

    pub fn start_hook(&mut self) {
        if self.thread_handle.is_some() {
            return;
        }

        runtime_slot().store(Some(Arc::clone(&self.runtime)));

        let thread_id_out = Arc::clone(&self.hook_thread_id);
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<bool>();

        let handle = thread::Builder::new()
            .name("winmozhi-kbd-hook".to_string())
            .spawn(move || unsafe {
                let tid = GetCurrentThreadId();
                thread_id_out.store(tid, Ordering::SeqCst);

                let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_keyboard_proc), None, 0)
                else {
                    let _ = ready_tx.send(false);
                    return;
                };

                let _ = ready_tx.send(true);

                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                let _ = UnhookWindowsHookEx(hook);
            })
            .expect("Failed to spawn keyboard hook thread");

        let _ = ready_rx.recv();
        self.thread_handle = Some(handle);
    }

    pub fn stop_hook(&mut self) {
        let tid = self.hook_thread_id.swap(0, Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(handle) = self.thread_handle.take() {
            let _ = handle.join();
        }
        runtime_slot().store(None);
    }
}

impl Drop for KeyboardHookService {
    fn drop(&mut self) {
        self.stop_hook();
    }
}

unsafe extern "system" fn low_level_keyboard_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code < 0 {
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }

    let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };

    // Ignore synthetic keys injected by SendInput
    if (kb.flags.0 & LLKHF_INJECTED.0) != 0 {
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }

    let Some(runtime) = runtime_slot().load_full() else {
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    };

    if runtime.injecting.load(Ordering::SeqCst) {
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }

    let msg = wparam.0 as u32;
    let is_keydown = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    let caps_on = unsafe { (GetKeyState(VK_CAPITAL.0 as i32) & 1) != 0 };
    let fg_hwnd = unsafe { GetForegroundWindow().0 as usize };

    let vk = kb.vkCode as u16;
    let is_modifier = matches!(
        vk,
        0x10 | 0xA0 | 0xA1 | 0x11 | 0xA2 | 0xA3 | 0x12 | 0xA4 | 0xA5 | 0x5B | 0x5C
    );

    let (decision, events) = {
        let Ok(mut st) = runtime.state.lock() else {
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        };
        if !is_modifier {
            unsafe {
                st.unstick_modifiers(
                    GetAsyncKeyState(VK_CONTROL.0 as i32) < 0,
                    GetAsyncKeyState(VK_SHIFT.0 as i32) < 0,
                    GetAsyncKeyState(VK_MENU.0 as i32) < 0,
                    GetAsyncKeyState(VK_LWIN.0 as i32) < 0
                        || GetAsyncKeyState(VK_RWIN.0 as i32) < 0,
                );
            }
        }
        st.handle_key(vk, is_keydown, caps_on, fg_hwnd)
    };

    for ev in events {
        let _ = runtime.tx.send(ev);
    }

    match decision {
        KeyDecision::Consume => LRESULT(1),
        KeyDecision::PassThrough => unsafe { CallNextHookEx(None, code, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32_ops::{build_replace_inputs, get_process_name_by_pid};
    use windows::Win32::UI::Input::KeyboardAndMouse::{KEYEVENTF_UNICODE, VK_BACK};

    #[test]
    fn state_machine_buffers_edits_and_commits() {
        let mut sm = HookStateMachine::new(true);

        for vk in [0x4E, 0x4A, 0x41, 0x41, 0x4E] {
            // n j a a n
            let (dec, _) = sm.handle_key(vk, true, false, 100);
            assert_eq!(dec, KeyDecision::PassThrough);
        }
        assert_eq!(sm.buffer, "njaan");

        // Backspace removes last 'n'
        let (dec, evs) = sm.handle_key(0x08, true, false, 100);
        assert_eq!(dec, KeyDecision::PassThrough);
        assert_eq!(evs, vec![HookEvent::WordTyped("njaa".into())]);

        // Space commits and consumes keystroke
        let (dec, evs) = sm.handle_key(0x20, true, false, 100);
        assert_eq!(dec, KeyDecision::Consume);
        assert_eq!(evs, vec![HookEvent::InsertRequested(" ".into())]);
        assert!(sm.buffer.is_empty());
    }

    #[test]
    fn ctrl_shift_m_toggles_enabled_state() {
        let mut sm = HookStateMachine::new(true);
        sm.handle_key(0xA2, true, false, 1); // LCtrl down
        sm.handle_key(0xA0, true, false, 1); // LShift down
        let (dec, evs) = sm.handle_key(0x4D, true, false, 1); // 'M'
        assert_eq!(dec, KeyDecision::Consume);
        assert_eq!(evs, vec![HookEvent::StateChanged(false)]);
        assert!(!sm.enabled);
    }

    #[test]
    fn build_replace_inputs_counts_backspaces_and_utf16_units() {
        let inputs = build_replace_inputs(5, "ഞാൻ", " ");
        // 5 backspaces (down+up = 10) + "ഞാൻ " (4 UTF-16 code units * 2 = 8) = 18
        assert_eq!(inputs.len(), 18);
        unsafe {
            assert_eq!(inputs[0].Anonymous.ki.wVk, VK_BACK);
            assert_ne!(
                inputs[10].Anonymous.ki.dwFlags & KEYEVENTF_UNICODE,
                windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS(0)
            );
        }
    }

    #[test]
    fn process_name_lookup_resolves_current_test_exe() {
        let name = get_process_name_by_pid(current_process_id());
        assert!(!name.is_empty());
    }
}