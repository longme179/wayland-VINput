#!/usr/bin/env python3
from __future__ import annotations

import ctypes

try:
    ctypes.CDLL("libgtk4-layer-shell.so.0", mode=ctypes.RTLD_GLOBAL)
except OSError:
    pass

import argparse
import json
from pathlib import Path
import signal
import sys
import threading

GUI_DIR = Path(__file__).resolve().parent
if str(GUI_DIR) not in sys.path:
    sys.path.insert(0, str(GUI_DIR))

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gdk, Gio, GLib, Gtk

try:
    gi.require_version("GLibUnix", "2.0")
    from gi.repository import GLibUnix
except (ImportError, ValueError):
    GLibUnix = None

try:
    gi.require_version("Gtk4LayerShell", "1.0")
    from gi.repository import Gtk4LayerShell
except (ImportError, ValueError):
    Gtk4LayerShell = None

import config_store
import ipc_client
import ui_common

APP_ID = "io.github.longme179.WaylandVinputCandidates"
LAYER_NAMESPACE = "wayland-vinput-candidates"
BOTTOM_MARGIN_PX = 48
MAX_VISIBLE_CANDIDATES = 9
RECONNECT_INTERVAL_MS = 1000


def _parse_non_neg_int(value: object) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or value < 0:
        return 0
    return value


def parse_candidate_payload(event: dict) -> dict | None:
    if not isinstance(event, dict):
        return None

    if "candidate" in event:
        raw = event["candidate"]
        if not isinstance(raw, dict):
            return None
    elif "preedit" in event or "candidates" in event:
        raw = event
    else:
        return None

    raw_preedit = raw.get("preedit")
    preedit = raw_preedit if isinstance(raw_preedit, str) else ""

    raw_candidates = raw.get("candidates")
    if isinstance(raw_candidates, list):
        candidates = [
            item for item in raw_candidates if isinstance(item, str) and item
        ][:MAX_VISIBLE_CANDIDATES]
    else:
        candidates = []

    if not preedit and not candidates:
        return None

    raw_engine = raw.get("engine_id")
    if isinstance(raw_engine, str) and raw_engine.strip():
        engine_id = raw_engine.strip()
    else:
        fallback_engine = event.get("active_engine")
        engine_id = (
            fallback_engine.strip()
            if isinstance(fallback_engine, str) and fallback_engine.strip()
            else ""
        )

    selected = _parse_non_neg_int(raw.get("selected"))
    if candidates:
        selected = min(selected, len(candidates) - 1)
    else:
        selected = 0

    page = _parse_non_neg_int(raw.get("page"))
    total_pages = _parse_non_neg_int(raw.get("total_pages"))
    if candidates and total_pages < 1:
        total_pages = 1
    if total_pages > 0 and page >= total_pages:
        page = total_pages - 1

    page_label = f"{page + 1} / {total_pages}" if total_pages > 0 else ""

    return {
        "engine_id": engine_id,
        "badge": config_store.engine_short_badge(engine_id),
        "preedit": preedit,
        "candidates": candidates,
        "selected": selected,
        "page": page,
        "total_pages": total_pages,
        "page_label": page_label,
    }


def layer_shell_is_supported() -> bool:
    if Gtk4LayerShell is None:
        return False
    if not Gtk.is_initialized() and not Gtk.init_check():
        return False
    if Gdk.Display.get_default() is None:
        return False
    return bool(Gtk4LayerShell.is_supported())


