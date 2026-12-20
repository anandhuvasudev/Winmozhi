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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalPreferences {
    pub is_hook_enabled: bool,
    pub is_online_engine_enabled: bool,
    pub is_fml_font_mode_enabled: bool,
    pub is_ml_font_mode_enabled: bool,
    pub popup_background_color: String,
    pub popup_text_color: String,
    pub popup_color_defaults_version: u8,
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
            popup_background_color: AUTO_POPUP_COLOR.to_string(),
            popup_text_color: AUTO_POPUP_COLOR.to_string(),
            popup_color_defaults_version: 1,
            popup_font_size: 16,
            popup_opacity: 0.62, // Frosted Windows 11 transparency by default
            is_first_run: true,
        }
    }
}

/// Transparent in the color selector means automatic, not invisible text.
pub const AUTO_POPUP_COLOR: &str = "#00000000";

pub fn is_auto_popup_color(value: &str) -> bool {
    let value = value.trim();
    value.eq_ignore_ascii_case("transparent") || value.eq_ignore_ascii_case("auto")
        || value.trim_start_matches('#').eq_ignore_ascii_case("00000000")
}

impl LocalPreferences {
    /// Resolve automatic colors for rendering, without changing persisted preferences.
    /// When a custom background is chosen, automatic text follows its contrast.
    pub fn resolved_popup_colors(&self, dark: bool) -> Self {
        let mut resolved = self.clone();
        let auto_bg = is_auto_popup_color(&self.popup_background_color);
        if auto_bg {
            resolved.popup_background_color = if dark { "#1C1C1C" } else { "#F5F5F5" }.into();
        }
        if is_auto_popup_color(&self.popup_text_color) {
            let hex = resolved.popup_background_color.trim_start_matches('#');
            let dark_bg = if hex.len() == 6 || hex.len() == 8 {
                u32::from_str_radix(hex, 16).ok().map(|rgb| {
                    let linear = |channel: u32| {
                        let x = channel as f64 / 255.0;
                        if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
                    };
                    0.2126 * linear((rgb >> 16) & 255) + 0.7152 * linear((rgb >> 8) & 255)
                        + 0.0722 * linear(rgb & 255) < 0.179
                }).unwrap_or(dark)
            } else { dark };
            resolved.popup_text_color = if dark_bg { "#FFFFFF" } else { "#000000" }.into();
        }
        resolved
    }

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
        let Ok(mut json) = serde_json::from_str::<serde_json::Value>(&raw) else {
            return Self::default();
        };
        // One-time cleanup of retired fields from older preferences files.
        // Neither field is part of the preferences model or used at runtime.
        let removed_legacy_fields = json.as_object_mut().map(|object| {
            let removed_id = object.remove("install_id").is_some();
            let removed_flag = object.remove("allow_telemetry").is_some();
            removed_id || removed_flag
        }).unwrap_or(false);
        let migrate_colors = json.get("popup_color_defaults_version").is_none();
        let Ok(mut prefs) = serde_json::from_value::<Self>(json) else {
            return Self::default();
        };
        // Only migrate the exact old default pair, not other custom colors.
        if migrate_colors && prefs.popup_background_color.eq_ignore_ascii_case("#1C1C1C")
            && prefs.popup_text_color.eq_ignore_ascii_case("#FFFFFF")
        {
            prefs.popup_background_color = AUTO_POPUP_COLOR.into();
            prefs.popup_text_color = AUTO_POPUP_COLOR.into();
        }
        prefs.sanitize();
        if removed_legacy_fields || migrate_colors {
            let _ = prefs.save_to(path);
        }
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

#[cfg(test)]
mod preference_migration_tests {
    use super::*;

    #[test]
    fn automatic_colors_follow_theme_and_custom_background() {
        let mut p = LocalPreferences::default();
        assert!(is_auto_popup_color(&p.popup_background_color));
        assert!(is_auto_popup_color(&p.popup_text_color));
        assert_eq!(p.resolved_popup_colors(true).popup_text_color, "#FFFFFF");
        assert_eq!(p.resolved_popup_colors(false).popup_text_color, "#000000");
        p.popup_background_color = "#FFFFFF".into();
        assert_eq!(p.resolved_popup_colors(true).popup_text_color, "#000000");
        p.popup_text_color = "#123456".into();
        assert_eq!(p.resolved_popup_colors(false).popup_text_color, "#123456");
    }

    #[test]
    fn old_default_pair_migrates_once_but_custom_pair_survives() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!(
            "winmozhi-color-{}-{}.json", std::process::id(), unique
        ));
        fs::write(&path, r##"{"popup_background_color":"#1C1C1C","popup_text_color":"#FFFFFF"}"##).unwrap();
        let mut prefs = LocalPreferences::load_from(&path);
        assert!(is_auto_popup_color(&prefs.popup_background_color));
        assert!(is_auto_popup_color(&prefs.popup_text_color));
        prefs.popup_background_color = "#1C1C1C".into();
        prefs.popup_text_color = "#FFFFFF".into();
        prefs.save_to(&path).unwrap();
        assert_eq!(LocalPreferences::load_from(&path).popup_background_color, "#1C1C1C");
        fs::write(&path, r##"{"popup_background_color":"#FF0000","popup_text_color":"#FFFFFF"}"##).unwrap();
        assert_eq!(LocalPreferences::load_from(&path).popup_background_color, "#FF0000");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn legacy_preferences_keep_settings_and_remove_retired_fields() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!(
            "winmozhi-prefs-{}-{}.json", std::process::id(), unique
        ));
        fs::write(&path, r#"{
            "install_id": "obsolete-id",
            "allow_telemetry": true,
            "is_online_engine_enabled": false,
            "popup_font_size": 26
        }"#).unwrap();

        let prefs = LocalPreferences::load_from(&path);
        assert!(!prefs.is_online_engine_enabled);
        assert_eq!(prefs.popup_font_size, 26);
        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(stored.get("install_id").is_none());
        assert!(stored.get("allow_telemetry").is_none());
        assert_eq!(stored["popup_font_size"].as_u64(), Some(26));
        let _ = fs::remove_file(&path);
    }
}
