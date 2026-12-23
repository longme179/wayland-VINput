from __future__ import annotations

from collections.abc import Callable, Iterator
from contextlib import contextmanager
from dataclasses import dataclass, field
import fcntl
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import threading
import tomllib
from typing import TypeVar

try:
    from .ipc_client import default_socket_path, send_command as ipc_send_command
except ImportError:
    from ipc_client import default_socket_path, send_command as ipc_send_command

SETTINGS_APP_ID: str = "io.github.longme179.WaylandVinput"

DEFAULT_AUTO_EN_APPS: tuple[str, ...] = (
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
    SETTINGS_APP_ID,
)

DEFAULT_BROWSER_SAFE_APPS: tuple[str, ...] = (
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
)

VALID_PROFILES: tuple[str, ...] = ("standard-vi", "browser-safe", "auto-en")
VALID_BROWSER_SAFE_STRATEGIES: tuple[str, ...] = ("space-backspace", "shift-left")
VALID_UI_THEMES: tuple[str, ...] = ("system", "light", "dark")
DEFAULT_UI_THEME: str = "system"

ENGINE_SPECS: tuple[tuple[str, str, str, str], ...] = (
    (
        "vi-telex",
        "VI",
        "Vietnamese (Telex)",
        "Direct Vietnamese Telex typing via static XKB keymap",
    ),
    (
        "zh-pinyin",
        "ZH",
        "Chinese (Pinyin)",
        "Simplified Chinese Pinyin with 1-9 candidate popup",
    ),
)
VALID_ENGINES: tuple[str, ...] = tuple(spec[0] for spec in ENGINE_SPECS)
DEFAULT_ENABLED_ENGINES: tuple[str, ...] = ("vi-telex",)
_ENGINE_SPEC_BY_ID: dict[str, tuple[str, str, str, str]] = {
    spec[0]: spec for spec in ENGINE_SPECS
}

DEFAULT_TOGGLE_HOTKEY: str = "ctrl+shift"
TOGGLE_HOTKEY_PRESETS: tuple[tuple[str, str], ...] = (
    ("ctrl+shift", "Ctrl + Shift (Modifier tap)"),
    ("alt+shift", "Alt + Shift (Modifier tap)"),
    ("alt+z", "Alt + Z (EVKey / UniKey style)"),
    ("ctrl+space", "Ctrl + Space"),
    ("alt+grave", "Alt + `"),
    ("ctrl+shift+space", "Ctrl + Shift + Space"),
)

_MODIFIER_DEFS: tuple[tuple[str, str, tuple[str, ...]], ...] = (
    ("ctrl", "Ctrl", ("ctrl", "control")),
    ("alt", "Alt", ("alt",)),
    ("shift", "Shift", ("shift",)),
    ("super", "Super", ("super", "meta", "win", "mod")),
)
MODIFIER_ORDER: tuple[str, ...] = tuple(canonical for canonical, _, _ in _MODIFIER_DEFS)
MODIFIER_KEYCAPS: dict[str, str] = {
    canonical: keycap for canonical, keycap, _ in _MODIFIER_DEFS
}
_MODIFIER_BY_ALIAS: dict[str, str] = {
    alias: canonical
    for canonical, _, aliases in _MODIFIER_DEFS
    for alias in aliases
}
_EMERGENCY_MODS: frozenset[str] = frozenset({"ctrl", "alt", "shift"})


@dataclass(frozen=True)
class _HotkeyKeyDef:
    canonical: str
    keycap: str
    aliases: tuple[str, ...] = ()
    allow_standalone: bool = False


_HOTKEY_KEY_DEFS: tuple[_HotkeyKeyDef, ...] = (
    *(_HotkeyKeyDef(ch, ch.upper()) for ch in "abcdefghijklmnopqrstuvwxyz"),
    *(_HotkeyKeyDef(d, d) for d in "0123456789"),
    _HotkeyKeyDef("space", "Space"),
    _HotkeyKeyDef("tab", "Tab"),
    _HotkeyKeyDef("enter", "Enter", ("return",)),
    _HotkeyKeyDef("backspace", "Backspace", ("bksp",)),
    _HotkeyKeyDef("esc", "Esc", ("escape",)),
    _HotkeyKeyDef("grave", "`", ("`", "backtick")),
    _HotkeyKeyDef("minus", "-", ("-",)),
    _HotkeyKeyDef("equal", "=", ("=",)),
    _HotkeyKeyDef("leftbrace", "[", ("[",)),
    _HotkeyKeyDef("rightbrace", "]", ("]",)),
    _HotkeyKeyDef("backslash", "\\", ("\\",)),
    _HotkeyKeyDef("semicolon", ";", (";",)),
    _HotkeyKeyDef("apostrophe", "'", ("'",)),
    _HotkeyKeyDef("comma", ",", (",",)),
    _HotkeyKeyDef("dot", ".", (".", "period")),
    _HotkeyKeyDef("slash", "/", ("/",)),
    *(
        _HotkeyKeyDef(f"f{n}", f"F{n}", allow_standalone=True)
        for n in range(1, 13)
    ),
    _HotkeyKeyDef("pause", "Pause", allow_standalone=True),
    _HotkeyKeyDef("scrolllock", "ScrollLock", allow_standalone=True),
    _HotkeyKeyDef("insert", "Insert", ("ins",), allow_standalone=True),
    _HotkeyKeyDef("capslock", "CapsLock", ("caps",), allow_standalone=True),
    _HotkeyKeyDef("home", "Home"),
    _HotkeyKeyDef("end", "End"),
    _HotkeyKeyDef("pageup", "PageUp", ("pgup",)),
    _HotkeyKeyDef("pagedown", "PageDown", ("pgdn",)),
    _HotkeyKeyDef("delete", "Delete", ("del",)),
    _HotkeyKeyDef("up", "Up"),
    _HotkeyKeyDef("down", "Down"),
    _HotkeyKeyDef("left", "Left"),
    _HotkeyKeyDef("right", "Right"),
)
_KEY_DEF_BY_ALIAS: dict[str, _HotkeyKeyDef] = {}
for _key_def in _HOTKEY_KEY_DEFS:
    _KEY_DEF_BY_ALIAS[_key_def.canonical] = _key_def
    for _alias in _key_def.aliases:
        _KEY_DEF_BY_ALIAS[_alias] = _key_def

