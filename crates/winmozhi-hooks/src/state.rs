#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaretPoint {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookEvent {
    WordTyped(String),
    WordEdited(String),
    InsertRequested(String),
    SelectionDelta(i32),
    StateChanged(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyDecision {
    PassThrough,
    Consume,
}

#[derive(Debug, Default)]
pub struct HookStateMachine {
    pub buffer: String,
    pub ctrl_down: bool,
    pub shift_down: bool,
    pub alt_down: bool,
    pub win_down: bool,
    pub enabled: bool,
    pub popup_visible: bool,
    pub last_fg_hwnd: usize,
    pub last_focus_hwnd: usize,
    pub(crate) word_started_tick: Option<u32>,
    // Only unfinished words already tracked by the hook, never a document history.
    pub(crate) suspended: Vec<(usize, usize, String)>,
    pub(crate) resume_allowed: bool,
    pub(crate) resume_deletions: usize,
    pub(crate) input_revision: u64,
    pub(crate) pending_commits: usize,

}

impl HookStateMachine {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Default::default()
        }
    }

    pub fn unstick_modifiers(&mut self, ctrl: bool, shift: bool, alt: bool, win: bool) {
        if self.ctrl_down && !ctrl {
            self.ctrl_down = false;
        }
        if self.shift_down && !shift {
            self.shift_down = false;
        }
        if self.alt_down && !alt {
            self.alt_down = false;
        }
        if self.win_down && !win {
            self.win_down = false;
        }
    }

    pub fn clear_buffer(&mut self, events: &mut Vec<HookEvent>) {
        self.popup_visible = false;
        if !self.buffer.is_empty() {
            self.buffer.clear();
            events.push(HookEvent::WordTyped(String::new()));
        }
    }

    /// Processes a low-level key event.
    /// `vk` is Win32 VIRTUAL_KEY code; `is_keydown` is true for WM_KEYDOWN/WM_SYSKEYDOWN.
    pub fn handle_key(
        &mut self,
        vk: u16,
        is_keydown: bool,
        caps_lock_on: bool,
        fg_hwnd: usize,
    ) -> (KeyDecision, Vec<HookEvent>) {
        let mut events = Vec::new();

        // Track modifier state reliably across keydown & keyup
        match vk {
            0x10 | 0xA0 | 0xA1 => {
                // VK_SHIFT / LSHIFT / RSHIFT
                self.shift_down = is_keydown;
                return (KeyDecision::PassThrough, events);
            }
            0x11 | 0xA2 | 0xA3 => {
                // VK_CONTROL / LCONTROL / RCONTROL
                self.ctrl_down = is_keydown;
                return (KeyDecision::PassThrough, events);
            }
            0x12 | 0xA4 | 0xA5 => {
                // VK_MENU / LMENU / RMENU (Alt)
                self.alt_down = is_keydown;
                return (KeyDecision::PassThrough, events);
            }
            0x5B | 0x5C => {
                // VK_LWIN / VK_RWIN
                self.win_down = is_keydown;
                if is_keydown {
                    self.clear_buffer(&mut events);
                }
                return (KeyDecision::PassThrough, events);
            }
            _ => {}
        }

        if !is_keydown {
            return (KeyDecision::PassThrough, events);
        }

        // Reset word buffer if user switched to another window
        if fg_hwnd != 0 && self.last_fg_hwnd != fg_hwnd {
            self.last_fg_hwnd = fg_hwnd;
            self.clear_buffer(&mut events);
        }

        // Global shortcut: Ctrl + Shift + M
        if self.ctrl_down && self.shift_down && !self.alt_down && vk == 0x4D {
            self.enabled = !self.enabled;
            self.clear_buffer(&mut events);
            events.push(HookEvent::StateChanged(self.enabled));
            return (KeyDecision::Consume, events);
        }

        if !self.enabled {
            self.clear_buffer(&mut events);
            return (KeyDecision::PassThrough, events);
        }

        // Do not intercept shortcuts like Ctrl+C, Ctrl+V, Alt+Tab, Win+R
        if self.ctrl_down || self.alt_down || self.win_down {
            self.clear_buffer(&mut events);
            return (KeyDecision::PassThrough, events);
        }

        // Popup navigation when suggestions are open
        if self.popup_visible {
            match vk {
                0x26 => {
                    // VK_UP
                    events.push(HookEvent::SelectionDelta(-1));
                    return (KeyDecision::Consume, events);
                }
                0x28 => {
                    // VK_DOWN
                    events.push(HookEvent::SelectionDelta(1));
                    return (KeyDecision::Consume, events);
                }
                0x1B => {
                    // VK_ESCAPE
                    self.clear_buffer(&mut events);
                    return (KeyDecision::Consume, events);
                }
                _ => {}
            }
        }

        // Shift+Tab is native backward focus navigation, never a suggestion key.
        if vk == 0x09 && self.shift_down {
            self.clear_buffer(&mut events);
            return (KeyDecision::PassThrough, events);
        }

        // Commit keys: Space, Enter, Tab
        if !self.buffer.is_empty() {
            match vk {
                0x20 => {
                    // VK_SPACE
                    self.buffer.clear();
                    self.popup_visible = false;
                    events.push(HookEvent::InsertRequested(" ".to_string()));
                    return (KeyDecision::Consume, events);
                }
                0x0D => {
                    // VK_RETURN
                    self.buffer.clear();
                    self.popup_visible = false;
                    events.push(HookEvent::InsertRequested(String::new()));
                    return (KeyDecision::Consume, events);
                }
                0x09 => {
                    // Commit the word, then replay an actual Tab to move to the next control.
                    self.buffer.clear();
                    self.popup_visible = false;
                    events.push(HookEvent::InsertRequested("\t".to_string()));
                    return (KeyDecision::Consume, events);
                }
                _ => {}
            }

            // Punctuation commit (.,!?;:)
            if let Some(punct) = punctuation_for_vk(vk, self.shift_down) {
                self.buffer.clear();
                self.popup_visible = false;
                events.push(HookEvent::InsertRequested(punct.to_string()));
                return (KeyDecision::Consume, events);
            }
        }

        // Backspace edits buffer while letting target app delete the char
        if vk == 0x08 {
            // VK_BACK
            if !self.buffer.is_empty() {
                self.buffer.pop();
                self.popup_visible = false; // previous suggestions are no longer selectable
                events.push(HookEvent::WordEdited(self.buffer.clone()));
            }
            return (KeyDecision::PassThrough, events);
        }

        // Alphabetic keys A..=Z
        if (0x41..=0x5A).contains(&vk) {
            let uppercase = self.shift_down ^ caps_lock_on;
            let base = (vk - 0x41) as u8;
            let ch = if uppercase {
                (b'A' + base) as char
            } else {
                (b'a' + base) as char
            };
            self.buffer.push(ch);
            events.push(HookEvent::WordTyped(self.buffer.clone()));
            return (KeyDecision::PassThrough, events);
        }

        // Navigation / other keys cancel current word buffer
        if matches!(vk, 0x25 | 0x27 | 0x24 | 0x23 | 0x2E) {
            // Left, Right, Home, End, Delete
            self.clear_buffer(&mut events);
        } else {
            self.clear_buffer(&mut events);
        }

        (KeyDecision::PassThrough, events)
    }
}

fn punctuation_for_vk(vk: u16, shift_down: bool) -> Option<char> {
    match (vk, shift_down) {
        (0xBE, false) => Some('.'), // VK_OEM_PERIOD
        (0xBC, false) => Some(','), // VK_OEM_COMMA
        (0xBF, true) => Some('?'),  // VK_OEM_2 ('/')
        (0x31, true) => Some('!'),  // VK_1
        (0xBA, false) => Some(';'), // VK_OEM_1
        (0xBA, true) => Some(':'),  // VK_OEM_1
        _ => None,
    }
}
