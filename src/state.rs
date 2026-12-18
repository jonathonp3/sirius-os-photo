use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub default_format: u32,
    pub default_quality: u8,
    pub default_filter: u32,
    pub default_fill_mode: u32,
    pub preserve_metadata: bool,
    pub remove_gps: bool,
    pub theme: String,
    pub custom_theme_file: Option<PathBuf>,
    pub hide_panels_on_fullscreen: bool,
    pub window_width: Option<u32>,
    pub window_height: Option<u32>,
    pub filename_pattern: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            default_format: 0,
            default_quality: 90,
            default_filter: 3,
            default_fill_mode: 0,
            preserve_metadata: true,
            remove_gps: false,
            theme: "system".to_string(),
            custom_theme_file: None,
            hide_panels_on_fullscreen: false,
            window_width: None,
            window_height: None,
            filename_pattern: "{name}.{ext}".to_string(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub last_open_dir: Option<PathBuf>,
    pub last_export_dir: Option<PathBuf>,
    pub recent_files: Vec<PathBuf>,
    pub recent_folders: Vec<PathBuf>,
    pub settings: AppSettings,
}

impl State {
    pub fn load() -> Self {
        state_path()
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = state_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, text + "\n");
        }
    }
}

fn state_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("auriga").join("state.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let state = State {
            last_open_dir: Some(PathBuf::from("/tmp/photos")),
            last_export_dir: Some(PathBuf::from("/tmp/export")),
            recent_files: vec![PathBuf::from("/tmp/photos/a.jpg")],
            recent_folders: vec![PathBuf::from("/tmp/photos")],
            settings: AppSettings {
                default_format: 1,
                default_quality: 85,
                theme: "dark".to_string(),
                custom_theme_file: Some(PathBuf::from("/tmp/theme.css")),
                window_width: Some(1100),
                window_height: Some(700),
                filename_pattern: "{name}-{width}x{height}.{ext}".to_string(),
                ..AppSettings::default()
            },
        };
        let text = serde_json::to_string(&state).unwrap();
        let parsed: State = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed.last_open_dir, state.last_open_dir);
        assert_eq!(parsed.last_export_dir, state.last_export_dir);
        assert_eq!(parsed.recent_files, state.recent_files);
        assert_eq!(parsed.recent_folders, state.recent_folders);
        assert_eq!(
            parsed.settings.default_format,
            state.settings.default_format
        );
        assert_eq!(
            parsed.settings.default_quality,
            state.settings.default_quality
        );
        assert_eq!(parsed.settings.theme, state.settings.theme);
        assert_eq!(
            parsed.settings.custom_theme_file,
            state.settings.custom_theme_file
        );
        assert_eq!(parsed.settings.window_width, state.settings.window_width);
        assert_eq!(parsed.settings.window_height, state.settings.window_height);
        assert_eq!(
            parsed.settings.filename_pattern,
            state.settings.filename_pattern
        );
    }

    #[test]
    fn missing_settings_fall_back_to_defaults() {
        let parsed: State = serde_json::from_str(r#"{"last_open_dir":"/tmp/photos"}"#).unwrap();
        assert_eq!(parsed.settings.default_format, 0);
        assert_eq!(parsed.settings.default_quality, 90);
        assert_eq!(parsed.settings.default_filter, 3);
        assert_eq!(parsed.settings.default_fill_mode, 0);
        assert!(parsed.settings.preserve_metadata);
        assert!(!parsed.settings.remove_gps);
        assert_eq!(parsed.settings.theme, "system");
        assert!(parsed.settings.custom_theme_file.is_none());
        assert!(!parsed.settings.hide_panels_on_fullscreen);
        assert!(parsed.settings.window_width.is_none());
        assert!(parsed.settings.window_height.is_none());
        assert_eq!(parsed.settings.filename_pattern, "{name}.{ext}");
    }
}