_NIRI_TOKEN_ALIASES: dict[str, str] = {
    "bracketleft": "leftbrace",
    "bracketright": "rightbrace",
    "period": "dot",
    "page_up": "pageup",
    "prior": "pageup",
    "page_down": "pagedown",
    "next": "pagedown",
    "escape": "esc",
    "return": "enter",
    "backspace": "backspace",
    "caps_lock": "capslock",
    "scroll_lock": "scrolllock",
    "iso_left_tab": "tab",
}

_BARE_TOML_KEY_RE = re.compile(r"^[A-Za-z0-9_-]+$")
_KDL_INCLUDE_RE = re.compile(r'^include(?:\s+[^\s"{}]+)*\s+"([^"]+)"')
_KDL_BINDS_RE = re.compile(r"^binds(?:\s|\{|$)")
DAEMON_UNIT = "wayland-vinput.service"
TRAY_UNIT = "wayland-vinput-tray.service"
_CONFIG_WRITE_LOCK = threading.RLock()
_CONFIG_LOCK_STATE = threading.local()
_T = TypeVar("_T")


def normalize_enabled_engines(raw: object) -> list[str]:
    if not isinstance(raw, list) or not all(isinstance(item, str) for item in raw):
        raise ValueError("enabled_engines must be a list of strings")
    normalized: list[str] = []
    for entry in raw:
        trimmed = entry.strip()
        if not trimmed:
            raise ValueError("enabled_engines must not contain empty engine ids")
        if trimmed not in _ENGINE_SPEC_BY_ID:
            available = ", ".join(VALID_ENGINES)
            raise ValueError(
                f"unknown input engine {trimmed!r} (available: {available})"
            )
        if trimmed not in normalized:
            normalized.append(trimmed)
    if not normalized:
        raise ValueError("enabled_engines must contain at least one engine")
    return normalized


def engine_short_badge(engine_id: str | None) -> str:
    if not engine_id:
        return "IM"
    spec = _ENGINE_SPEC_BY_ID.get(engine_id)
    if spec is not None:
        return spec[1]
    cleaned = engine_id.strip()
    return cleaned[:2].upper() if cleaned else "IM"


def engine_display_name(engine_id: str | None) -> str:
    if not engine_id:
        return "English"
    spec = _ENGINE_SPEC_BY_ID.get(engine_id)
    if spec is not None:
        return spec[2]
    return engine_id


def toggle_enabled_engine(
    current_engines: list[str],
    engine_id: str,
    enabled: bool,
) -> list[str]:
    if engine_id not in _ENGINE_SPEC_BY_ID:
        available = ", ".join(VALID_ENGINES)
        raise ValueError(
            f"unknown input engine {engine_id!r} (available: {available})"
        )
    ordered = list(current_engines)
    if enabled:
        if engine_id not in ordered:
            ordered.append(engine_id)
        return ordered
    return [existing for existing in ordered if existing != engine_id]


def macro_trigger_error(raw: str) -> str | None:
    trimmed = raw.strip()
    if not trimmed:
        return "Trigger must not be empty"
    if not (trimmed.isascii() and trimmed.isalpha()):
        return "Triggers must use ASCII letters (a-z) only, with no accents, digits, or spaces"
    return None


def normalize_macro_trigger(raw: str) -> str:
    err = macro_trigger_error(raw)
    if err is not None:
        raise ValueError(err)
    return raw.strip().lower()


def normalize_macros_dict(macros: dict[str, str]) -> dict[str, str]:
    normalized: dict[str, str] = {}
    for key, value in macros.items():
        clean_key = key.strip().lower()
        if not clean_key:
            continue
        normalized[clean_key] = value
    return normalized


