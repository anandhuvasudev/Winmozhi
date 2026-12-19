use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// Mirrors Winmozhi.Core.Models.UserDictionaryEntry
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserDictionaryEntry {
    pub id: i64,
    pub manglish_word: String,
    pub malayalam_word: String,
    pub frequency: i32,
    pub last_used_unix_secs: i64,
}

/// Returns `%LOCALAPPDATA%\Winmozhi` (creates it if missing).
pub fn app_data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir());
    let dir = base.join("Winmozhi");
    let _ = fs::create_dir_all(&dir);
    dir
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

impl LocalPreferences {
    pub fn config_path() -> PathBuf {
        app_data_dir().join("preferences.json")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::config_path())
    }

    pub fn load_from(path: &PathBuf) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let mut prefs: Self = serde_json::from_str(&raw).unwrap_or_default();
        prefs.sanitize();
        prefs
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&Self::config_path())
    }

    pub fn save_to(&self, path: &PathBuf) -> std::io::Result<()> {
        let mut clean = self.clone();
        clean.sanitize();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(&clean)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn sanitize(&mut self) {
        self.popup_font_size = self.popup_font_size.clamp(10, 32);
        self.popup_opacity = self.popup_opacity.clamp(0.1, 1.0);
        if self.is_fml_font_mode_enabled && self.is_ml_font_mode_enabled {
            self.is_ml_font_mode_enabled = false;
        }
    }
}