#!/usr/bin/env python3
from __future__ import annotations

from collections.abc import Callable, Iterator
from contextlib import contextmanager
import copy
from dataclasses import dataclass
import os
from pathlib import Path
import queue
import signal
import sys
import threading

GUI_DIR = Path(__file__).resolve().parent
if str(GUI_DIR) not in sys.path:
    sys.path.insert(0, str(GUI_DIR))

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gdk, Gio, GLib, Gtk, Pango

try:
    gi.require_version("GLibUnix", "2.0")
    from gi.repository import GLibUnix
except (ImportError, ValueError):
    GLibUnix = None

import config_store
import ipc_client
import ui_common

APP_ID = config_store.SETTINGS_APP_ID
RECONNECT_INTERVAL_MS = 1500
HOTKEY_CAPTURE_TIMEOUT_SEC = 30
DEFAULT_SIMULATE_INPUT = "nhungw loook turrn "
SIM_ENGINE_OPTIONS: tuple[tuple[str, str], ...] = (
    ("vi-telex", "VI Telex"),
    ("zh-pinyin", "ZH Pinyin"),
)
DEFAULT_SIMULATE_INPUTS: dict[str, str] = {
    "vi-telex": DEFAULT_SIMULATE_INPUT,
    "zh-pinyin": "nihao1 shijie1",
}

PAGES: tuple[tuple[str, str, str], ...] = (
    ("general", "General", "preferences-system-symbolic"),
    ("profiles", "App Profiles", "application-x-executable-symbolic"),
    ("macros", "Macros", "document-edit-symbolic"),
    ("sandbox", "Sandbox", "utilities-terminal-symbolic"),
)

VALID_PAGE_IDS: frozenset[str] = frozenset(page_id for page_id, _, _ in PAGES)

PROFILE_OPTIONS: tuple[tuple[str, str], ...] = (
    ("standard-vi", "Standard Vietnamese"),
    ("browser-safe", "Browser-Safe"),
    ("auto-en", "Auto-English"),
)

STRATEGY_OPTIONS: tuple[tuple[str, str], ...] = (
    ("space-backspace", "Space + Backspace"),
    ("shift-left", "Shift + Left"),
)

THEME_LABELS: tuple[tuple[str, str], ...] = (
    ("system", "System"),
    ("light", "Light"),
    ("dark", "Dark"),
)

PROFILE_TABS: tuple[tuple[str, str, str], ...] = (
    (
        "auto-en",
        "Auto-English",
        "Automatically switch to English passthrough in terminals, IDEs, and games.",
    ),
    (
        "browser-safe",
        "Browser-Safe",
        "Use omnibox-safe commit sequences for web browsers and address bars.",
    ),
    (
        "standard-vi",
        "Standard VI",
        "Always start in Vietnamese Telex mode, overriding Browser-Safe and Auto-English.",
    ),
)

_GDK_MODIFIER_SIDE_BY_NAME: dict[str, tuple[str, str]] = {
    "Control_L": ("ctrl", "L"),
    "Control_R": ("ctrl", "R"),
    "Alt_L": ("alt", "L"),
    "Alt_R": ("alt", "R"),
    "Meta_L": ("alt", "L"),
    "Meta_R": ("alt", "R"),
    "ISO_Level3_Shift": ("alt", "R"),
    "Shift_L": ("shift", "L"),
    "Shift_R": ("shift", "R"),
    "Super_L": ("super", "L"),
    "Super_R": ("super", "R"),
    "Hyper_L": ("super", "L"),
    "Hyper_R": ("super", "R"),
}

_GDK_KEY_NAME_TO_CANONICAL: dict[str, str] = {
    "space": "space",
    "Tab": "tab",
    "ISO_Left_Tab": "tab",
    "Return": "enter",
    "BackSpace": "backspace",
    "Escape": "esc",
    "grave": "grave",
    "asciitilde": "grave",
    "dead_grave": "grave",
    "dead_tilde": "grave",
    "dead_perispomeni": "grave",
    "minus": "minus",
    "underscore": "minus",
    "equal": "equal",
    "plus": "equal",
    "bracketleft": "leftbrace",
    "braceleft": "leftbrace",
    "bracketright": "rightbrace",
    "braceright": "rightbrace",
    "backslash": "backslash",
    "bar": "backslash",
    "semicolon": "semicolon",
    "colon": "semicolon",
    "apostrophe": "apostrophe",
    "quotedbl": "apostrophe",
    "comma": "comma",
    "less": "comma",
    "period": "dot",
    "greater": "dot",
    "slash": "slash",
    "question": "slash",
    "exclam": "1",
    "at": "2",
    "numbersign": "3",
    "dollar": "4",
    "percent": "5",
    "asciicircum": "6",
    "ampersand": "7",
    "asterisk": "8",
    "parenleft": "9",
    "parenright": "0",
    "Pause": "pause",
    "Break": "pause",
    "Scroll_Lock": "scrolllock",
    "Insert": "insert",
    "Caps_Lock": "capslock",
    "Home": "home",
    "End": "end",
    "Page_Up": "pageup",
    "Prior": "pageup",
    "Page_Down": "pagedown",
    "Next": "pagedown",
    "Delete": "delete",
    "Up": "up",
    "Down": "down",
    "Left": "left",
    "Right": "right",
    **{f"F{n}": f"f{n}" for n in range(1, 13)},
}


@dataclass(frozen=True)
class RecorderResult:
    kind: str
    hotkey: str = ""
    keycaps: tuple[str, ...] = ()
    message: str = ""


def gdk_key_name_to_canonical(key_name: str) -> str | None:
    if len(key_name) == 1 and key_name.isascii() and key_name.isalnum():
        return key_name.lower()
    return _GDK_KEY_NAME_TO_CANONICAL.get(key_name)


def gdk_modifiers_from_state(state: Gdk.ModifierType) -> set[str]:
    mods: set[str] = set()
    if bool(state & Gdk.ModifierType.CONTROL_MASK):
        mods.add("ctrl")
    if bool(state & Gdk.ModifierType.ALT_MASK):
        mods.add("alt")
    if bool(state & Gdk.ModifierType.SHIFT_MASK):
        mods.add("shift")
    if bool(state & Gdk.ModifierType.SUPER_MASK):
        mods.add("super")
    return mods


class ShortcutRecorder:
    def __init__(self) -> None:
        self.active: bool = False
        self._pressed_mod_sides: set[tuple[str, str]] = set()
        self._chord_mods: set[str] = set()
        self._poisoned: bool = False

    def start(self) -> None:
        self.active = True
        self._pressed_mod_sides.clear()
        self._chord_mods.clear()
        self._poisoned = False

    def cancel(self) -> RecorderResult:
        self.active = False
        self._pressed_mod_sides.clear()
        self._chord_mods.clear()
        self._poisoned = False
        return RecorderResult(kind="cancel")

    def _pressed_canonical_mods(self) -> set[str]:
        return {mod for mod, _side in self._pressed_mod_sides}

    @staticmethod
    def _ordered_mod_keycaps(mods: set[str]) -> tuple[str, ...]:
        return tuple(
            config_store.MODIFIER_KEYCAPS[m]
            for m in config_store.MODIFIER_ORDER
            if m in mods
        )

    def on_key_press(
        self,
        key_name: str,
        extra_mods: set[str] | None = None,
    ) -> RecorderResult:
        if not self.active:
            return RecorderResult(kind="none")

        mod_side = _GDK_MODIFIER_SIDE_BY_NAME.get(key_name)
        if mod_side is not None:
            if not self._pressed_mod_sides:
                self._chord_mods.clear()
                self._poisoned = False
            self._pressed_mod_sides.add(mod_side)
            self._chord_mods.add(mod_side[0])
            return RecorderResult(
                kind="preview",
                keycaps=self._ordered_mod_keycaps(self._chord_mods),
            )

        effective_mods = self._pressed_canonical_mods()
        if extra_mods:
            effective_mods.update(extra_mods)

        canonical_key = gdk_key_name_to_canonical(key_name)
        if canonical_key == "esc" and not effective_mods:
            return self.cancel()

        if canonical_key is None:
            if self._pressed_mod_sides:
                self._poisoned = True
            return RecorderResult(kind="error", message=f"Unsupported key: {key_name}")

        ordered_parts = [m for m in config_store.MODIFIER_ORDER if m in effective_mods]
        ordered_parts.append(canonical_key)
        candidate = "+".join(ordered_parts)
        try:
            canonical = config_store.normalize_toggle_hotkey(candidate)
        except ValueError as err:
            if self._pressed_mod_sides:
                self._poisoned = True
            return RecorderResult(kind="error", message=str(err))

        self.active = False
        self._pressed_mod_sides.clear()
        self._chord_mods.clear()
        self._poisoned = False
        return RecorderResult(
            kind="commit",
            hotkey=canonical,
            keycaps=tuple(config_store.hotkey_keycaps(canonical)),
        )

    def on_key_release(self, key_name: str) -> RecorderResult:
        if not self.active:
            return RecorderResult(kind="none")

        mod_side = _GDK_MODIFIER_SIDE_BY_NAME.get(key_name)
        if mod_side is None:
            return RecorderResult(kind="none")

        self._pressed_mod_sides.discard(mod_side)
        if self._pressed_mod_sides:
            if self._poisoned:
                return RecorderResult(kind="none")
            return RecorderResult(
                kind="preview",
                keycaps=self._ordered_mod_keycaps(self._chord_mods),
            )

        candidate_mods = set(self._chord_mods)
        was_poisoned = self._poisoned
        self._chord_mods.clear()
        self._poisoned = False

        if was_poisoned or not candidate_mods:
            return RecorderResult(kind="none")

        if len(candidate_mods) >= 2:
            ordered = "+".join(
                m for m in config_store.MODIFIER_ORDER if m in candidate_mods
            )
            canonical = config_store.normalize_toggle_hotkey(ordered)
            self.active = False
            return RecorderResult(
                kind="commit",
                hotkey=canonical,
                keycaps=tuple(config_store.hotkey_keycaps(canonical)),
            )

        return RecorderResult(
            kind="error",
            message="Press at least two modifiers (e.g. Ctrl+Shift) or a modifier with a key (e.g. Alt+Z)",
        )


def _profile_index(profile: str) -> int | None:
    return next(
        (i for i, (key, _) in enumerate(PROFILE_OPTIONS) if key == profile),
        None,
    )


def _strategy_index(strategy: str) -> int | None:
    return next(
        (i for i, (key, _) in enumerate(STRATEGY_OPTIONS) if key == strategy),
        None,
    )


def profile_display_name(profile: str) -> str:
    for key, label in PROFILE_OPTIONS:
        if key == profile:
            return label
    return profile


def safe_format_hotkey_label(hotkey: str) -> str:
    try:
        return config_store.format_hotkey_label(hotkey)
    except ValueError:
        return hotkey


def hotkey_mode_subtitle(hotkey: str) -> str:
    try:
        if config_store.is_modifier_only_hotkey(hotkey):
            return "Modifier tap-and-release"
        return "Key shortcut (swallowed)"
    except ValueError:
        return "Modifier tap-and-release"


def format_macro_preview(trigger: str, replacement: str) -> str:
    clean_trigger = trigger.strip().lower()
    clean_replacement = replacement.strip()
    if not clean_trigger or not clean_replacement:
        return "ko → không · Ko → Không · KO → KHÔNG"
    cap_t = clean_trigger[:1].upper() + clean_trigger[1:]
    cap_r = clean_replacement[:1].upper() + clean_replacement[1:]
    if len(clean_trigger) == 1:
        return f"{clean_trigger} → {clean_replacement} · {cap_t} → {cap_r}"
    up_t = clean_trigger.upper()
    up_r = clean_replacement.upper()
    return f"{clean_trigger} → {clean_replacement} · {cap_t} → {cap_r} · {up_t} → {up_r}"


def format_service_summary(service: dict) -> str:
    active = str(service.get("active_state", "unknown"))
    sub = str(service.get("sub_state", "unknown"))
    pid = service.get("pid")
    rss_kb = service.get("rss_kb")
    parts = [f"{active} ({sub})"]
    if isinstance(pid, int):
        parts.append(f"PID {pid}")
        parts.append(
            config_store.format_rss_kb(rss_kb if isinstance(rss_kb, int) else None)
        )
    return " · ".join(parts)


def format_diagnostics_text(
    diag: dict,
    live_state: dict | None,
    toggle_hotkey: str = config_store.DEFAULT_TOGGLE_HOTKEY,
) -> str:
    daemon = diag.get("daemon", {})
    tray = diag.get("tray", {})
    hotkey_text = safe_format_hotkey_label(toggle_hotkey)
    lines = [
        "VINput Diagnostics",
        f"Active hotkey: {hotkey_text} ({toggle_hotkey})",
        f"Daemon service: {format_service_summary(daemon)}",
        f"Tray & overlay service: {format_service_summary(tray)}",
        f"Socket: {diag.get('socket_path', '')} ({'present' if diag.get('socket_exists') else 'missing'})",
        f"Config: {diag.get('config_path', '')} ({'present' if diag.get('config_exists') else 'defaults'})",
    ]
    if live_state is not None:
        active_engine = live_state.get("active_engine")
        if isinstance(active_engine, str) and active_engine:
            mode = config_store.engine_short_badge(active_engine)
        elif live_state.get("enabled"):
            mode = "VI"
        else:
            mode = "EN"
        engines = live_state.get("enabled_engines")
        engines_str = (
            ",".join(e for e in engines if isinstance(e, str))
            if isinstance(engines, list)
            else "vi-telex"
        )
        lines.append(
            f"Live state: mode={mode} engines={engines_str} "
            f"app={live_state.get('app_id', '') or '<none>'} "
            f"profile={live_state.get('profile', '')} "
            f"restore_double_tone_undo={live_state.get('restore_double_tone_undo')}"
        )
    else:
        lines.append("Live state: offline")
    return "\n".join(lines)


def _clear_box(box: Gtk.Box) -> None:
    child = box.get_first_child()
    while child is not None:
        nxt = child.get_next_sibling()
        box.remove(child)
        child = nxt


def build_keycap_box(
    keys: tuple[str, ...] | list[str],
    recording: bool = False,
) -> Gtk.Box:
    box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=4)
    box.set_valign(Gtk.Align.CENTER)
    populate_keycap_box(box, keys, recording=recording)
    return box