def set_macro(cfg: DaemonConfig, trigger: str, replacement: str) -> tuple[str, str]:
    clean_trigger = normalize_macro_trigger(trigger)
    clean_replacement = replacement.strip()
    if not clean_replacement:
        raise ValueError("Replacement must not be empty")
    cfg.macros = normalize_macros_dict(cfg.macros)
    cfg.macros[clean_trigger] = clean_replacement
    return (clean_trigger, clean_replacement)


def remove_macro(cfg: DaemonConfig, trigger: str) -> bool:
    needle = trigger.strip().lower()
    if not needle:
        return False
    removed = False
    remaining: dict[str, str] = {}
    for key, value in cfg.macros.items():
        if key.strip().lower() == needle:
            removed = True
        else:
            remaining[key] = value
    if removed:
        cfg.macros = remaining
    return removed


def app_pattern_error(raw: str) -> str | None:
    trimmed = raw.strip()
    if not trimmed:
        return "Pattern must not be empty"
    if "*" in trimmed:
        if trimmed == "*":
            return "Enter an app_id prefix before '*' (for example, org.mozilla.*)"
        if trimmed.count("*") > 1 or not trimmed.endswith("*"):
            return "Wildcard '*' is only allowed once at the end (for example, org.mozilla.*)"
    return None


def validate_app_pattern(raw: str) -> str:
    err = app_pattern_error(raw)
    if err is not None:
        raise ValueError(err)
    return raw.strip()


def matches_app_pattern(pattern: str, app_id: str) -> bool:
    if pattern.endswith("*"):
        prefix = pattern[:-1]
        return app_id.casefold().startswith(prefix.casefold())
    return app_id.casefold() == pattern.casefold()


def profile_for_app(cfg: DaemonConfig, app_id: str) -> str:
    if any(matches_app_pattern(pat, app_id) for pat in cfg.standard_vi_apps):
        return "standard-vi"
    if any(matches_app_pattern(pat, app_id) for pat in cfg.browser_safe_apps):
        return "browser-safe"
    if any(matches_app_pattern(pat, app_id) for pat in cfg.auto_en_apps):
        return "auto-en"
    return cfg.default_profile


def filter_picker_windows(windows: list[dict]) -> list[dict]:
    hidden = SETTINGS_APP_ID.casefold()
    return [
        win
        for win in windows
        if str(win.get("app_id", "")).strip().casefold() != hidden
    ]


def _parse_toggle_hotkey(raw: str) -> tuple[tuple[str, ...], _HotkeyKeyDef | None]:
    if not isinstance(raw, str):
        raise ValueError("toggle_hotkey must be a string")
    trimmed = raw.strip()
    if not trimmed:
        raise ValueError("toggle hotkey must not be empty")

    mods: set[str] = set()
    key_def: _HotkeyKeyDef | None = None

    for part in trimmed.split("+"):
        token = part.strip()
        if not token:
            raise ValueError(f"invalid empty token in toggle hotkey: {raw!r}")
        lower = token.lower()
        mod = _MODIFIER_BY_ALIAS.get(lower)
        if mod is not None:
            if mod in mods:
                raise ValueError(f"duplicate modifier {token!r} in toggle hotkey: {raw!r}")
            mods.add(mod)
            continue
        found_key = _KEY_DEF_BY_ALIAS.get(lower)
        if found_key is not None:
            if key_def is not None:
                raise ValueError(
                    f"toggle hotkey must contain at most one non-modifier key: {raw!r}"
                )
            key_def = found_key
            continue
        raise ValueError(f"unknown key {token!r} in toggle hotkey: {raw!r}")

    ordered_mods = tuple(canonical for canonical in MODIFIER_ORDER if canonical in mods)
    if key_def is None:
        if len(ordered_mods) < 2:
            raise ValueError(
                "modifier-only toggle hotkey requires at least two modifiers"
            )
        return (ordered_mods, None)

    if not ordered_mods and not key_def.allow_standalone:
        raise ValueError(
            f"key '{key_def.canonical}' requires a modifier "
            f"(e.g. ctrl+{key_def.canonical}, alt+{key_def.canonical})"
        )
    if key_def.canonical == "esc" and mods == _EMERGENCY_MODS:
        raise ValueError(
            "toggle hotkey cannot collide with emergency ungrab chord (ctrl+alt+shift+esc)"
        )
    return (ordered_mods, key_def)


def normalize_toggle_hotkey(raw: str) -> str:
    ordered_mods, key_def = _parse_toggle_hotkey(raw)
    parts = list(ordered_mods)
    if key_def is not None:
        parts.append(key_def.canonical)
    return "+".join(parts)


def hotkey_keycaps(hotkey: str) -> list[str]:
    ordered_mods, key_def = _parse_toggle_hotkey(hotkey)
    caps = [MODIFIER_KEYCAPS[mod] for mod in ordered_mods]
    if key_def is not None:
        caps.append(key_def.keycap)
    return caps


def format_hotkey_label(hotkey: str) -> str:
    return " + ".join(hotkey_keycaps(hotkey))


