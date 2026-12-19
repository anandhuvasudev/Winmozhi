use winmozhi_core::{sqlite_smoke_test, LocalPreferences};
use winmozhi_hooks::current_process_id;

fn main() {
    let prefs = LocalPreferences::default();
    let sqlite_version = sqlite_smoke_test().expect("Failed to initialize bundled SQLite");
    let pid = current_process_id();

    println!("Winmozhi Rust Workspace Ready!");
    println!("  PID            : {pid}");
    println!("  SQLite Version : {sqlite_version}");
    println!("  Default Font   : {}px", prefs.popup_font_size);
}