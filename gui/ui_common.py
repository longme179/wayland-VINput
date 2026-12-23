from __future__ import annotations

from pathlib import Path

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gdk, Gtk

GUI_DIR = Path(__file__).resolve().parent

THEME_SCHEMES: dict[str, Adw.ColorScheme] = {
    "system": Adw.ColorScheme.DEFAULT,
    "light": Adw.ColorScheme.FORCE_LIGHT,
    "dark": Adw.ColorScheme.FORCE_DARK,
}

LIGHT_PALETTE_CSS = """
@define-color vinput_canvas #f5f5f7;
@define-color vinput_sidebar #ededf0;
@define-color vinput_card #ffffff;
@define-color vinput_elevated #ffffff;
@define-color vinput_seg_active #ffffff;
@define-color vinput_hover #f0f0f3;
@define-color vinput_hover_strong #e8e8ed;
@define-color vinput_subtle rgba(0, 0, 0, 0.05);
@define-color vinput_hairline rgba(0, 0, 0, 0.08);
@define-color vinput_control_border rgba(0, 0, 0, 0.12);
@define-color vinput_frame_border rgba(0, 0, 0, 0.10);
@define-color vinput_ink #1d1d1f;
@define-color vinput_ink_secondary #6e6e73;
@define-color vinput_placeholder rgba(29, 29, 31, 0.42);
@define-color vinput_accent #0071e3;
@define-color vinput_accent_hover #0077ed;
@define-color vinput_accent_text #0066cc;
@define-color vinput_accent_solid #0071e3;
@define-color vinput_accent_solid_hover #0077ed;
@define-color vinput_accent_tint rgba(0, 113, 227, 0.12);
@define-color vinput_record_bg rgba(0, 113, 227, 0.10);
@define-color vinput_record_border rgba(0, 113, 227, 0.35);
@define-color vinput_keycap_bg rgba(0, 0, 0, 0.05);
@define-color vinput_keycap_border rgba(0, 0, 0, 0.10);
@define-color vinput_switch_bg rgba(0, 0, 0, 0.14);
@define-color vinput_online #248a3d;
@define-color vinput_online_bg rgba(36, 138, 61, 0.12);
@define-color vinput_online_border rgba(36, 138, 61, 0.22);
@define-color vinput_advisory #b25000;
@define-color vinput_frame_bg #f5f5f7;
@define-color vinput_trace_bg rgba(0, 0, 0, 0.05);
@define-color vinput_inset_track rgba(0, 0, 0, 0.05);
@define-color vinput_picker_bg #f5f5f7;
@define-color vinput_picker_btn_bg #ffffff;
@define-color vinput_popover_bg #ffffff;
@define-color vinput_popover_border rgba(0, 0, 0, 0.10);
@define-color vinput_cand_badge_ink #0066cc;
@define-color vinput_zh_solid #c9342b;
@define-color vinput_zh_solid_hover #dc3e35;
@define-color vinput_zh_text #b52a22;
@define-color vinput_zh_badge_ink #b52a22;
@define-color vinput_zh_tint rgba(201, 52, 43, 0.12);
@define-color vinput_zh_border rgba(201, 52, 43, 0.24);
"""

