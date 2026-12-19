#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaretPoint {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookEvent {
    WordTyped(String),
    InsertRequested(String),
    SelectionDelta(i32),
    StateChanged(bool),
}

pub fn current_process_id() -> u32 {
    unsafe { windows::Win32::System::Threading::GetCurrentProcessId() }
}