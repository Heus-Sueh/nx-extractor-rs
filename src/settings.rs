use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::lang::Language;
use crate::platform;

/// Theme preference persisted across launches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

/// User settings stored in `settings.json` (compatible with original field names).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    #[serde(rename = "Prod", alias = "prod")]
    pub prod_keys: String,
    #[serde(rename = "Title", alias = "title")]
    pub title_keys: String,
    #[serde(rename = "Out", alias = "out")]
    pub extract_out: String,
    #[serde(rename = "ConvOut", alias = "conv_out")]
    pub convert_out: String,
    #[serde(rename = "FwOut", alias = "fw_out")]
    pub firmware_out: String,
    #[serde(rename = "Lang", alias = "lang")]
    pub language: Language,
    #[serde(rename = "Theme", alias = "theme")]
    pub theme: ThemeMode,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            prod_keys: String::new(),
            title_keys: String::new(),
            extract_out: String::new(),
            convert_out: String::new(),
            firmware_out: String::new(),
            language: Language::En,
            theme: ThemeMode::System,
        }
    }
}

impl AppSettings {
    pub fn path() -> PathBuf {
        platform::config_dir().join("settings.json")
    }

    pub fn load() -> Self {
        let mut s: Self = fs::read_to_string(Self::path())
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        s.fill_defaults();
        s
    }

    pub fn fill_defaults(&mut self) {
        if self.prod_keys.trim().is_empty() {
            let (prod, title) = platform::detect_keys();
            if let Some(p) = prod {
                self.prod_keys = p.to_string_lossy().into_owned();
            }
            if self.title_keys.trim().is_empty()
                && let Some(t) = title
            {
                self.title_keys = t.to_string_lossy().into_owned();
            }
        }
        if self.extract_out.trim().is_empty() {
            self.extract_out = platform::default_output_dir("extracted")
                .to_string_lossy()
                .into_owned();
        }
        if self.convert_out.trim().is_empty() {
            self.convert_out = platform::default_output_dir("converted")
                .to_string_lossy()
                .into_owned();
        }
        if self.firmware_out.trim().is_empty() {
            self.firmware_out = platform::default_output_dir("patched")
                .to_string_lossy()
                .into_owned();
        }
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }
}