def populate_keycap_box(
    box: Gtk.Box,
    keys: tuple[str, ...] | list[str],
    recording: bool = False,
) -> None:
    _clear_box(box)
    for idx, key in enumerate(keys):
        if idx > 0:
            plus = Gtk.Label(label="+")
            plus.add_css_class("vinput-keycap-plus")
            box.append(plus)
        cap = Gtk.Label(label=key)
        cap.add_css_class("vinput-keycap")
        if recording:
            cap.add_css_class("recording")
        box.append(cap)


def _find_brand_svg_path(
    gui_dir: Path | None = None,
    env: dict[str, str] | None = None,
    home: Path | None = None,
) -> Path | None:
    base_gui_dir = gui_dir if gui_dir is not None else GUI_DIR
    env_map = env if env is not None else os.environ
    xdg_data = env_map.get("XDG_DATA_HOME", "").strip()
    data_home = (
        Path(xdg_data)
        if xdg_data
        else (home if home is not None else Path.home()) / ".local" / "share"
    )
    candidates = (
        base_gui_dir.parent / "packaging" / "wayland-vinput.svg",
        data_home / "icons" / "hicolor" / "scalable" / "apps" / "wayland-vinput.svg",
    )
    for path in candidates:
        if path.is_file():
            return path
    return None


def _build_brand_logo(
    pixel_size: int = 28,
    svg_path: Path | None = None,
) -> Gtk.Image:
    resolved = svg_path if svg_path is not None else _find_brand_svg_path()
    image: Gtk.Image | None = None
    if resolved is not None:
        try:
            texture = Gdk.Texture.new_from_filename(str(resolved))
            image = Gtk.Image.new_from_paintable(texture)
        except GLib.Error:
            image = None
    if image is None:
        image = Gtk.Image.new_from_icon_name("wayland-vinput")
    image.set_pixel_size(pixel_size)
    return image


