//! Persistent settings, Sedge theme choice, audio devices, and recent files list.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub struct Paths {
    pub config: PathBuf,
}

impl Paths {
    pub fn get() -> Self {
        let base = std::env::var_os("THRUM_PROFILE_DIR")
            .map(PathBuf::from)
            .or_else(dirs::config_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            config: base.join("thrum").join("settings.json"),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: String,
    pub scheme: String,
    pub accent: String,
    pub width: f32,
    pub height: f32,
    pub output_device: Option<String>,
    pub input_device: Option<String>,
    pub overdub_monitor: bool,
    pub recent_files: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "sedge".into(),
            scheme: "system".into(),
            accent: String::new(),
            width: 1280.0,
            height: 840.0,
            output_device: None,
            input_device: None,
            overdub_monitor: true,
            recent_files: Vec::new(),
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }

    pub fn record_recent(&mut self, file: PathBuf) {
        self.recent_files.retain(|p| p != &file);
        self.recent_files.insert(0, file);
        if self.recent_files.len() > 10 {
            self.recent_files.truncate(10);
        }
    }
}
