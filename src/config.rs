use std::collections::{BTreeMap, HashMap};
use std::env;
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::engines::vi_telex::MacroTable;
use crate::engines::{ENGINE_VI_TELEX, EngineRegistry};
use crate::hotkey::ToggleHotkey;
use crate::types::AppProfile;

static TEMP_FILE_SEQ: AtomicU64 = AtomicU64::new(0);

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
    "io.github.longme179.WaylandVinput",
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
    "org.mozilla.firefox",
    "app.zen_browser.zen",
    "com.google.Chrome",
    "com.brave.Browser",
    "org.chromium.Chromium",
    "com.microsoft.Edge",
    "com.vivaldi.Vivaldi",
    "chrome-*",
    "msedge-*",
    "brave-*",
    "Slack",
    "com.slack.Slack",
    "teams-for-linux",
    "discord",
    "vesktop",
    "obsidian",
    "md.obsidian.Obsidian",
    "thunderbird",
    "org.mozilla.Thunderbird",
    "onlyoffice-desktopeditors",
    "Zalo",
    "notion-app",
    "Signal",
    "Element",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BrowserSafeStrategy {
    #[default]
    SpaceBackspace,
    ShiftLeft,
    Direct,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonConfig {
    pub default_profile: AppProfile,
    pub browser_safe_strategy: BrowserSafeStrategy,
    pub restore_double_tone_undo: bool,
    pub toggle_hotkey: ToggleHotkey,
    pub enabled_engines: Vec<String>,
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
            toggle_hotkey: ToggleHotkey::default(),
            enabled_engines: vec![ENGINE_VI_TELEX.to_string()],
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

    pub fn default_enabled_engine(&self) -> Option<&str> {
        self.enabled_engines.first().map(String::as_str)
    }

    pub fn set_enabled_engines(&mut self, engines: Vec<String>) -> Result<bool, String> {
        let normalized = EngineRegistry::normalize_enabled_engines(&engines)?;
        if self.enabled_engines == normalized {
            return Ok(false);
        }
        self.enabled_engines = normalized;
        Ok(true)
    }

    pub fn set_app_profile(&mut self, app_id: &str, profile: AppProfile) -> bool {
        let trimmed = app_id.trim();
        if trimmed.is_empty() {
            return false;
        }
        for list in [
            &mut self.auto_en_apps,
            &mut self.browser_safe_apps,
            &mut self.standard_vi_apps,
        ] {
            list.retain(|entry| !equals_ignore_case(entry, trimmed));
        }
        match profile {
            AppProfile::AutoEn => self.auto_en_apps.push(trimmed.to_string()),
            AppProfile::BrowserSafe => self.browser_safe_apps.push(trimmed.to_string()),
            AppProfile::StandardVi => self.standard_vi_apps.push(trimmed.to_string()),
        }
        true
    }

    pub fn merge_office_browser_safe_defaults(&mut self) -> usize {
        let mut added = 0usize;
        for &default_app in DEFAULT_BROWSER_SAFE_APPS {
            let exists = self
                .auto_en_apps
                .iter()
                .chain(self.browser_safe_apps.iter())
                .chain(self.standard_vi_apps.iter())
                .any(|existing| equals_ignore_case(existing, default_app));
            if !exists {
                self.browser_safe_apps.push(default_app.to_string());
                added += 1;
            }
        }
        added
    }
}

#[derive(Debug)]
pub enum ConfigError {
    Io(io::Error),
    Parse(toml::de::Error),
    Serialize(toml::ser::Error),
    InvalidValue(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "config file I/O error: {err}"),
            Self::Parse(err) => write!(f, "failed to parse config TOML: {err}"),
            Self::Serialize(err) => write!(f, "failed to serialize config TOML: {err}"),
            Self::InvalidValue(msg) => write!(f, "invalid config value: {msg}"),
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            Self::Parse(err) => Some(err),
            Self::Serialize(err) => Some(err),
            Self::InvalidValue(_) => None,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct RawConfig {
    default_profile: Option<AppProfile>,
    browser_safe_strategy: Option<BrowserSafeStrategy>,
    restore_double_tone_undo: Option<bool>,
    toggle_hotkey: Option<ToggleHotkey>,
    enabled_engines: Option<Vec<String>>,
    profiles: Option<RawProfiles>,
    macros: Option<HashMap<String, String>>,
}

#[derive(Debug, Default, Deserialize)]
struct RawProfiles {
    auto_en: Option<Vec<String>>,
    browser_safe: Option<Vec<String>>,
    standard_vi: Option<Vec<String>>,
}

#[derive(Serialize)]
struct SerializableConfig<'a> {
    default_profile: AppProfile,
    browser_safe_strategy: BrowserSafeStrategy,
    restore_double_tone_undo: bool,
    toggle_hotkey: ToggleHotkey,
    enabled_engines: &'a [String],
    profiles: SerializableProfiles<'a>,
    macros: BTreeMap<&'a str, &'a str>,
}

#[derive(Serialize)]
struct SerializableProfiles<'a> {
    auto_en: &'a [String],
    browser_safe: &'a [String],
    standard_vi: &'a [String],
}

