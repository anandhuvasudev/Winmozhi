pub mod state;
pub mod win32_ops;

pub use state::{CaretPoint, HookEvent, HookStateMachine, KeyDecision};
pub use win32_ops::{
    current_process_id, get_caret_position, get_cursor_position, get_foreground_process_name,
    send_replace_word,
};

use arc_swap::ArcSwapOption;
use crossbeam_channel::{unbounded, Receiver, Sender};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use win32_ops::{build_replace_inputs, current_input_target, send_built_inputs, InputTarget};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, VK_CAPITAL, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetAncestor, GetMessageW, PostThreadMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WindowFromPoint,
    KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, MSLLHOOKSTRUCT, GA_ROOT,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN,
    WM_LBUTTONDOWN, WM_RBUTTONDOWN, WM_MBUTTONDOWN, WM_XBUTTONDOWN,
    EVENT_OBJECT_FOCUS, EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookNotification {
    pub epoch: u64,
    pub event: HookEvent,
}

struct HookRuntime {
    state: Mutex<HookStateMachine>,
    tx: Sender<HookNotification>,
    epoch: AtomicU64,
    popup_hwnd: AtomicUsize,
    injecting: AtomicBool,
    active_context: AtomicBool,
}

fn target_matches(st: &HookStateMachine, target: InputTarget) -> bool {
    target.foreground != 0 && st.last_fg_hwnd == target.foreground
        && st.last_focus_hwnd == target.focus
}

impl HookRuntime {
    fn send_locked(&self, event: HookEvent) {
        let _ = self.tx.send(HookNotification {
            epoch: self.epoch.load(Ordering::Relaxed), event,
        });
    }

    // Always invalidate, even when the keyboard buffer was consumed already:
    // an InsertRequested job or an online result might still be in flight.
    fn reset_locked(&self, st: &mut HookStateMachine, target: InputTarget) {
        self.active_context.store(!st.suspended.is_empty(), Ordering::Release);
        let had_context = st.pending_commits != 0 || st.popup_visible || !st.buffer.is_empty();
        st.pending_commits = 0;
        st.last_fg_hwnd = target.foreground;
        st.last_focus_hwnd = target.focus;
        st.buffer.clear();
        st.resume_allowed = false;
        st.resume_deletions = 0;
        st.popup_visible = false;
        st.word_started_tick = None;
        self.epoch.fetch_add(1, Ordering::AcqRel);
        if had_context { self.send_locked(HookEvent::WordTyped(String::new())); }
    }

    fn remember_partial(&self, st: &mut HookStateMachine) {
        if !st.buffer.is_empty() && st.buffer.len() <= 128
            && st.buffer.bytes().all(|c| c.is_ascii_alphabetic())
            && st.last_fg_hwnd != 0
        {
            // Shared browser HWNDs can represent several different fields.
            // Keep a few distinct candidates, but require a real caret suffix match.
            let entry = (st.last_fg_hwnd, st.last_focus_hwnd, st.buffer.clone());
            st.suspended.retain(|old| old != &entry);
            st.suspended.push(entry);
            if st.suspended.len() > 4 { st.suspended.remove(0); }
        }
    }

    fn suspend_locked(&self, st: &mut HookStateMachine, target: InputTarget) {
        self.remember_partial(st);
        self.reset_locked(st, target);
        st.resume_allowed = true;
        // Even if no word is being typed, focus changes must still invalidate
        // the candidate until actual verification takes place.
        self.active_context.store(!st.suspended.is_empty(), Ordering::Release);
    }
}

fn candidate_words(st: &HookStateMachine, suffix: &str) -> Vec<String> {
    if !st.resume_allowed { return Vec::new(); }
    st.suspended.iter().rev()
        .filter(|(fg, focus, _)| *fg == st.last_fg_hwnd && *focus == st.last_focus_hwnd)
        .filter_map(|(_, _, old)| {
            let len = old.len().checked_sub(st.resume_deletions)?;
            if len == 0 || len + suffix.len() > 128 { return None; }
            Some(format!("{}{}", &old[..len], suffix))
        }).collect()
}

fn matches_caret_word(prefix: &str, expected: &str) -> bool {
    prefix.strip_suffix(expected).is_some_and(|before| {
        !before.chars().next_back().is_some_and(|c| c.is_alphabetic())
    })
}


static HOOK_RUNTIME: OnceLock<ArcSwapOption<HookRuntime>> = OnceLock::new();

fn runtime_slot() -> &'static ArcSwapOption<HookRuntime> {
    HOOK_RUNTIME.get_or_init(ArcSwapOption::empty)
}