DARK_PALETTE_CSS = """
@define-color vinput_canvas #1c1c1e;
@define-color vinput_sidebar #222224;
@define-color vinput_card #272729;
@define-color vinput_elevated #2c2c2e;
@define-color vinput_seg_active #3a3a3c;
@define-color vinput_hover #323236;
@define-color vinput_hover_strong #48484a;
@define-color vinput_subtle rgba(255, 255, 255, 0.06);
@define-color vinput_hairline rgba(255, 255, 255, 0.09);
@define-color vinput_control_border rgba(255, 255, 255, 0.12);
@define-color vinput_frame_border rgba(255, 255, 255, 0.11);
@define-color vinput_ink #f5f5f7;
@define-color vinput_ink_secondary #98989d;
@define-color vinput_placeholder rgba(245, 245, 247, 0.38);
@define-color vinput_accent #2997ff;
@define-color vinput_accent_hover #40a3ff;
@define-color vinput_accent_text #2997ff;
@define-color vinput_accent_solid #0071e3;
@define-color vinput_accent_solid_hover #0077ed;
@define-color vinput_accent_tint rgba(41, 151, 255, 0.16);
@define-color vinput_record_bg rgba(41, 151, 255, 0.14);
@define-color vinput_record_border rgba(41, 151, 255, 0.40);
@define-color vinput_keycap_bg #2c2c2e;
@define-color vinput_keycap_border rgba(255, 255, 255, 0.12);
@define-color vinput_switch_bg rgba(255, 255, 255, 0.18);
@define-color vinput_online #30d158;
@define-color vinput_online_bg rgba(48, 209, 88, 0.14);
@define-color vinput_online_border rgba(48, 209, 88, 0.25);
@define-color vinput_advisory #ffd60a;
@define-color vinput_frame_bg #1c1c1e;
@define-color vinput_trace_bg #1c1c1e;
@define-color vinput_inset_track #1c1c1e;
@define-color vinput_picker_bg #2c2c2e;
@define-color vinput_picker_btn_bg #3a3a3c;
@define-color vinput_popover_bg #2c2c2e;
@define-color vinput_popover_border rgba(255, 255, 255, 0.12);
@define-color vinput_cand_badge_ink #40a3ff;
@define-color vinput_zh_solid #c9342b;
@define-color vinput_zh_solid_hover #dc3e35;
@define-color vinput_zh_text #ff6961;
@define-color vinput_zh_badge_ink #ff7d75;
@define-color vinput_zh_tint rgba(255, 105, 97, 0.14);
@define-color vinput_zh_border rgba(255, 105, 97, 0.28);
"""

_PALETTE_PROVIDERS: dict[int, Gtk.CssProvider] = {}


def init_adwaita_cleanly() -> None:
    if not Adw.is_initialized():
        Gtk.init()
        settings = Gtk.Settings.get_default()
        if settings is not None:
            settings.set_property("gtk-application-prefer-dark-theme", False)
    Adw.init()


def apply_theme_palette(
    is_dark: bool,
    display: Gdk.Display | None = None,
) -> Gtk.CssProvider | None:
    target_display = display if display is not None else Gdk.Display.get_default()
    if target_display is None:
        return None
    key = id(target_display)
    provider = _PALETTE_PROVIDERS.get(key)
    if provider is None:
        provider = Gtk.CssProvider()
        Gtk.StyleContext.add_provider_for_display(
            target_display,
            provider,
            Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        )
        _PALETTE_PROVIDERS[key] = provider
    css = DARK_PALETTE_CSS if is_dark else LIGHT_PALETTE_CSS
    if hasattr(provider, "load_from_string"):
        provider.load_from_string(css)
    else:
        provider.load_from_data(css.encode("utf-8"))
    return provider


def load_vinput_css(
    display: Gdk.Display | None = None,
    css_dir: Path | None = None,
) -> Gtk.CssProvider:
    provider = Gtk.CssProvider()
    css_path = (css_dir if css_dir is not None else GUI_DIR) / "style.css"
    if css_path.is_file():
        provider.load_from_path(str(css_path))
    target_display = display if display is not None else Gdk.Display.get_default()
    if target_display is not None:
        Gtk.StyleContext.add_provider_for_display(
            target_display,
            provider,
            Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION,
        )
        apply_theme_palette(Adw.StyleManager.get_default().get_dark(), target_display)
    return provider


def sync_theme_class(
    widget: Gtk.Widget,
    style_manager: Adw.StyleManager,
    is_dark: bool | None = None,
) -> None:
    dark = style_manager.get_dark() if is_dark is None else bool(is_dark)
    if dark:
        widget.remove_css_class("vinput-light")
        widget.add_css_class("vinput-dark")
    else:
        widget.remove_css_class("vinput-dark")
        widget.add_css_class("vinput-light")
    apply_theme_palette(dark, widget.get_display())
