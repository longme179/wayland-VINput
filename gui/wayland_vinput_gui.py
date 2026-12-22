#!/usr/bin/env python3
from __future__ import annotations

from pathlib import Path
import sys

GUI_DIR = Path(__file__).resolve().parent
if str(GUI_DIR) not in sys.path:
    sys.path.insert(0, str(GUI_DIR))

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gdk, Gio, GLib, Gtk, Pango

import config_store
import ipc_client

APP_ID = "io.github.longme179.WaylandVinput"
RECONNECT_INTERVAL_MS = 1500
DEFAULT_SIMULATE_INPUT = "nhungw loook turrn "

PAGES: tuple[tuple[str, str, str, str], ...] = (
    ("general", "General", "General", "preferences-system-symbolic"),
    ("profiles", "App Profiles", "App Profiles", "application-x-executable-symbolic"),
    ("macros", "Macros", "Macros", "document-edit-symbolic"),
    ("sandbox", "Sandbox", "Sandbox & Diagnostics", "utilities-terminal-symbolic"),
)

VALID_PAGE_IDS: frozenset[str] = frozenset(page_id for page_id, _, _, _ in PAGES)

PROFILE_OPTIONS: tuple[tuple[str, str], ...] = (
    ("standard-vi", "Standard Vietnamese"),
    ("browser-safe", "Browser-Safe"),
    ("auto-en", "Auto-English"),
)

STRATEGY_OPTIONS: tuple[tuple[str, str], ...] = (
    ("space-backspace", "Space + Backspace"),
    ("shift-left", "Shift + Left"),
)

PROFILE_SECTIONS: tuple[tuple[str, str, str], ...] = (
    (
        "auto-en",
        "Auto-English",
        "Switch automatically to English passthrough for terminals, IDEs, and games",
    ),
    (
        "browser-safe",
        "Browser-Safe",
        "Use omnibox-safe diacritic commits for web browsers",
    ),
    (
        "standard-vi",
        "Standard Vietnamese",
        "Always start in Vietnamese Telex mode (overrides Browser-Safe and Auto-English)",
    ),
)


def profile_display_name(profile: str) -> str:
    for key, label in PROFILE_OPTIONS:
        if key == profile:
            return label
    return profile


def format_macro_preview(trigger: str, replacement: str) -> str:
    clean_trigger = trigger.strip()
    clean_replacement = replacement.strip()
    if not clean_trigger or not clean_replacement:
        return "Example: ko → không · Ko → Không · KO → KHÔNG"
    low_t = clean_trigger.lower()
    low_r = clean_replacement
    cap_t = low_t[:1].upper() + low_t[1:]
    cap_r = clean_replacement[:1].upper() + clean_replacement[1:]
    up_t = clean_trigger.upper()
    up_r = clean_replacement.upper()
    return f"{low_t} → {low_r} · {cap_t} → {cap_r} · {up_t} → {up_r}"


def format_service_summary(service: dict) -> str:
    active = str(service.get("active_state", "unknown"))
    sub = str(service.get("sub_state", "unknown"))
    pid = service.get("pid")
    rss_kb = service.get("rss_kb")
    parts = [f"{active} ({sub})"]
    if isinstance(pid, int):
        parts.append(f"PID {pid}")
        parts.append(config_store.format_rss_kb(rss_kb if isinstance(rss_kb, int) else None))
    return " · ".join(parts)


def format_diagnostics_text(diag: dict, live_state: dict | None) -> str:
    daemon = diag.get("daemon", {})
    tray = diag.get("tray", {})
    lines = [
        "VINput Diagnostics",
        f"Daemon service: {format_service_summary(daemon)}",
        f"Tray service: {format_service_summary(tray)}",
        f"Socket: {diag.get('socket_path', '')} ({'present' if diag.get('socket_exists') else 'missing'})",
        f"Config: {diag.get('config_path', '')} ({'present' if diag.get('config_exists') else 'defaults'})",
    ]
    if live_state is not None:
        mode = "VI" if live_state.get("enabled") else "EN"
        lines.append(
            f"Live state: mode={mode} app={live_state.get('app_id', '') or '<none>'} "
            f"profile={live_state.get('profile', '')} "
            f"restore_double_tone_undo={live_state.get('restore_double_tone_undo')}"
        )
    else:
        lines.append("Live state: offline")
    return "\n".join(lines)


def build_keycap_box(keys: tuple[str, ...]) -> Gtk.Box:
    box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=5)
    box.set_valign(Gtk.Align.CENTER)
    for idx, key in enumerate(keys):
        if idx > 0:
            plus = Gtk.Label(label="+")
            plus.add_css_class("vinput-keycap-plus")
            box.append(plus)
        cap = Gtk.Label(label=key)
        cap.add_css_class("vinput-keycap")
        box.append(cap)
    return box


def load_app_css(display: Gdk.Display | None = None) -> Gtk.CssProvider:
    provider = Gtk.CssProvider()
    css_path = GUI_DIR / "style.css"
    if css_path.is_file():
        provider.load_from_path(str(css_path))
    target_display = display if display is not None else Gdk.Display.get_default()
    if target_display is not None:
        Gtk.StyleContext.add_provider_for_display(
            target_display,
            provider,
            Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION,
        )
    return provider