class VinputWindow(Adw.ApplicationWindow):
    def __init__(
        self,
        application: Adw.Application | None = None,
        config_path: Path | None = None,
        socket_path: Path | None = None,
        connect_ipc: bool = True,
    ) -> None:
        super().__init__(application=application, title="VINput Settings")
        self.set_default_size(820, 560)
        self.set_size_request(660, 460)
        self.set_icon_name("wayland-vinput")
        self.add_css_class("vinput-window")

        self.config_path: Path = (
            config_path if config_path is not None else config_store.default_config_path()
        )
        self.gui_prefs_path: Path = config_store.gui_prefs_path_for_config(
            self.config_path
        )
        self.socket_path: Path = (
            socket_path if socket_path is not None else ipc_client.default_socket_path()
        )
        self.config: config_store.DaemonConfig = self._load_initial_config()
        self._last_config_stat: tuple[int, int, int] | None = (
            config_store.stat_config_file(self.config_path)
        )
        self._ui_theme: str = config_store.load_gui_theme(self.gui_prefs_path)

        self._style_manager = Adw.StyleManager.get_default()
        self._dark_handler_id: int | None = self._style_manager.connect(
            "notify::dark", self._on_style_dark_changed
        )
        self.theme_seg_buttons: dict[str, Gtk.Button] = {}

        self._destroyed: bool = False
        self._live_state: dict | None = None
        self._last_ipc_event: dict | None = None
        self._syncing_controls: bool = False
        self._watcher = ipc_client.AsyncSocketWatcher(self.socket_path)
        self._capture_lease = ipc_client.HotkeyCaptureLease(self.socket_path)
        self._lease_requested: bool = False
        self._lease_gen: int = 0
        self._recorder = ShortcutRecorder()
        self._recorder_error_msg: str | None = None
        self._conflict_cache_gen: int = 0
        self._conflict_cache_key: tuple[str, int] | None = None
        self._conflict_cache_value: str | None = None
        self._watch_source_id: int | None = None
        self._reconnect_source_id: int | None = None
        self._capture_timeout_source_id: int | None = None
        self._restart_refresh_source_id: int | None = None
        self._restart_cancellable: Gio.Cancellable | None = None
        self._restart_req_id: int = 0
        self._config_monitor: Gio.FileMonitor | None = None

        self._diag_req_id: int = 0
        self._diag_callbacks: list[Callable[[dict], None]] = []
        self._diag_show_toast: bool = False
        self._picker_req_id: int = 0
        self._sim_req_id: int = 0
        self._mode_req_id: int = 0
        self._config_gen: int = 0
        self._pending_config_writes: int = 0
        self._io_queue: queue.Queue[Callable[[], None] | None] = queue.Queue()
        self._io_stopped: bool = False
        self._io_worker = threading.Thread(
            target=self._run_io_worker,
            daemon=True,
        )
        self._io_worker.start()
        self._reads_lock = threading.Lock()
        self._inflight_reads: int = 0
        self._reads_idle = threading.Event()
        self._reads_idle.set()

        self._current_page_id: str | None = None
        self._active_profile_tab: str = "auto-en"
        self._active_sim_engine: str = "vi-telex"
        self.sim_engine_buttons: dict[str, Gtk.Button] = {}
        self._nav_rows: dict[str, Gtk.ListBoxRow] = {}
        self._row_meta: dict[Gtk.ListBoxRow, tuple[str, str]] = {}
        self.profile_tab_buttons: dict[str, Gtk.Button] = {}
        self._profile_dynamic_rows: list[Gtk.Widget] = []
        self._macro_dynamic_rows: list[Gtk.Widget] = []
        self._macro_trigger_size_group = Gtk.SizeGroup(
            mode=Gtk.SizeGroupMode.HORIZONTAL
        )
        self._last_diagnostics: dict = {}

        self._build_layout()
        self._apply_theme_preference(self._ui_theme, persist=False)
        self._install_key_capture_controller()
        self._sync_all_config_views()
        self._update_profile_add_state()
        self._update_macro_preview()
        self._sync_sim_engine_buttons()
        self._update_live_mode_ui()
        self._setup_config_monitor()
        self._refresh_diagnostics()
        self.select_page("general")

        self.connect("notify::is-active", self._on_window_is_active_changed)
        self.connect("close-request", self._on_close_request)
        self.connect("destroy", self._on_destroy)
        if connect_ipc:
            self._connect_ipc()

    def _run_io_worker(self) -> None:
        while True:
            task = self._io_queue.get()
            try:
                if task is None:
                    return
                task()
            finally:
                self._io_queue.task_done()

    def _enqueue_io(self, task: Callable[[], None]) -> None:
        if self._io_stopped:
            return
        self._io_queue.put(task)

    def _spawn_read_task(self, task: Callable[[], None]) -> None:
        with self._reads_lock:
            self._inflight_reads += 1
            self._reads_idle.clear()

        def _wrapped() -> None:
            try:
                task()
            finally:
                with self._reads_lock:
                    self._inflight_reads -= 1
                    if self._inflight_reads == 0:
                        self._reads_idle.set()

        threading.Thread(target=_wrapped, daemon=True).start()

    def flush_background_tasks(self, timeout: float = 2.0) -> None:
        import time

        deadline = time.monotonic() + timeout
        ctx = GLib.MainContext.default()
        while time.monotonic() < deadline:
            remaining = max(0.0, deadline - time.monotonic())
            self._reads_idle.wait(timeout=min(remaining, 0.05))
            if self._io_queue.unfinished_tasks > 0:
                time.sleep(0.005)
                continue
            drained = False
            while ctx.pending():
                ctx.iteration(False)
                drained = True
            if (
                self._reads_idle.is_set()
                and self._io_queue.unfinished_tasks == 0
                and not ctx.pending()
            ):
                if not drained:
                    return
        while ctx.pending():
            ctx.iteration(False)

    def _begin_config_op(self) -> int:
        self._config_gen += 1
        self._pending_config_writes += 1
        return self._config_gen

    def _finish_config_op(self, gen: int) -> bool:
        if self._pending_config_writes > 0:
            self._pending_config_writes -= 1
        is_latest = (
            not self._destroyed
            and gen == self._config_gen
            and self._pending_config_writes == 0
        )
        if is_latest:
            self._last_ipc_event = None
        return is_latest

    def _setup_config_monitor(self) -> None:
        if self._config_monitor is not None or self._destroyed:
            return
        parent = self.config_path.parent
        try:
            parent.mkdir(parents=True, exist_ok=True)
        except OSError:
            return
        if not parent.is_dir():
            return
        try:
            monitor = Gio.File.new_for_path(str(parent)).monitor_directory(
                Gio.FileMonitorFlags.WATCH_MOVES, None
            )
        except GLib.Error:
            return
        monitor.connect("changed", self._on_config_file_changed)
        self._config_monitor = monitor

    def _on_config_file_changed(
        self,
        _monitor: Gio.FileMonitor,
        changed_file: Gio.File | None,
        other_file: Gio.File | None,
        _event_type: Gio.FileMonitorEvent,
    ) -> None:
        target_name = self.config_path.name
        matched = (
            changed_file is not None and changed_file.get_basename() == target_name
        ) or (other_file is not None and other_file.get_basename() == target_name)
        if matched and not self._destroyed:
            self._reload_external_config_if_changed()

    def _reload_external_config_if_changed(self, force: bool = False) -> bool:
        if self._destroyed or self._pending_config_writes > 0:
            return False
        current_stat = config_store.stat_config_file(self.config_path)
        if not force and current_stat == self._last_config_stat:
            return False
        if current_stat is None:
            self._last_config_stat = None
            return False
        try:
            fresh = config_store.load_config(self.config_path)
        except (OSError, ValueError):
            self._last_config_stat = current_stat
            return False
        self._last_config_stat = current_stat
        self.config = fresh
        self._invalidate_conflict_cache()
        if self._live_state is not None:
            self._sync_config_from_ipc_state(self._live_state)
        self._sync_all_config_views()
        self._update_macro_preview()
        return True

    @contextmanager
    def _suppressing_control_signals(self) -> Iterator[None]:
        prev = self._syncing_controls
        self._syncing_controls = True
        try:
            yield
        finally:
            self._syncing_controls = prev

    def _load_initial_config(self) -> config_store.DaemonConfig:
        try:
            return config_store.load_config(self.config_path)
        except (OSError, ValueError):
            return config_store.DaemonConfig()

    def _sync_theme_class(self, is_dark: bool | None = None) -> None:
        ui_common.sync_theme_class(self, self._style_manager, is_dark)

    def _on_style_dark_changed(self, _manager: Adw.StyleManager, _pspec: object) -> None:
        if self._destroyed:
            return
        self._sync_theme_class()

    def _sync_theme_segmented(self) -> None:
        for theme_key, btn in self.theme_seg_buttons.items():
            if theme_key == self._ui_theme:
                btn.add_css_class("active")
            else:
                btn.remove_css_class("active")

    def _apply_theme_preference(self, theme: str, persist: bool = True) -> bool:
        scheme = ui_common.THEME_SCHEMES.get(theme)
        if scheme is None:
            return False
        self._ui_theme = theme
        self._style_manager.set_color_scheme(scheme)
        self._sync_theme_class()
        self._sync_theme_segmented()
        if persist:
            try:
                config_store.save_gui_theme_atomic(theme, self.gui_prefs_path)
            except OSError as err:
                self._show_toast(f"Failed to save appearance: {err}")
                return False
        return True

    def set_theme_preference(self, theme: str) -> bool:
        return self._apply_theme_preference(theme, persist=True)

    def _on_window_is_active_changed(
        self,
        _window: Gtk.Window,
        _pspec: object,
    ) -> None:
        if self._destroyed:
            return
        if not self.is_active() and (
            self._recorder.active or self._lease_requested or self._capture_lease.is_active
        ):
            self._stop_hotkey_recording()

    def _install_key_capture_controller(self) -> None:
        self._key_controller = Gtk.EventControllerKey()
        self._key_controller.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
        self._key_controller.connect("key-pressed", self._on_capture_key_pressed)
        self._key_controller.connect("key-released", self._on_capture_key_released)
        self.add_controller(self._key_controller)

    def _build_layout(self) -> None:
        self.toast_overlay = Adw.ToastOverlay()
        self.split_view = Adw.NavigationSplitView(
            min_sidebar_width=204,
            max_sidebar_width=228,
            sidebar_width_fraction=0.25,
        )
        self.split_view.set_sidebar(self._build_sidebar())
        self.split_view.set_content(self._build_content())
        self.toast_overlay.set_child(self.split_view)
        self.set_content(self.toast_overlay)

    def _build_sidebar(self) -> Adw.NavigationPage:
        toolbar_view = Adw.ToolbarView()
        toolbar_view.add_css_class("vinput-sidebar-pane")

        header = Adw.HeaderBar()
        header.set_show_end_title_buttons(False)
        header.set_show_title(False)
        toolbar_view.add_top_bar(header)

        sidebar_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        sidebar_box.add_css_class("vinput-sidebar-box")

        brand_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=9)
        brand_box.add_css_class("vinput-brand-box")
        self.brand_icon = _build_brand_logo(28)
        self.brand_icon.add_css_class("vinput-brand-icon")
        self.brand_icon.set_valign(Gtk.Align.CENTER)
        brand_text = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=1)
        brand_text.set_valign(Gtk.Align.CENTER)
        brand_title = Gtk.Label(label="VINput", xalign=0.0)
        brand_title.add_css_class("vinput-brand-title")
        brand_subtitle = Gtk.Label(label="Wayland Input", xalign=0.0)
        brand_subtitle.add_css_class("vinput-brand-subtitle")
        brand_text.append(brand_title)
        brand_text.append(brand_subtitle)
        brand_box.append(self.brand_icon)
        brand_box.append(brand_text)
        sidebar_box.append(brand_box)

        self.nav_list = Gtk.ListBox()
        self.nav_list.set_selection_mode(Gtk.SelectionMode.SINGLE)
        self.nav_list.add_css_class("navigation-sidebar")
        self.nav_list.add_css_class("vinput-nav-list")
        self.nav_list.set_vexpand(True)

        for page_id, page_title, icon_name in PAGES:
            row = Gtk.ListBoxRow()
            inner = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=9)
            icon = Gtk.Image.new_from_icon_name(icon_name)
            icon.set_pixel_size(16)
            label = Gtk.Label(label=page_title, xalign=0.0)
            inner.append(icon)
            inner.append(label)
            row.set_child(inner)
            self.nav_list.append(row)
            self._nav_rows[page_id] = row
            self._row_meta[row] = (page_id, page_title)

        self.nav_list.connect("row-selected", self._on_nav_row_selected)
        sidebar_box.append(self.nav_list)

        conn_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=7)
        conn_row.add_css_class("vinput-conn-row")
        conn_row.set_halign(Gtk.Align.START)
        self.conn_dot = Gtk.Box()
        self.conn_dot.add_css_class("vinput-conn-dot")
        self.conn_dot.set_valign(Gtk.Align.CENTER)
        self.conn_label = Gtk.Label(label="Offline", xalign=0.0)
        self.conn_label.add_css_class("vinput-conn-label")
        conn_row.append(self.conn_dot)
        conn_row.append(self.conn_label)
        sidebar_box.append(conn_row)

        toolbar_view.set_content(sidebar_box)
        return Adw.NavigationPage.new(toolbar_view, "VINput")

    def _build_content(self) -> Adw.NavigationPage:
        toolbar_view = Adw.ToolbarView()
        toolbar_view.add_css_class("vinput-content-pane")

        header = Adw.HeaderBar()
        header.add_css_class("vinput-content-header")

        self.header_title_label = Gtk.Label(label="General")
        self.header_title_label.add_css_class("vinput-header-title")
        header.set_title_widget(self.header_title_label)

        self.reload_btn = Gtk.Button.new_from_icon_name("view-refresh-symbolic")
        self.reload_btn.add_css_class("vinput-icon-btn")
        self.reload_btn.set_valign(Gtk.Align.CENTER)
        self.reload_btn.set_tooltip_text("Reload configuration")
        self.reload_btn.connect("clicked", self._on_reload_clicked)
        header.pack_end(self.reload_btn)

        self.mode_segmented = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=2)
        self.mode_segmented.set_homogeneous(True)
        self.mode_segmented.add_css_class("vinput-mode-segmented")
        self.mode_segmented.set_valign(Gtk.Align.CENTER)
        self.mode_seg_buttons: dict[str, Gtk.Button] = {}
        self._mode_switcher_engines: tuple[str, ...] = ()
        self.seg_vi_btn: Gtk.Button | None = None
        self.seg_en_btn: Gtk.Button | None = None
        self._rebuild_mode_switcher()
        header.pack_end(self.mode_segmented)

        toolbar_view.add_top_bar(header)

        self.stack = Gtk.Stack()
        self.stack.set_transition_type(Gtk.StackTransitionType.CROSSFADE)
        self.stack.set_transition_duration(120)

        self.stack.add_named(self._wrap_page(self._build_general_page()), "general")
        self.stack.add_named(self._wrap_page(self._build_profiles_page()), "profiles")
        self.stack.add_named(self._wrap_page(self._build_macros_page()), "macros")
        self.stack.add_named(self._wrap_page(self._build_sandbox_page()), "sandbox")

        toolbar_view.set_content(self.stack)
        self.content_page = Adw.NavigationPage.new(toolbar_view, "General")
        return self.content_page

    def _wrap_page(self, child: Gtk.Widget) -> Gtk.ScrolledWindow:
        clamp = Adw.Clamp(maximum_size=680, tightening_threshold=520)
        clamp.set_child(child)
        scroller = Gtk.ScrolledWindow()
        scroller.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroller.set_child(clamp)
        return scroller

    def _build_general_page(self) -> Gtk.Box:
        page = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=18)
        page.add_css_class("vinput-page-box")

        focus_group = Adw.PreferencesGroup(title="Current Focus")
        focus_row = Gtk.ListBoxRow(activatable=False, selectable=False)
        focus_row.add_css_class("vinput-focus-row")
        focus_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        focus_box.set_valign(Gtk.Align.CENTER)

        focus_left = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        focus_left.set_hexpand(True)
        self.focus_app_label = Gtk.Label(label="No active window", xalign=0.0)
        self.focus_app_label.set_use_markup(False)
        self.focus_app_label.add_css_class("vinput-focus-app")
        self.focus_app_label.set_ellipsize(Pango.EllipsizeMode.END)
        self.focus_profile_label = Gtk.Label(
            label="Changes save directly to config.toml",
            xalign=0.0,
        )
        self.focus_profile_label.set_use_markup(False)
        self.focus_profile_label.add_css_class("vinput-focus-profile")
        self.focus_profile_label.set_ellipsize(Pango.EllipsizeMode.END)
        focus_left.append(self.focus_app_label)
        focus_left.append(self.focus_profile_label)

        self.focus_mode_label = Gtk.Label(label="Daemon Offline")
        self.focus_mode_label.add_css_class("vinput-focus-mode")
        self.focus_mode_label.set_valign(Gtk.Align.CENTER)

        focus_box.append(focus_left)
        focus_box.append(self.focus_mode_label)
        focus_row.set_child(focus_box)
        focus_group.add(focus_row)
        page.append(focus_group)

        shortcuts_group = Adw.PreferencesGroup(title="Shortcuts")

        self.toggle_hotkey_row = Adw.ActionRow(use_markup=False)
        self.toggle_hotkey_row.set_title("Toggle Vietnamese / English")
        self.toggle_hotkey_row.set_subtitle("Modifier tap-and-release")

        hotkey_controls = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        hotkey_controls.set_valign(Gtk.Align.CENTER)

        self.hotkey_keycaps_box = build_keycap_box(("Ctrl", "Shift"))
        hotkey_controls.append(self.hotkey_keycaps_box)

        self.record_hotkey_btn = Gtk.Button(label="Record...")
        self.record_hotkey_btn.add_css_class("vinput-btn-secondary")
        self.record_hotkey_btn.add_css_class("vinput-btn-record")
        self.record_hotkey_btn.set_valign(Gtk.Align.CENTER)
        self.record_hotkey_btn.connect("clicked", self._on_record_hotkey_clicked)
        hotkey_controls.append(self.record_hotkey_btn)

        self.presets_popover = Gtk.Popover()
        self.presets_popover.set_has_arrow(True)
        self.presets_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        self.presets_box.set_margin_top(6)
        self.presets_box.set_margin_bottom(6)
        self.presets_box.set_margin_start(6)
        self.presets_box.set_margin_end(6)
        self.presets_popover.set_child(self.presets_box)
        self.presets_popover.connect("show", self._refresh_presets_popover)

        self.presets_menu_btn = Gtk.MenuButton(label="Presets")
        self.presets_menu_btn.set_always_show_arrow(True)
        self.presets_menu_btn.add_css_class("vinput-btn-secondary")
        self.presets_menu_btn.set_valign(Gtk.Align.CENTER)
        self.presets_menu_btn.set_popover(self.presets_popover)
        hotkey_controls.append(self.presets_menu_btn)

        self.toggle_hotkey_row.add_suffix(hotkey_controls)
        shortcuts_group.add(self.toggle_hotkey_row)

        self.hotkey_advisory_row = Gtk.ListBoxRow(activatable=False, selectable=False)
        self.hotkey_advisory_row.add_css_class("vinput-advisory-row")
        advisory_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        advisory_box.set_valign(Gtk.Align.CENTER)
        advisory_icon = Gtk.Image.new_from_icon_name("dialog-warning-symbolic")
        advisory_icon.set_pixel_size(14)
        advisory_icon.add_css_class("vinput-advisory-icon")
        self.hotkey_advisory_label = Gtk.Label(label="", xalign=0.0)
        self.hotkey_advisory_label.set_use_markup(False)
        self.hotkey_advisory_label.add_css_class("vinput-advisory-text")
        self.hotkey_advisory_label.set_wrap(True)
        self.hotkey_advisory_label.set_hexpand(True)
        advisory_box.append(advisory_icon)
        advisory_box.append(self.hotkey_advisory_label)
        self.hotkey_advisory_row.set_child(advisory_box)
        self.hotkey_advisory_row.set_visible(False)
        shortcuts_group.add(self.hotkey_advisory_row)

        emergency_row = Adw.ActionRow(use_markup=False)
        emergency_row.set_title("Emergency Ungrab")
        emergency_row.set_subtitle("Always active safety release")
        emergency_row.add_suffix(build_keycap_box(("Ctrl", "Alt", "Shift", "Esc")))
        shortcuts_group.add(emergency_row)

        page.append(shortcuts_group)

        languages_group = Adw.PreferencesGroup(title="Input Languages")
        self.engine_switch_rows: dict[str, Adw.SwitchRow] = {}
        for engine_id, _badge, display_name, subtitle in config_store.ENGINE_SPECS:
            row = Adw.SwitchRow(
                title=display_name,
                subtitle=subtitle,
                use_markup=False,
            )
            row.connect(
                "notify::active",
                lambda r, _pspec, eid=engine_id: self._on_engine_toggled(eid, r),
            )
            languages_group.add(row)
            self.engine_switch_rows[engine_id] = row
        page.append(languages_group)

        behavior_group = Adw.PreferencesGroup(title="Typing Behavior")

        self.strict_undo_row = Adw.SwitchRow(
            title="Strict Telex Undo",
            subtitle="Keep l-o-o-o-k as look and t-u-r-r-n as turn instead of restoring doubled tone keys",
        )
        self.strict_undo_row.connect("notify::active", self._on_strict_undo_toggled)
        behavior_group.add(self.strict_undo_row)

        self.default_profile_row = Adw.ComboRow(
            title="Default Profile",
            subtitle="Fallback profile for applications without a matching rule",
        )
        self.default_profile_row.set_model(
            Gtk.StringList.new([label for _, label in PROFILE_OPTIONS])
        )
        self.default_profile_row.connect(
            "notify::selected", self._on_default_profile_changed
        )
        behavior_group.add(self.default_profile_row)

        self.strategy_row = Adw.ComboRow(
            title="Browser-Safe Strategy",
            subtitle="Commit sequence used in Browser-Safe windows and address bars",
        )
        self.strategy_row.set_model(
            Gtk.StringList.new([label for _, label in STRATEGY_OPTIONS])
        )
        self.strategy_row.connect("notify::selected", self._on_strategy_changed)
        behavior_group.add(self.strategy_row)

        page.append(behavior_group)

        appearance_group = Adw.PreferencesGroup(title="Appearance")

        self.theme_row = Adw.ActionRow(use_markup=False)
        self.theme_row.set_title("Theme")
        self.theme_row.set_subtitle("Follow system appearance or lock Light / Dark")

        theme_segmented = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=2)
        theme_segmented.set_homogeneous(True)
        theme_segmented.add_css_class("vinput-theme-segmented")
        theme_segmented.set_valign(Gtk.Align.CENTER)

        for theme_key, theme_label in THEME_LABELS:
            btn = Gtk.Button(label=theme_label)
            btn.add_css_class("vinput-theme-seg")
            btn.connect(
                "clicked",
                lambda _b, key=theme_key: self.set_theme_preference(key),
            )
            theme_segmented.append(btn)
            self.theme_seg_buttons[theme_key] = btn

        self.theme_row.add_suffix(theme_segmented)
        appearance_group.add(self.theme_row)
        page.append(appearance_group)
        return page

    def _build_profiles_page(self) -> Gtk.Box:
        page = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14)
        page.add_css_class("vinput-page-box")

        tab_track = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=2)
        tab_track.set_homogeneous(True)
        tab_track.add_css_class("vinput-tab-segmented")

        for profile_key, tab_title, _ in PROFILE_TABS:
            btn = Gtk.Button(label=tab_title)
            btn.add_css_class("vinput-tab-seg")
            btn.connect(
                "clicked",
                lambda _b, key=profile_key: self.select_profile_tab(key),
            )
            tab_track.append(btn)
            self.profile_tab_buttons[profile_key] = btn

        page.append(tab_track)

        toolbar = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.profile_search = Gtk.SearchEntry()
        self.profile_search.add_css_class("vinput-search-entry")
        self.profile_search.set_placeholder_text("Filter patterns...")
        self.profile_search.set_hexpand(True)
        self.profile_search.connect(
            "search-changed", lambda _e: self._rebuild_active_profile_group()
        )
        toolbar.append(self.profile_search)

        self.window_picker_popover = Gtk.Popover()
        self.window_picker_popover.set_has_arrow(True)
        self.window_picker_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self.window_picker_box.set_margin_top(10)
        self.window_picker_box.set_margin_bottom(10)
        self.window_picker_box.set_margin_start(10)
        self.window_picker_box.set_margin_end(10)
        self.window_picker_box.set_size_request(340, -1)

        picker_scroller = Gtk.ScrolledWindow()
        picker_scroller.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        picker_scroller.set_propagate_natural_height(True)
        picker_scroller.set_max_content_height(300)
        picker_scroller.set_child(self.window_picker_box)
        self.window_picker_popover.set_child(picker_scroller)
        self.window_picker_popover.connect("show", self._refresh_window_picker)

        self.window_picker_btn = Gtk.MenuButton(label="Pick Window")
        self.window_picker_btn.set_always_show_arrow(True)
        self.window_picker_btn.add_css_class("vinput-btn-secondary")
        self.window_picker_btn.set_popover(self.window_picker_popover)
        toolbar.append(self.window_picker_btn)

        page.append(toolbar)

        self.active_profile_group = Adw.PreferencesGroup()

        header_row = Gtk.ListBoxRow(activatable=False, selectable=False)
        header_row.add_css_class("vinput-profile-header-row")
        header_inner = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)

        self.active_profile_desc_label = Gtk.Label(label="", xalign=0.0)
        self.active_profile_desc_label.add_css_class("vinput-muted-caption")
        self.active_profile_desc_label.set_wrap(True)
        header_inner.append(self.active_profile_desc_label)

        add_bar = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.profile_add_entry = Gtk.Entry()
        self.profile_add_entry.set_placeholder_text("app_id or prefix*")
        self.profile_add_entry.set_hexpand(True)
        self.profile_add_entry.connect("changed", self._update_profile_add_state)
        self.profile_add_entry.connect("activate", self._on_add_active_profile_pattern)
        self.profile_add_btn = Gtk.Button(label="Add")
        self.profile_add_btn.add_css_class("vinput-btn-secondary")
        self.profile_add_btn.connect("clicked", self._on_add_active_profile_pattern)
        add_bar.append(self.profile_add_entry)
        add_bar.append(self.profile_add_btn)
        header_inner.append(add_bar)

        self.profile_validation_label = Gtk.Label(label="", xalign=0.0)
        self.profile_validation_label.set_use_markup(False)
        self.profile_validation_label.add_css_class("vinput-advisory-text")
        self.profile_validation_label.set_wrap(True)
        self.profile_validation_label.set_visible(False)
        header_inner.append(self.profile_validation_label)

        header_row.set_child(header_inner)
        self.active_profile_group.add(header_row)
        page.append(self.active_profile_group)

        return page

    def _build_macros_page(self) -> Gtk.Box:
        page = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14)
        page.add_css_class("vinput-page-box")

        composer_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        composer_card.add_css_class("vinput-inset-card")

        inputs_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.macro_trigger_entry = Gtk.Entry()
        self.macro_trigger_entry.set_placeholder_text("Trigger (a-z)")
        self.macro_trigger_entry.set_width_chars(12)
        self.macro_trigger_entry.connect("changed", self._update_macro_preview)
        self.macro_trigger_entry.connect("activate", self._on_add_macro_clicked)

        arrow_lbl = Gtk.Label(label="→")
        arrow_lbl.add_css_class("vinput-muted-caption")

        self.macro_replacement_entry = Gtk.Entry()
        self.macro_replacement_entry.set_placeholder_text("Replacement")
        self.macro_replacement_entry.set_hexpand(True)
        self.macro_replacement_entry.connect("changed", self._update_macro_preview)
        self.macro_replacement_entry.connect("activate", self._on_add_macro_clicked)

        self.macro_add_btn = Gtk.Button(label="Add")
        self.macro_add_btn.add_css_class("vinput-btn-primary")
        self.macro_add_btn.connect("clicked", self._on_add_macro_clicked)

        inputs_row.append(self.macro_trigger_entry)
        inputs_row.append(arrow_lbl)
        inputs_row.append(self.macro_replacement_entry)
        inputs_row.append(self.macro_add_btn)
        composer_card.append(inputs_row)

        self.macro_validation_label = Gtk.Label(label="", xalign=0.0)
        self.macro_validation_label.set_use_markup(False)
        self.macro_validation_label.add_css_class("vinput-advisory-text")
        self.macro_validation_label.set_wrap(True)
        self.macro_validation_label.set_visible(False)
        composer_card.append(self.macro_validation_label)

        self.macro_preview_label = Gtk.Label(
            label=format_macro_preview("", ""),
            xalign=0.0,
        )
        self.macro_preview_label.set_use_markup(False)
        self.macro_preview_label.add_css_class("vinput-macro-preview")
        self.macro_preview_label.set_wrap(True)
        composer_card.append(self.macro_preview_label)

        page.append(composer_card)

        self.macro_search = Gtk.SearchEntry()
        self.macro_search.add_css_class("vinput-search-entry")
        self.macro_search.set_placeholder_text("Filter macros...")
        self.macro_search.connect(
            "search-changed", lambda _e: self._rebuild_macro_rows()
        )
        page.append(self.macro_search)

        self.macros_group = Adw.PreferencesGroup(title="Saved Macros")
        page.append(self.macros_group)
        return page

    def _build_sandbox_page(self) -> Gtk.Box:
        page = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=16)
        page.add_css_class("vinput-page-box")

        sandbox_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        sandbox_card.add_css_class("vinput-inset-card")

        sandbox_header = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        sandbox_titles = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        sandbox_titles.set_hexpand(True)
        sandbox_title = Gtk.Label(label="Live Typing Area", xalign=0.0)
        sandbox_title.add_css_class("vinput-card-title")
        sandbox_sub = Gtk.Label(
            label="Test Vietnamese Telex, Chinese Pinyin, double-key undo, and Shift+Enter directly",
            xalign=0.0,
        )
        sandbox_sub.add_css_class("vinput-card-subtitle")
        sandbox_titles.append(sandbox_title)
        sandbox_titles.append(sandbox_sub)

        clear_btn = Gtk.Button(label="Clear")
        clear_btn.add_css_class("vinput-btn-secondary")
        clear_btn.set_valign(Gtk.Align.CENTER)
        clear_btn.connect("clicked", self._on_clear_sandbox_clicked)
        sandbox_header.append(sandbox_titles)
        sandbox_header.append(clear_btn)
        sandbox_card.append(sandbox_header)

        self.sandbox_view = Gtk.TextView()
        self.sandbox_view.add_css_class("vinput-sandbox-view")
        self.sandbox_view.set_wrap_mode(Gtk.WrapMode.WORD_CHAR)
        self.sandbox_view.set_top_margin(10)
        self.sandbox_view.set_bottom_margin(12)
        self.sandbox_view.set_left_margin(12)
        self.sandbox_view.set_right_margin(12)

        self.sandbox_placeholder = Gtk.Label(
            label="Type here to test (nhungw, loook, turrn, or switch to ZH for Pinyin)...",
            xalign=0.0,
            yalign=0.0,
        )
        self.sandbox_placeholder.add_css_class("vinput-sandbox-placeholder")
        self.sandbox_placeholder.set_can_target(False)
        self.sandbox_placeholder.set_wrap(True)
        self.sandbox_view.get_buffer().connect(
            "changed", self._on_sandbox_buffer_changed
        )

        sandbox_scroller = Gtk.ScrolledWindow()
        sandbox_scroller.add_css_class("vinput-sandbox-frame")
        sandbox_scroller.set_min_content_height(104)
        sandbox_scroller.set_max_content_height(180)
        sandbox_scroller.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        sandbox_scroller.set_child(self.sandbox_view)

        sandbox_overlay = Gtk.Overlay()
        sandbox_overlay.set_child(sandbox_scroller)
        sandbox_overlay.add_overlay(self.sandbox_placeholder)
        sandbox_card.append(sandbox_overlay)
        page.append(sandbox_card)

        sim_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        sim_card.add_css_class("vinput-inset-card")

        sim_header = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        sim_titles = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        sim_titles.set_hexpand(True)
        sim_title = Gtk.Label(label="Engine Trace", xalign=0.0)
        sim_title.add_css_class("vinput-card-title")
        sim_sub = Gtk.Label(
            label="Inspect step-by-step engine traces using wayland-vinput --simulate",
            xalign=0.0,
        )
        sim_sub.add_css_class("vinput-card-subtitle")
        sim_titles.append(sim_title)
        sim_titles.append(sim_sub)

        sim_engine_segmented = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=2)
        sim_engine_segmented.set_homogeneous(True)
        sim_engine_segmented.add_css_class("vinput-theme-segmented")
        sim_engine_segmented.set_valign(Gtk.Align.CENTER)
        for eng_id, eng_label in SIM_ENGINE_OPTIONS:
            eng_btn = Gtk.Button(label=eng_label)
            eng_btn.add_css_class("vinput-theme-seg")
            eng_btn.connect(
                "clicked",
                lambda _b, eid=eng_id: self.select_simulate_engine(eid),
            )
            sim_engine_segmented.append(eng_btn)
            self.sim_engine_buttons[eng_id] = eng_btn

        sim_header.append(sim_titles)
        sim_header.append(sim_engine_segmented)
        sim_card.append(sim_header)

        sim_controls = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.sim_entry = Gtk.Entry()
        self.sim_entry.set_text(DEFAULT_SIMULATE_INPUT)
        self.sim_entry.set_hexpand(True)
        self.sim_entry.connect("activate", self._on_simulate_clicked)
        self.sim_btn = Gtk.Button(label="Simulate")
        self.sim_btn.add_css_class("vinput-btn-primary")
        self.sim_btn.connect("clicked", self._on_simulate_clicked)
        sim_controls.append(self.sim_entry)
        sim_controls.append(self.sim_btn)
        sim_card.append(sim_controls)

        self.sim_output_view = Gtk.TextView()
        self.sim_output_view.add_css_class("vinput-trace-view")
        self.sim_output_view.set_editable(False)
        self.sim_output_view.set_cursor_visible(False)
        self.sim_output_view.set_monospace(True)
        self.sim_output_view.set_wrap_mode(Gtk.WrapMode.WORD_CHAR)
        self.sim_output_view.set_top_margin(10)
        self.sim_output_view.set_bottom_margin(16)
        self.sim_output_view.set_left_margin(12)
        self.sim_output_view.set_right_margin(12)
        self.sim_output_view.get_buffer().set_text(
            "Click Simulate to inspect the engine trace."
        )

        self.sim_scroller = Gtk.ScrolledWindow()
        self.sim_scroller.add_css_class("vinput-trace-frame")
        self.sim_scroller.set_min_content_height(120)
        self.sim_scroller.set_max_content_height(240)
        self.sim_scroller.set_propagate_natural_height(True)
        self.sim_scroller.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.sim_scroller.set_child(self.sim_output_view)
        sim_card.append(self.sim_scroller)
        page.append(sim_card)

        health_group = Adw.PreferencesGroup(title="System Health")
        refresh_diag_btn = Gtk.Button.new_from_icon_name("view-refresh-symbolic")
        refresh_diag_btn.add_css_class("vinput-icon-btn")
        refresh_diag_btn.set_tooltip_text("Refresh diagnostics")
        refresh_diag_btn.connect(
            "clicked", lambda _b: self._refresh_diagnostics(show_toast=True)
        )
        health_group.set_header_suffix(refresh_diag_btn)

        self.diag_hotkey_row = Adw.ActionRow(use_markup=False)
        self.diag_hotkey_row.set_title("Active Hotkey")
        self.diag_hotkey_tag = Gtk.Label(label="Ctrl + Shift")
        self.diag_hotkey_tag.add_css_class("vinput-status-tag")
        self.diag_hotkey_tag.add_css_class("mono")
        self.diag_hotkey_tag.add_css_class("muted")
        self.diag_hotkey_tag.set_valign(Gtk.Align.CENTER)
        self.diag_hotkey_row.add_suffix(self.diag_hotkey_tag)
        health_group.add(self.diag_hotkey_row)

        self.diag_daemon_row = Adw.ActionRow(use_markup=False)
        self.diag_daemon_row.set_title("Daemon Service")
        self.diag_daemon_badge = Gtk.Label(label="Unknown")
        self.diag_daemon_badge.add_css_class("vinput-status-tag")
        self.diag_daemon_badge.set_valign(Gtk.Align.CENTER)
        self.diag_daemon_row.add_suffix(self.diag_daemon_badge)
        health_group.add(self.diag_daemon_row)

        self.diag_tray_row = Adw.ActionRow(use_markup=False)
        self.diag_tray_row.set_title("Tray & Overlay")
        self.diag_tray_badge = Gtk.Label(label="Unknown")
        self.diag_tray_badge.add_css_class("vinput-status-tag")
        self.diag_tray_badge.set_valign(Gtk.Align.CENTER)
        self.diag_tray_row.add_suffix(self.diag_tray_badge)
        health_group.add(self.diag_tray_row)

        self.diag_socket_row = Adw.ActionRow(use_markup=False)
        self.diag_socket_row.set_title("IPC Socket")
        self.diag_socket_badge = Gtk.Label(label="Missing")
        self.diag_socket_badge.add_css_class("vinput-status-tag")
        self.diag_socket_badge.set_valign(Gtk.Align.CENTER)
        self.diag_socket_row.add_suffix(self.diag_socket_badge)
        health_group.add(self.diag_socket_row)

        self.diag_config_row = Adw.ActionRow(use_markup=False)
        self.diag_config_row.set_title("Config File")
        self.diag_config_badge = Gtk.Label(label="Defaults")
        self.diag_config_badge.add_css_class("vinput-status-tag")
        self.diag_config_badge.set_valign(Gtk.Align.CENTER)
        self.diag_config_row.add_suffix(self.diag_config_badge)
        health_group.add(self.diag_config_row)

        page.append(health_group)

        footer_actions = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        open_cfg_btn = Gtk.Button(label="Open Config")
        open_cfg_btn.add_css_class("vinput-btn-secondary")
        open_cfg_btn.connect("clicked", self._on_open_config_clicked)

        copy_diag_btn = Gtk.Button(label="Copy Diagnostics")
        copy_diag_btn.add_css_class("vinput-btn-secondary")
        copy_diag_btn.connect("clicked", self._on_copy_diagnostics_clicked)

        restart_btn = Gtk.Button(label="Restart Daemon")
        restart_btn.add_css_class("vinput-btn-secondary")
        restart_btn.connect("clicked", self._on_restart_daemon_clicked)

        footer_actions.append(open_cfg_btn)
        footer_actions.append(copy_diag_btn)
        footer_actions.append(restart_btn)
        page.append(footer_actions)

        return page

    def _activate_page(self, page_id: str, page_title: str) -> None:
        if self._recorder.active or self._lease_requested or self._capture_lease.is_active:
            self._stop_hotkey_recording()
        self._current_page_id = page_id
        self.stack.set_visible_child_name(page_id)
        self.header_title_label.set_label(page_title)
        self.content_page.set_title(page_title)
        if page_id == "sandbox":
            self._refresh_diagnostics()

    def select_page(self, page_id: str) -> bool:
        row = self._nav_rows.get(page_id)
        if row is None:
            return False
        if self.nav_list.get_selected_row() is not row:
            self.nav_list.select_row(row)
        elif self._current_page_id != page_id:
            meta = self._row_meta.get(row)
            if meta is not None:
                self._activate_page(*meta)
        return True

    def select_profile_tab(self, profile_key: str) -> bool:
        if profile_key not in self.profile_tab_buttons:
            return False
        self._active_profile_tab = profile_key
        self._rebuild_active_profile_group()
        return True

    def _show_toast(self, message: str) -> None:
        toast = Adw.Toast.new(message)
        toast.set_timeout(3)
        self.toast_overlay.add_toast(toast)

    def _set_badge_style(self, label: Gtk.Label, text: str, ok: bool) -> None:
        label.set_label(text)
        label.remove_css_class("ok")
        label.remove_css_class("muted")
        label.add_css_class("ok" if ok else "muted")

    def _rebuild_mode_switcher(self) -> None:
        engines = tuple(self.config.enabled_engines)
        if not engines:
            engines = config_store.DEFAULT_ENABLED_ENGINES
        if engines == self._mode_switcher_engines and self.seg_en_btn is not None:
            return
        self._mode_switcher_engines = engines
        _clear_box(self.mode_segmented)
        self.mode_seg_buttons.clear()

        for engine_id in engines:
            badge = config_store.engine_short_badge(engine_id)
            display_name = config_store.engine_display_name(engine_id)
            btn = Gtk.Button(label=badge)
            btn.add_css_class("vinput-mode-seg")
            btn.set_tooltip_text(f"Switch to {display_name}")
            btn.connect("clicked", lambda _b, eid=engine_id: self._set_live_engine(eid))
            self.mode_segmented.append(btn)
            self.mode_seg_buttons[engine_id] = btn

        self.seg_vi_btn = self.mode_seg_buttons.get("vi-telex")

        self.seg_en_btn = Gtk.Button(label="EN")
        self.seg_en_btn.add_css_class("vinput-mode-seg")
        self.seg_en_btn.set_tooltip_text("Switch to English passthrough")
        self.seg_en_btn.connect("clicked", lambda _b: self._set_live_engine(None))
        self.mode_segmented.append(self.seg_en_btn)

    def _sync_engine_controls(self) -> None:
        enabled_set = set(self.config.enabled_engines)
        only_one = len(enabled_set) <= 1
        for engine_id, row in self.engine_switch_rows.items():
            is_on = engine_id in enabled_set
            row.set_active(is_on)
            row.set_sensitive(not (only_one and is_on))

    def _sync_config_controls(self) -> None:
        with self._suppressing_control_signals():
            self._sync_engine_controls()
            self.strict_undo_row.set_active(not self.config.restore_double_tone_undo)
            profile_idx = _profile_index(self.config.default_profile)
            self.default_profile_row.set_selected(
                profile_idx if profile_idx is not None else 0
            )
            strategy_idx = _strategy_index(self.config.browser_safe_strategy)
            self.strategy_row.set_selected(
                strategy_idx if strategy_idx is not None else 0
            )
        self._rebuild_mode_switcher()

    def _sync_all_config_views(self) -> None:
        self._sync_config_controls()
        self._update_live_mode_ui()
        if not self._recorder.active:
            self._refresh_hotkey_ui()
        self._rebuild_active_profile_group()
        self._rebuild_macro_rows()

    def _invalidate_conflict_cache(self) -> None:
        self._conflict_cache_gen += 1
        self._conflict_cache_key = None

    def _get_cached_niri_conflict(self, hotkey: str) -> str | None:
        key = (hotkey, self._conflict_cache_gen)
        if self._conflict_cache_key != key:
            self._conflict_cache_value = config_store.find_niri_hotkey_conflict(hotkey)
            self._conflict_cache_key = key
        return self._conflict_cache_value

    def _refresh_hotkey_ui(self, preview_caps: tuple[str, ...] | None = None) -> None:
        hotkey = self.config.toggle_hotkey
        if self.config.enabled_engines == ["vi-telex"]:
            self.toggle_hotkey_row.set_title("Toggle Vietnamese / English")
        else:
            self.toggle_hotkey_row.set_title("Cycle Input Language")
        if self._recorder.active:
            self.record_hotkey_btn.set_label("Cancel")
            self.record_hotkey_btn.add_css_class("recording")
            self.toggle_hotkey_row.set_subtitle("Press keys now, or Esc to cancel")
            caps = preview_caps if preview_caps else ("Listening...",)
            populate_keycap_box(self.hotkey_keycaps_box, caps, recording=True)
        else:
            self.record_hotkey_btn.set_label("Record...")
            self.record_hotkey_btn.remove_css_class("recording")
            self.toggle_hotkey_row.set_subtitle(hotkey_mode_subtitle(hotkey))
            try:
                caps = tuple(config_store.hotkey_keycaps(hotkey))
            except ValueError:
                caps = ("Ctrl", "Shift")
            populate_keycap_box(self.hotkey_keycaps_box, caps, recording=False)

        advisory = self._recorder_error_msg
        if advisory is None:
            advisory = self._get_cached_niri_conflict(hotkey)
        if advisory:
            self.hotkey_advisory_label.set_label(advisory)
            self.hotkey_advisory_row.set_visible(True)
        else:
            self.hotkey_advisory_label.set_label("")
            self.hotkey_advisory_row.set_visible(False)

        self.diag_hotkey_row.set_subtitle(hotkey_mode_subtitle(hotkey))
        self.diag_hotkey_tag.set_label(safe_format_hotkey_label(hotkey))

    def _cancel_capture_timeout(self) -> None:
        if self._capture_timeout_source_id is not None:
            GLib.source_remove(self._capture_timeout_source_id)
            self._capture_timeout_source_id = None

    def _on_hotkey_capture_timeout(self) -> bool:
        self._capture_timeout_source_id = None
        if self._destroyed:
            return False
        if self._recorder.active or self._lease_requested or self._capture_lease.is_active:
            self._stop_hotkey_recording()
            self._show_toast("Shortcut recording timed out")
        return False

    def _acquire_capture_lease_async(self) -> None:
        self._lease_gen += 1
        gen = self._lease_gen
        self._lease_requested = True
        sock = self.socket_path

        def _work() -> None:
            if self._destroyed or self._lease_gen != gen:
                return
            self._capture_lease.acquire(sock)

        self._enqueue_io(_work)

    def _release_capture_lease_async(self) -> None:
        self._lease_gen += 1
        self._lease_requested = False
        self._enqueue_io(self._capture_lease.release)

    def _start_hotkey_recording(self) -> None:
        self._cancel_capture_timeout()
        self._recorder_error_msg = None
        self._acquire_capture_lease_async()
        self._recorder.start()
        self._capture_timeout_source_id = GLib.timeout_add_seconds(
            HOTKEY_CAPTURE_TIMEOUT_SEC,
            self._on_hotkey_capture_timeout,
        )
        self._refresh_hotkey_ui()

    def _stop_hotkey_recording(self, clear_error: bool = True) -> None:
        if self._destroyed:
            return
        self._cancel_capture_timeout()
        if self._recorder.active:
            self._recorder.cancel()
        self._release_capture_lease_async()
        if clear_error:
            self._recorder_error_msg = None
        self._refresh_hotkey_ui()

    def _on_record_hotkey_clicked(self, _btn: Gtk.Button) -> None:
        if self._recorder.active:
            self._stop_hotkey_recording()
        else:
            self._start_hotkey_recording()

    def _on_capture_key_pressed(
        self,
        _controller: Gtk.EventControllerKey,
        keyval: int,
        _keycode: int,
        state: Gdk.ModifierType,
    ) -> bool:
        if not self._recorder.active:
            return False
        key_name = Gdk.keyval_name(keyval) or ""
        extra_mods = gdk_modifiers_from_state(state)
        result = self._recorder.on_key_press(key_name, extra_mods=extra_mods)
        self._handle_recorder_result(result)
        return True

    def _on_capture_key_released(
        self,
        _controller: Gtk.EventControllerKey,
        keyval: int,
        _keycode: int,
        _state: Gdk.ModifierType,
    ) -> bool:
        if not self._recorder.active:
            return False
        key_name = Gdk.keyval_name(keyval) or ""
        result = self._recorder.on_key_release(key_name)
        self._handle_recorder_result(result)
        return True

    def _handle_recorder_result(self, result: RecorderResult) -> None:
        if result.kind == "preview":
            self._recorder_error_msg = None
            self._refresh_hotkey_ui(preview_caps=result.keycaps)
        elif result.kind == "cancel":
            self._cancel_capture_timeout()
            self._release_capture_lease_async()
            self._recorder_error_msg = None
            self._refresh_hotkey_ui()
        elif result.kind == "error":
            self._recorder_error_msg = result.message
            self._refresh_hotkey_ui()
        elif result.kind == "commit":
            self._cancel_capture_timeout()
            self._release_capture_lease_async()
            self._recorder_error_msg = None
            self._apply_toggle_hotkey(result.hotkey)

    def _refresh_presets_popover(self, _popover: Gtk.Popover) -> None:
        _clear_box(self.presets_box)
        current = self.config.toggle_hotkey
        for preset_key, preset_label in config_store.TOGGLE_HOTKEY_PRESETS:
            btn = Gtk.Button()
            btn.add_css_class("vinput-preset-item")
            is_active = current == preset_key
            if is_active:
                btn.add_css_class("active")

            row_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
            lbl = Gtk.Label(label=preset_label, xalign=0.0)
            lbl.set_hexpand(True)
            row_box.append(lbl)
            if is_active:
                check = Gtk.Image.new_from_icon_name("object-select-symbolic")
                check.set_pixel_size(14)
                row_box.append(check)
            btn.set_child(row_box)
            btn.connect(
                "clicked",
                lambda _b, key=preset_key: self._on_preset_selected(key),
            )
            self.presets_box.append(btn)

    def _on_preset_selected(self, preset_key: str) -> None:
        self.presets_popover.popdown()
        if self._recorder.active or self._lease_requested or self._capture_lease.is_active:
            self._stop_hotkey_recording()
        self._apply_toggle_hotkey(preset_key)

    def _apply_toggle_hotkey(self, raw_hotkey: str) -> None:
        try:
            canonical = config_store.normalize_toggle_hotkey(raw_hotkey)
        except ValueError as err:
            self._recorder_error_msg = str(err)
            self._refresh_hotkey_ui()
            return

        previous = self.config.toggle_hotkey
        self.config.toggle_hotkey = canonical
        self._invalidate_conflict_cache()
        self._recorder_error_msg = None
        self._refresh_hotkey_ui()

        if self._destroyed or self._io_stopped:
            return
        gen = self._begin_config_op()
        sock = self.socket_path
        cfg_path = self.config_path
        label = safe_format_hotkey_label(canonical)

        def _work() -> None:
            reply: dict | None = None
            fresh_cfg: config_store.DaemonConfig | None = None
            saved_stat: tuple[int, int, int] | None = None
            save_err: str | None = None
            offline = False
            try:
                reply = ipc_client.send_command(
                    {
                        "cmd": "set_toggle_hotkey",
                        "hotkey": canonical,
                        "persist": True,
                    },
                    sock,
                )
                saved_stat = config_store.stat_config_file(cfg_path)
            except OSError:
                offline = True
                try:
                    fresh_cfg, _ = config_store.update_config_atomic(
                        lambda c: setattr(c, "toggle_hotkey", canonical),
                        cfg_path,
                    )
                    saved_stat = config_store.stat_config_file(cfg_path)
                except (OSError, ValueError) as err:
                    save_err = str(err)

            GLib.idle_add(
                self._on_apply_toggle_hotkey_done,
                gen,
                previous,
                label,
                offline,
                reply,
                fresh_cfg,
                saved_stat,
                save_err,
            )

        self._enqueue_io(_work)

    def _on_apply_toggle_hotkey_done(
        self,
        gen: int,
        previous: str,
        label: str,
        offline: bool,
        reply: dict | None,
        fresh_cfg: config_store.DaemonConfig | None,
        saved_stat: tuple[int, int, int] | None,
        save_err: str | None,
    ) -> bool:
        if not self._finish_config_op(gen):
            return False
        if saved_stat is not None:
            self._last_config_stat = saved_stat
            self._setup_config_monitor()
        if offline:
            if save_err is not None:
                self.config.toggle_hotkey = previous
                self._invalidate_conflict_cache()
                self._refresh_hotkey_ui()
                self._show_toast(f"Failed to save hotkey: {save_err}")
                return False
            if fresh_cfg is not None:
                self.config = fresh_cfg
                self._sync_all_config_views()
            else:
                self._refresh_hotkey_ui()
            self._show_toast(f"Toggle hotkey set to {label} (saved; daemon offline)")
            return False

        if reply is not None and reply.get("ok") is False:
            self.config.toggle_hotkey = previous
            self._invalidate_conflict_cache()
            self._refresh_hotkey_ui()
            self._show_toast(
                f"Daemon rejected hotkey: {reply.get('error', 'unknown')}"
            )
            return False

        if reply is not None:
            self._apply_ipc_event(reply)
        self._refresh_hotkey_ui()
        self._show_toast(f"Toggle hotkey set to {label}")
        return False

    def _sync_config_from_ipc_state(self, state: dict) -> tuple[bool, bool]:
        hotkey_changed = False
        engines_changed = False
        if "restore_double_tone_undo" in state:
            self.config.restore_double_tone_undo = bool(
                state["restore_double_tone_undo"]
            )
        if "browser_safe_strategy" in state:
            strategy = str(state["browser_safe_strategy"])
            if _strategy_index(strategy) is not None:
                self.config.browser_safe_strategy = strategy
        if "enabled_engines" in state:
            try:
                normalized_engines = config_store.normalize_enabled_engines(
                    state["enabled_engines"]
                )
            except ValueError:
                normalized_engines = None
            if (
                normalized_engines is not None
                and normalized_engines != self.config.enabled_engines
            ):
                self.config.enabled_engines = normalized_engines
                engines_changed = True
        if "toggle_hotkey" in state:
            raw_hotkey = state["toggle_hotkey"]
            if isinstance(raw_hotkey, str):
                try:
                    normalized = config_store.normalize_toggle_hotkey(raw_hotkey)
                except ValueError:
                    normalized = None
                if normalized is not None and normalized != self.config.toggle_hotkey:
                    self.config.toggle_hotkey = normalized
                    self._invalidate_conflict_cache()
                    hotkey_changed = True
        return (hotkey_changed, engines_changed)

    def _resolved_active_engine(self, state: dict) -> str | None:
        if "active_engine" in state:
            raw = state["active_engine"]
            return raw if isinstance(raw, str) and raw else None
        if bool(state.get("enabled", False)):
            if self.config.enabled_engines:
                return self.config.enabled_engines[0]
            return "vi-telex"
        return None

    def _update_live_mode_ui(self) -> None:
        state = self._live_state
        self._rebuild_mode_switcher()

        all_seg_buttons = list(self.mode_seg_buttons.values())
        if self.seg_en_btn is not None:
            all_seg_buttons.append(self.seg_en_btn)

        for btn in all_seg_buttons:
            btn.remove_css_class("active-vi")
            btn.remove_css_class("active-zh")
            btn.remove_css_class("active-en")
        for cls in ("mode-vi", "mode-zh", "mode-en", "mode-off"):
            self.focus_mode_label.remove_css_class(cls)
        for cls in ("online", "offline"):
            self.conn_dot.remove_css_class(cls)

        if state is None:
            self.conn_dot.add_css_class("offline")
            self.conn_label.set_label("Offline")
            for btn in all_seg_buttons:
                btn.set_sensitive(False)
            self.focus_app_label.set_label("No active window")
            self.focus_profile_label.set_label("Changes save directly to config.toml")
            self.focus_mode_label.set_label("Daemon Offline")
            self.focus_mode_label.add_css_class("mode-off")
            return

        active_engine = self._resolved_active_engine(state)
        app_id = str(state.get("app_id", "") or "")
        profile = str(state.get("profile", self.config.default_profile))
        profile_label = profile_display_name(profile)

        self.conn_dot.add_css_class("online")
        self.conn_label.set_label("Running")
        for btn in all_seg_buttons:
            btn.set_sensitive(True)

        self.focus_app_label.set_label(app_id if app_id else "No focused window")
        self.focus_profile_label.set_label(profile_label)

        if active_engine is not None:
            is_zh = active_engine == "zh-pinyin"
            active_btn = self.mode_seg_buttons.get(active_engine)
            if active_btn is not None:
                active_btn.add_css_class("active-zh" if is_zh else "active-vi")
            self.focus_mode_label.set_label(
                config_store.engine_display_name(active_engine)
            )
            self.focus_mode_label.add_css_class("mode-zh" if is_zh else "mode-vi")
        else:
            if self.seg_en_btn is not None:
                self.seg_en_btn.add_css_class("active-en")
            self.focus_mode_label.set_label("English")
            self.focus_mode_label.add_css_class("mode-en")

    def _apply_ipc_event(self, event: dict) -> None:
        if self._destroyed or "enabled" not in event:
            return
        self._live_state = event
        stripped = {k: v for k, v in event.items() if k != "candidate"}
        if self._pending_config_writes > 0:
            if stripped == self._last_ipc_event:
                return
            self._last_ipc_event = stripped
            self._update_live_mode_ui()
            return
        disk_changed = (
            config_store.stat_config_file(self.config_path) != self._last_config_stat
        )
        if stripped == self._last_ipc_event and not disk_changed:
            return
        self._last_ipc_event = stripped
        reloaded = False
        if disk_changed:
            reloaded = self._reload_external_config_if_changed()
        hotkey_changed, engines_changed = self._sync_config_from_ipc_state(event)
        if not reloaded:
            self._sync_config_controls()
            self._update_live_mode_ui()
            if (hotkey_changed or engines_changed) and not self._recorder.active:
                self._refresh_hotkey_ui()

    def _connect_ipc(self) -> None:
        if self._destroyed:
            return
        self._cancel_reconnect()
        self._remove_watch()
        if not self._watcher.connect():
            self._live_state = None
            self._last_ipc_event = None
            self._update_live_mode_ui()
            self._schedule_reconnect()
            return

        events, alive = self._watcher.drain_events()
        for event in events:
            self._apply_ipc_event(event)

        fd = self._watcher.fileno()
        if not alive or fd is None:
            self._live_state = None
            self._last_ipc_event = None
            self._update_live_mode_ui()
            self._schedule_reconnect()
            return

        condition = GLib.IOCondition.IN | GLib.IOCondition.HUP | GLib.IOCondition.ERR
        self._watch_source_id = GLib.io_add_watch(
            fd,
            GLib.PRIORITY_DEFAULT,
            condition,
            self._on_ipc_io,
        )

    def _on_ipc_io(self, _source: int, condition: GLib.IOCondition) -> bool:
        if self._destroyed:
            self._watch_source_id = None
            return False
        events, alive = self._watcher.drain_events()
        for event in events:
            if self._destroyed:
                self._watch_source_id = None
                return False
            self._apply_ipc_event(event)

        dead_flags = GLib.IOCondition.HUP | GLib.IOCondition.ERR
        if not alive or bool(condition & dead_flags):
            self._watch_source_id = None
            self._watcher.close()
            self._live_state = None
            self._last_ipc_event = None
            if not self._destroyed:
                self._update_live_mode_ui()
                self._schedule_reconnect()
            return False
        return True

    def _schedule_reconnect(self) -> None:
        if self._destroyed or self._reconnect_source_id is not None:
            return
        self._reconnect_source_id = GLib.timeout_add(
            RECONNECT_INTERVAL_MS,
            self._on_reconnect_timer,
        )

    def _on_reconnect_timer(self) -> bool:
        self._reconnect_source_id = None
        if not self._destroyed:
            self._connect_ipc()
        return False

    def _remove_watch(self) -> None:
        if self._watch_source_id is not None:
            GLib.source_remove(self._watch_source_id)
            self._watch_source_id = None

    def _cancel_reconnect(self) -> None:
        if self._reconnect_source_id is not None:
            GLib.source_remove(self._reconnect_source_id)
            self._reconnect_source_id = None

    def _cancel_restart_tasks(self) -> None:
        self._restart_req_id += 1
        if self._restart_cancellable is not None:
            self._restart_cancellable.cancel()
            self._restart_cancellable = None
        if self._restart_refresh_source_id is not None:
            GLib.source_remove(self._restart_refresh_source_id)
            self._restart_refresh_source_id = None

    def _cleanup_ipc(self) -> None:
        self._cancel_capture_timeout()
        self._cancel_restart_tasks()
        self._diag_callbacks.clear()
        self._diag_show_toast = False
        if self._dark_handler_id is not None:
            self._style_manager.disconnect(self._dark_handler_id)
            self._dark_handler_id = None
        if self._config_monitor is not None:
            self._config_monitor.cancel()
            self._config_monitor = None
        self._lease_gen += 1
        self._lease_requested = False
        self._recorder.cancel()
        if not self._io_stopped:
            self._io_stopped = True
            self._io_queue.put(self._capture_lease.release)
            self._io_queue.put(None)
        self._remove_watch()
        self._cancel_reconnect()
        self._watcher.close()

    def _on_close_request(self, _window: Gtk.Window) -> bool:
        self._destroyed = True
        self._cleanup_ipc()
        return False

    def destroy(self) -> None:
        self._destroyed = True
        self._cleanup_ipc()
        super().destroy()

    def _on_destroy(self, _window: Gtk.Window) -> None:
        self._destroyed = True
        self._cleanup_ipc()

    def _persist_mutation(
        self,
        mutator: Callable[[config_store.DaemonConfig], object],
        toast_message: str,
        previous_config: config_store.DaemonConfig | None = None,
    ) -> None:
        if self._destroyed or self._io_stopped:
            return
        gen = self._begin_config_op()
        cfg_path = self.config_path
        sock = self.socket_path

        def _work() -> None:
            fresh_cfg: config_store.DaemonConfig | None = None
            saved_stat: tuple[int, int, int] | None = None
            save_err: str | None = None
            reply: dict | None = None
            offline = False
            try:
                fresh_cfg, _ = config_store.update_config_atomic(mutator, cfg_path)
                saved_stat = config_store.stat_config_file(cfg_path)
            except (OSError, ValueError) as err:
                save_err = str(err)
            else:
                try:
                    reply = ipc_client.send_command({"cmd": "reload_config"}, sock)
                except OSError:
                    offline = True

            GLib.idle_add(
                self._on_persist_mutation_done,
                gen,
                toast_message,
                previous_config,
                fresh_cfg,
                saved_stat,
                save_err,
                offline,
                reply,
            )

        self._enqueue_io(_work)

    def _on_persist_mutation_done(
        self,
        gen: int,
        toast_message: str,
        previous_config: config_store.DaemonConfig | None,
        fresh_cfg: config_store.DaemonConfig | None,
        saved_stat: tuple[int, int, int] | None,
        save_err: str | None,
        offline: bool,
        reply: dict | None,
    ) -> bool:
        if not self._finish_config_op(gen):
            if not self._destroyed and save_err is not None:
                self._show_toast(f"Failed to save config: {save_err}")
            return False
        if save_err is not None:
            if previous_config is not None:
                self.config = previous_config
                self._sync_all_config_views()
                self._update_macro_preview()
            self._show_toast(f"Failed to save config: {save_err}")
            return False

        if saved_stat is not None:
            self._last_config_stat = saved_stat
            self._setup_config_monitor()
        if fresh_cfg is not None:
            self.config = fresh_cfg
            self._sync_all_config_views()
            self._update_macro_preview()

        if offline:
            self._show_toast(f"{toast_message} (saved; daemon offline)")
            return False
        if reply is not None and reply.get("ok") is False:
            self._show_toast(
                f"Saved, but daemon reload failed: {reply.get('error', 'unknown')}"
            )
            return False
        if reply is not None:
            self._apply_ipc_event(reply)
        self._show_toast(toast_message)
        return False

    def _on_nav_row_selected(
        self,
        _listbox: Gtk.ListBox,
        row: Gtk.ListBoxRow | None,
    ) -> None:
        if row is None:
            return
        meta = self._row_meta.get(row)
        if meta is not None:
            self._activate_page(*meta)

    def _set_live_engine(self, engine_id: str | None) -> None:
        self._mode_req_id += 1
        req_id = self._mode_req_id
        sock = self.socket_path

        def _work() -> None:
            reply: dict | None = None
            offline = False
            try:
                reply = ipc_client.send_command(
                    {"cmd": "set_active_engine", "engine": engine_id},
                    sock,
                )
            except OSError:
                offline = True
            GLib.idle_add(self._on_set_live_engine_done, req_id, offline, reply)

        self._enqueue_io(_work)

    def _on_set_live_engine_done(
        self,
        req_id: int,
        offline: bool,
        reply: dict | None,
    ) -> bool:
        if self._destroyed or req_id != self._mode_req_id:
            return False
        if offline:
            self._show_toast("Daemon is offline")
            return False
        if reply is not None and reply.get("ok") is False:
            self._show_toast(f"Mode change failed: {reply.get('error', 'unknown')}")
            return False
        if reply is not None:
            self._apply_ipc_event(reply)
        return False

    def _on_engine_toggled(self, engine_id: str, row: Adw.SwitchRow) -> None:
        if self._syncing_controls:
            return
        want_enabled = row.get_active()
        next_engines = config_store.toggle_enabled_engine(
            self.config.enabled_engines,
            engine_id,
            want_enabled,
        )
        if not next_engines:
            self._sync_config_controls()
            self._show_toast("At least one input language must stay enabled")
            return
        if next_engines == self.config.enabled_engines:
            self._sync_config_controls()
            return

        previous_engines = list(self.config.enabled_engines)
        self.config.enabled_engines = next_engines
        self._sync_config_controls()
        self._update_live_mode_ui()
        self._refresh_hotkey_ui()

        display_name = config_store.engine_display_name(engine_id)
        state_label = "enabled" if want_enabled else "disabled"
        if self._destroyed or self._io_stopped:
            return
        gen = self._begin_config_op()
        sock = self.socket_path
        cfg_path = self.config_path
        target_engines = list(next_engines)

        def _work() -> None:
            reply: dict | None = None
            fresh_cfg: config_store.DaemonConfig | None = None
            saved_stat: tuple[int, int, int] | None = None
            save_err: str | None = None
            offline = False
            try:
                reply = ipc_client.send_command(
                    {
                        "cmd": "set_enabled_engines",
                        "engines": target_engines,
                        "persist": True,
                    },
                    sock,
                )
                saved_stat = config_store.stat_config_file(cfg_path)
            except OSError:
                offline = True
                try:
                    fresh_cfg, _ = config_store.update_config_atomic(
                        lambda c: setattr(
                            c,
                            "enabled_engines",
                            config_store.toggle_enabled_engine(
                                c.enabled_engines, engine_id, want_enabled
                            )
                            or list(target_engines),
                        ),
                        cfg_path,
                    )
                    saved_stat = config_store.stat_config_file(cfg_path)
                except (OSError, ValueError) as err:
                    save_err = str(err)

            GLib.idle_add(
                self._on_engine_toggled_done,
                gen,
                previous_engines,
                display_name,
                state_label,
                offline,
                reply,
                fresh_cfg,
                saved_stat,
                save_err,
            )

        self._enqueue_io(_work)

    def _on_engine_toggled_done(
        self,
        gen: int,
        previous_engines: list[str],
        display_name: str,
        state_label: str,
        offline: bool,
        reply: dict | None,
        fresh_cfg: config_store.DaemonConfig | None,
        saved_stat: tuple[int, int, int] | None,
        save_err: str | None,
    ) -> bool:
        if not self._finish_config_op(gen):
            return False
        if saved_stat is not None:
            self._last_config_stat = saved_stat
            self._setup_config_monitor()
        if offline:
            if save_err is not None:
                self.config.enabled_engines = previous_engines
                self._sync_config_controls()
                self._update_live_mode_ui()
                self._refresh_hotkey_ui()
                self._show_toast(f"Failed to save config: {save_err}")
                return False
            if fresh_cfg is not None:
                self.config = fresh_cfg
                self._sync_all_config_views()
            else:
                self._sync_config_controls()
                self._update_live_mode_ui()
                self._refresh_hotkey_ui()
            self._show_toast(
                f"{display_name} {state_label} (saved; daemon offline)"
            )
            return False

        if reply is not None and reply.get("ok") is False:
            self.config.enabled_engines = previous_engines
            self._sync_config_controls()
            self._update_live_mode_ui()
            self._refresh_hotkey_ui()
            self._show_toast(
                f"Daemon rejected update: {reply.get('error', 'unknown')}"
            )
            return False

        if reply is not None:
            self._apply_ipc_event(reply)
        self._refresh_hotkey_ui()
        self._show_toast(f"{display_name} {state_label}")
        return False

    def _on_reload_clicked(self, _btn: Gtk.Button) -> None:
        if self._destroyed or self._io_stopped:
            return
        if self._recorder.active or self._lease_requested or self._capture_lease.is_active:
            self._stop_hotkey_recording()

        gen = self._begin_config_op()
        cfg_path = self.config_path
        sock = self.socket_path

        def _work() -> None:
            fresh_cfg: config_store.DaemonConfig | None = None
            loaded_stat: tuple[int, int, int] | None = None
            load_err: str | None = None
            reply: dict | None = None
            offline = False
            try:
                fresh_cfg = config_store.load_config(cfg_path)
                loaded_stat = config_store.stat_config_file(cfg_path)
            except (OSError, ValueError) as err:
                load_err = str(err)
            else:
                try:
                    reply = ipc_client.send_command({"cmd": "reload_config"}, sock)
                except OSError:
                    offline = True
            GLib.idle_add(
                self._on_reload_done,
                gen,
                fresh_cfg,
                loaded_stat,
                load_err,
                offline,
                reply,
            )

        self._enqueue_io(_work)

    def _on_reload_done(
        self,
        gen: int,
        fresh_cfg: config_store.DaemonConfig | None,
        loaded_stat: tuple[int, int, int] | None,
        load_err: str | None,
        offline: bool,
        reply: dict | None,
    ) -> bool:
        if not self._finish_config_op(gen):
            return False
        if load_err is not None:
            self._show_toast(f"Config error: {load_err}")
            return False
        if fresh_cfg is not None:
            self.config = fresh_cfg
        self._last_config_stat = loaded_stat
        self._invalidate_conflict_cache()
        self._sync_all_config_views()
        self._update_macro_preview()
        if offline:
            self._show_toast("Reloaded config from disk (daemon offline)")
            return False
        if reply is not None and reply.get("ok") is False:
            self._show_toast(f"Daemon reload failed: {reply.get('error', 'unknown')}")
            return False
        if reply is not None:
            self._apply_ipc_event(reply)
        self._refresh_hotkey_ui()
        self._show_toast("Configuration reloaded")
        return False

    def _on_strict_undo_toggled(self, row: Adw.SwitchRow, _pspec: object) -> None:
        if self._syncing_controls:
            return
        strict_enabled = row.get_active()
        restore_val = not strict_enabled
        previous_restore = self.config.restore_double_tone_undo
        self.config.restore_double_tone_undo = restore_val
        state_label = "enabled" if strict_enabled else "disabled"

        if self._destroyed or self._io_stopped:
            return
        gen = self._begin_config_op()
        sock = self.socket_path
        cfg_path = self.config_path

        def _work() -> None:
            reply: dict | None = None
            fresh_cfg: config_store.DaemonConfig | None = None
            saved_stat: tuple[int, int, int] | None = None
            save_err: str | None = None
            offline = False
            try:
                reply = ipc_client.send_command(
                    {
                        "cmd": "set_restore_double_tone_undo",
                        "enabled": restore_val,
                        "persist": True,
                    },
                    sock,
                )
                saved_stat = config_store.stat_config_file(cfg_path)
            except OSError:
                offline = True
                try:
                    fresh_cfg, _ = config_store.update_config_atomic(
                        lambda c: setattr(c, "restore_double_tone_undo", restore_val),
                        cfg_path,
                    )
                    saved_stat = config_store.stat_config_file(cfg_path)
                except (OSError, ValueError) as err:
                    save_err = str(err)

            GLib.idle_add(
                self._on_strict_undo_done,
                gen,
                previous_restore,
                state_label,
                offline,
                reply,
                fresh_cfg,
                saved_stat,
                save_err,
            )

        self._enqueue_io(_work)

    def _on_strict_undo_done(
        self,
        gen: int,
        previous_restore: bool,
        state_label: str,
        offline: bool,
        reply: dict | None,
        fresh_cfg: config_store.DaemonConfig | None,
        saved_stat: tuple[int, int, int] | None,
        save_err: str | None,
    ) -> bool:
        if not self._finish_config_op(gen):
            return False
        if saved_stat is not None:
            self._last_config_stat = saved_stat
            self._setup_config_monitor()
        if offline:
            if save_err is not None:
                self.config.restore_double_tone_undo = previous_restore
                with self._suppressing_control_signals():
                    self.strict_undo_row.set_active(
                        not self.config.restore_double_tone_undo
                    )
                self._show_toast(f"Failed to save config: {save_err}")
                return False
            if fresh_cfg is not None:
                self.config = fresh_cfg
                self._sync_all_config_views()
            self._show_toast(f"Strict Telex Undo {state_label} (saved; daemon offline)")
            return False

        if reply is not None and reply.get("ok") is False:
            self.config.restore_double_tone_undo = previous_restore
            with self._suppressing_control_signals():
                self.strict_undo_row.set_active(
                    not self.config.restore_double_tone_undo
                )
            self._show_toast(
                f"Daemon rejected update: {reply.get('error', 'unknown')}"
            )
            return False

        if reply is not None:
            self._apply_ipc_event(reply)
        self._show_toast(f"Strict Telex Undo {state_label}")
        return False

    def _on_default_profile_changed(self, row: Adw.ComboRow, _pspec: object) -> None:
        if self._syncing_controls:
            return
        idx = row.get_selected()
        if idx < 0 or idx >= len(PROFILE_OPTIONS):
            return
        key, label = PROFILE_OPTIONS[idx]
        if self.config.default_profile == key:
            return
        previous = copy.deepcopy(self.config)
        self.config.default_profile = key
        self._persist_mutation(
            lambda c: setattr(c, "default_profile", key),
            f"Default profile set to {label}",
            previous,
        )

    def _on_strategy_changed(self, row: Adw.ComboRow, _pspec: object) -> None:
        if self._syncing_controls:
            return
        idx = row.get_selected()
        if idx < 0 or idx >= len(STRATEGY_OPTIONS):
            return
        key, label = STRATEGY_OPTIONS[idx]
        if self.config.browser_safe_strategy == key:
            return
        previous = copy.deepcopy(self.config)
        self.config.browser_safe_strategy = key
        self._persist_mutation(
            lambda c: setattr(c, "browser_safe_strategy", key),
            f"Browser-safe strategy set to {label}",
            previous,
        )

    def _patterns_for_profile(self, profile: str) -> list[str]:
        return self.config.apps_for_profile(profile)

    def _update_profile_tab_headers(self) -> None:
        for profile_key, tab_title, description in PROFILE_TABS:
            count = len(self._patterns_for_profile(profile_key))
            btn = self.profile_tab_buttons[profile_key]
            btn.set_label(f"{tab_title} ({count})")
            if profile_key == self._active_profile_tab:
                btn.add_css_class("active")
                self.active_profile_desc_label.set_label(description)
            else:
                btn.remove_css_class("active")

    def _rebuild_active_profile_group(self) -> None:
        self._update_profile_tab_headers()

        for old_row in self._profile_dynamic_rows:
            self.active_profile_group.remove(old_row)
        self._profile_dynamic_rows.clear()

        profile_key = self._active_profile_tab
        query = self.profile_search.get_text().strip().casefold()
        patterns = self._patterns_for_profile(profile_key)
        matching = [p for p in patterns if not query or query in p.casefold()]

        if not matching:
            placeholder = Adw.ActionRow(
                use_markup=False,
                title="No matching patterns" if query else "No patterns configured",
            )
            placeholder.add_css_class("vinput-dense-row")
            placeholder.set_sensitive(False)
            self.active_profile_group.add(placeholder)
            self._profile_dynamic_rows.append(placeholder)
            return

        for pattern in matching:
            row = Gtk.ListBoxRow(activatable=False, selectable=False)
            row.add_css_class("vinput-dense-row")
            row_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
            row_box.set_valign(Gtk.Align.CENTER)

            pat_label = Gtk.Label(label=pattern, xalign=0.0)
            pat_label.set_use_markup(False)
            pat_label.add_css_class("vinput-mono-row-label")
            pat_label.set_hexpand(True)
            pat_label.set_ellipsize(Pango.EllipsizeMode.END)

            delete_btn = Gtk.Button.new_from_icon_name("user-trash-symbolic")
            delete_btn.add_css_class("vinput-icon-btn")
            delete_btn.set_valign(Gtk.Align.CENTER)
            delete_btn.set_tooltip_text(f"Remove {pattern}")
            delete_btn.connect(
                "clicked",
                lambda _b, pat=pattern, prof=profile_key: self._on_remove_profile_pattern(
                    pat, prof
                ),
            )

            row_box.append(pat_label)
            row_box.append(delete_btn)
            row.set_child(row_box)
            self.active_profile_group.add(row)
            self._profile_dynamic_rows.append(row)

    def _update_profile_add_state(self, _entry: object = None) -> None:
        raw = self.profile_add_entry.get_text()
        if not raw.strip():
            self.profile_add_entry.remove_css_class("invalid")
            self.profile_validation_label.set_label("")
            self.profile_validation_label.set_visible(False)
            self.profile_add_btn.set_sensitive(False)
            return
        err = config_store.app_pattern_error(raw)
        if err is not None:
            self.profile_add_entry.add_css_class("invalid")
            self.profile_validation_label.set_label(err)
            self.profile_validation_label.set_visible(True)
            self.profile_add_btn.set_sensitive(False)
            return
        self.profile_add_entry.remove_css_class("invalid")
        self.profile_validation_label.set_label("")
        self.profile_validation_label.set_visible(False)
        self.profile_add_btn.set_sensitive(True)

    def _on_add_active_profile_pattern(self, _widget: object = None) -> None:
        raw = self.profile_add_entry.get_text()
        err = config_store.app_pattern_error(raw)
        if err is not None:
            self._update_profile_add_state()
            self._show_toast(err)
            return
        pattern = raw.strip()
        profile_key = self._active_profile_tab
        previous = copy.deepcopy(self.config)
        config_store.set_app_profile(self.config, pattern, profile_key)
        self._rebuild_active_profile_group()
        self.profile_add_entry.set_text("")
        self._update_profile_add_state()
        self._persist_mutation(
            lambda c: config_store.set_app_profile(c, pattern, profile_key),
            f"Added {pattern} to {profile_display_name(profile_key)}",
            previous,
        )

    def _on_remove_profile_pattern(self, pattern: str, profile_key: str) -> None:
        previous = copy.deepcopy(self.config)
        if not config_store.remove_app_pattern(self.config, pattern, profile_key):
            return
        self._rebuild_active_profile_group()
        self._persist_mutation(
            lambda c: config_store.remove_app_pattern(c, pattern, profile_key),
            f"Removed {pattern} from {profile_display_name(profile_key)}",
            previous,
        )

    def _refresh_window_picker(self, _popover: Gtk.Popover) -> None:
        if self._destroyed:
            return
        _clear_box(self.window_picker_box)

        heading = Gtk.Label(label="Open Niri Windows", xalign=0.0)
        heading.add_css_class("vinput-card-title")
        self.window_picker_box.append(heading)

        loading = Gtk.Label(label="Loading open windows...", xalign=0.0)
        loading.add_css_class("vinput-card-subtitle")
        self.window_picker_box.append(loading)

        self._picker_req_id += 1
        req_id = self._picker_req_id

        def _work() -> None:
            windows = config_store.list_niri_windows(self.socket_path)
            GLib.idle_add(self._apply_window_picker_results, req_id, windows)

        self._spawn_read_task(_work)

    def _apply_window_picker_results(self, req_id: int, windows: list[dict]) -> bool:
        if self._destroyed or req_id != self._picker_req_id:
            return False

        _clear_box(self.window_picker_box)

        heading = Gtk.Label(label="Open Niri Windows", xalign=0.0)
        heading.add_css_class("vinput-card-title")
        self.window_picker_box.append(heading)

        visible_windows = config_store.filter_picker_windows(windows)
        if not visible_windows:
            empty = Gtk.Label(label="No open Niri windows detected", xalign=0.0)
            empty.add_css_class("vinput-card-subtitle")
            self.window_picker_box.append(empty)
            return False

        for win in visible_windows:
            app_id = str(win.get("app_id", ""))
            title = str(win.get("title", ""))
            is_focused = bool(win.get("is_focused", False))
            matched_profile = config_store.profile_for_app(self.config, app_id)

            card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
            card.add_css_class("vinput-picker-row")

            top_line = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
            app_lbl = Gtk.Label(label=app_id, xalign=0.0)
            app_lbl.set_use_markup(False)
            app_lbl.add_css_class("vinput-focus-app")
            app_lbl.set_hexpand(True)
            app_lbl.set_ellipsize(Pango.EllipsizeMode.END)
            top_line.append(app_lbl)
            if is_focused:
                focused_lbl = Gtk.Label(label="Focused")
                focused_lbl.add_css_class("vinput-status-tag")
                focused_lbl.add_css_class("ok")
                top_line.append(focused_lbl)
            card.append(top_line)

            if title:
                title_lbl = Gtk.Label(label=title, xalign=0.0)
                title_lbl.set_use_markup(False)
                title_lbl.add_css_class("vinput-card-subtitle")
                title_lbl.set_ellipsize(Pango.EllipsizeMode.END)
                card.append(title_lbl)

            actions = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
            for prof_key, short_label in (
                ("auto-en", "Auto-EN"),
                ("browser-safe", "Browser-Safe"),
                ("standard-vi", "Standard VI"),
            ):
                btn = Gtk.Button(label=short_label)
                btn.add_css_class("vinput-picker-assign-btn")
                if prof_key == matched_profile:
                    btn.add_css_class("matched-profile")
                btn.connect(
                    "clicked",
                    lambda _b, aid=app_id, pkey=prof_key: self._on_assign_window_profile(
                        aid, pkey
                    ),
                )
                actions.append(btn)
            card.append(actions)
            self.window_picker_box.append(card)
        return False

    def _on_assign_window_profile(self, app_id: str, profile_key: str) -> None:
        if config_store.app_pattern_error(app_id) is not None:
            return
        previous = copy.deepcopy(self.config)
        config_store.set_app_profile(self.config, app_id, profile_key)
        self.window_picker_popover.popdown()
        self._active_profile_tab = profile_key
        self._rebuild_active_profile_group()
        self._persist_mutation(
            lambda c: config_store.set_app_profile(c, app_id, profile_key),
            f"Assigned {app_id} to {profile_display_name(profile_key)}",
            previous,
        )

    def _update_macro_preview(self, _entry: object = None) -> None:
        raw_trigger = self.macro_trigger_entry.get_text()
        raw_replacement = self.macro_replacement_entry.get_text()
        trimmed_trigger = raw_trigger.strip()
        trimmed_replacement = raw_replacement.strip()

        if not trimmed_trigger:
            self.macro_trigger_entry.remove_css_class("invalid")
            self.macro_validation_label.set_label("")
            self.macro_validation_label.set_visible(False)
            self.macro_preview_label.set_label(format_macro_preview("", ""))
            self.macro_preview_label.set_visible(True)
            self.macro_add_btn.set_label("Add")
            self.macro_add_btn.set_sensitive(False)
            return

        err = config_store.macro_trigger_error(raw_trigger)
        if err is not None:
            self.macro_trigger_entry.add_css_class("invalid")
            self.macro_validation_label.set_label(err)
            self.macro_validation_label.set_visible(True)
            self.macro_preview_label.set_visible(False)
            self.macro_add_btn.set_label("Add")
            self.macro_add_btn.set_sensitive(False)
            return

        norm_trigger = trimmed_trigger.lower()
        existing_keys = {k.strip().lower() for k in self.config.macros}
        self.macro_trigger_entry.remove_css_class("invalid")
        self.macro_validation_label.set_label("")
        self.macro_validation_label.set_visible(False)
        self.macro_preview_label.set_label(
            format_macro_preview(norm_trigger, raw_replacement)
        )
        self.macro_preview_label.set_visible(True)
        self.macro_add_btn.set_label("Save" if norm_trigger in existing_keys else "Add")
        self.macro_add_btn.set_sensitive(bool(trimmed_replacement))

    def _rebuild_macro_rows(self) -> None:
        for old_row in self._macro_dynamic_rows:
            self.macros_group.remove(old_row)
        self._macro_dynamic_rows.clear()
        self._macro_trigger_size_group = Gtk.SizeGroup(
            mode=Gtk.SizeGroupMode.HORIZONTAL
        )

        query = self.macro_search.get_text().strip().casefold()
        items = [
            (trigger, replacement)
            for trigger, replacement in sorted(
                config_store.normalize_macros_dict(self.config.macros).items()
            )
            if not query
            or query in trigger.casefold()
            or query in replacement.casefold()
        ]

        if not items:
            placeholder = Adw.ActionRow(
                use_markup=False,
                title="No matching macros" if query else "No macros configured",
            )
            placeholder.add_css_class("vinput-dense-row")
            placeholder.set_sensitive(False)
            self.macros_group.add(placeholder)
            self._macro_dynamic_rows.append(placeholder)
            return

        for trigger, replacement in items:
            row = Adw.ActionRow(use_markup=False)
            row.add_css_class("vinput-dense-row")
            row.set_title(replacement)
            badge = Gtk.Label(label=trigger, xalign=0.0)
            badge.set_use_markup(False)
            badge.add_css_class("vinput-macro-trigger")
            badge.set_valign(Gtk.Align.CENTER)
            self._macro_trigger_size_group.add_widget(badge)
            row.add_prefix(badge)

            delete_btn = Gtk.Button.new_from_icon_name("user-trash-symbolic")
            delete_btn.add_css_class("vinput-icon-btn")
            delete_btn.set_valign(Gtk.Align.CENTER)
            delete_btn.set_tooltip_text(f"Delete macro {trigger}")
            delete_btn.connect(
                "clicked",
                lambda _b, trig=trigger: self._on_delete_macro_clicked(trig),
            )
            row.add_suffix(delete_btn)
            self.macros_group.add(row)
            self._macro_dynamic_rows.append(row)

    def _on_add_macro_clicked(self, _widget: object) -> None:
        raw_trigger = self.macro_trigger_entry.get_text()
        raw_replacement = self.macro_replacement_entry.get_text()
        trigger_err = config_store.macro_trigger_error(raw_trigger)
        if trigger_err is not None:
            self._update_macro_preview()
            self._show_toast(trigger_err)
            return
        replacement = raw_replacement.strip()
        if not replacement:
            self._update_macro_preview()
            self._show_toast("Enter both a trigger and replacement")
            return
        previous = copy.deepcopy(self.config)
        trigger, clean_replacement = config_store.set_macro(
            self.config, raw_trigger, replacement
        )
        self._rebuild_macro_rows()
        self.macro_trigger_entry.set_text("")
        self.macro_replacement_entry.set_text("")
        self._update_macro_preview()
        self._persist_mutation(
            lambda c: config_store.set_macro(c, trigger, clean_replacement),
            f"Saved macro {trigger} → {clean_replacement}",
            previous,
        )

    def _on_delete_macro_clicked(self, trigger: str) -> None:
        previous = copy.deepcopy(self.config)
        if not config_store.remove_macro(self.config, trigger):
            return
        self._rebuild_macro_rows()
        self._update_macro_preview()
        self._persist_mutation(
            lambda c: config_store.remove_macro(c, trigger),
            f"Deleted macro {trigger}",
            previous,
        )

    def _on_sandbox_buffer_changed(self, buf: Gtk.TextBuffer) -> None:
        self.sandbox_placeholder.set_visible(buf.get_char_count() == 0)

    def _on_clear_sandbox_clicked(self, _btn: Gtk.Button) -> None:
        self.sandbox_view.get_buffer().set_text("")
        self.sandbox_view.grab_focus()

    def _sync_sim_engine_buttons(self) -> None:
        for eng_id, btn in self.sim_engine_buttons.items():
            if eng_id == self._active_sim_engine:
                btn.add_css_class("active")
            else:
                btn.remove_css_class("active")

    def select_simulate_engine(self, engine_id: str) -> bool:
        if engine_id not in DEFAULT_SIMULATE_INPUTS:
            return False
        prev_default = DEFAULT_SIMULATE_INPUTS.get(self._active_sim_engine, "")
        self._active_sim_engine = engine_id
        self._sync_sim_engine_buttons()
        current_text = self.sim_entry.get_text()
        if not current_text or current_text == prev_default:
            self.sim_entry.set_text(DEFAULT_SIMULATE_INPUTS[engine_id])
        return True

    def _on_simulate_clicked(self, _widget: object) -> None:
        if self._destroyed:
            return
        keystrokes = self.sim_entry.get_text()
        engine_id = self._active_sim_engine
        self._sim_req_id += 1
        req_id = self._sim_req_id

        def _work() -> None:
            output: str | None = None
            err_msg: str | None = None
            try:
                output = config_store.run_simulate(keystrokes, engine=engine_id)
            except (OSError, RuntimeError, ValueError) as err:
                err_msg = str(err)
            GLib.idle_add(self._apply_simulate_result, req_id, output, err_msg)

        self._spawn_read_task(_work)

    def _apply_simulate_result(
        self,
        req_id: int,
        output: str | None,
        err_msg: str | None,
    ) -> bool:
        if self._destroyed or req_id != self._sim_req_id:
            return False
        if err_msg is not None:
            self.sim_output_view.get_buffer().set_text(f"Error: {err_msg}")
            self._show_toast("Simulation failed")
            return False
        self.sim_output_view.get_buffer().set_text((output or "").rstrip("\n"))
        return False

    def _refresh_diagnostics(
        self,
        show_toast: bool = False,
        on_complete: Callable[[dict], None] | None = None,
    ) -> None:
        if self._destroyed:
            return
        if show_toast:
            self._diag_show_toast = True
        if on_complete is not None:
            self._diag_callbacks.append(on_complete)
        self._diag_req_id += 1
        req_id = self._diag_req_id
        sock = self.socket_path
        cfg = self.config_path

        def _work() -> None:
            diag = config_store.collect_diagnostics(sock, cfg)
            GLib.idle_add(self._apply_diagnostics_result, req_id, diag)

        self._spawn_read_task(_work)

    def _apply_diagnostics_result(
        self,
        req_id: int,
        diag: dict,
        show_toast: bool = False,
        on_complete: Callable[[dict], None] | None = None,
    ) -> bool:
        if self._destroyed or req_id != self._diag_req_id:
            return False
        self._last_diagnostics = diag

        self.diag_hotkey_row.set_subtitle(hotkey_mode_subtitle(self.config.toggle_hotkey))
        self.diag_hotkey_tag.set_label(
            safe_format_hotkey_label(self.config.toggle_hotkey)
        )

        daemon = diag["daemon"]
        tray = diag["tray"]
        self.diag_daemon_row.set_subtitle(format_service_summary(daemon))
        daemon_state = str(daemon.get("active_state", "unknown"))
        self._set_badge_style(
            self.diag_daemon_badge,
            daemon_state.capitalize(),
            daemon_state == "active",
        )

        self.diag_tray_row.set_subtitle(format_service_summary(tray))
        tray_state = str(tray.get("active_state", "unknown"))
        self._set_badge_style(
            self.diag_tray_badge,
            tray_state.capitalize(),
            tray_state == "active",
        )

        self.diag_socket_row.set_subtitle(str(diag["socket_path"]))
        self._set_badge_style(
            self.diag_socket_badge,
            "Present" if diag["socket_exists"] else "Missing",
            bool(diag["socket_exists"]),
        )

        self.diag_config_row.set_subtitle(str(diag["config_path"]))
        self._set_badge_style(
            self.diag_config_badge,
            "Present" if diag["config_exists"] else "Defaults",
            bool(diag["config_exists"]),
        )

        callbacks = list(self._diag_callbacks)
        self._diag_callbacks.clear()
        if on_complete is not None:
            callbacks.append(on_complete)
        should_toast = self._diag_show_toast or show_toast
        self._diag_show_toast = False

        for cb in callbacks:
            if self._destroyed:
                return False
            cb(diag)
        if should_toast and not self._destroyed:
            self._show_toast("Diagnostics refreshed")
        return False

    def _on_open_config_clicked(self, _btn: Gtk.Button) -> None:
        if not self.config_path.exists():
            try:
                config_store.update_config_atomic(lambda _c: None, self.config_path)
            except (OSError, ValueError) as err:
                self._show_toast(f"Failed to create config file: {err}")
                return
            self._last_config_stat = config_store.stat_config_file(self.config_path)
            self._setup_config_monitor()
            self._refresh_diagnostics()
        try:
            Gio.AppInfo.launch_default_for_uri(self.config_path.as_uri(), None)
        except GLib.Error as err:
            self._show_toast(f"Could not open config: {err.message}")

    def _copy_diagnostics_to_clipboard(self, diag: dict) -> None:
        summary = format_diagnostics_text(
            diag,
            self._live_state,
            self.config.toggle_hotkey,
        )
        display = Gdk.Display.get_default()
        if display is None:
            self._show_toast("Clipboard unavailable")
            return
        display.get_clipboard().set(summary)
        self._show_toast("Diagnostics copied to clipboard")

    def _on_copy_diagnostics_clicked(self, _btn: Gtk.Button) -> None:
        self._refresh_diagnostics(on_complete=self._copy_diagnostics_to_clipboard)

    def _on_restart_daemon_clicked(self, _btn: Gtk.Button) -> None:
        self._cancel_restart_tasks()
        req_id = self._restart_req_id
        try:
            proc = Gio.Subprocess.new(
                ["systemctl", "--user", "restart", config_store.DAEMON_UNIT],
                Gio.SubprocessFlags.NONE,
            )
        except GLib.Error as err:
            self._show_toast(f"Failed to restart daemon: {err.message}")
            return
        cancellable = Gio.Cancellable()
        self._restart_cancellable = cancellable
        self._show_toast("Restarting wayland-vinput daemon...")
        proc.wait_async(
            cancellable,
            lambda p, res, rid=req_id: self._on_restart_daemon_finished(p, res, rid),
        )

    def _on_restart_daemon_finished(
        self,
        proc: Gio.Subprocess,
        result: Gio.AsyncResult,
        req_id: int,
    ) -> None:
        try:
            proc.wait_finish(result)
        except GLib.Error as err:
            if (
                self._destroyed
                or req_id != self._restart_req_id
                or err.matches(Gio.io_error_quark(), Gio.IOErrorEnum.CANCELLED)
            ):
                return
            self._show_toast(f"Daemon restart failed: {err.message}")
            return
        if self._destroyed or req_id != self._restart_req_id:
            return
        self._restart_cancellable = None
        if not proc.get_successful():
            self._show_toast("systemctl reported an error restarting daemon")
        if self._restart_refresh_source_id is not None:
            GLib.source_remove(self._restart_refresh_source_id)
        self._restart_refresh_source_id = GLib.timeout_add(
            400, self._on_post_restart_refresh
        )

    def _on_post_restart_refresh(self) -> bool:
        self._restart_refresh_source_id = None
        if self._destroyed:
            return False
        self._refresh_diagnostics()
        self._connect_ipc()
        return False