pub struct KeyboardHookService {
    runtime: Arc<HookRuntime>,
    rx: Receiver<HookNotification>,
    hook_thread_id: Arc<AtomicU32>,
    thread_handle: Option<JoinHandle<()>>,
}

impl KeyboardHookService {
    pub fn new(initial_enabled: bool) -> Self {
        let (tx, rx) = unbounded();
        let runtime = Arc::new(HookRuntime {
            state: Mutex::new(HookStateMachine::new(initial_enabled)),
            tx,
            epoch: AtomicU64::new(1),
            popup_hwnd: AtomicUsize::new(0),
            injecting: AtomicBool::new(false),
            active_context: AtomicBool::new(false),
        });

        Self {
            runtime,
            rx,
            hook_thread_id: Arc::new(AtomicU32::new(0)),
            thread_handle: None,
        }
    }

    pub fn receiver(&self) -> &Receiver<HookNotification> {
        &self.rx
    }

    pub fn set_enabled(&self, enabled: bool) {
        if let Ok(mut st) = self.runtime.state.lock() {
            if st.enabled != enabled {
                st.enabled = enabled;
                if !enabled { st.suspended.clear(); }
                self.runtime.reset_locked(&mut st, current_input_target());
            }
        }
    }

    pub fn set_popup_window(&self, hwnd: usize) {
        self.runtime.popup_hwnd.store(hwnd, Ordering::Release);
    }

    pub fn epoch_is_current(&self, epoch: u64) -> bool {
        self.runtime.epoch.load(Ordering::Acquire) == epoch
    }

    pub fn set_popup_visible(&self, visible: bool) {
        if let Ok(mut st) = self.runtime.state.lock() {
            st.popup_visible = visible;
        }
    }

    /// Only show suggestions belonging to the still-active word and field.
    pub fn show_popup_for(&self, epoch: u64, word: &str) -> bool {
        let Ok(mut st) = self.runtime.state.lock() else { return false; };
        if !self.epoch_is_current(epoch) || !st.enabled || st.buffer != word || word.is_empty() {
            return false;
        }
        st.popup_visible = true;
        true
    }

    /// Existing debounce worker only; never call UI Automation on the keyboard hook.
    /// Returns true when a verified resumed word was published as a new generation.
    pub fn try_resume_context(&self, epoch: u64, suffix: &str) -> bool {
        self.verify_resume(epoch, suffix, false).is_some()
    }

    /// If a user committed before the debounce worker could restore context,
    /// verify the same raw suffix immediately before converting it.
    pub fn resume_for_commit(&self, epoch: u64, suffix: &str) -> Option<String> {
        self.verify_resume(epoch, suffix, true)
    }

    fn verify_resume(&self, epoch: u64, suffix: &str, committing: bool) -> Option<String> {
        let (target, candidates, revision) = {
            let mut st = self.runtime.state.lock().ok()?;
            let expected_buffer = if committing { "" } else { suffix };
            if !self.epoch_is_current(epoch) || st.buffer != expected_buffer || !st.resume_allowed
                || (committing && st.pending_commits != 1) {
                return None;
            }
            let candidates = candidate_words(&st, suffix);
            if candidates.is_empty() {
                st.resume_allowed = false;
                return None;
            }
            (InputTarget { foreground: st.last_fg_hwnd, focus: st.last_focus_hwnd },
                candidates, st.input_revision)
        };
        if current_input_target() != target { return None; }
        let max_chars = candidates.iter().map(String::len).max().unwrap_or(0) + 1;
        let actual = win32_ops::verified_caret_prefix(max_chars);
        let selected = actual.as_deref().and_then(|prefix| {
            candidates.into_iter().find(|word| matches_caret_word(prefix, word))
        });
        let live_target = current_input_target();
        let mut st = self.runtime.state.lock().ok()?;
        let expected_buffer = if committing { "" } else { suffix };
        if !self.epoch_is_current(epoch) || !st.resume_allowed || st.buffer != expected_buffer
            || st.input_revision != revision || target != live_target {
            return None;
        }
        st.resume_allowed = false;
        let deletions = st.resume_deletions;
        st.resume_deletions = 0;
        let word = selected?;
        // Remove the revived candidate; a later focus switch can save its updated form.
        st.suspended.retain(|(fg, focus, w)| {
            *fg != target.foreground || *focus != target.focus ||
                w.len().checked_sub(deletions).is_none_or(|len| len == 0 ||
                    word.strip_suffix(suffix) != Some(&w[..len]))
        });
        if !committing {
            st.buffer = word.clone();
            st.popup_visible = false;
            self.runtime.active_context.store(true, Ordering::Release);
            self.runtime.send_locked(HookEvent::WordEdited(word.clone()));
        }
        Some(word)
    }