class VinputWindow(Adw.ApplicationWindow):
    def __init__(
        self,
        application: Adw.Application | None = None,
        config_path: Path | None = None,
        socket_path: Path | None = None,
        connect_ipc: bool = True,
    ) -> None:
        super().__init__(application=application, title="VINput Settings")
        self.set_default_size(900, 640)
        self.set_size_request(680, 480)
        self.set_icon_name("wayland-vinput")
        self.add_css_class("vinput-window")

        self.config_path: Path = (
            config_path if config_path is not None else config_store.default_config_path()
        )
        self.socket_path: Path = (
            socket_path if socket_path is not None else ipc_client.default_socket_path()
        )
        self.config: config_store.DaemonConfig = self._load_initial_config()

        self._live_state: dict | None = None
        self._syncing_controls: bool = False
        self._watcher = ipc_client.AsyncSocketWatcher(self.socket_path)
        self._watch_source_id: int | None = None
        self._reconnect_source_id: int | None = None

        self._nav_rows: dict[str, Gtk.ListBoxRow] = {}
        self._profile_groups: dict[str, Adw.PreferencesGroup] = {}
        self._profile_count_badges: dict[str, Gtk.Label] = {}
        self._profile_entries: dict[str, Gtk.Entry] = {}
        self._profile_dynamic_rows: dict[str, list[Gtk.Widget]] = {
            key: [] for key, _, _ in PROFILE_SECTIONS
        }
        self._macro_dynamic_rows: list[Gtk.Widget] = []
        self._last_diagnostics: dict = {}

        self._build_layout()
        self._sync_config_controls()
        self._rebuild_profile_groups()
        self._rebuild_macro_rows()
        self._update_live_mode_ui()
        self._refresh_diagnostics()
        self.select_page("general")

        self.connect("close-request", self._on_close_request)
        self.connect("destroy", self._on_destroy)
        if connect_ipc:
            self._connect_ipc()

    def _load_initial_config(self) -> config_store.DaemonConfig:
        try:
            return config_store.load_config(self.config_path)
        except (OSError, ValueError):
            return config_store.DaemonConfig()

    def _build_layout(self) -> None:
        self.toast_overlay = Adw.ToastOverlay()
        self.split_view = Adw.NavigationSplitView(
            min_sidebar_width=238,
            max_sidebar_width=268,
        )
        self.split_view.set_sidebar(self._build_sidebar())
        self.split_view.set_content(self._build_content())
        self.toast_overlay.set_child(self.split_view)
        self.set_content(self.toast_overlay)

    def _build_sidebar(self) -> Adw.NavigationPage:
        toolbar_view = Adw.ToolbarView()
        header = Adw.HeaderBar()
        header.set_show_end_title_buttons(False)
        header.set_show_title(False)
        toolbar_view.add_top_bar(header)

        sidebar_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        sidebar_box.add_css_class("vinput-sidebar-box")

        brand_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        brand_row.add_css_class("vinput-brand-row")
        brand_row.set_valign(Gtk.Align.CENTER)

        brand_text = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=1)
        brand_text.set_hexpand(True)
        brand_title = Gtk.Label(label="VINput", xalign=0.0)
        brand_title.add_css_class("vinput-brand-title")
        brand_subtitle = Gtk.Label(label="Telex IME", xalign=0.0)
        brand_subtitle.add_css_class("vinput-brand-subtitle")
        brand_text.append(brand_title)
        brand_text.append(brand_subtitle)

        self.sidebar_mode_btn = Gtk.Button(label="OFF")
        self.sidebar_mode_btn.add_css_class("vinput-mode-pill")
        self.sidebar_mode_btn.set_valign(Gtk.Align.CENTER)
        self.sidebar_mode_btn.set_tooltip_text("Click to toggle Vietnamese / English")
        self.sidebar_mode_btn.connect("clicked", self._on_toggle_mode_clicked)

        brand_row.append(brand_text)
        brand_row.append(self.sidebar_mode_btn)
        sidebar_box.append(brand_row)

        self.nav_list = Gtk.ListBox()
        self.nav_list.set_selection_mode(Gtk.SelectionMode.SINGLE)
        self.nav_list.add_css_class("navigation-sidebar")
        self.nav_list.add_css_class("vinput-nav-list")
        self.nav_list.set_vexpand(True)

        for page_id, nav_label, page_title, icon_name in PAGES:
            row = Gtk.ListBoxRow()
            row.page_id = page_id
            row.page_title = page_title
            inner = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
            icon = Gtk.Image.new_from_icon_name(icon_name)
            icon.set_pixel_size(16)
            label = Gtk.Label(label=nav_label, xalign=0.0)
            label.set_ellipsize(Pango.EllipsizeMode.END)
            inner.append(icon)
            inner.append(label)
            row.set_child(inner)
            self.nav_list.append(row)
            self._nav_rows[page_id] = row

        self.nav_list.connect("row-selected", self._on_nav_row_selected)
        sidebar_box.append(self.nav_list)

        conn_pill = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        conn_pill.add_css_class("vinput-conn-pill")
        conn_pill.set_halign(Gtk.Align.FILL)
        self.conn_dot = Gtk.Box()
        self.conn_dot.add_css_class("vinput-conn-dot")
        self.conn_dot.set_valign(Gtk.Align.CENTER)
        self.conn_label = Gtk.Label(label="Daemon offline", xalign=0.0)
        self.conn_label.set_ellipsize(Pango.EllipsizeMode.END)
        conn_pill.append(self.conn_dot)
        conn_pill.append(self.conn_label)
        sidebar_box.append(conn_pill)

        toolbar_view.set_content(sidebar_box)
        return Adw.NavigationPage.new(toolbar_view, "VINput")

    def _build_content(self) -> Adw.NavigationPage:
        toolbar_view = Adw.ToolbarView()
        header = Adw.HeaderBar()
        toolbar_view.add_top_bar(header)

        self.stack = Gtk.Stack()
        self.stack.set_transition_type(Gtk.StackTransitionType.CROSSFADE)
        self.stack.set_transition_duration(150)

        self.stack.add_named(self._wrap_page(self._build_general_page()), "general")
        self.stack.add_named(self._wrap_page(self._build_profiles_page()), "profiles")
        self.stack.add_named(self._wrap_page(self._build_macros_page()), "macros")
        self.stack.add_named(self._wrap_page(self._build_sandbox_page()), "sandbox")

        toolbar_view.set_content(self.stack)
        self.content_page = Adw.NavigationPage.new(toolbar_view, "General")
        return self.content_page

    def _wrap_page(self, child: Gtk.Widget) -> Gtk.ScrolledWindow:
        clamp = Adw.Clamp(maximum_size=720, tightening_threshold=560)
        clamp.set_child(child)
        scroller = Gtk.ScrolledWindow()
        scroller.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroller.set_child(clamp)
        return scroller

    def _build_general_page(self) -> Gtk.Box:
        page = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=22)
        page.add_css_class("vinput-page-box")

        self.hero_card = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=16)
        self.hero_card.add_css_class("vinput-card")
        self.hero_card.add_css_class("vinput-hero-card")
        self.hero_card.set_valign(Gtk.Align.START)

        self.hero_emblem = Gtk.Label(label="--")
        self.hero_emblem.add_css_class("vinput-hero-emblem")
        self.hero_emblem.set_valign(Gtk.Align.CENTER)
        self.hero_card.append(self.hero_emblem)

        hero_text = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        hero_text.set_hexpand(True)
        hero_text.set_valign(Gtk.Align.CENTER)
        self.hero_title = Gtk.Label(label="Daemon Offline", xalign=0.0)
        self.hero_title.add_css_class("vinput-hero-title")
        self.hero_subtitle = Gtk.Label(
            label="Start wayland-vinput daemon for live mode switching",
            xalign=0.0,
        )
        self.hero_subtitle.add_css_class("vinput-hero-subtitle")
        self.hero_subtitle.set_ellipsize(Pango.EllipsizeMode.END)
        hero_text.append(self.hero_title)
        hero_text.append(self.hero_subtitle)
        self.hero_card.append(hero_text)

        hero_actions = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        hero_actions.set_valign(Gtk.Align.CENTER)

        segmented = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=2)
        segmented.add_css_class("vinput-segmented")
        self.seg_vi_btn = Gtk.Button(label="VI")
        self.seg_vi_btn.add_css_class("vinput-seg-btn")
        self.seg_vi_btn.connect("clicked", lambda _b: self._set_live_enabled(True))
        self.seg_en_btn = Gtk.Button(label="EN")
        self.seg_en_btn.add_css_class("vinput-seg-btn")
        self.seg_en_btn.connect("clicked", lambda _b: self._set_live_enabled(False))
        segmented.append(self.seg_vi_btn)
        segmented.append(self.seg_en_btn)
        hero_actions.append(segmented)

        reload_btn = Gtk.Button.new_from_icon_name("view-refresh-symbolic")
        reload_btn.add_css_class("flat")
        reload_btn.add_css_class("circular")
        reload_btn.set_tooltip_text("Reload configuration")
        reload_btn.connect("clicked", self._on_reload_clicked)
        hero_actions.append(reload_btn)

        self.hero_card.append(hero_actions)
        page.append(self.hero_card)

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
        self.default_profile_row.connect("notify::selected", self._on_default_profile_changed)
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

        hotkeys_group = Adw.PreferencesGroup(title="Hotkeys")

        toggle_row = Adw.ActionRow(use_markup=False)
        toggle_row.set_title("Toggle Vietnamese / English")
        toggle_row.set_subtitle("Switch active input mode for the focused window")
        toggle_row.add_suffix(build_keycap_box(("Ctrl", "Shift")))
        hotkeys_group.add(toggle_row)

        emergency_row = Adw.ActionRow(use_markup=False)
        emergency_row.set_title("Emergency Ungrab & Exit")
        emergency_row.set_subtitle("Immediately release grabbed keyboards and exit the daemon")
        emergency_row.add_suffix(build_keycap_box(("Ctrl", "Alt", "Shift", "Esc")))
        hotkeys_group.add(emergency_row)

        page.append(hotkeys_group)
        return page

    def _build_profiles_page(self) -> Gtk.Box:
        page = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=20)
        page.add_css_class("vinput-page-box")

        toolbar = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        self.profile_search = Gtk.SearchEntry()
        self.profile_search.set_placeholder_text("Filter app patterns...")
        self.profile_search.set_hexpand(True)
        self.profile_search.connect("search-changed", lambda _e: self._rebuild_profile_groups())
        toolbar.append(self.profile_search)

        self.window_picker_popover = Gtk.Popover()
        self.window_picker_popover.set_has_arrow(True)
        self.window_picker_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self.window_picker_box.set_margin_top(10)
        self.window_picker_box.set_margin_bottom(10)
        self.window_picker_box.set_margin_start(10)
        self.window_picker_box.set_margin_end(10)
        self.window_picker_box.set_size_request(360, -1)

        picker_scroller = Gtk.ScrolledWindow()
        picker_scroller.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        picker_scroller.set_propagate_natural_height(True)
        picker_scroller.set_max_content_height(320)
        picker_scroller.set_child(self.window_picker_box)
        self.window_picker_popover.set_child(picker_scroller)
        self.window_picker_popover.connect("show", self._refresh_window_picker)

        picker_btn = Gtk.MenuButton(label="Pick Open Window")
        picker_btn.add_css_class("vinput-primary-pill")
        picker_btn.set_popover(self.window_picker_popover)
        toolbar.append(picker_btn)

        page.append(toolbar)

        for profile_key, title, description in PROFILE_SECTIONS:
            group = Adw.PreferencesGroup(title=title, description=description)
            count_badge = Gtk.Label(label="0")
            count_badge.add_css_class("vinput-count-badge")
            count_badge.set_valign(Gtk.Align.CENTER)
            group.set_header_suffix(count_badge)
            self._profile_count_badges[profile_key] = count_badge

            add_row = Gtk.ListBoxRow(activatable=False, selectable=False)
            add_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
            add_box.add_css_class("vinput-inline-add-box")
            entry = Gtk.Entry()
            entry.set_placeholder_text("app_id or prefix*")
            entry.set_hexpand(True)
            entry.connect("activate", lambda _e, key=profile_key: self._on_add_profile_pattern(key))
            add_btn = Gtk.Button(label="Add")
            add_btn.add_css_class("vinput-tonal-pill")
            add_btn.connect("clicked", lambda _b, key=profile_key: self._on_add_profile_pattern(key))
            add_box.append(entry)
            add_box.append(add_btn)
            add_row.set_child(add_box)
            group.add(add_row)

            self._profile_groups[profile_key] = group
            self._profile_entries[profile_key] = entry
            page.append(group)

        return page

    def _build_macros_page(self) -> Gtk.Box:
        page = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=20)
        page.add_css_class("vinput-page-box")

        add_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        add_card.add_css_class("vinput-card")

        header_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        title_lbl = Gtk.Label(label="Add Macro", xalign=0.0)
        title_lbl.add_css_class("vinput-card-title")
        sub_lbl = Gtk.Label(
            label="Expand shorthand triggers on word boundary with automatic case matching",
            xalign=0.0,
        )
        sub_lbl.add_css_class("vinput-card-subtitle")
        header_box.append(title_lbl)
        header_box.append(sub_lbl)
        add_card.append(header_box)

        inputs_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        self.macro_trigger_entry = Gtk.Entry()
        self.macro_trigger_entry.set_placeholder_text("ko")
        self.macro_trigger_entry.set_width_chars(12)
        self.macro_trigger_entry.connect("changed", self._update_macro_preview)
        self.macro_trigger_entry.connect("activate", self._on_add_macro_clicked)

        arrow_lbl = Gtk.Label(label="→")
        arrow_lbl.add_css_class("dim-label")

        self.macro_replacement_entry = Gtk.Entry()
        self.macro_replacement_entry.set_placeholder_text("không")
        self.macro_replacement_entry.set_hexpand(True)
        self.macro_replacement_entry.connect("changed", self._update_macro_preview)
        self.macro_replacement_entry.connect("activate", self._on_add_macro_clicked)

        add_macro_btn = Gtk.Button(label="Add")
        add_macro_btn.add_css_class("vinput-primary-pill")
        add_macro_btn.connect("clicked", self._on_add_macro_clicked)

        inputs_row.append(self.macro_trigger_entry)
        inputs_row.append(arrow_lbl)
        inputs_row.append(self.macro_replacement_entry)
        inputs_row.append(add_macro_btn)
        add_card.append(inputs_row)

        self.macro_preview_label = Gtk.Label(
            label=format_macro_preview("", ""),
            xalign=0.0,
        )
        self.macro_preview_label.add_css_class("vinput-macro-preview")
        self.macro_preview_label.set_wrap(True)
        add_card.append(self.macro_preview_label)

        page.append(add_card)

        self.macro_search = Gtk.SearchEntry()
        self.macro_search.set_placeholder_text("Filter macros...")
        self.macro_search.connect("search-changed", lambda _e: self._rebuild_macro_rows())
        page.append(self.macro_search)

        self.macros_group = Adw.PreferencesGroup(title="Active Macros")
        page.append(self.macros_group)
        return page

    def _build_sandbox_page(self) -> Gtk.Box:
        page = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=20)
        page.add_css_class("vinput-page-box")

        sandbox_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        sandbox_card.add_css_class("vinput-card")

        sandbox_header = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        sandbox_titles = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        sandbox_titles.set_hexpand(True)
        sandbox_title = Gtk.Label(label="Live Typing Sandbox", xalign=0.0)
        sandbox_title.add_css_class("vinput-card-title")
        sandbox_sub = Gtk.Label(
            label="Test Vietnamese Telex input, double-key undo, and Shift+Enter directly",
            xalign=0.0,
        )
        sandbox_sub.add_css_class("vinput-card-subtitle")
        sandbox_titles.append(sandbox_title)
        sandbox_titles.append(sandbox_sub)

        clear_btn = Gtk.Button(label="Clear")
        clear_btn.add_css_class("vinput-tonal-pill")
        clear_btn.set_valign(Gtk.Align.CENTER)
        clear_btn.connect("clicked", self._on_clear_sandbox_clicked)
        sandbox_header.append(sandbox_titles)
        sandbox_header.append(clear_btn)
        sandbox_card.append(sandbox_header)

        self.sandbox_view = Gtk.TextView()
        self.sandbox_view.add_css_class("vinput-sandbox-view")
        self.sandbox_view.set_wrap_mode(Gtk.WrapMode.WORD_CHAR)
        self.sandbox_view.set_top_margin(8)
        self.sandbox_view.set_bottom_margin(8)
        self.sandbox_view.set_left_margin(10)
        self.sandbox_view.set_right_margin(10)

        self.sandbox_placeholder = Gtk.Label(
            label="Type Vietnamese here to test (nhungw, loook, turrn, Shift+Enter)...",
            xalign=0.0,
            yalign=0.0,
        )
        self.sandbox_placeholder.add_css_class("vinput-sandbox-placeholder")
        self.sandbox_placeholder.set_can_target(False)
        self.sandbox_placeholder.set_wrap(True)
        self.sandbox_view.get_buffer().connect("changed", self._on_sandbox_buffer_changed)

        sandbox_scroller = Gtk.ScrolledWindow()
        sandbox_scroller.add_css_class("vinput-sandbox-frame")
        sandbox_scroller.set_min_content_height(120)
        sandbox_scroller.set_max_content_height(200)
        sandbox_scroller.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        sandbox_scroller.set_child(self.sandbox_view)

        sandbox_overlay = Gtk.Overlay()
        sandbox_overlay.set_child(sandbox_scroller)
        sandbox_overlay.add_overlay(self.sandbox_placeholder)
        sandbox_card.append(sandbox_overlay)
        page.append(sandbox_card)

        sim_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        sim_card.add_css_class("vinput-card")

        sim_titles = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        sim_title = Gtk.Label(label="Telex Simulator", xalign=0.0)
        sim_title.add_css_class("vinput-card-title")
        sim_sub = Gtk.Label(
            label="Inspect step-by-step Telex diff traces using wayland-vinput --simulate",
            xalign=0.0,
        )
        sim_sub.add_css_class("vinput-card-subtitle")
        sim_titles.append(sim_title)
        sim_titles.append(sim_sub)
        sim_card.append(sim_titles)

        sim_controls = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        self.sim_entry = Gtk.Entry()
        self.sim_entry.set_text(DEFAULT_SIMULATE_INPUT)
        self.sim_entry.set_hexpand(True)
        self.sim_entry.connect("activate", self._on_simulate_clicked)
        sim_btn = Gtk.Button(label="Simulate")
        sim_btn.add_css_class("vinput-primary-pill")
        sim_btn.connect("clicked", self._on_simulate_clicked)
        sim_controls.append(self.sim_entry)
        sim_controls.append(sim_btn)
        sim_card.append(sim_controls)

        self.sim_output_view = Gtk.TextView()
        self.sim_output_view.add_css_class("vinput-trace-view")
        self.sim_output_view.set_editable(False)
        self.sim_output_view.set_cursor_visible(False)
        self.sim_output_view.set_monospace(True)
        self.sim_output_view.set_wrap_mode(Gtk.WrapMode.WORD_CHAR)
        self.sim_output_view.set_top_margin(10)
        self.sim_output_view.set_bottom_margin(10)
        self.sim_output_view.set_left_margin(12)
        self.sim_output_view.set_right_margin(12)
        self.sim_output_view.get_buffer().set_text(
            "Click Simulate to inspect the Telex engine diff trace."
        )

        sim_scroller = Gtk.ScrolledWindow()
        sim_scroller.add_css_class("vinput-trace-frame")
        sim_scroller.set_min_content_height(120)
        sim_scroller.set_max_content_height(220)
        sim_scroller.set_policy(Gtk.PolicyType.AUTOMATIC, Gtk.PolicyType.AUTOMATIC)
        sim_scroller.set_child(self.sim_output_view)
        sim_card.append(sim_scroller)
        page.append(sim_card)

        health_group = Adw.PreferencesGroup(title="System &amp; Daemon Health")
        refresh_diag_btn = Gtk.Button.new_from_icon_name("view-refresh-symbolic")
        refresh_diag_btn.add_css_class("flat")
        refresh_diag_btn.set_tooltip_text("Refresh diagnostics")
        refresh_diag_btn.connect("clicked", lambda _b: self._refresh_diagnostics(show_toast=True))
        health_group.set_header_suffix(refresh_diag_btn)

        self.diag_daemon_row = Adw.ActionRow(use_markup=False)
        self.diag_daemon_row.set_title("Daemon Service")
        self.diag_daemon_badge = Gtk.Label(label="unknown")
        self.diag_daemon_badge.add_css_class("vinput-status-badge")
        self.diag_daemon_badge.set_valign(Gtk.Align.CENTER)
        self.diag_daemon_row.add_suffix(self.diag_daemon_badge)
        health_group.add(self.diag_daemon_row)

        self.diag_tray_row = Adw.ActionRow(use_markup=False)
        self.diag_tray_row.set_title("Tray Service")
        self.diag_tray_badge = Gtk.Label(label="unknown")
        self.diag_tray_badge.add_css_class("vinput-status-badge")
        self.diag_tray_badge.set_valign(Gtk.Align.CENTER)
        self.diag_tray_row.add_suffix(self.diag_tray_badge)
        health_group.add(self.diag_tray_row)

        self.diag_socket_row = Adw.ActionRow(use_markup=False)
        self.diag_socket_row.set_title("IPC Socket")
        self.diag_socket_badge = Gtk.Label(label="Missing")
        self.diag_socket_badge.add_css_class("vinput-status-badge")
        self.diag_socket_badge.set_valign(Gtk.Align.CENTER)
        self.diag_socket_row.add_suffix(self.diag_socket_badge)
        health_group.add(self.diag_socket_row)

        self.diag_config_row = Adw.ActionRow(use_markup=False)
        self.diag_config_row.set_title("Config File")
        self.diag_config_badge = Gtk.Label(label="Defaults")
        self.diag_config_badge.add_css_class("vinput-status-badge")
        self.diag_config_badge.set_valign(Gtk.Align.CENTER)
        self.diag_config_row.add_suffix(self.diag_config_badge)
        health_group.add(self.diag_config_row)

        page.append(health_group)

        footer_actions = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        open_cfg_btn = Gtk.Button(label="Open Config")
        open_cfg_btn.add_css_class("vinput-tonal-pill")
        open_cfg_btn.connect("clicked", self._on_open_config_clicked)

        copy_diag_btn = Gtk.Button(label="Copy Diagnostics")
        copy_diag_btn.add_css_class("vinput-tonal-pill")
        copy_diag_btn.connect("clicked", self._on_copy_diagnostics_clicked)

        restart_btn = Gtk.Button(label="Restart Daemon")
        restart_btn.add_css_class("vinput-tonal-pill")
        restart_btn.connect("clicked", self._on_restart_daemon_clicked)

        footer_actions.append(open_cfg_btn)
        footer_actions.append(copy_diag_btn)
        footer_actions.append(restart_btn)
        page.append(footer_actions)

        return page

    def select_page(self, page_id: str) -> bool:
        row = self._nav_rows.get(page_id)
        if row is None:
            return False
        self.nav_list.select_row(row)
        self.stack.set_visible_child_name(page_id)
        self.content_page.set_title(row.page_title)
        if page_id == "sandbox":
            self._refresh_diagnostics()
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

    def _sync_config_controls(self) -> None:
        self._syncing_controls = True
        try:
            self.strict_undo_row.set_active(not self.config.restore_double_tone_undo)
            profile_idx = next(
                (i for i, (key, _) in enumerate(PROFILE_OPTIONS) if key == self.config.default_profile),
                0,
            )
            self.default_profile_row.set_selected(profile_idx)
            strategy_idx = next(
                (
                    i
                    for i, (key, _) in enumerate(STRATEGY_OPTIONS)
                    if key == self.config.browser_safe_strategy
                ),
                0,
            )
            self.strategy_row.set_selected(strategy_idx)
        finally:
            self._syncing_controls = False

    def _update_live_mode_ui(self) -> None:
        state = self._live_state

        for cls in ("mode-vi", "mode-en", "mode-off"):
            self.sidebar_mode_btn.remove_css_class(cls)
            self.hero_emblem.remove_css_class(cls)
        for cls in ("state-vi", "state-en"):
            self.hero_card.remove_css_class(cls)
        for cls in ("active-vi", "active-en"):
            self.seg_vi_btn.remove_css_class(cls)
            self.seg_en_btn.remove_css_class(cls)
        for cls in ("online", "offline"):
            self.conn_dot.remove_css_class(cls)

        if state is None:
            self.sidebar_mode_btn.set_label("OFF")
            self.sidebar_mode_btn.add_css_class("mode-off")
            self.hero_emblem.set_label("--")
            self.hero_emblem.add_css_class("mode-off")
            self.hero_title.set_label("Daemon Offline")
            self.hero_subtitle.set_label("Changes save directly to config.toml")
            self.conn_dot.add_css_class("offline")
            self.conn_label.set_label("Daemon offline")
            self.seg_vi_btn.set_sensitive(False)
            self.seg_en_btn.set_sensitive(False)
            return

        enabled = bool(state.get("enabled", False))
        app_id = str(state.get("app_id", "") or "")
        profile = str(state.get("profile", self.config.default_profile))
        profile_label = profile_display_name(profile)

        self.seg_vi_btn.set_sensitive(True)
        self.seg_en_btn.set_sensitive(True)
        self.conn_dot.add_css_class("online")
        self.conn_label.set_label("Daemon connected")

        if enabled:
            self.sidebar_mode_btn.set_label("VI")
            self.sidebar_mode_btn.add_css_class("mode-vi")
            self.hero_emblem.set_label("VI")
            self.hero_emblem.add_css_class("mode-vi")
            self.hero_card.add_css_class("state-vi")
            self.hero_title.set_label("Vietnamese · Telex")
            self.seg_vi_btn.add_css_class("active-vi")
        else:
            self.sidebar_mode_btn.set_label("EN")
            self.sidebar_mode_btn.add_css_class("mode-en")
            self.hero_emblem.set_label("EN")
            self.hero_emblem.add_css_class("mode-en")
            self.hero_card.add_css_class("state-en")
            self.hero_title.set_label("English · Passthrough")
            self.seg_en_btn.add_css_class("active-en")

        if app_id:
            self.hero_subtitle.set_label(f"Active: {app_id} · {profile_label}")
        else:
            self.hero_subtitle.set_label(f"Profile: {profile_label}")

        if "restore_double_tone_undo" in state:
            restore_val = bool(state["restore_double_tone_undo"])
            self.config.restore_double_tone_undo = restore_val
            self._syncing_controls = True
            try:
                self.strict_undo_row.set_active(not restore_val)
            finally:
                self._syncing_controls = False

        if "browser_safe_strategy" in state:
            strategy = str(state["browser_safe_strategy"])
            strategy_idx = next(
                (i for i, (key, _) in enumerate(STRATEGY_OPTIONS) if key == strategy),
                None,
            )
            if strategy_idx is not None:
                self.config.browser_safe_strategy = strategy
                self._syncing_controls = True
                try:
                    self.strategy_row.set_selected(strategy_idx)
                finally:
                    self._syncing_controls = False

    def _apply_ipc_event(self, event: dict) -> None:
        if "enabled" not in event:
            return
        self._live_state = event
        self._update_live_mode_ui()

    def _connect_ipc(self) -> None:
        self._cancel_reconnect()
        self._remove_watch()
        if not self._watcher.connect():
            self._live_state = None
            self._update_live_mode_ui()
            self._schedule_reconnect()
            return

        events, alive = self._watcher.drain_events()
        for event in events:
            self._apply_ipc_event(event)

        fd = self._watcher.fileno()
        if not alive or fd is None:
            self._live_state = None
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
        events, alive = self._watcher.drain_events()
        for event in events:
            self._apply_ipc_event(event)

        dead_flags = GLib.IOCondition.HUP | GLib.IOCondition.ERR
        if not alive or bool(condition & dead_flags):
            self._watch_source_id = None
            self._watcher.close()
            self._live_state = None
            self._update_live_mode_ui()
            self._schedule_reconnect()
            return False
        return True

    def _schedule_reconnect(self) -> None:
        if self._reconnect_source_id is not None:
            return
        self._reconnect_source_id = GLib.timeout_add(
            RECONNECT_INTERVAL_MS,
            self._on_reconnect_timer,
        )

    def _on_reconnect_timer(self) -> bool:
        self._reconnect_source_id = None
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

    def _cleanup_ipc(self) -> None:
        self._remove_watch()
        self._cancel_reconnect()
        self._watcher.close()

    def _on_close_request(self, _window: Gtk.Window) -> bool:
        self._cleanup_ipc()
        return False

    def _on_destroy(self, _window: Gtk.Window) -> None:
        self._cleanup_ipc()

    def _persist_and_reload(self, toast_message: str) -> None:
        try:
            config_store.save_config_atomic(self.config, self.config_path)
        except (OSError, ValueError) as err:
            self._show_toast(f"Failed to save config: {err}")
            return

        try:
            reply = ipc_client.send_command({"cmd": "reload_config"}, self.socket_path)
        except OSError:
            self._show_toast(f"{toast_message} (saved; daemon offline)")
            return

        if reply.get("ok") is False:
            self._show_toast(f"Saved, but daemon reload failed: {reply.get('error', 'unknown')}")
            return

        self._apply_ipc_event(reply)
        self._show_toast(toast_message)

    def _on_nav_row_selected(
        self,
        _listbox: Gtk.ListBox,
        row: Gtk.ListBoxRow | None,
    ) -> None:
        if row is None:
            return
        page_id = getattr(row, "page_id", None)
        page_title = getattr(row, "page_title", None)
        if page_id:
            self.stack.set_visible_child_name(page_id)
        if page_title:
            self.content_page.set_title(page_title)
        if page_id == "sandbox":
            self._refresh_diagnostics()

    def _on_toggle_mode_clicked(self, _btn: Gtk.Button) -> None:
        try:
            reply = ipc_client.send_command({"cmd": "toggle"}, self.socket_path)
        except OSError:
            self._show_toast("Daemon is offline")
            return
        if reply.get("ok") is False:
            self._show_toast(f"Toggle failed: {reply.get('error', 'unknown')}")
            return
        self._apply_ipc_event(reply)

    def _set_live_enabled(self, enabled: bool) -> None:
        try:
            reply = ipc_client.send_command(
                {"cmd": "set_enabled", "enabled": enabled},
                self.socket_path,
            )
        except OSError:
            self._show_toast("Daemon is offline")
            return
        if reply.get("ok") is False:
            self._show_toast(f"Mode change failed: {reply.get('error', 'unknown')}")
            return
        self._apply_ipc_event(reply)

    def _on_reload_clicked(self, _btn: Gtk.Button) -> None:
        try:
            self.config = config_store.load_config(self.config_path)
        except (OSError, ValueError) as err:
            self._show_toast(f"Config error: {err}")
            return
        self._sync_config_controls()
        self._rebuild_profile_groups()
        self._rebuild_macro_rows()

        try:
            reply = ipc_client.send_command({"cmd": "reload_config"}, self.socket_path)
        except OSError:
            self._show_toast("Reloaded config from disk (daemon offline)")
            return
        if reply.get("ok") is False:
            self._show_toast(f"Daemon reload failed: {reply.get('error', 'unknown')}")
            return
        self._apply_ipc_event(reply)
        self._show_toast("Configuration reloaded")

    def _on_strict_undo_toggled(self, row: Adw.SwitchRow, _pspec: object) -> None:
        if self._syncing_controls:
            return
        strict_enabled = row.get_active()
        restore_val = not strict_enabled
        self.config.restore_double_tone_undo = restore_val
        state_label = "enabled" if strict_enabled else "disabled"

        try:
            reply = ipc_client.send_command(
                {
                    "cmd": "set_restore_double_tone_undo",
                    "enabled": restore_val,
                    "persist": True,
                },
                self.socket_path,
            )
        except OSError:
            try:
                config_store.save_config_atomic(self.config, self.config_path)
            except (OSError, ValueError) as err:
                self._show_toast(f"Failed to save config: {err}")
                return
            self._show_toast(f"Strict Telex Undo {state_label} (saved; daemon offline)")
            return

        if reply.get("ok") is False:
            self.config.restore_double_tone_undo = not restore_val
            self._syncing_controls = True
            try:
                self.strict_undo_row.set_active(not self.config.restore_double_tone_undo)
            finally:
                self._syncing_controls = False
            self._show_toast(f"Daemon rejected update: {reply.get('error', 'unknown')}")
            return

        self._apply_ipc_event(reply)
        self._show_toast(f"Strict Telex Undo {state_label}")

    def _on_default_profile_changed(self, row: Adw.ComboRow, _pspec: object) -> None:
        if self._syncing_controls:
            return
        idx = row.get_selected()
        if idx < 0 or idx >= len(PROFILE_OPTIONS):
            return
        key, label = PROFILE_OPTIONS[idx]
        if self.config.default_profile == key:
            return
        self.config.default_profile = key
        self._persist_and_reload(f"Default profile set to {label}")

    def _on_strategy_changed(self, row: Adw.ComboRow, _pspec: object) -> None:
        if self._syncing_controls:
            return
        idx = row.get_selected()
        if idx < 0 or idx >= len(STRATEGY_OPTIONS):
            return
        key, label = STRATEGY_OPTIONS[idx]
        if self.config.browser_safe_strategy == key:
            return
        self.config.browser_safe_strategy = key
        self._persist_and_reload(f"Browser-safe strategy set to {label}")

    def _patterns_for_profile(self, profile: str) -> list[str]:
        if profile == "auto-en":
            return self.config.auto_en_apps
        if profile == "browser-safe":
            return self.config.browser_safe_apps
        return self.config.standard_vi_apps

    def _rebuild_profile_groups(self) -> None:
        query = self.profile_search.get_text().strip().casefold()
        for profile_key, _, _ in PROFILE_SECTIONS:
            group = self._profile_groups[profile_key]
            for old_row in self._profile_dynamic_rows[profile_key]:
                group.remove(old_row)
            self._profile_dynamic_rows[profile_key].clear()

            patterns = self._patterns_for_profile(profile_key)
            matching = [p for p in patterns if not query or query in p.casefold()]
            count_badge = self._profile_count_badges.get(profile_key)
            if count_badge is not None:
                count_text = (
                    f"{len(matching)}/{len(patterns)}" if query else str(len(patterns))
                )
                count_badge.set_label(count_text)

            if not matching:
                placeholder = Adw.ActionRow(
                    title="No matching patterns" if query else "No patterns configured",
                )
                placeholder.set_sensitive(False)
                group.add(placeholder)
                self._profile_dynamic_rows[profile_key].append(placeholder)
                continue

            for pattern in matching:
                row = Adw.ActionRow(use_markup=False)
                row.set_title(pattern)
                delete_btn = Gtk.Button.new_from_icon_name("user-trash-symbolic")
                delete_btn.add_css_class("flat")
                delete_btn.set_valign(Gtk.Align.CENTER)
                delete_btn.set_tooltip_text(f"Remove {pattern}")
                delete_btn.connect(
                    "clicked",
                    lambda _b, pat=pattern, prof=profile_key: self._on_remove_profile_pattern(
                        pat, prof
                    ),
                )
                row.add_suffix(delete_btn)
                group.add(row)
                self._profile_dynamic_rows[profile_key].append(row)

    def _on_add_profile_pattern(self, profile_key: str) -> None:
        entry = self._profile_entries[profile_key]
        pattern = entry.get_text().strip()
        if not pattern:
            self._show_toast("Enter an app_id or prefix* pattern")
            return
        config_store.set_app_profile(self.config, pattern, profile_key)
        entry.set_text("")
        self._rebuild_profile_groups()
        self._persist_and_reload(f"Added {pattern} to {profile_display_name(profile_key)}")

    def _on_remove_profile_pattern(self, pattern: str, profile_key: str) -> None:
        if not config_store.remove_app_pattern(self.config, pattern, profile_key):
            return
        self._rebuild_profile_groups()
        self._persist_and_reload(
            f"Removed {pattern} from {profile_display_name(profile_key)}"
        )

    def _refresh_window_picker(self, _popover: Gtk.Popover) -> None:
        child = self.window_picker_box.get_first_child()
        while child is not None:
            next_child = child.get_next_sibling()
            self.window_picker_box.remove(child)
            child = next_child

        heading = Gtk.Label(label="Open Niri Windows", xalign=0.0)
        heading.add_css_class("vinput-card-title")
        self.window_picker_box.append(heading)

        windows = config_store.list_niri_windows()
        if not windows:
            empty = Gtk.Label(label="No open Niri windows detected", xalign=0.0)
            empty.add_css_class("vinput-card-subtitle")
            self.window_picker_box.append(empty)
            return

        for win in windows:
            app_id = str(win.get("app_id", ""))
            title = str(win.get("title", ""))
            is_focused = bool(win.get("is_focused", False))

            card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
            card.add_css_class("vinput-picker-row")

            top_line = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
            app_lbl = Gtk.Label(label=app_id, xalign=0.0)
            app_lbl.add_css_class("heading")
            app_lbl.set_hexpand(True)
            app_lbl.set_ellipsize(Pango.EllipsizeMode.END)
            top_line.append(app_lbl)
            if is_focused:
                focused_lbl = Gtk.Label(label="Focused")
                focused_lbl.add_css_class("vinput-status-badge")
                focused_lbl.add_css_class("ok")
                top_line.append(focused_lbl)
            card.append(top_line)

            if title:
                title_lbl = Gtk.Label(label=title, xalign=0.0)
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
                btn.add_css_class("vinput-compact-pill")
                btn.connect(
                    "clicked",
                    lambda _b, aid=app_id, pkey=prof_key: self._on_assign_window_profile(
                        aid, pkey
                    ),
                )
                actions.append(btn)
            card.append(actions)
            self.window_picker_box.append(card)

    def _on_assign_window_profile(self, app_id: str, profile_key: str) -> None:
        config_store.set_app_profile(self.config, app_id, profile_key)
        self.window_picker_popover.popdown()
        self._rebuild_profile_groups()
        self._persist_and_reload(f"Assigned {app_id} to {profile_display_name(profile_key)}")

    def _update_macro_preview(self, _entry: Gtk.Editable) -> None:
        self.macro_preview_label.set_label(
            format_macro_preview(
                self.macro_trigger_entry.get_text(),
                self.macro_replacement_entry.get_text(),
            )
        )

    def _rebuild_macro_rows(self) -> None:
        for old_row in self._macro_dynamic_rows:
            self.macros_group.remove(old_row)
        self._macro_dynamic_rows.clear()

        query = self.macro_search.get_text().strip().casefold()
        items = [
            (trigger, replacement)
            for trigger, replacement in sorted(self.config.macros.items())
            if not query
            or query in trigger.casefold()
            or query in replacement.casefold()
        ]

        if not items:
            placeholder = Adw.ActionRow(
                title="No matching macros" if query else "No macros configured yet",
            )
            placeholder.set_sensitive(False)
            self.macros_group.add(placeholder)
            self._macro_dynamic_rows.append(placeholder)
            return

        for trigger, replacement in items:
            row = Adw.ActionRow(use_markup=False)
            row.set_title(replacement)
            badge = Gtk.Label(label=trigger)
            badge.add_css_class("vinput-macro-trigger")
            badge.set_valign(Gtk.Align.CENTER)
            row.add_prefix(badge)

            delete_btn = Gtk.Button.new_from_icon_name("user-trash-symbolic")
            delete_btn.add_css_class("flat")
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
        trigger = self.macro_trigger_entry.get_text().strip()
        replacement = self.macro_replacement_entry.get_text().strip()
        if not trigger or not replacement:
            self._show_toast("Enter both a trigger and replacement")
            return
        self.config.macros[trigger] = replacement
        self.macro_trigger_entry.set_text("")
        self.macro_replacement_entry.set_text("")
        self._update_macro_preview(self.macro_trigger_entry)
        self._rebuild_macro_rows()
        self._persist_and_reload(f"Saved macro {trigger} → {replacement}")

    def _on_delete_macro_clicked(self, trigger: str) -> None:
        if trigger not in self.config.macros:
            return
        del self.config.macros[trigger]
        self._rebuild_macro_rows()
        self._persist_and_reload(f"Deleted macro {trigger}")

    def _on_sandbox_buffer_changed(self, buf: Gtk.TextBuffer) -> None:
        self.sandbox_placeholder.set_visible(buf.get_char_count() == 0)

    def _on_clear_sandbox_clicked(self, _btn: Gtk.Button) -> None:
        self.sandbox_view.get_buffer().set_text("")
        self.sandbox_view.grab_focus()

    def _on_simulate_clicked(self, _widget: object) -> None:
        keystrokes = self.sim_entry.get_text()
        try:
            output = config_store.run_simulate(keystrokes)
        except (OSError, RuntimeError) as err:
            self.sim_output_view.get_buffer().set_text(f"Error: {err}")
            self._show_toast("Simulation failed")
            return
        self.sim_output_view.get_buffer().set_text(output.rstrip("\n"))

    def _refresh_diagnostics(self, show_toast: bool = False) -> None:
        diag = config_store.collect_diagnostics(self.socket_path, self.config_path)
        self._last_diagnostics = diag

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

        if show_toast:
            self._show_toast("Diagnostics refreshed")

    def _on_open_config_clicked(self, _btn: Gtk.Button) -> None:
        if not self.config_path.exists():
            try:
                config_store.save_config_atomic(self.config, self.config_path)
            except (OSError, ValueError) as err:
                self._show_toast(f"Failed to create config file: {err}")
                return
            self._refresh_diagnostics()
        try:
            Gio.AppInfo.launch_default_for_uri(self.config_path.as_uri(), None)
        except GLib.Error as err:
            self._show_toast(f"Could not open config: {err.message}")

    def _on_copy_diagnostics_clicked(self, _btn: Gtk.Button) -> None:
        self._refresh_diagnostics()
        summary = format_diagnostics_text(self._last_diagnostics, self._live_state)
        display = Gdk.Display.get_default()
        if display is None:
            self._show_toast("Clipboard unavailable")
            return
        display.get_clipboard().set(summary)
        self._show_toast("Diagnostics copied to clipboard")

    def _on_restart_daemon_clicked(self, _btn: Gtk.Button) -> None:
        try:
            proc = Gio.Subprocess.new(
                ["systemctl", "--user", "restart", "wayland-vinput.service"],
                Gio.SubprocessFlags.NONE,
            )
        except GLib.Error as err:
            self._show_toast(f"Failed to restart daemon: {err.message}")
            return
        self._show_toast("Restarting wayland-vinput daemon...")
        proc.wait_async(None, self._on_restart_daemon_finished)

    def _on_restart_daemon_finished(
        self,
        proc: Gio.Subprocess,
        result: Gio.AsyncResult,
    ) -> None:
        try:
            proc.wait_finish(result)
        except GLib.Error as err:
            self._show_toast(f"Daemon restart failed: {err.message}")
            return
        if not proc.get_successful():
            self._show_toast("systemctl reported an error restarting daemon")
        GLib.timeout_add(400, self._on_post_restart_refresh)

    def _on_post_restart_refresh(self) -> bool:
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
        load_app_css()

    def do_activate(self) -> None:
        if self.window is None:
            self.window = VinputWindow(application=self)
        self.window.present()

    def do_command_line(self, command_line: Gio.ApplicationCommandLine) -> int:
        options = command_line.get_options_dict().end().unpack()
        self.activate()
        page = options.get("page")
        if isinstance(page, str) and page in VALID_PAGE_IDS and self.window is not None:
            self.window.select_page(page)
        return 0


def main(argv: list[str] | None = None) -> int:
    app = VinputApplication()
    return app.run(argv if argv is not None else sys.argv)


if __name__ == "__main__":
    raise SystemExit(main())