def is_modifier_only_hotkey(hotkey: str) -> bool:
    _, key_def = _parse_toggle_hotkey(hotkey)
    return key_def is None


@dataclass
class DaemonConfig:
    default_profile: str = "standard-vi"
    browser_safe_strategy: str = "space-backspace"
    restore_double_tone_undo: bool = False
    toggle_hotkey: str = DEFAULT_TOGGLE_HOTKEY
    enabled_engines: list[str] = field(
        default_factory=lambda: list(DEFAULT_ENABLED_ENGINES)
    )
    auto_en_apps: list[str] = field(default_factory=lambda: list(DEFAULT_AUTO_EN_APPS))
    browser_safe_apps: list[str] = field(
        default_factory=lambda: list(DEFAULT_BROWSER_SAFE_APPS)
    )
    standard_vi_apps: list[str] = field(default_factory=list)
    macros: dict[str, str] = field(default_factory=dict)

    def apps_for_profile(self, profile: str) -> list[str]:
        if profile == "auto-en":
            return self.auto_en_apps
        if profile == "browser-safe":
            return self.browser_safe_apps
        if profile == "standard-vi":
            return self.standard_vi_apps
        raise ValueError(f"invalid profile: {profile!r}")


def default_config_path() -> Path:
    xdg = os.environ.get("XDG_CONFIG_HOME")
    if xdg:
        return Path(xdg) / "wayland-vinput" / "config.toml"
    return Path.home() / ".config" / "wayland-vinput" / "config.toml"


def _require_str_list(value: object, field_name: str) -> list[str]:
    if not isinstance(value, list) or not all(isinstance(item, str) for item in value):
        raise ValueError(f"{field_name} must be a list of strings")
    return list(value)


def parse_config_str(raw: str) -> DaemonConfig:
    parsed = tomllib.loads(raw)
    cfg = DaemonConfig()

    if "default_profile" in parsed:
        profile = parsed["default_profile"]
        if not isinstance(profile, str) or profile not in VALID_PROFILES:
            raise ValueError(f"invalid default_profile: {profile!r}")
        cfg.default_profile = profile

    if "browser_safe_strategy" in parsed:
        strategy = parsed["browser_safe_strategy"]
        if (
            not isinstance(strategy, str)
            or strategy not in VALID_BROWSER_SAFE_STRATEGIES
        ):
            raise ValueError(f"invalid browser_safe_strategy: {strategy!r}")
        cfg.browser_safe_strategy = strategy

    if "restore_double_tone_undo" in parsed:
        restore = parsed["restore_double_tone_undo"]
        if not isinstance(restore, bool):
            raise ValueError("restore_double_tone_undo must be a boolean")
        cfg.restore_double_tone_undo = restore

    if "toggle_hotkey" in parsed:
        raw_hotkey = parsed["toggle_hotkey"]
        if not isinstance(raw_hotkey, str):
            raise ValueError("toggle_hotkey must be a string")
        cfg.toggle_hotkey = normalize_toggle_hotkey(raw_hotkey)

    if "enabled_engines" in parsed:
        cfg.enabled_engines = normalize_enabled_engines(parsed["enabled_engines"])

    if "profiles" in parsed:
        profiles = parsed["profiles"]
        if not isinstance(profiles, dict):
            raise ValueError("profiles must be a table")
        if "auto_en" in profiles:
            cfg.auto_en_apps = _require_str_list(profiles["auto_en"], "profiles.auto_en")
        if "browser_safe" in profiles:
            cfg.browser_safe_apps = _require_str_list(
                profiles["browser_safe"], "profiles.browser_safe"
            )
        if "standard_vi" in profiles:
            cfg.standard_vi_apps = _require_str_list(
                profiles["standard_vi"], "profiles.standard_vi"
            )

    if "macros" in parsed:
        macros = parsed["macros"]
        if not isinstance(macros, dict) or not all(
            isinstance(k, str) and isinstance(v, str) for k, v in macros.items()
        ):
            raise ValueError("macros must be a table of string pairs")
        cfg.macros = normalize_macros_dict(macros)

    return cfg


def load_config(path: Path | None = None) -> DaemonConfig:
    target = path if path is not None else default_config_path()
    if not target.exists():
        return DaemonConfig()
    return parse_config_str(target.read_text(encoding="utf-8"))


def _toml_string(value: str) -> str:
    return json.dumps(value, ensure_ascii=False).replace("\x7f", "\\u007f")


def _toml_key(key: str) -> str:
    if _BARE_TOML_KEY_RE.match(key):
        return key
    return _toml_string(key)


def _format_toml_array(name: str, items: list[str]) -> list[str]:
    if not items:
        return [f"{name} = []"]
    lines = [f"{name} = ["]
    for item in items:
        lines.append(f"    {_toml_string(item)},")
    lines.append("]")
    return lines


