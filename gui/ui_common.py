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


def init_adwaita_cleanly() -> None:
    if not Adw.is_initialized():
        Gtk.init()
        settings = Gtk.Settings.get_default()
        if settings is not None:
            settings.set_property("gtk-application-prefer-dark-theme", False)
    Adw.init()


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