class CandidateWindow(Gtk.Window):
    def __init__(
        self,
        application: Gtk.Application | None = None,
        config_path: Path | None = None,
        socket_path: Path | None = None,
        connect_ipc: bool = True,
        use_layer_shell: bool = True,
        theme_override: str | None = None,
        preview_mode: bool = False,
    ) -> None:
        super().__init__(application=application, title="VINput Candidates")
        self.set_decorated(False)
        self.set_resizable(False)
        self.set_focusable(False)
        self.set_can_focus(False)
        self.set_default_size(1, 1)
        self.add_css_class("vinput-window")
        self.add_css_class("vinput-candidate-window")

        self.config_path: Path = (
            config_path if config_path is not None else config_store.default_config_path()
        )
        self.gui_prefs_path: Path = config_store.gui_prefs_path_for_config(
            self.config_path
        )
        self.socket_path: Path = (
            socket_path if socket_path is not None else ipc_client.default_socket_path()
        )
        self._preview_mode: bool = preview_mode
        self._theme_override: str | None = (
            theme_override if theme_override in ui_common.THEME_SCHEMES else None
        )
        self._destroyed: bool = False
        self._watcher = ipc_client.AsyncSocketWatcher(self.socket_path)
        self._watch_source_id: int | None = None
        self._reconnect_source_id: int | None = None
        self._prefs_monitor: Gio.FileMonitor | None = None

        if use_layer_shell and layer_shell_is_supported():
            Gtk4LayerShell.init_for_window(self)
            Gtk4LayerShell.set_namespace(self, LAYER_NAMESPACE)
            Gtk4LayerShell.set_layer(self, Gtk4LayerShell.Layer.OVERLAY)
            Gtk4LayerShell.set_keyboard_mode(self, Gtk4LayerShell.KeyboardMode.NONE)
            Gtk4LayerShell.set_anchor(self, Gtk4LayerShell.Edge.BOTTOM, True)
            Gtk4LayerShell.set_margin(
                self, Gtk4LayerShell.Edge.BOTTOM, BOTTOM_MARGIN_PX
            )
            Gtk4LayerShell.set_exclusive_zone(self, 0)

        self._style_manager = Adw.StyleManager.get_default()
        self._dark_handler_id: int | None = self._style_manager.connect(
            "notify::dark", self._on_style_dark_changed
        )

        self._candidate_slots: list[tuple[Gtk.Button, Gtk.Label, Gtk.Label]] = []
        self._candidate_clicks: list[Gtk.GestureClick] = []
        self._build_ui()
        self._apply_theme_from_prefs()
        if self._theme_override is None:
            self._setup_theme_monitor()

        self.connect("destroy", self._on_destroy)
        if connect_ipc and not preview_mode:
            self._connect_ipc()

    def _build_ui(self) -> None:
        card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        card.add_css_class("vinput-candidate-card")

        header = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        header.add_css_class("vinput-cand-header")

        self.badge_label = Gtk.Label(label="ZH")
        self.badge_label.set_use_markup(False)
        self.badge_label.add_css_class("vinput-cand-badge")
        self.badge_label.set_valign(Gtk.Align.CENTER)

        self.preedit_label = Gtk.Label(label="", xalign=0.0)
        self.preedit_label.set_use_markup(False)
        self.preedit_label.add_css_class("vinput-cand-preedit")
        self.preedit_label.set_valign(Gtk.Align.CENTER)

        spacer = Gtk.Box()
        spacer.set_hexpand(True)

        self.page_label = Gtk.Label(label="", xalign=1.0)
        self.page_label.set_use_markup(False)
        self.page_label.add_css_class("vinput-cand-page")
        self.page_label.set_valign(Gtk.Align.CENTER)

        header.append(self.badge_label)
        header.append(self.preedit_label)
        header.append(spacer)
        header.append(self.page_label)
        card.append(header)

        self.cand_strip = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=4)
        self.cand_strip.add_css_class("vinput-cand-strip")

        for idx in range(MAX_VISIBLE_CANDIDATES):
            btn = Gtk.Button()
            btn.set_focusable(False)
            btn.set_can_focus(False)
            btn.add_css_class("vinput-cand-item")

            inner = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=4)
            idx_lbl = Gtk.Label(label=str(idx + 1))
            idx_lbl.set_use_markup(False)
            idx_lbl.add_css_class("vinput-cand-index")
            idx_lbl.set_valign(Gtk.Align.CENTER)

            txt_lbl = Gtk.Label(label="")
            txt_lbl.set_use_markup(False)
            txt_lbl.add_css_class("vinput-cand-text")
            txt_lbl.set_valign(Gtk.Align.CENTER)

            inner.append(idx_lbl)
            inner.append(txt_lbl)
            btn.set_child(inner)
            btn.set_visible(False)
            click = Gtk.GestureClick()
            click.set_button(1)
            click.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
            click.connect(
                "pressed",
                lambda _g, _n, _x, _y, slot=idx: self._on_candidate_clicked(slot),
            )
            btn.add_controller(click)
            self._candidate_clicks.append(click)

            self.cand_strip.append(btn)
            self._candidate_slots.append((btn, idx_lbl, txt_lbl))

        card.append(self.cand_strip)
        self.set_child(card)

    def _sync_theme_class(self, is_dark: bool | None = None) -> None:
        ui_common.sync_theme_class(self, self._style_manager, is_dark)

    def _on_style_dark_changed(self, _manager: Adw.StyleManager, _pspec: object) -> None:
        self._sync_theme_class()

    def _apply_theme_from_prefs(self) -> None:
        theme = (
            self._theme_override
            if self._theme_override is not None
            else config_store.load_gui_theme(self.gui_prefs_path)
        )
        scheme = ui_common.THEME_SCHEMES.get(theme, Adw.ColorScheme.DEFAULT)
        self._style_manager.set_color_scheme(scheme)
        self._sync_theme_class()

    def _setup_theme_monitor(self) -> None:
        monitor: Gio.FileMonitor | None = None
        parent = self.gui_prefs_path.parent
        try:
            parent.mkdir(parents=True, exist_ok=True)
        except OSError:
            pass
        try:
            if parent.is_dir():
                monitor = Gio.File.new_for_path(str(parent)).monitor_directory(
                    Gio.FileMonitorFlags.WATCH_MOVES, None
                )
            else:
                monitor = Gio.File.new_for_path(str(self.gui_prefs_path)).monitor_file(
                    Gio.FileMonitorFlags.NONE, None
                )
        except GLib.Error:
            monitor = None
        if monitor is not None:
            monitor.connect("changed", self._on_prefs_file_changed)
            self._prefs_monitor = monitor

    def _on_prefs_file_changed(
        self,
        _monitor: Gio.FileMonitor,
        changed_file: Gio.File | None,
        other_file: Gio.File | None,
        _event_type: Gio.FileMonitorEvent,
    ) -> None:
        target_name = self.gui_prefs_path.name
        matched = (
            changed_file is not None and changed_file.get_basename() == target_name
        ) or (other_file is not None and other_file.get_basename() == target_name)
        if matched and not self._destroyed:
            self._apply_theme_from_prefs()

    def apply_candidate(self, payload: dict | None) -> None:
        if payload is None:
            self.set_visible(False)
            return

        self.badge_label.set_label(payload["badge"])
        if payload["engine_id"] == "zh-pinyin":
            self.badge_label.add_css_class("badge-zh")
        else:
            self.badge_label.remove_css_class("badge-zh")
        self.preedit_label.set_label(payload["preedit"])

        page_text = payload["page_label"]
        self.page_label.set_label(page_text)
        self.page_label.set_visible(bool(page_text))

        candidates = payload["candidates"]
        selected = payload["selected"]
        for idx, (btn, _idx_lbl, txt_lbl) in enumerate(self._candidate_slots):
            if idx < len(candidates):
                txt_lbl.set_label(candidates[idx])
                if idx == selected:
                    btn.add_css_class("selected")
                else:
                    btn.remove_css_class("selected")
                btn.set_visible(True)
            else:
                btn.remove_css_class("selected")
                btn.set_visible(False)

        self.cand_strip.set_visible(bool(candidates))
        self.set_visible(True)

    def apply_event(self, event: dict) -> None:
        self.apply_candidate(parse_candidate_payload(event))

    def _on_candidate_clicked(self, index: int) -> None:
        if self._preview_mode:
            return
        socket_path = self.socket_path

        def _dispatch() -> None:
            try:
                ipc_client.send_command(
                    {"cmd": "select_candidate", "index": index},
                    socket_path,
                )
            except OSError:
                pass

        threading.Thread(target=_dispatch, daemon=True).start()

    def _connect_ipc(self) -> None:
        if self._destroyed:
            return
        self._cancel_reconnect()
        self._remove_watch()
        if not self._watcher.connect():
            self.apply_candidate(None)
            self._schedule_reconnect()
            return

        events, alive = self._watcher.drain_events()
        if events:
            self.apply_event(events[-1])

        fd = self._watcher.fileno()
        if not alive or fd is None:
            self.apply_candidate(None)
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
        events, alive = self._watcher.drain_events()
        if events:
            self.apply_event(events[-1])

        dead_flags = GLib.IOCondition.HUP | GLib.IOCondition.ERR
        if not alive or bool(condition & dead_flags):
            self._watch_source_id = None
            self._watcher.close()
            self.apply_candidate(None)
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

    def _on_destroy(self, _window: Gtk.Window) -> None:
        self._destroyed = True
        if self._dark_handler_id is not None:
            self._style_manager.disconnect(self._dark_handler_id)
            self._dark_handler_id = None
        if self._prefs_monitor is not None:
            self._prefs_monitor.cancel()
            self._prefs_monitor = None
        self._remove_watch()
        self._cancel_reconnect()
        self._watcher.close()


