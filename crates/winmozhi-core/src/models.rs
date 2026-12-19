use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// Returns `%LOCALAPPDATA%\Winmozhi` (creates it if missing).
pub fn app_data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("Winmozhi");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn generate_anonymous_id() -> String {
    let mut bytes = [0u8; 16];
    let _ = getrandom::fill(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40; // UUID v4
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        u16::from_be_bytes([bytes[4], bytes[5]]),
        u16::from_be_bytes([bytes[6], bytes[7]]),
        u16::from_be_bytes([bytes[8], bytes[9]]),
        u64::from_be_bytes([
            0, 0, bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
        ])
    )
}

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
    pub install_id: String,
    pub allow_telemetry: bool,
}

impl Default for LocalPreferences {
    fn default() -> Self {
        Self {
            is_hook_enabled: true,
            is_online_engine_enabled: true,
            is_fml_font_mode_enabled: false,
            is_ml_font_mode_enabled: false,
            popup_background_color: "#1C1C1C".to_string(),
            popup_text_color: "#FFFFFF".to_string(),
            popup_font_size: 16,
            popup_opacity: 0.62, // Frosted Windows 11 transparency by default
            is_first_run: true,
            install_id: generate_anonymous_id(),
            allow_telemetry: true,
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
            let def = Self::default();
            let _ = def.save_to(path);
            return def;
        };
        let mut prefs: Self = serde_json::from_str(&raw).unwrap_or_default();
        if prefs.install_id.trim().is_empty() {
            prefs.install_id = generate_anonymous_id();
        }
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