def serialize_config(cfg: DaemonConfig) -> str:
    if cfg.default_profile not in VALID_PROFILES:
        raise ValueError(f"invalid default_profile: {cfg.default_profile!r}")
    if cfg.browser_safe_strategy not in VALID_BROWSER_SAFE_STRATEGIES:
        raise ValueError(
            f"invalid browser_safe_strategy: {cfg.browser_safe_strategy!r}"
        )
    canonical_hotkey = normalize_toggle_hotkey(cfg.toggle_hotkey)
    normalized_engines = normalize_enabled_engines(cfg.enabled_engines)

    lines: list[str] = [
        f"default_profile = {_toml_string(cfg.default_profile)}",
        f"browser_safe_strategy = {_toml_string(cfg.browser_safe_strategy)}",
        f"restore_double_tone_undo = {'true' if cfg.restore_double_tone_undo else 'false'}",
        f"toggle_hotkey = {_toml_string(canonical_hotkey)}",
    ]
    lines.extend(_format_toml_array("enabled_engines", normalized_engines))
    lines.extend(["", "[profiles]"])
    lines.extend(_format_toml_array("auto_en", cfg.auto_en_apps))
    lines.extend(_format_toml_array("browser_safe", cfg.browser_safe_apps))
    lines.extend(_format_toml_array("standard_vi", cfg.standard_vi_apps))
    lines.extend(["", "[macros]"])

    for trigger, replacement in sorted(normalize_macros_dict(cfg.macros).items()):
        lines.append(f"{_toml_key(trigger)} = {_toml_string(replacement)}")

    return "\n".join(lines) + "\n"


def _write_text_atomic(path: Path, content: str) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)

    tmp_path: Path | None = None
    try:
        with tempfile.NamedTemporaryFile(
            mode="w",
            encoding="utf-8",
            dir=path.parent,
            prefix=f".{path.name}.",
            suffix=".tmp",
            delete=False,
        ) as handle:
            tmp_path = Path(handle.name)
            handle.write(content)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp_path, path)
        tmp_path = None
    finally:
        if tmp_path is not None:
            try:
                tmp_path.unlink()
            except FileNotFoundError:
                pass

    return path


def _config_lock_path(path: Path) -> Path:
    return path.parent / f".{path.name}.lock"


@contextmanager
def _config_file_lock(path: Path) -> Iterator[None]:
    lock_path = _config_lock_path(path).resolve(strict=False)
    held: set[Path] | None = getattr(_CONFIG_LOCK_STATE, "held", None)
    if held is None:
        held = set()
        _CONFIG_LOCK_STATE.held = held
    if lock_path in held:
        yield
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    handle = open(lock_path, "a+", encoding="utf-8")
    try:
        fcntl.flock(handle.fileno(), fcntl.LOCK_EX)
        held.add(lock_path)
        try:
            yield
        finally:
            held.discard(lock_path)
            fcntl.flock(handle.fileno(), fcntl.LOCK_UN)
    finally:
        handle.close()


def save_config_atomic(cfg: DaemonConfig, path: Path | None = None) -> Path:
    target = path if path is not None else default_config_path()
    serialized = serialize_config(cfg)
    with _CONFIG_WRITE_LOCK, _config_file_lock(target):
        return _write_text_atomic(target, serialized)


def stat_config_file(path: Path | None = None) -> tuple[int, int, int] | None:
    target = path if path is not None else default_config_path()
    try:
        st = target.stat()
    except OSError:
        return None
    return (st.st_ino, st.st_mtime_ns, st.st_size)


def update_config_atomic(
    mutator: Callable[[DaemonConfig], _T],
    path: Path | None = None,
) -> tuple[DaemonConfig, _T]:
    target = path if path is not None else default_config_path()
    with _CONFIG_WRITE_LOCK, _config_file_lock(target):
        fresh = load_config(target)
        result = mutator(fresh)
        save_config_atomic(fresh, target)
        return (fresh, result)


def gui_prefs_path_for_config(config_path: Path | None = None) -> Path:
    base = config_path if config_path is not None else default_config_path()
    return base.parent / "gui.json"


def load_gui_theme(path: Path | None = None) -> str:
    target = path if path is not None else gui_prefs_path_for_config()
    try:
        raw = target.read_text(encoding="utf-8")
        parsed = json.loads(raw)
    except (OSError, ValueError):
        return DEFAULT_UI_THEME
    if not isinstance(parsed, dict):
        return DEFAULT_UI_THEME
    theme = parsed.get("theme")
    if isinstance(theme, str) and theme in VALID_UI_THEMES:
        return theme
    return DEFAULT_UI_THEME


def save_gui_theme_atomic(theme: str, path: Path | None = None) -> Path:
    if not isinstance(theme, str) or theme not in VALID_UI_THEMES:
        raise ValueError(f"invalid ui theme: {theme!r}")
    target = path if path is not None else gui_prefs_path_for_config()
    content = json.dumps({"theme": theme}, indent=2) + "\n"
    return _write_text_atomic(target, content)


def set_app_profile(cfg: DaemonConfig, app_id: str, profile: str) -> bool:
    if app_pattern_error(app_id) is not None:
        return False
    trimmed = app_id.strip()
    target_list = cfg.apps_for_profile(profile)
    needle = trimmed.casefold()
    for prof in VALID_PROFILES:
        apps = cfg.apps_for_profile(prof)
        apps[:] = [p for p in apps if p.casefold() != needle]
    target_list.append(trimmed)
    return True