class VinputApplication(Adw.Application):
    def __init__(self) -> None:
        super().__init__(
            application_id=APP_ID,
            flags=Gio.ApplicationFlags.HANDLES_COMMAND_LINE,
        )
        self.window: VinputWindow | None = None
        self.add_main_option(
            "page",
            ord("p"),
            GLib.OptionFlags.NONE,
            GLib.OptionArg.STRING,
            "Open a specific page (general, profiles, macros, sandbox)",
            "PAGE",
        )

    def do_startup(self) -> None:
        Adw.Application.do_startup(self)
        ui_common.load_vinput_css()

    def _on_window_destroyed(self, window: Gtk.Window) -> None:
        if self.window is window:
            self.window = None

    def do_activate(self) -> None:
        if self.window is None or self.window._destroyed:
            self.window = VinputWindow(application=self)
            self.window.connect("destroy", self._on_window_destroyed)
        self.window.present()

    def do_command_line(self, command_line: Gio.ApplicationCommandLine) -> int:
        options = command_line.get_options_dict().end().unpack()
        self.activate()
        page = options.get("page")
        if isinstance(page, str) and page in VALID_PAGE_IDS and self.window is not None:
            self.window.select_page(page)
        return 0

    def request_quit(self) -> bool:
        if self.window is not None:
            self.window.destroy()
            self.window = None
        self.quit()
        return False


def main(argv: list[str] | None = None) -> int:
    ui_common.init_adwaita_cleanly()
    app = VinputApplication()
    signal_add = (
        GLibUnix.signal_add if GLibUnix is not None else GLib.unix_signal_add
    )
    for sig in (signal.SIGINT, signal.SIGTERM):
        signal_add(GLib.PRIORITY_DEFAULT, sig, app.request_quit)
    return app.run(argv if argv is not None else sys.argv)


if __name__ == "__main__":
    raise SystemExit(main())
