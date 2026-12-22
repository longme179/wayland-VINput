from __future__ import annotations

from dataclasses import dataclass, field
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib

try:
    from .ipc_client import default_socket_path
except ImportError:
    from ipc_client import default_socket_path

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

_BARE_TOML_KEY_RE = re.compile(r"^[A-Za-z0-9_-]+$")
_DAEMON_UNIT = "wayland-vinput.service"
_TRAY_UNIT = "wayland-vinput-tray.service"


@dataclass
class DaemonConfig:
    default_profile: str = "standard-vi"
    browser_safe_strategy: str = "space-backspace"
    restore_double_tone_undo: bool = False
    auto_en_apps: list[str] = field(default_factory=lambda: list(DEFAULT_AUTO_EN_APPS))
    browser_safe_apps: list[str] = field(
        default_factory=lambda: list(DEFAULT_BROWSER_SAFE_APPS)
    )
    standard_vi_apps: list[str] = field(default_factory=list)
    macros: dict[str, str] = field(default_factory=dict)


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
        cfg.macros = dict(macros)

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

    lines: list[str] = [
        f"default_profile = {_toml_string(cfg.default_profile)}",
        f"browser_safe_strategy = {_toml_string(cfg.browser_safe_strategy)}",
        f"restore_double_tone_undo = {'true' if cfg.restore_double_tone_undo else 'false'}",
        "",
        "[profiles]",
    ]
    lines.extend(_format_toml_array("auto_en", cfg.auto_en_apps))
    lines.extend(_format_toml_array("browser_safe", cfg.browser_safe_apps))
    lines.extend(_format_toml_array("standard_vi", cfg.standard_vi_apps))
    lines.extend(["", "[macros]"])

    for trigger, replacement in sorted(cfg.macros.items()):
        lines.append(f"{_toml_key(trigger)} = {_toml_string(replacement)}")

    return "\n".join(lines) + "\n"


def save_config_atomic(cfg: DaemonConfig, path: Path | None = None) -> Path:
    target = path if path is not None else default_config_path()
    serialized = serialize_config(cfg)
    target.parent.mkdir(parents=True, exist_ok=True)

    tmp_path: Path | None = None
    try:
        with tempfile.NamedTemporaryFile(
            mode="w",
            encoding="utf-8",
            dir=target.parent,
            prefix=f".{target.name}.",
            suffix=".tmp",
            delete=False,
        ) as handle:
            tmp_path = Path(handle.name)
            handle.write(serialized)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp_path, target)
        tmp_path = None
    finally:
        if tmp_path is not None:
            try:
                tmp_path.unlink()
            except FileNotFoundError:
                pass

    return target


def set_app_profile(cfg: DaemonConfig, app_id: str, profile: str) -> bool:
    trimmed = app_id.strip()
    if not trimmed:
        return False
    if profile not in VALID_PROFILES:
        raise ValueError(f"invalid profile: {profile!r}")

    needle = trimmed.casefold()
    cfg.auto_en_apps = [p for p in cfg.auto_en_apps if p.casefold() != needle]
    cfg.browser_safe_apps = [p for p in cfg.browser_safe_apps if p.casefold() != needle]
    cfg.standard_vi_apps = [p for p in cfg.standard_vi_apps if p.casefold() != needle]

    if profile == "auto-en":
        cfg.auto_en_apps.append(trimmed)
    elif profile == "browser-safe":
        cfg.browser_safe_apps.append(trimmed)
    else:
        cfg.standard_vi_apps.append(trimmed)
    return True


def remove_app_pattern(cfg: DaemonConfig, pattern: str, profile: str) -> bool:
    if profile not in VALID_PROFILES:
        raise ValueError(f"invalid profile: {profile!r}")
    needle = pattern.strip().casefold()
    if not needle:
        return False

    if profile == "auto-en":
        target_list = cfg.auto_en_apps
    elif profile == "browser-safe":
        target_list = cfg.browser_safe_apps
    else:
        target_list = cfg.standard_vi_apps

    filtered = [entry for entry in target_list if entry.casefold() != needle]
    if len(filtered) == len(target_list):
        return False

    if profile == "auto-en":
        cfg.auto_en_apps = filtered
    elif profile == "browser-safe":
        cfg.browser_safe_apps = filtered
    else:
        cfg.standard_vi_apps = filtered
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


def list_niri_windows() -> list[dict]:
    try:
        proc = subprocess.run(
            ["niri", "msg", "-j", "windows"],
            capture_output=True,
            text=True,
            timeout=2.0,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return []
    if proc.returncode != 0:
        return []
    return parse_niri_windows_json(proc.stdout)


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


def run_simulate(keystrokes: str, binary: str | None = None) -> str:
    bin_path = find_vinput_binary(binary)
    proc = subprocess.run(
        [str(bin_path), "--simulate", keystrokes],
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
        "daemon": _query_systemd_unit(_DAEMON_UNIT),
        "tray": _query_systemd_unit(_TRAY_UNIT),
        "socket_path": str(sock),
        "socket_exists": sock.exists(),
        "config_path": str(cfg),
        "config_exists": cfg.exists(),
    }