pub fn default_config_path() -> Option<PathBuf> {
    if let Some(xdg) = env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Some(PathBuf::from(xdg).join("wayland-vinput/config.toml"));
    }
    let home = env::var_os("HOME")?;
    if home.is_empty() {
        return None;
    }
    Some(PathBuf::from(home).join(".config/wayland-vinput/config.toml"))
}

pub fn serialize_config(cfg: &DaemonConfig) -> Result<String, ConfigError> {
    let macros: BTreeMap<&str, &str> = cfg
        .macros
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let dto = SerializableConfig {
        default_profile: cfg.default_profile,
        browser_safe_strategy: cfg.browser_safe_strategy,
        restore_double_tone_undo: cfg.restore_double_tone_undo,
        toggle_hotkey: cfg.toggle_hotkey,
        enabled_engines: &cfg.enabled_engines,
        profiles: SerializableProfiles {
            auto_en: &cfg.auto_en_apps,
            browser_safe: &cfg.browser_safe_apps,
            standard_vi: &cfg.standard_vi_apps,
        },
        macros,
    };
    toml::to_string_pretty(&dto).map_err(ConfigError::Serialize)
}

struct ConfigFileLock {
    file: File,
}

impl ConfigFileLock {
    fn acquire(path: &Path) -> Result<Self, ConfigError> {
        let file_name = path.file_name().ok_or_else(|| {
            ConfigError::Io(io::Error::new(
                ErrorKind::InvalidInput,
                format!("invalid config file path: {}", path.display()),
            ))
        })?;
        let parent = match path.parent() {
            Some(dir) if !dir.as_os_str().is_empty() => {
                fs::create_dir_all(dir).map_err(ConfigError::Io)?;
                dir
            }
            _ => Path::new("."),
        };
        let mut lock_name = OsString::from(".");
        lock_name.push(file_name);
        lock_name.push(".lock");
        let lock_path = parent.join(lock_name);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(ConfigError::Io)?;
        loop {
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
            if rc == 0 {
                return Ok(Self { file });
            }
            let err = io::Error::last_os_error();
            if err.kind() != ErrorKind::Interrupted {
                return Err(ConfigError::Io(err));
            }
        }
    }
}

impl Drop for ConfigFileLock {
    fn drop(&mut self) {
        unsafe {
            let _ = libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

fn save_config_atomic_unlocked(path: &Path, cfg: &DaemonConfig) -> Result<(), ConfigError> {
    let serialized = serialize_config(cfg)?;
    let file_name = path.file_name().ok_or_else(|| {
        ConfigError::Io(io::Error::new(
            ErrorKind::InvalidInput,
            format!("invalid config file path: {}", path.display()),
        ))
    })?;
    let parent = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => {
            fs::create_dir_all(dir).map_err(ConfigError::Io)?;
            dir
        }
        _ => Path::new("."),
    };
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut tmp_name = file_name.to_os_string();
    tmp_name.push(format!(".tmp.{}.{nanos}.{seq}", std::process::id()));
    let tmp_path = parent.join(tmp_name);

    let write_res = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(serialized.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, path)?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(ConfigError::Io(err));
    }

    Ok(())
}

pub fn save_config_atomic(path: &Path, cfg: &DaemonConfig) -> Result<(), ConfigError> {
    let _lock = ConfigFileLock::acquire(path)?;
    save_config_atomic_unlocked(path, cfg)
}

pub fn update_config_atomic<F>(
    path: &Path,
    fallback: &DaemonConfig,
    mutate: F,
) -> Result<DaemonConfig, ConfigError>
where
    F: FnOnce(&mut DaemonConfig),
{
    let _lock = ConfigFileLock::acquire(path)?;
    let mut cfg = match fs::read_to_string(path) {
        Ok(raw) => parse_config_str(&raw).unwrap_or_else(|_| fallback.clone()),
        Err(err) if err.kind() == ErrorKind::NotFound => fallback.clone(),
        Err(err) => return Err(ConfigError::Io(err)),
    };
    mutate(&mut cfg);
    save_config_atomic_unlocked(path, &cfg)?;
    Ok(cfg)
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
    if let Some(hotkey) = parsed.toggle_hotkey {
        cfg.toggle_hotkey = hotkey;
    }
    if let Some(engines) = parsed.enabled_engines {
        cfg.enabled_engines = EngineRegistry::normalize_enabled_engines(&engines)
            .map_err(ConfigError::InvalidValue)?;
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

fn equals_ignore_case(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(b)
    } else {
        a.to_lowercase() == b.to_lowercase()
    }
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
    } else {
        equals_ignore_case(pattern, app_id)
    }
}