    pub fn has_resume_candidate(&self, epoch: u64) -> bool {
        self.epoch_is_current(epoch) && self.runtime.state.lock().map(|st| {
            !candidate_words(&st, &st.buffer).is_empty()
        }).unwrap_or(false)
    }

    pub fn clear_buffer(&self) {
        if let Ok(mut st) = self.runtime.state.lock() {
            self.runtime.reset_locked(&mut st, current_input_target());
        }
    }

    /// A popup click is not a focus change; claim the current word without a
    /// cancellation notification and reject clicks on outdated suggestions.
    pub fn claim_popup_word(&self, epoch: u64, word: &str) -> bool {
        let target = current_input_target();
        let Ok(mut st) = self.runtime.state.lock() else { return false; };
        if !self.epoch_is_current(epoch) || !st.enabled || !st.popup_visible
            || st.buffer != word || word.is_empty() || !target_matches(&st, target)
        {
            return false;
        }
        st.buffer.clear();
        st.popup_visible = false;
        st.pending_commits = st.pending_commits.saturating_add(1);
        true
    }

    /// Revalidate the field immediately before injecting any destructive backspaces.
    /// Never send an old composition into another field.
    pub fn replace_word_if_current(&self, epoch: u64, manglish_char_len: usize,
        malayalam_word: &str, trailing_text: &str) -> bool
    {
        let inputs = build_replace_inputs(manglish_char_len, malayalam_word, trailing_text);
        let target = current_input_target();
        let valid = self.runtime.state.lock().map(|st| {
            self.epoch_is_current(epoch) && st.enabled && target_matches(&st, target)
        }).unwrap_or(false);
        let result = if valid {
            self.runtime.injecting.store(true, Ordering::SeqCst);
            // Check again after constructing the batch, without holding a mutex during SendInput.
            let result = self.epoch_is_current(epoch) && current_input_target() == target
                && send_built_inputs(&inputs);
            self.runtime.injecting.store(false, Ordering::SeqCst);
            result
        } else { false };
        if let Ok(mut st) = self.runtime.state.lock() {
            if self.epoch_is_current(epoch) {
                st.pending_commits = st.pending_commits.saturating_sub(1);
                self.runtime.active_context.store(
                    st.pending_commits != 0 || !st.buffer.is_empty() || !st.suspended.is_empty(),
                    Ordering::Release);
            }
        }
        result
    }

