use crate::config::{BrowserSafeStrategy, DaemonConfig};
use crate::engines::EngineRegistry;
use crate::types::AppProfile;

pub const SETTINGS_APP_ID: &str = "io.github.longme179.WaylandVinput";

pub const HOTKEY_PRESETS: &[(&str, &str)] = &[
    ("alt+shift", "Alt + Shift (Default)"),
    ("ctrl+shift", "Ctrl + Shift"),
    ("ctrl+space", "Ctrl + Space"),
    ("super+space", "Super + Space"),
    ("alt+z", "Alt + Z"),
    ("ctrl+alt+v", "Ctrl + Alt + V"),
];

pub fn profile_display_name(profile: AppProfile) -> &'static str {
    match profile {
        AppProfile::AutoEn => "Auto-English",
        AppProfile::BrowserSafe => "Browser-Safe",
        AppProfile::StandardVi => "Standard VI",
    }
}

pub fn strategy_display_name(strategy: BrowserSafeStrategy) -> &'static str {
    match strategy {
        BrowserSafeStrategy::SpaceBackspace => "Space + Backspace (Recommended)",
        BrowserSafeStrategy::ShiftLeft => "Shift + Left",
    }
}

pub fn is_strict_telex_undo(restore_double_tone_undo: bool) -> bool {
    !restore_double_tone_undo
}

pub fn restore_double_tone_for_strict_undo(strict_undo: bool) -> bool {
    !strict_undo
}

pub fn macro_trigger_error(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Some("Trigger must not be empty");
    }
    if !trimmed.chars().all(|ch| ch.is_ascii_alphabetic()) {
        return Some("Triggers must use ASCII letters (a-z) only, with no accents, digits, or spaces");
    }
    None
}

pub fn normalize_macro_trigger(raw: &str) -> Result<String, &'static str> {
    if let Some(err) = macro_trigger_error(raw) {
        return Err(err);
    }
    Ok(raw.trim().to_ascii_lowercase())
}

pub fn set_macro(cfg: &mut DaemonConfig, trigger: &str, replacement: &str) -> Result<(String, String), &'static str> {
    let clean_trigger = normalize_macro_trigger(trigger)?;
    let clean_replacement = replacement.trim().to_string();
    if clean_replacement.is_empty() {
        return Err("Replacement must not be empty");
    }
    cfg.macros.retain(|k, _| !k.eq_ignore_ascii_case(&clean_trigger));
    cfg.macros.insert(clean_trigger.clone(), clean_replacement.clone());
    Ok((clean_trigger, clean_replacement))
}

pub fn remove_macro(cfg: &mut DaemonConfig, trigger: &str) -> bool {
    let needle = trigger.trim();
    if needle.is_empty() {
        return false;
    }
    let before = cfg.macros.len();
    cfg.macros.retain(|k, _| !k.eq_ignore_ascii_case(needle));
    cfg.macros.len() < before
}

pub fn format_macro_preview(trigger: &str, replacement: &str) -> String {
    let clean_trigger = trigger.trim().to_ascii_lowercase();
    let clean_replacement = replacement.trim();
    if clean_trigger.is_empty() || clean_replacement.is_empty() {
        return "ko → không · Ko → Không · KO → KHÔNG".to_string();
    }
    let cap_t = capitalize_first(&clean_trigger);
    let cap_r = capitalize_first(clean_replacement);
    if clean_trigger.chars().count() == 1 {
        return format!("{clean_trigger} → {clean_replacement} · {cap_t} → {cap_r}");
    }
    let up_t = clean_trigger.to_uppercase();
    let up_r = clean_replacement.to_uppercase();
    format!("{clean_trigger} → {clean_replacement} · {cap_t} → {cap_r} · {up_t} → {up_r}")
}

fn capitalize_first(text: &str) -> String {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out: String = first.to_uppercase().collect();
    out.push_str(chars.as_str());
    out
}

pub fn app_pattern_error(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Some("Pattern must not be empty");
    }
    if trimmed.contains('*') {
        if trimmed == "*" {
            return Some("Enter an app_id prefix before '*' (for example, org.mozilla.*)");
        }
        if trimmed.matches('*').count() > 1 || !trimmed.ends_with('*') {
            return Some("Wildcard '*' is only allowed once at the end (for example, org.mozilla.*)");
        }
    }
    None
}

pub fn validate_app_pattern(raw: &str) -> Result<String, &'static str> {
    if let Some(err) = app_pattern_error(raw) {
        return Err(err);
    }
    Ok(raw.trim().to_string())
}

pub fn patterns_for_profile(cfg: &DaemonConfig, profile: AppProfile) -> &[String] {
    match profile {
        AppProfile::AutoEn => &cfg.auto_en_apps,
        AppProfile::BrowserSafe => &cfg.browser_safe_apps,
        AppProfile::StandardVi => &cfg.standard_vi_apps,
    }
}

pub fn remove_app_pattern(cfg: &mut DaemonConfig, pattern: &str, profile: AppProfile) -> bool {
    let needle = pattern.trim();
    if needle.is_empty() {
        return false;
    }
    let list = match profile {
        AppProfile::AutoEn => &mut cfg.auto_en_apps,
        AppProfile::BrowserSafe => &mut cfg.browser_safe_apps,
        AppProfile::StandardVi => &mut cfg.standard_vi_apps,
    };
    let before = list.len();
    list.retain(|entry| !entry.eq_ignore_ascii_case(needle));
    list.len() < before
}

pub fn toggle_enabled_engine(
    current: &[String],
    engine_id: &str,
    enable: bool,
) -> Result<Vec<String>, &'static str> {
    if !EngineRegistry::is_known_engine(engine_id) {
        return Err("Unknown input engine");
    }
    let mut next: Vec<String> = current.to_vec();
    if enable {
        if !next.iter().any(|id| id == engine_id) {
            next.push(engine_id.to_string());
        }
        Ok(next)
    } else {
        let remaining: Vec<String> = next.into_iter().filter(|id| id != engine_id).collect();
        if remaining.is_empty() {
            return Err("At least one input language must remain enabled");
        }
        Ok(remaining)
    }
}
