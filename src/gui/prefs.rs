use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::config::default_config_path;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePreference {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::System,
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuiPrefs {
    pub theme: ThemePreference,
    pub show_mode_popup: bool,
    pub show_mode_popup_on_focus_change: bool,
}

impl Default for GuiPrefs {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            show_mode_popup: true,
            show_mode_popup_on_focus_change: false,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct GuiPrefsFile {
    #[serde(default)]
    theme: String,
    #[serde(default = "default_true")]
    show_mode_popup: bool,
    #[serde(default)]
    show_mode_popup_on_focus_change: bool,
}

pub fn gui_prefs_path_for_config(config_path: Option<&Path>) -> PathBuf {
    let base = config_path
        .map(Path::to_path_buf)
        .or_else(default_config_path)
        .unwrap_or_else(|| PathBuf::from("config.toml"));
    base.parent()
        .map(|parent| parent.join("gui.json"))
        .unwrap_or_else(|| PathBuf::from("gui.json"))
}

pub fn load_gui_prefs(path: Option<&Path>) -> GuiPrefs {
    let target = path
        .map(Path::to_path_buf)
        .unwrap_or_else(|| gui_prefs_path_for_config(None));
    let Ok(raw) = fs::read_to_string(&target) else {
        return GuiPrefs::default();
    };
    let Ok(parsed) = serde_json::from_str::<GuiPrefsFile>(&raw) else {
        return GuiPrefs::default();
    };
    GuiPrefs {
        theme: ThemePreference::from_str_lossy(&parsed.theme),
        show_mode_popup: parsed.show_mode_popup,
        show_mode_popup_on_focus_change: parsed.show_mode_popup_on_focus_change,
    }
}

pub fn save_gui_prefs_atomic(prefs: GuiPrefs, path: Option<&Path>) -> io::Result<PathBuf> {
    let target = path
        .map(Path::to_path_buf)
        .unwrap_or_else(|| gui_prefs_path_for_config(None));
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let payload = GuiPrefsFile {
        theme: prefs.theme.as_str().to_string(),
        show_mode_popup: prefs.show_mode_popup,
        show_mode_popup_on_focus_change: prefs.show_mode_popup_on_focus_change,
    };
    let mut text = serde_json::to_string_pretty(&payload)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    text.push('\n');

    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("gui.json");
    let tmp_path = target.with_file_name(format!(".{file_name}.{}.{}.tmp", std::process::id(), seq));

    let write_res = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, &target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(target)
}

pub fn load_gui_theme(path: Option<&Path>) -> ThemePreference {
    load_gui_prefs(path).theme
}

pub fn save_gui_theme_atomic(pref: ThemePreference, path: Option<&Path>) -> io::Result<PathBuf> {
    let mut prefs = load_gui_prefs(path);
    prefs.theme = pref;
    save_gui_prefs_atomic(prefs, path)
}