    pub fn start_hook(&mut self) -> bool {
        if self.thread_handle.is_some() {
            return true;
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
                    thread_id_out.store(0, Ordering::Release);
                    let _ = ready_tx.send(false);
                    return;
                };

                let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_proc), None, 0).ok();
                let focus = SetWinEventHook(EVENT_OBJECT_FOCUS, EVENT_OBJECT_FOCUS, None,
                    Some(focus_event_proc), 0, 0, WINEVENT_OUTOFCONTEXT);
                let foreground = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND,
                    None, Some(focus_event_proc), 0, 0, WINEVENT_OUTOFCONTEXT);
                let _ = ready_tx.send(true);

                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                if let Some(mouse) = mouse { let _ = UnhookWindowsHookEx(mouse); }
                if !focus.0.is_null() { let _ = UnhookWinEvent(focus); }
                if !foreground.0.is_null() { let _ = UnhookWinEvent(foreground); }
                let _ = UnhookWindowsHookEx(hook);
            })
            .expect("Failed to spawn keyboard hook thread");

        if ready_rx.recv().unwrap_or(false) {
            self.thread_handle = Some(handle);
            true
        } else {
            let _ = handle.join();
            self.hook_thread_id.store(0, Ordering::Release);
            runtime_slot().store(None);
            false
        }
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
    let vk = kb.vkCode as u16;
    let is_modifier = matches!(
        vk,
        0x10 | 0xA0 | 0xA1 | 0x11 | 0xA2 | 0xA3 | 0x12 | 0xA4 | 0xA5 | 0x5B | 0x5C
    );

    if !is_keydown && !is_modifier {
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }
    let caps_on = is_keydown && (0x41..=0x5A).contains(&vk)
        && unsafe { (GetKeyState(VK_CAPITAL.0 as i32) & 1) != 0 };

    let decision = {
        let Ok(mut st) = runtime.state.lock() else {
            return unsafe { CallNextHookEx(None, code, wparam, lparam) };
        };
        if is_keydown && !is_modifier {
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
        if is_keydown && !is_modifier && st.enabled {
            let target = current_input_target();
            if !target_matches(&st, target) {
                runtime.suspend_locked(&mut st, target);
            }
        }
        if is_keydown && !is_modifier { st.input_revision = st.input_revision.wrapping_add(1); }
        let fg = st.last_fg_hwnd;
        let was_empty = st.buffer.is_empty();
        let resume_backspace = is_keydown && vk == 0x08 && st.enabled && was_empty
            && !st.ctrl_down && !st.alt_down && !st.win_down
            && st.resume_allowed && !candidate_words(&st, "").is_empty();
        if is_keydown && st.enabled && vk == 0x09 && (st.shift_down || st.alt_down) {
            runtime.remember_partial(&mut st);
        }
        let (decision, mut events) = st.handle_key(vk, is_keydown, caps_on, fg);
        if resume_backspace {
            st.resume_deletions = st.resume_deletions.saturating_add(1);
            events.push(HookEvent::WordEdited(String::new()));
        }
        if events.iter().any(|ev| matches!(ev, HookEvent::StateChanged(false))) {
            st.suspended.clear();
            st.resume_allowed = false;
        }
        if was_empty && !st.buffer.is_empty() {
            st.word_started_tick = Some(kb.time);
        }
        // Publish under the same mutex as focus/mouse invalidations.
        // Cancel old async work on navigation, shortcuts or explicit buffer reset.
        let native_navigation = st.enabled && is_keydown && decision == KeyDecision::PassThrough
            && (matches!(vk, 0x09 | 0x25 | 0x26 | 0x27 | 0x28 | 0x24 | 0x23 | 0x2E | 0x1B)
                || (!is_modifier && (st.ctrl_down || st.alt_down || st.win_down)));
        if native_navigation && !events.iter().any(|ev| matches!(ev, HookEvent::WordTyped(word) | HookEvent::WordEdited(word) if word.is_empty())) {
            runtime.reset_locked(&mut st, current_input_target());
        } else if events.iter().any(|ev| matches!(ev, HookEvent::WordTyped(word) if word.is_empty())
            || matches!(ev, HookEvent::WordEdited(word) if word.is_empty() && !st.resume_allowed)
            || matches!(ev, HookEvent::StateChanged(_))) {
            runtime.epoch.fetch_add(1, Ordering::AcqRel);
            st.pending_commits = 0;
            st.word_started_tick = None;
            runtime.active_context.store(!st.suspended.is_empty(), Ordering::Release);
        }
        if events.iter().any(|e| matches!(e, HookEvent::InsertRequested(_))) {
            st.pending_commits = st.pending_commits.saturating_add(1);
        }
        if !st.buffer.is_empty() || st.pending_commits != 0 {
            runtime.active_context.store(true, Ordering::Release);
        }
        if native_navigation || events.iter().any(|ev| matches!(ev, HookEvent::StateChanged(false))) {
            st.resume_allowed = false;
            runtime.active_context.store(!st.suspended.is_empty(), Ordering::Release);
        }
        for ev in events { runtime.send_locked(ev); }
        decision
    };

    match decision {
        KeyDecision::Consume => LRESULT(1),
        KeyDecision::PassThrough => unsafe { CallNextHookEx(None, code, wparam, lparam) },
    }
}