class CandidateApplication(Adw.Application):
    def __init__(
        self,
        socket_path: Path | None = None,
        config_path: Path | None = None,
        preview_payload: dict | None = None,
        theme_override: str | None = None,
        windowed: bool = False,
    ) -> None:
        super().__init__(
            application_id=None if preview_payload is not None else APP_ID,
            flags=Gio.ApplicationFlags.NON_UNIQUE,
        )
        self._socket_path = socket_path
        self._config_path = config_path
        self._preview_payload = preview_payload
        self._theme_override = theme_override
        self._windowed = windowed
        self._held = False
        self.window: CandidateWindow | None = None

    def do_startup(self) -> None:
        Adw.Application.do_startup(self)
        ui_common.load_vinput_css()

    def do_activate(self) -> None:
        if self.window is None:
            preview_mode = self._preview_payload is not None
            use_layer_shell = (not self._windowed) and layer_shell_is_supported()
            self.window = CandidateWindow(
                application=self,
                config_path=self._config_path,
                socket_path=self._socket_path,
                connect_ipc=not preview_mode,
                use_layer_shell=use_layer_shell,
                theme_override=self._theme_override,
                preview_mode=preview_mode,
            )
            if preview_mode:
                self.window.apply_candidate(self._preview_payload)
                if not use_layer_shell:
                    self.window.present()
            else:
                self.hold()
                self._held = True

    def request_quit(self) -> bool:
        if self.window is not None:
            self.window.destroy()
            self.window = None
        if self._held:
            self._held = False
            self.release()
        self.quit()
        return False


