use serde::{Deserialize, Serialize};

/// Mirrors Winmozhi.Core.Models.UserDictionaryEntry
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserDictionaryEntry {
    pub id: i64,
    pub manglish_word: String,
    pub malayalam_word: String,
    pub frequency: i32,
    pub last_used_unix_secs: i64,
}

/// Mirrors Winmozhi.Core.Utilities.LocalPreferences
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalPreferences {
    pub is_hook_enabled: bool,
    pub is_online_engine_enabled: bool,
    pub is_fml_font_mode_enabled: bool,
    pub is_ml_font_mode_enabled: bool,
    pub popup_background_color: String,
    pub popup_text_color: String,
    pub popup_font_size: u32,
    pub popup_opacity: f64,
    pub is_first_run: bool,
}

impl Default for LocalPreferences {
    fn default() -> Self {
        Self {
            is_hook_enabled: true,
            is_online_engine_enabled: true,
            is_fml_font_mode_enabled: false,
            is_ml_font_mode_enabled: false,
            popup_background_color: "#000000".to_string(),
            popup_text_color: "#FFFFFF".to_string(),
            popup_font_size: 16,
            popup_opacity: 0.90,
            is_first_run: true,
        }
    }
}

/// Smoke-test helper to verify bundled SQLite compiles and links via MSVC.
pub fn sqlite_smoke_test() -> rusqlite::Result<String> {
    let conn = rusqlite::Connection::open_in_memory()?;
    conn.query_row("SELECT sqlite_version()", [], |row| row.get(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_preferences_match_expected_bounds() {
        let prefs = LocalPreferences::default();
        assert!(prefs.is_hook_enabled);
        assert!((10..=32).contains(&prefs.popup_font_size));
        assert!((0.1..=1.0).contains(&prefs.popup_opacity));
    }

    #[test]
    fn bundled_sqlite_works() {
        let ver = sqlite_smoke_test().expect("SQLite in-memory check failed");
        assert!(!ver.is_empty());
    }
}