// Mouse movement does no work. A pointer-down outside our no-activate popup
// cancels the composition before the target app moves its cursor, including
// web form fields sharing a single HWND.
unsafe extern "system" fn low_level_mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wparam.0 as u32,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN)
    {
        if let Some(runtime) = runtime_slot().load_full() {
            if !runtime.active_context.load(Ordering::Acquire) {
                return unsafe { CallNextHookEx(None, code, wparam, lparam) };
            }
            let mouse = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
            let hit = unsafe { WindowFromPoint(mouse.pt) }.0 as usize;
            let popup = runtime.popup_hwnd.load(Ordering::Acquire);
            if popup == 0 || hit != popup {
                if let Ok(mut st) = runtime.state.lock() {
                    if st.enabled { runtime.suspend_locked(&mut st, current_input_target()); }
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn focus_event_proc(_hook: HWINEVENTHOOK, event: u32, hwnd: HWND,
    _object: i32, _child: i32, _event_thread: u32, event_time: u32)
{
    let Some(runtime) = runtime_slot().load_full() else { return; };
    if !runtime.active_context.load(Ordering::Acquire) { return; }
    let target = current_input_target();
    if hwnd.0.is_null() || hwnd.0 as usize == runtime.popup_hwnd.load(Ordering::Acquire) {
        return;
    }
    // Ignore background accessibility notifications and stale foreground broadcasts.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) }.0 as usize;
    if (event == EVENT_SYSTEM_FOREGROUND && hwnd.0 as usize != target.foreground)
        || (event == EVENT_OBJECT_FOCUS && root != target.foreground
            && hwnd.0 as usize != target.focus && hwnd.0 as usize != target.foreground)
    {
        return;
    }
    if let Ok(mut st) = runtime.state.lock() {
        if st.enabled {
            // Out-of-context WinEvents can arrive after a newer word has already
            // begun in the current native target. Do not clear that new word
            // for an older notification (compare wrapping Win32 millisecond ticks).
            if target_matches(&st, target) && st.word_started_tick.is_some_and(|started| {
                let elapsed = started.wrapping_sub(event_time);
                elapsed != 0 && elapsed < 0x8000_0000
            }) {
                return;
            }
            // An accessibility focus event can represent another logical field
            // under the exact same HWND. No polling or new worker thread is needed.
            runtime.suspend_locked(&mut st, target);
        }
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
        assert_eq!(evs, vec![HookEvent::WordEdited("njaa".into())]);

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

    #[test]
    fn field_reset_invalidates_even_a_consumed_word_and_stale_popup() {
        let service = KeyboardHookService::new(true);
        let epoch = service.runtime.epoch.load(Ordering::Acquire);
        {
            let mut st = service.runtime.state.lock().unwrap();
            st.last_fg_hwnd = 10;
            st.last_focus_hwnd = 11;
            st.popup_visible = true;
            // Simulate a commit already queued: hook buffer is empty.
            service.runtime.reset_locked(&mut st, InputTarget { foreground: 10, focus: 12 });
            assert!(!st.popup_visible);
            assert!(target_matches(&st, InputTarget { foreground: 10, focus: 12 }));
            assert!(!target_matches(&st, InputTarget { foreground: 10, focus: 11 }));
        }
        assert!(!service.epoch_is_current(epoch));
        let reset = service.receiver().try_recv().unwrap();
        assert_eq!(reset.epoch, epoch + 1);
        assert_eq!(reset.event, HookEvent::WordTyped(String::new()));
        assert!(!service.show_popup_for(epoch, "njan"));
    }

    #[test]
    fn tab_commits_forward_and_shift_tab_remains_native() {
        let mut st = HookStateMachine::new(true);
        st.handle_key(0x4E, true, false, 1);
        assert_eq!(st.handle_key(0x09, true, false, 1),
            (KeyDecision::Consume, vec![HookEvent::InsertRequested("\t".into())]));
        let inputs = build_replace_inputs(1, "ന", "\t");
        unsafe {
            assert_eq!(inputs[inputs.len() - 2].Anonymous.ki.wVk,
                windows::Win32::UI::Input::KeyboardAndMouse::VK_TAB);
            assert_eq!(inputs[inputs.len() - 1].Anonymous.ki.dwFlags,
                windows::Win32::UI::Input::KeyboardAndMouse::KEYEVENTF_KEYUP);
        }
        st.handle_key(0x4E, true, false, 1);
        st.handle_key(0xA0, true, false, 1);
        let (decision, events) = st.handle_key(0x09, true, false, 1);
        assert_eq!(decision, KeyDecision::PassThrough);
        assert_eq!(events, vec![HookEvent::WordTyped(String::new())]);
        assert!(st.buffer.is_empty());
    }

    #[test]
    fn returned_field_candidates_are_bounded_and_require_real_word_suffix() {
        let service = KeyboardHookService::new(true);
        let mut st = service.runtime.state.lock().unwrap();
        st.last_fg_hwnd = 10; st.last_focus_hwnd = 11;
        st.buffer = "malay".into();
        service.runtime.suspend_locked(&mut st, InputTarget { foreground: 10, focus: 12 });
        assert!(candidate_words(&st, "a").is_empty());
        service.runtime.suspend_locked(&mut st, InputTarget { foreground: 10, focus: 11 });
        assert_eq!(candidate_words(&st, "a"), vec!["malaya"]);
        st.resume_deletions = 1;
        assert_eq!(candidate_words(&st, ""), vec!["mala"]);
        assert!(matches_caret_word("hello mala", "mala"));
        assert!(!matches_caret_word("unmala", "mala"));
        assert!(!matches_caret_word("different", "mala"));
        assert!(candidate_words(&st, &"a".repeat(129)).is_empty());
    }

}