def parse_cli_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        prog="wayland-vinput candidate-ui",
        description="Floating Wayland candidate popup for wayland-vinput",
    )
    parser.add_argument("--socket", type=Path, default=None)
    parser.add_argument("--config", type=Path, default=None)
    parser.add_argument("--preview-json", type=str, default=None)
    parser.add_argument(
        "--theme",
        choices=config_store.VALID_UI_THEMES,
        default=None,
    )
    parser.add_argument("--windowed", action="store_true")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_cli_args(argv)
    preview_payload: dict | None = None

    if args.preview_json is not None:
        try:
            raw_obj = json.loads(args.preview_json)
        except json.JSONDecodeError as err:
            print(
                f"wayland-vinput candidate-ui: invalid --preview-json: {err}",
                file=sys.stderr,
            )
            return 2
        preview_payload = parse_candidate_payload(raw_obj)
        if preview_payload is None:
            print(
                "wayland-vinput candidate-ui: --preview-json has no candidate data",
                file=sys.stderr,
            )
            return 2
    elif not args.windowed and not layer_shell_is_supported():
        print(
            "wayland-vinput candidate-ui: gtk4-layer-shell is unavailable or unsupported "
            "on this session (install gtk4-layer-shell to enable the floating candidate popup)",
            file=sys.stderr,
        )
        return 0

    ui_common.init_adwaita_cleanly()
    app = CandidateApplication(
        socket_path=args.socket,
        config_path=args.config,
        preview_payload=preview_payload,
        theme_override=args.theme,
        windowed=args.windowed,
    )
    signal_add = (
        GLibUnix.signal_add if GLibUnix is not None else GLib.unix_signal_add
    )
    for sig in (signal.SIGINT, signal.SIGTERM):
        signal_add(GLib.PRIORITY_DEFAULT, sig, app.request_quit)
    return app.run([])


if __name__ == "__main__":
    raise SystemExit(main())
