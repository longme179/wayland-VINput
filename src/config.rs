use std::collections::HashMap;
use std::env;
use std::fmt;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::engine::MacroTable;
use crate::types::AppProfile;

const DEFAULT_AUTO_EN_APPS: &[&str] = &[
    "kitty",
    "foot",
    "alacritty",
    "wezterm",
    "org.wezfurlong.wezterm",
    "ghostty",
    "com.mitchellh.ghostty",
    "code",
    "code-oss",
    "codium",
    "antigravity-app",
    "neovide",
    "steam",
    "steam_app_*",
    "gamescope",
];

const DEFAULT_BROWSER_SAFE_APPS: &[&str] = &[
    "helium",
    "chromium",
    "chromium-browser",
    "google-chrome",
    "brave-browser",
    "vivaldi-stable",
    "firefox",
    "zen",
    "librewolf",
    "microsoft-edge",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BrowserSafeStrategy {
    #[default]
    SpaceBackspace,
    ShiftLeft,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonConfig {
    pub default_profile: AppProfile,
    pub browser_safe_strategy: BrowserSafeStrategy,
    pub restore_double_tone_undo: bool,
    pub auto_en_apps: Vec<String>,
    pub browser_safe_apps: Vec<String>,
    pub standard_vi_apps: Vec<String>,
    pub macros: HashMap<String, String>,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            default_profile: AppProfile::StandardVi,
            browser_safe_strategy: BrowserSafeStrategy::SpaceBackspace,
            restore_double_tone_undo: false,
            auto_en_apps: DEFAULT_AUTO_EN_APPS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            browser_safe_apps: DEFAULT_BROWSER_SAFE_APPS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            standard_vi_apps: Vec::new(),
            macros: HashMap::new(),
        }
    }
}

impl DaemonConfig {
    pub fn profile_for_app(&self, app_id: &str) -> AppProfile {
        if matches_any(&self.standard_vi_apps, app_id) {
            return AppProfile::StandardVi;
        }
        if matches_any(&self.browser_safe_apps, app_id) {
            return AppProfile::BrowserSafe;
        }
        if matches_any(&self.auto_en_apps, app_id) {
            return AppProfile::AutoEn;
        }
        self.default_profile
    }

    pub fn macro_table(&self) -> MacroTable {
        let mut table = MacroTable::new();
        for (trigger, replacement) in &self.macros {
            table.insert(trigger.clone(), replacement.clone());
        }
        table
    }
}

#[derive(Debug)]
pub enum ConfigError {
    Io(io::Error),
    Parse(toml::de::Error),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "failed to read config file: {err}"),
            Self::Parse(err) => write!(f, "failed to parse config TOML: {err}"),
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            Self::Parse(err) => Some(err),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct RawConfig {
    default_profile: Option<AppProfile>,
    browser_safe_strategy: Option<BrowserSafeStrategy>,
    restore_double_tone_undo: Option<bool>,
    profiles: Option<RawProfiles>,
    macros: Option<HashMap<String, String>>,
}

#[derive(Debug, Default, Deserialize)]
struct RawProfiles {
    auto_en: Option<Vec<String>>,
    browser_safe: Option<Vec<String>>,
    standard_vi: Option<Vec<String>>,
}

pub fn default_config_path() -> Option<PathBuf> {
    if let Some(xdg) = env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Some(PathBuf::from(xdg).join("wayland-im-vtech/config.toml"));
    }
    let home = env::var_os("HOME")?;
    if home.is_empty() {
        return None;
    }
    Some(PathBuf::from(home).join(".config/wayland-im-vtech/config.toml"))
}

pub fn parse_config_str(raw: &str) -> Result<DaemonConfig, ConfigError> {
    let parsed: RawConfig = toml::from_str(raw).map_err(ConfigError::Parse)?;
    let mut cfg = DaemonConfig::default();

    if let Some(profile) = parsed.default_profile {
        cfg.default_profile = profile;
    }
    if let Some(strategy) = parsed.browser_safe_strategy {
        cfg.browser_safe_strategy = strategy;
    }
    if let Some(restore) = parsed.restore_double_tone_undo {
        cfg.restore_double_tone_undo = restore;
    }
    if let Some(profiles) = parsed.profiles {
        if let Some(auto_en) = profiles.auto_en {
            cfg.auto_en_apps = auto_en;
        }
        if let Some(browser_safe) = profiles.browser_safe {
            cfg.browser_safe_apps = browser_safe;
        }
        if let Some(standard_vi) = profiles.standard_vi {
            cfg.standard_vi_apps = standard_vi;
        }
    }
    if let Some(macros) = parsed.macros {
        cfg.macros = macros;
    }

    Ok(cfg)
}

pub fn load_config(explicit_path: Option<&Path>) -> Result<DaemonConfig, ConfigError> {
    if let Some(path) = explicit_path {
        let raw = fs::read_to_string(path).map_err(ConfigError::Io)?;
        return parse_config_str(&raw);
    }

    let Some(path) = default_config_path() else {
        return Ok(DaemonConfig::default());
    };

    match fs::read_to_string(&path) {
        Ok(raw) => parse_config_str(&raw),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(DaemonConfig::default()),
        Err(err) => Err(ConfigError::Io(err)),
    }
}

fn matches_any(patterns: &[String], app_id: &str) -> bool {
    patterns
        .iter()
        .any(|pattern| matches_app_pattern(pattern, app_id))
}

fn matches_app_pattern(pattern: &str, app_id: &str) -> bool {
    if let Some(prefix) = pattern.strip_suffix('*') {
        if prefix.is_ascii() {
            app_id
                .get(..prefix.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
        } else {
            app_id.to_lowercase().starts_with(&prefix.to_lowercase())
        }
    } else if pattern.is_ascii() {
        app_id.eq_ignore_ascii_case(pattern)
    } else {
        app_id.to_lowercase() == pattern.to_lowercase()
    }
}