def remove_app_pattern(cfg: DaemonConfig, pattern: str, profile: str) -> bool:
    target_list = cfg.apps_for_profile(profile)
    needle = pattern.strip().casefold()
    if not needle:
        return False
    filtered = [entry for entry in target_list if entry.casefold() != needle]
    if len(filtered) == len(target_list):
        return False
    target_list[:] = filtered
    return True


def parse_niri_windows_json(raw: str) -> list[dict]:
    try:
        data = json.loads(raw)
    except json.JSONDecodeError:
        return []
    if not isinstance(data, list):
        return []

    by_key: dict[str, dict] = {}
    for entry in data:
        if not isinstance(entry, dict):
            continue
        raw_app_id = entry.get("app_id")
        if not isinstance(raw_app_id, str):
            continue
        app_id = raw_app_id.strip()
        if not app_id:
            continue

        raw_title = entry.get("title")
        title = raw_title if isinstance(raw_title, str) else ""
        is_focused = bool(entry.get("is_focused", False))
        key = app_id.casefold()

        existing = by_key.get(key)
        if existing is None:
            by_key[key] = {
                "app_id": app_id,
                "title": title,
                "is_focused": is_focused,
            }
        elif is_focused and not existing["is_focused"]:
            by_key[key] = {
                "app_id": app_id,
                "title": title,
                "is_focused": True,
            }
        elif is_focused == existing["is_focused"] and not existing["title"] and title:
            existing["title"] = title

    return sorted(
        by_key.values(),
        key=lambda item: (not item["is_focused"], item["app_id"].casefold()),
    )


