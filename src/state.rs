use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub last_open_dir: Option<PathBuf>,
    pub last_export_dir: Option<PathBuf>,
    pub recent_files: Vec<PathBuf>,
    pub recent_folders: Vec<PathBuf>,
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
        };
        let text = serde_json::to_string(&state).unwrap();
        let parsed: State = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed.last_open_dir, state.last_open_dir);
        assert_eq!(parsed.last_export_dir, state.last_export_dir);
        assert_eq!(parsed.recent_files, state.recent_files);
        assert_eq!(parsed.recent_folders, state.recent_folders);
    }
}