def _list_hyprland_windows() -> list[dict]:
    try:
        proc = subprocess.run(
            ["hyprctl", "-j", "clients"],
            capture_output=True,
            text=True,
            timeout=2.0,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return []
    if proc.returncode != 0:
        return []
    try:
        raw = json.loads(proc.stdout)
    except json.JSONDecodeError:
        return []
    if not isinstance(raw, list):
        return []
    mapped: list[dict] = []
    for item in raw:
        if not isinstance(item, dict):
            continue
        app_id = item.get("class") or item.get("initialClass") or ""
        if isinstance(app_id, str) and app_id.strip():
            mapped.append({"app_id": app_id, "is_focused": False})
    return parse_niri_windows_json(json.dumps(mapped))


def _collect_sway_nodes(node: object, out: list[dict]) -> None:
    if not isinstance(node, dict):
        return
    node_type = node.get("type")
    if node_type in ("con", "floating_con"):
        app_id = node.get("app_id")
        if not app_id and isinstance(node.get("window_properties"), dict):
            app_id = node["window_properties"].get("class")
        if isinstance(app_id, str) and app_id.strip():
            out.append({"app_id": app_id, "is_focused": bool(node.get("focused"))})
    for key in ("nodes", "floating_nodes"):
        children = node.get(key)
        if isinstance(children, list):
            for child in children:
                _collect_sway_nodes(child, out)


def _list_sway_windows() -> list[dict]:
    try:
        proc = subprocess.run(
            ["swaymsg", "-t", "get_tree"],
            capture_output=True,
            text=True,
            timeout=2.0,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return []
    if proc.returncode != 0:
        return []
    try:
        root = json.loads(proc.stdout)
    except json.JSONDecodeError:
        return []
    collected: list[dict] = []
    _collect_sway_nodes(root, collected)
    return parse_niri_windows_json(json.dumps(collected))


def list_niri_windows(socket_path: Path | None = None) -> list[dict]:
    if socket_path is not None:
        try:
            reply = ipc_send_command({"cmd": "list_windows"}, socket_path)
            raw_windows = reply.get("windows")
            if isinstance(raw_windows, list) and raw_windows:
                return parse_niri_windows_json(json.dumps(raw_windows))
        except Exception:
            pass
    if os.environ.get("NIRI_SOCKET"):
        try:
            proc = subprocess.run(
                ["niri", "msg", "-j", "windows"],
                capture_output=True,
                text=True,
                timeout=2.0,
                check=False,
            )
            if proc.returncode == 0:
                return parse_niri_windows_json(proc.stdout)
        except (OSError, subprocess.SubprocessError):
            pass
    if os.environ.get("HYPRLAND_INSTANCE_SIGNATURE"):
        windows = _list_hyprland_windows()
        if windows:
            return windows
    if os.environ.get("SWAYSOCK"):
        windows = _list_sway_windows()
        if windows:
            return windows
    return []


def find_vinput_binary(binary: str | None = None) -> Path:
    if binary:
        candidate = Path(binary)
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return candidate
        raise FileNotFoundError(f"wayland-vinput binary not executable: {binary}")

    local_bin = Path.home() / ".local" / "bin" / "wayland-vinput"
    if local_bin.is_file() and os.access(local_bin, os.X_OK):
        return local_bin

    on_path = shutil.which("wayland-vinput")
    if on_path:
        return Path(on_path)

    repo_root = Path(__file__).resolve().parent.parent
    for rel in ("target/release/wayland-vinput", "target/debug/wayland-vinput"):
        candidate = repo_root / rel
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return candidate

    raise FileNotFoundError("could not locate wayland-vinput binary")


def run_simulate(
    keystrokes: str,
    binary: str | None = None,
    engine: str = "vi-telex",
) -> str:
    if engine not in _ENGINE_SPEC_BY_ID:
        available = ", ".join(VALID_ENGINES)
        raise ValueError(
            f"unknown input engine {engine!r} (available: {available})"
        )
    bin_path = find_vinput_binary(binary)
    proc = subprocess.run(
        [str(bin_path), "--simulate", "--engine", engine, "--", keystrokes],
        capture_output=True,
        text=True,
        timeout=5.0,
        check=False,
    )
    if proc.returncode != 0:
        detail = proc.stderr.strip() or proc.stdout.strip() or f"exit {proc.returncode}"
        raise RuntimeError(f"simulate failed: {detail}")
    return proc.stdout


def _read_proc_rss_kb(pid: int) -> int | None:
    try:
        text = Path(f"/proc/{pid}/status").read_text(encoding="utf-8")
    except OSError:
        return None
    for line in text.splitlines():
        if line.startswith("VmRSS:"):
            parts = line.split()
            if len(parts) >= 2 and parts[1].isdigit():
                return int(parts[1])
            return None
    return None


def _query_systemd_unit(unit: str) -> dict:
    info: dict[str, object] = {
        "unit": unit,
        "active_state": "unknown",
        "sub_state": "unavailable",
        "pid": None,
        "rss_kb": None,
    }
    try:
        proc = subprocess.run(
            [
                "systemctl",
                "--user",
                "show",
                unit,
                "--property=ActiveState,SubState,MainPID",
            ],
            capture_output=True,
            text=True,
            timeout=2.0,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return info

    if proc.returncode != 0:
        return info

    props: dict[str, str] = {}
    for line in proc.stdout.splitlines():
        key, sep, value = line.partition("=")
        if sep:
            props[key.strip()] = value.strip()

    info["active_state"] = props.get("ActiveState") or "unknown"
    info["sub_state"] = props.get("SubState") or "unknown"
    raw_pid = props.get("MainPID", "")
    if raw_pid.isdigit():
        pid_val = int(raw_pid)
        if pid_val > 0:
            info["pid"] = pid_val
            info["rss_kb"] = _read_proc_rss_kb(pid_val)
    return info


def format_rss_kb(rss_kb: int | None) -> str:
    if rss_kb is None:
        return "n/a"
    if rss_kb >= 1024:
        return f"{rss_kb / 1024.0:.1f} MB"
    return f"{rss_kb} KB"


def collect_diagnostics(
    socket_path: Path | None = None,
    config_path: Path | None = None,
) -> dict:
    sock = socket_path if socket_path is not None else default_socket_path()
    cfg = config_path if config_path is not None else default_config_path()
    return {
        "daemon": _query_systemd_unit(DAEMON_UNIT),
        "tray": _query_systemd_unit(TRAY_UNIT),
        "socket_path": str(sock),
        "socket_exists": sock.exists(),
        "config_path": str(cfg),
        "config_exists": cfg.exists(),
    }


def _match_kdl_raw_string_start(text: str, pos: int) -> tuple[int, int] | None:
    n = len(text)
    if text[pos] == "r":
        if pos > 0 and (text[pos - 1].isalnum() or text[pos - 1] in ("_", "-")):
            return None
        j = pos + 1
        while j < n and text[j] == "#":
            j += 1
        if j < n and text[j] == '"':
            return (j - (pos + 1), j + 1)
        return None
    if text[pos] == "#":
        j = pos
        while j < n and text[j] == "#":
            j += 1
        if j < n and text[j] == '"':
            return (j - pos, j + 1)
    return None


def _scan_kdl_lines(text: str) -> list[tuple[str, int, int]]:
    lines: list[tuple[str, int, int]] = []
    buf: list[str] = []
    opens = 0
    closes = 0
    i = 0
    n = len(text)
    in_string = False
    raw_hashes: int | None = None
    block_comment_depth = 0

    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""

        if block_comment_depth > 0:
            if ch == "/" and nxt == "*":
                block_comment_depth += 1
                i += 2
                continue
            if ch == "*" and nxt == "/":
                block_comment_depth -= 1
                i += 2
                continue
            if ch == "\n":
                lines.append(("".join(buf), opens, closes))
                buf.clear()
                opens = 0
                closes = 0
            i += 1
            continue

        if raw_hashes is not None:
            if ch == "\n":
                lines.append(("".join(buf), opens, closes))
                buf.clear()
                opens = 0
                closes = 0
                i += 1
                continue
            if ch == '"':
                end_pos = i + 1 + raw_hashes
                if end_pos <= n and text[i + 1 : end_pos] == "#" * raw_hashes:
                    buf.append(text[i:end_pos])
                    raw_hashes = None
                    i = end_pos
                    continue
            buf.append(ch)
            i += 1
            continue

        if in_string:
            if ch == "\n":
                lines.append(("".join(buf), opens, closes))
                buf.clear()
                opens = 0
                closes = 0
                i += 1
                continue
            buf.append(ch)
            if ch == "\\" and i + 1 < n:
                buf.append(nxt)
                i += 2
                continue
            if ch == '"':
                in_string = False
            i += 1
            continue

        if ch == "\n":
            lines.append(("".join(buf), opens, closes))
            buf.clear()
            opens = 0
            closes = 0
            i += 1
            continue

        if ch == "/" and nxt == "/":
            i += 2
            while i < n and text[i] != "\n":
                i += 1
            continue

        if ch == "/" and nxt == "*":
            block_comment_depth = 1
            i += 2
            continue

        if ch in ("r", "#"):
            raw_match = _match_kdl_raw_string_start(text, i)
            if raw_match is not None:
                raw_hashes, next_pos = raw_match
                buf.append(text[i:next_pos])
                i = next_pos
                continue

        if ch == '"':
            in_string = True
            buf.append(ch)
            i += 1
            continue

        if ch == "{":
            opens += 1
        elif ch == "}":
            closes += 1
        buf.append(ch)
        i += 1

    if buf or opens or closes:
        lines.append(("".join(buf), opens, closes))
    return lines


def _extract_kdl_bind_token(stripped: str) -> str | None:
    if not stripped or stripped.startswith("}"):
        return None
    if stripped.startswith('"'):
        end = stripped.find('"', 1)
        if end <= 1:
            return None
        return stripped[1:end]
    token = stripped.split(None, 1)[0]
    for stop in ("{", ";"):
        idx = token.find(stop)
        if idx != -1:
            token = token[:idx]
    return token or None


def _normalize_niri_bind(raw_bind: str) -> str | None:
    parts: list[str] = []
    for part in raw_bind.split("+"):
        token = part.strip()
        if not token:
            return None
        lower = token.lower()
        parts.append(_NIRI_TOKEN_ALIASES.get(lower, lower))
    try:
        return normalize_toggle_hotkey("+".join(parts))
    except ValueError:
        return None


def _scan_niri_kdl(path: Path, target: str, visited: set[Path]) -> str | None:
    try:
        resolved = path.resolve(strict=False)
    except OSError:
        return None
    if resolved in visited:
        return None
    visited.add(resolved)

    try:
        raw_text = path.read_text(encoding="utf-8")
    except OSError:
        return None

    depth = 0
    binds_open_depth: int | None = None
    pending_binds = False
    skip_block_depth: int | None = None

    for line, opens, closes in _scan_kdl_lines(raw_text):
        stripped = line.strip()

        if skip_block_depth is not None:
            depth = max(0, depth + opens - closes)
            if depth <= skip_block_depth:
                skip_block_depth = None
            continue

        if not stripped:
            continue

        if stripped.startswith("/-"):
            if opens > closes:
                skip_block_depth = depth
                depth += opens - closes
            continue

        if pending_binds:
            if opens > closes and stripped.startswith("{"):
                binds_open_depth = depth + 1
                pending_binds = False
                depth = max(0, depth + opens - closes)
                continue
            pending_binds = False

        if binds_open_depth is None:
            if depth == 0:
                inc_match = _KDL_INCLUDE_RE.match(stripped)
                if inc_match is not None:
                    inc_raw = inc_match.group(1).strip()
                    if inc_raw:
                        inc_path = Path(inc_raw).expanduser()
                        if not inc_path.is_absolute():
                            inc_path = path.parent / inc_path
                        conflict = _scan_niri_kdl(inc_path, target, visited)
                        if conflict is not None:
                            return conflict
                elif _KDL_BINDS_RE.match(stripped):
                    if opens > closes:
                        binds_open_depth = depth + 1
                    elif opens == 0 and closes == 0:
                        pending_binds = True
        elif depth == binds_open_depth:
            raw_bind = _extract_kdl_bind_token(stripped)
            if raw_bind is not None:
                normalized = _normalize_niri_bind(raw_bind)
                if normalized == target:
                    return f"Conflicts with Niri bind ({raw_bind}) in {path.name}"

        depth = max(0, depth + opens - closes)
        if binds_open_depth is not None and depth < binds_open_depth:
            binds_open_depth = None

    return None


def find_niri_hotkey_conflict(
    hotkey: str,
    niri_config_path: Path | None = None,
) -> str | None:
    try:
        target = normalize_toggle_hotkey(hotkey)
    except ValueError:
        return None

    if niri_config_path is not None:
        root = niri_config_path
    else:
        xdg = os.environ.get("XDG_CONFIG_HOME")
        root = (
            Path(xdg) / "niri" / "config.kdl"
            if xdg
            else Path.home() / ".config" / "niri" / "config.kdl"
        )

    return _scan_niri_kdl(root, target, set())
