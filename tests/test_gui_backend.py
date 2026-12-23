from __future__ import annotations

import json
import os
from pathlib import Path
import re
import socket
import sys
import tempfile
import threading
import time
import tomllib
import unittest
from unittest import mock

REPO_ROOT = Path(__file__).resolve().parent.parent
GUI_DIR = REPO_ROOT / "gui"
if str(GUI_DIR) not in sys.path:
    sys.path.insert(0, str(GUI_DIR))

import config_store
import ipc_client


class TestConfigStore(unittest.TestCase):
    def test_defaults_match_daemon_schema(self) -> None:
        cfg = config_store.DaemonConfig()
        self.assertEqual(cfg.default_profile, "standard-vi")
        self.assertEqual(cfg.browser_safe_strategy, "space-backspace")
        self.assertFalse(cfg.restore_double_tone_undo)
        self.assertEqual(cfg.toggle_hotkey, "ctrl+shift")
        self.assertEqual(cfg.enabled_engines, ["vi-telex"])
        self.assertEqual(tuple(cfg.auto_en_apps), config_store.DEFAULT_AUTO_EN_APPS)
        self.assertEqual(
            tuple(cfg.browser_safe_apps), config_store.DEFAULT_BROWSER_SAFE_APPS
        )
        self.assertEqual(cfg.standard_vi_apps, [])
        self.assertEqual(cfg.macros, {})
        self.assertIn("kitty", cfg.auto_en_apps)
        self.assertIn("steam_app_*", cfg.auto_en_apps)
        self.assertIn(config_store.SETTINGS_APP_ID, cfg.auto_en_apps)
        self.assertIn("helium", cfg.browser_safe_apps)
        self.assertIn("firefox", cfg.browser_safe_apps)

    def test_default_config_path_uses_xdg_then_home(self) -> None:
        with mock.patch.dict(
            os.environ, {"XDG_CONFIG_HOME": "/tmp/custom-xdg"}, clear=False
        ):
            self.assertEqual(
                config_store.default_config_path(),
                Path("/tmp/custom-xdg/wayland-vinput/config.toml"),
            )
        with mock.patch.dict(os.environ, {"XDG_CONFIG_HOME": ""}, clear=False):
            self.assertEqual(
                config_store.default_config_path(),
                Path.home() / ".config" / "wayland-vinput" / "config.toml",
            )

    def test_load_missing_file_returns_defaults(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            missing = Path(tmp) / "nonexistent" / "config.toml"
            loaded = config_store.load_config(missing)
            self.assertEqual(loaded, config_store.DaemonConfig())

    def test_load_example_config_matches_rust_schema(self) -> None:
        example_path = REPO_ROOT / "packaging" / "config.example.toml"
        cfg = config_store.load_config(example_path)
        self.assertEqual(cfg.default_profile, "standard-vi")
        self.assertEqual(cfg.browser_safe_strategy, "space-backspace")
        self.assertFalse(cfg.restore_double_tone_undo)
        self.assertEqual(cfg.toggle_hotkey, "ctrl+shift")
        self.assertEqual(cfg.enabled_engines, ["vi-telex"])
        self.assertEqual(cfg.standard_vi_apps, ["org.telegram.desktop"])
        self.assertIn(config_store.SETTINGS_APP_ID, cfg.auto_en_apps)
        self.assertEqual(cfg.macros["ko"], "không")
        self.assertEqual(cfg.macros["vn"], "Việt Nam")

    def test_serialize_and_parse_round_trip_unicode_and_escapes(self) -> None:
        cfg = config_store.DaemonConfig(
            default_profile="browser-safe",
            browser_safe_strategy="shift-left",
            restore_double_tone_undo=True,
            toggle_hotkey="alt+z",
            enabled_engines=["vi-telex", "zh-pinyin"],
            auto_en_apps=["kitty", 'weird"app\\path*'],
            browser_safe_apps=["helium", "firefox"],
            standard_vi_apps=["org.telegram.desktop"],
            macros={
                "vn": "Việt Nam",
                "ko": "không",
                "dc": "được",
                "a.b": 'line1\n"quoted"\\slash',
                "z_key": "tiếng Việt",
            },
        )
        serialized = config_store.serialize_config(cfg)
        raw_parsed = tomllib.loads(serialized)
        self.assertEqual(raw_parsed["default_profile"], "browser-safe")
        self.assertEqual(raw_parsed["browser_safe_strategy"], "shift-left")
        self.assertTrue(raw_parsed["restore_double_tone_undo"])
        self.assertEqual(raw_parsed["toggle_hotkey"], "alt+z")
        self.assertEqual(raw_parsed["enabled_engines"], ["vi-telex", "zh-pinyin"])

        macro_section = serialized.split("[macros]\n", 1)[1].strip().splitlines()
        macro_keys = [line.split(" = ", 1)[0] for line in macro_section]
        self.assertEqual(macro_keys, ['"a.b"', "dc", "ko", "vn", "z_key"])

        reparsed = config_store.parse_config_str(serialized)
        self.assertEqual(reparsed, cfg)

    def test_parse_and_serialize_reject_invalid_toggle_hotkey(self) -> None:
        with self.assertRaises(ValueError):
            config_store.parse_config_str('toggle_hotkey = "z"\n')
        with self.assertRaises(ValueError):
            config_store.parse_config_str('toggle_hotkey = "ctrl+alt+shift+esc"\n')
        with self.assertRaises(ValueError):
            config_store.parse_config_str("toggle_hotkey = 123\n")
        bad_cfg = config_store.DaemonConfig(toggle_hotkey="ctrl")
        with self.assertRaises(ValueError):
            config_store.serialize_config(bad_cfg)

    def test_enabled_engines_normalization_and_validation(self) -> None:
        self.assertEqual(
            config_store.normalize_enabled_engines(
                [" vi-telex ", "zh-pinyin", "vi-telex"]
            ),
            ["vi-telex", "zh-pinyin"],
        )
        self.assertEqual(config_store.engine_short_badge("vi-telex"), "VI")
        self.assertEqual(config_store.engine_short_badge("zh-pinyin"), "ZH")
        self.assertEqual(config_store.engine_short_badge("ja-romaji"), "JA")
        self.assertEqual(config_store.engine_short_badge(None), "IM")
        self.assertEqual(
            config_store.engine_display_name("vi-telex"), "Vietnamese (Telex)"
        )
        self.assertEqual(
            config_store.engine_display_name("zh-pinyin"), "Chinese (Pinyin)"
        )
        self.assertEqual(config_store.engine_display_name(None), "English")

        parsed = config_store.parse_config_str(
            'enabled_engines = ["zh-pinyin", "vi-telex", "zh-pinyin"]\n'
        )
        self.assertEqual(parsed.enabled_engines, ["zh-pinyin", "vi-telex"])

        for bad in ([], [""], ["unknown-lang"], ["vi-telex", 123], "vi-telex"):
            with self.subTest(bad=bad):
                with self.assertRaises(ValueError):
                    config_store.normalize_enabled_engines(bad)

        with self.assertRaises(ValueError):
            config_store.parse_config_str("enabled_engines = []\n")
        with self.assertRaises(ValueError):
            config_store.parse_config_str('enabled_engines = ["bogus"]\n')
        with self.assertRaises(ValueError):
            config_store.serialize_config(
                config_store.DaemonConfig(enabled_engines=[])
            )
        with self.assertRaises(ValueError):
            config_store.serialize_config(
                config_store.DaemonConfig(enabled_engines=["bogus"])
            )

    def test_normalize_toggle_hotkey_keycaps_and_validation(self) -> None:
        self.assertEqual(
            config_store.normalize_toggle_hotkey("Shift + Control"), "ctrl+shift"
        )
        self.assertEqual(
            config_store.normalize_toggle_hotkey("Win+Alt+Z"), "alt+super+z"
        )
        self.assertEqual(config_store.normalize_toggle_hotkey("Mod+Space"), "super+space")
        self.assertEqual(config_store.normalize_toggle_hotkey("Meta+`"), "super+grave")
        self.assertEqual(config_store.normalize_toggle_hotkey("Ctrl+-"), "ctrl+minus")
        self.assertEqual(config_store.normalize_toggle_hotkey("Ctrl+="), "ctrl+equal")
        self.assertEqual(config_store.normalize_toggle_hotkey("Ctrl+["), "ctrl+leftbrace")
        self.assertEqual(config_store.normalize_toggle_hotkey("Ctrl+]"), "ctrl+rightbrace")
        self.assertEqual(config_store.normalize_toggle_hotkey("Ctrl+\\"), "ctrl+backslash")
        self.assertEqual(config_store.normalize_toggle_hotkey("Ctrl+;"), "ctrl+semicolon")
        self.assertEqual(config_store.normalize_toggle_hotkey("Ctrl+'"), "ctrl+apostrophe")
        self.assertEqual(config_store.normalize_toggle_hotkey("Ctrl+,"), "ctrl+comma")
        self.assertEqual(config_store.normalize_toggle_hotkey("Ctrl+."), "ctrl+dot")
        self.assertEqual(config_store.normalize_toggle_hotkey("Ctrl+/"), "ctrl+slash")
        self.assertEqual(config_store.normalize_toggle_hotkey("Alt+Return"), "alt+enter")
        self.assertEqual(config_store.normalize_toggle_hotkey("Alt+Escape"), "alt+esc")
        self.assertEqual(config_store.normalize_toggle_hotkey("CapsLock"), "capslock")
        self.assertEqual(config_store.normalize_toggle_hotkey("caps"), "capslock")
        self.assertEqual(config_store.normalize_toggle_hotkey("ScrollLock"), "scrolllock")
        self.assertEqual(config_store.normalize_toggle_hotkey("F12"), "f12")
        self.assertEqual(config_store.normalize_toggle_hotkey("Pause"), "pause")
        self.assertEqual(config_store.normalize_toggle_hotkey("Insert"), "insert")

        self.assertEqual(config_store.hotkey_keycaps("ctrl+shift"), ["Ctrl", "Shift"])
        self.assertEqual(config_store.hotkey_keycaps("alt+grave"), ["Alt", "`"])
        self.assertEqual(
            config_store.format_hotkey_label("ctrl+shift+space"),
            "Ctrl + Shift + Space",
        )
        self.assertTrue(config_store.is_modifier_only_hotkey("ctrl+shift"))
        self.assertTrue(config_store.is_modifier_only_hotkey("alt+shift"))
        self.assertFalse(config_store.is_modifier_only_hotkey("alt+z"))
        self.assertFalse(config_store.is_modifier_only_hotkey("f12"))

        for invalid in (
            "",
            "   ",
            "ctrl+",
            "+shift",
            "ctrl++z",
            "ctrl+control+z",
            "alt+alt",
            "alt+a+b",
            "ctrl",
            "shift",
            "z",
            "space",
            "enter",
            "esc",
            "home",
            "caps_lock",
            "scroll_lock",
            "ctrl+unknownkey",
            "ctrl+alt+shift+esc",
            "Shift+Control+Alt+Escape",
        ):
            with self.subTest(invalid=invalid):
                with self.assertRaises(ValueError):
                    config_store.normalize_toggle_hotkey(invalid)

    def test_find_niri_hotkey_conflict_handles_includes_comments_and_cycles(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            config_kdl = root / "config.kdl"
            extra_kdl = root / "sub" / "extra.kdl"
            cycle_kdl = root / "sub" / "cycle.kdl"
            ignored_kdl = root / "ignored.kdl"
            extra_kdl.parent.mkdir(parents=True, exist_ok=True)

            ignored_kdl.write_text(
                'binds {\n    Alt+Z { spawn "nope"; }\n}\n',
                encoding="utf-8",
            )
            cycle_kdl.write_text(
                f'include "{config_kdl}"\nbinds {{\n    Mod+Page_Up {{ focus-workspace-up; }}\n}}\n',
                encoding="utf-8",
            )
            extra_kdl.write_text(
                'include "cycle.kdl"\n'
                "binds {\n"
                '    Mod+Space { spawn "fuzzel"; }\n'
                "    Mod+BracketLeft { consume-or-expel-window-left; }\n"
                "    Mod+Period { expel-window-from-column; }\n"
                "}\n",
                encoding="utf-8",
            )
            config_kdl.write_text(
                "// Mod+Q { close-window; }\n"
                '/- include "ignored.kdl"\n'
                'include "sub/extra.kdl"\n'
                "window-rule {\n"
                '    match app-id=r#"^foo//bar{not_a_brace}$"#\n'
                '    match title=##"raw } // comment { test"##\n'
                "}\n"
                "binds {\n"
                "    // Alt+Z { spawn \"commented\"; }\n"
                "    /- Alt+Z { spawn \"slashdashed\"; }\n"
                "    /- Mod+K {\n"
                '        spawn "multiline-slashdash"\n'
                "    }\n"
                "    /* Mod+J { focus-window-down; } */\n"
                '    Mod+T hotkey-overlay-title=r#"Term // {ok}"# { spawn "kitty"; }\n'
                '    Mod+R hotkey-overlay-title=##"Run } { // ok"## { spawn "fuzzel"; }\n'
                "    Ctrl+Alt+Delete { quit; }\n"
                "    Caps_Lock { toggle-overview; }\n"
                "    Scroll_Lock { toggle-overview; }\n"
                "    Mod+Escape allow-inhibiting=false { toggle-keyboard-shortcuts-inhibit; }\n"
                "}\n",
                encoding="utf-8",
            )

            self.assertEqual(
                config_store.find_niri_hotkey_conflict("super+t", config_kdl),
                "Conflicts with Niri bind (Mod+T) in config.kdl",
            )
            self.assertEqual(
                config_store.find_niri_hotkey_conflict("super+r", config_kdl),
                "Conflicts with Niri bind (Mod+R) in config.kdl",
            )
            self.assertEqual(
                config_store.find_niri_hotkey_conflict("capslock", config_kdl),
                "Conflicts with Niri bind (Caps_Lock) in config.kdl",
            )
            self.assertEqual(
                config_store.find_niri_hotkey_conflict("scrolllock", config_kdl),
                "Conflicts with Niri bind (Scroll_Lock) in config.kdl",
            )
            self.assertEqual(
                config_store.find_niri_hotkey_conflict("super+space", config_kdl),
                "Conflicts with Niri bind (Mod+Space) in extra.kdl",
            )
            self.assertEqual(
                config_store.find_niri_hotkey_conflict("super+leftbrace", config_kdl),
                "Conflicts with Niri bind (Mod+BracketLeft) in extra.kdl",
            )
            self.assertEqual(
                config_store.find_niri_hotkey_conflict("super+dot", config_kdl),
                "Conflicts with Niri bind (Mod+Period) in extra.kdl",
            )
            self.assertEqual(
                config_store.find_niri_hotkey_conflict("super+pageup", config_kdl),
                "Conflicts with Niri bind (Mod+Page_Up) in cycle.kdl",
            )
            self.assertEqual(
                config_store.find_niri_hotkey_conflict("ctrl+alt+delete", config_kdl),
                "Conflicts with Niri bind (Ctrl+Alt+Delete) in config.kdl",
            )
            self.assertEqual(
                config_store.find_niri_hotkey_conflict("super+esc", config_kdl),
                "Conflicts with Niri bind (Mod+Escape) in config.kdl",
            )
            self.assertIsNone(config_store.find_niri_hotkey_conflict("alt+z", config_kdl))
            self.assertIsNone(config_store.find_niri_hotkey_conflict("super+q", config_kdl))
            self.assertIsNone(config_store.find_niri_hotkey_conflict("super+k", config_kdl))
            self.assertIsNone(config_store.find_niri_hotkey_conflict("super+j", config_kdl))
            self.assertIsNone(
                config_store.find_niri_hotkey_conflict("ctrl+shift", config_kdl)
            )
            self.assertIsNone(
                config_store.find_niri_hotkey_conflict("invalid", config_kdl)
            )
            self.assertIsNone(
                config_store.find_niri_hotkey_conflict(
                    "super+space", root / "missing.kdl"
                )
            )

    def test_save_config_atomic_creates_dirs_and_leaves_no_temp_files(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / "nested" / "dir" / "config.toml"
            cfg = config_store.DaemonConfig(
                default_profile="auto-en",
                restore_double_tone_undo=True,
                toggle_hotkey="ctrl+space",
                macros={"ko": "không", "tks": "cảm ơn"},
            )
            saved_path = config_store.save_config_atomic(cfg, target)
            self.assertEqual(saved_path, target)
            self.assertEqual(
                sorted(p.name for p in target.parent.iterdir()),
                [".config.toml.lock", "config.toml"],
            )
            self.assertEqual(config_store.load_config(target), cfg)

            cfg.macros["vn"] = "Việt Nam"
            config_store.save_config_atomic(cfg, target)
            self.assertEqual(
                sorted(p.name for p in target.parent.iterdir()),
                [".config.toml.lock", "config.toml"],
            )
            self.assertEqual(config_store.load_config(target), cfg)

    def test_config_file_lock_serializes_cross_fd_updates(self) -> None:
        import fcntl

        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / "config.toml"
            config_store.save_config_atomic(config_store.DaemonConfig(), target)
            lock_path = target.parent / ".config.toml.lock"
            done = threading.Event()
            errors: list[BaseException] = []

            def worker() -> None:
                try:
                    config_store.update_config_atomic(
                        lambda c: config_store.set_macro(c, "ko", "không"),
                        target,
                    )
                except BaseException as err:
                    errors.append(err)
                finally:
                    done.set()

            with lock_path.open("a+") as lock_file:
                fcntl.flock(lock_file.fileno(), fcntl.LOCK_EX)
                try:
                    t = threading.Thread(target=worker, daemon=True)
                    t.start()
                    self.assertFalse(done.wait(0.15))
                finally:
                    fcntl.flock(lock_file.fileno(), fcntl.LOCK_UN)
                self.assertTrue(done.wait(2.0))
                t.join(timeout=2.0)

            self.assertEqual(errors, [])
            self.assertEqual(config_store.load_config(target).macros, {"ko": "không"})

    def test_gui_theme_prefs_path_load_save_and_validation(self) -> None:
        with mock.patch.dict(
            os.environ, {"XDG_CONFIG_HOME": "/tmp/custom-xdg"}, clear=False
        ):
            self.assertEqual(
                config_store.gui_prefs_path_for_config(),
                Path("/tmp/custom-xdg/wayland-vinput/gui.json"),
            )
        self.assertEqual(
            config_store.gui_prefs_path_for_config(Path("/tmp/alt/config.toml")),
            Path("/tmp/alt/gui.json"),
        )

        with tempfile.TemporaryDirectory() as tmp:
            prefs_path = Path(tmp) / "nested" / "gui.json"
            self.assertEqual(config_store.load_gui_theme(prefs_path), "system")

            for theme in config_store.VALID_UI_THEMES:
                with self.subTest(theme=theme):
                    saved = config_store.save_gui_theme_atomic(theme, prefs_path)
                    self.assertEqual(saved, prefs_path)
                    self.assertEqual(
                        sorted(p.name for p in prefs_path.parent.iterdir()),
                        ["gui.json"],
                    )
                    self.assertEqual(
                        json.loads(prefs_path.read_text(encoding="utf-8")),
                        {"theme": theme},
                    )
                    self.assertEqual(config_store.load_gui_theme(prefs_path), theme)

            for invalid_theme in ("", "sepia", "LIGHT", "auto", 123):
                with self.subTest(invalid_theme=invalid_theme):
                    with self.assertRaises(ValueError):
                        config_store.save_gui_theme_atomic(invalid_theme, prefs_path)

            for bad_payload in (
                "{not valid json",
                '["dark"]',
                '{"theme": "sepia"}',
                '{"theme": 42}',
                "{}",
            ):
                with self.subTest(bad_payload=bad_payload):
                    prefs_path.write_text(bad_payload, encoding="utf-8")
                    self.assertEqual(config_store.load_gui_theme(prefs_path), "system")

            self.assertEqual(
                config_store.load_gui_theme(prefs_path.parent),
                "system",
            )

    def test_set_app_profile_moves_case_insensitively_across_all_lists(self) -> None:
        cfg = config_store.DaemonConfig()
        self.assertFalse(config_store.set_app_profile(cfg, "   ", "standard-vi"))

        self.assertTrue(config_store.set_app_profile(cfg, "KITTY", "standard-vi"))
        self.assertNotIn("kitty", cfg.auto_en_apps)
        self.assertIn("KITTY", cfg.standard_vi_apps)

        self.assertTrue(config_store.set_app_profile(cfg, "kitty", "browser-safe"))
        self.assertNotIn("KITTY", cfg.standard_vi_apps)
        self.assertIn("kitty", cfg.browser_safe_apps)

        self.assertTrue(config_store.set_app_profile(cfg, "Kitty", "auto-en"))
        self.assertNotIn("kitty", cfg.browser_safe_apps)
        self.assertIn("Kitty", cfg.auto_en_apps)

        self.assertTrue(config_store.remove_app_pattern(cfg, "kitty", "auto-en"))
        self.assertFalse(config_store.remove_app_pattern(cfg, "kitty", "auto-en"))

    def test_parse_niri_windows_json_deduplicates_and_sorts(self) -> None:
        payload = json.dumps(
            [
                {"id": 1, "app_id": "", "title": "Empty", "is_focused": False},
                {"id": 2, "app_id": None, "title": "NoneApp", "is_focused": True},
                {"id": 3, "app_id": "zen", "title": "Docs", "is_focused": False},
                {"id": 4, "app_id": "kitty", "title": "shell 1", "is_focused": False},
                {"id": 5, "app_id": "KITTY", "title": "active shell", "is_focused": True},
                {"id": 6, "app_id": "alacritty", "title": "logs", "is_focused": False},
                {"id": 7, "app_id": "Alacritty", "title": "other", "is_focused": False},
            ]
        )
        windows = config_store.parse_niri_windows_json(payload)
        self.assertEqual(
            windows,
            [
                {"app_id": "KITTY", "title": "active shell", "is_focused": True},
                {"app_id": "alacritty", "title": "logs", "is_focused": False},
                {"app_id": "zen", "title": "Docs", "is_focused": False},
            ],
        )
        self.assertEqual(config_store.parse_niri_windows_json("{invalid"), [])
        self.assertEqual(config_store.parse_niri_windows_json('{"not": "list"}'), [])

    def test_collect_diagnostics_reports_paths(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            sock = Path(tmp) / "test.sock"
            cfg = Path(tmp) / "config.toml"
            cfg.write_text('default_profile = "standard-vi"\n', encoding="utf-8")
            diag = config_store.collect_diagnostics(sock, cfg)
            self.assertEqual(diag["socket_path"], str(sock))
            self.assertFalse(diag["socket_exists"])
            self.assertEqual(diag["config_path"], str(cfg))
            self.assertTrue(diag["config_exists"])
            self.assertIn("daemon", diag)
            self.assertIn("tray", diag)
            self.assertNotIn("candidates", diag)

    def test_p24_macro_normalization_dedup_validation_and_config_merge_race(self) -> None:
        self.assertEqual(config_store.normalize_macro_trigger(" Ko "), "ko")
        self.assertEqual(config_store.normalize_macro_trigger("VN"), "vn")
        for bad in ("", "   ", "mă", "việt", "a b", "ko1", "a-b", "a.b"):
            with self.subTest(bad=bad):
                self.assertIsNotNone(config_store.macro_trigger_error(bad))
                with self.assertRaises(ValueError):
                    config_store.normalize_macro_trigger(bad)

        loaded = config_store.parse_config_str(
            '[macros]\nko = "old"\nKo = "không"\nKO = "không mới"\n'
        )
        self.assertEqual(loaded.macros, {"ko": "không mới"})

        cfg = config_store.DaemonConfig(macros={"Ko": "old", "dc": "được"})
        self.assertEqual(config_store.set_macro(cfg, "KO", "không"), ("ko", "không"))
        self.assertEqual(cfg.macros, {"ko": "không", "dc": "được"})
        self.assertTrue(config_store.remove_macro(cfg, "KO"))
        self.assertEqual(cfg.macros, {"dc": "được"})

        dup_cfg = config_store.DaemonConfig(macros={"ko": "old", "Ko": "new"})
        serialized = config_store.serialize_config(dup_cfg)
        self.assertEqual(serialized.count(" = "), 9)
        self.assertEqual(config_store.parse_config_str(serialized).macros, {"ko": "new"})

        with tempfile.TemporaryDirectory() as tmp:
            cfg_path = Path(tmp) / "config.toml"
            initial = config_store.DaemonConfig(toggle_hotkey="ctrl+shift")
            config_store.save_config_atomic(initial, cfg_path)

            tray_cfg = config_store.load_config(cfg_path)
            tray_cfg.toggle_hotkey = "alt+z"
            tray_cfg.restore_double_tone_undo = True
            config_store.set_app_profile(tray_cfg, "helium", "standard-vi")
            config_store.save_config_atomic(tray_cfg, cfg_path)

            merged, _ = config_store.update_config_atomic(
                lambda c: config_store.set_macro(c, "Ko", "không"),
                cfg_path,
            )
            self.assertEqual(merged.toggle_hotkey, "alt+z")
            self.assertTrue(merged.restore_double_tone_undo)
            self.assertIn("helium", merged.standard_vi_apps)
            self.assertEqual(merged.macros, {"ko": "không"})
            self.assertEqual(config_store.load_config(cfg_path), merged)

    def test_p24_app_pattern_validation_profile_matching_and_engine_order(self) -> None:
        for valid in ("helium", "org.mozilla.*", "steam_app_*", "app&name"):
            with self.subTest(valid=valid):
                self.assertIsNone(config_store.app_pattern_error(valid))
        for invalid in ("", "  ", "*", "org.*.firefox", "a*b", "foo**"):
            with self.subTest(invalid=invalid):
                self.assertIsNotNone(config_store.app_pattern_error(invalid))
                self.assertFalse(
                    config_store.set_app_profile(
                        config_store.DaemonConfig(), invalid, "auto-en"
                    )
                )

        cfg = config_store.DaemonConfig(standard_vi_apps=["org.telegram.desktop"])
        self.assertEqual(config_store.profile_for_app(cfg, "kitty"), "auto-en")
        self.assertEqual(config_store.profile_for_app(cfg, "steam_app_730"), "auto-en")
        self.assertEqual(
            config_store.profile_for_app(cfg, config_store.SETTINGS_APP_ID), "auto-en"
        )
        self.assertEqual(config_store.profile_for_app(cfg, "helium"), "browser-safe")
        self.assertEqual(
            config_store.profile_for_app(cfg, "org.telegram.desktop"), "standard-vi"
        )

        filtered = config_store.filter_picker_windows(
            [
                {"app_id": config_store.SETTINGS_APP_ID, "title": "VINput Settings"},
                {"app_id": "kitty", "title": "Term"},
            ]
        )
        self.assertEqual([w["app_id"] for w in filtered], ["kitty"])

        self.assertEqual(
            config_store.toggle_enabled_engine(["zh-pinyin", "vi-telex"], "vi-telex", False),
            ["zh-pinyin"],
        )
        self.assertEqual(
            config_store.toggle_enabled_engine(["zh-pinyin"], "vi-telex", True),
            ["zh-pinyin", "vi-telex"],
        )


class TestIpcClient(unittest.TestCase):
    def test_default_socket_path_precedence(self) -> None:
        with mock.patch.dict(
            os.environ,
            {
                "WAYLAND_VINPUT_SOCKET": "/tmp/override.sock",
                "XDG_RUNTIME_DIR": "/run/user/1000",
            },
            clear=False,
        ):
            self.assertEqual(ipc_client.default_socket_path(), Path("/tmp/override.sock"))

        with mock.patch.dict(
            os.environ,
            {
                "WAYLAND_VINPUT_SOCKET": "",
                "XDG_RUNTIME_DIR": "/run/user/1000",
            },
            clear=False,
        ):
            self.assertEqual(
                ipc_client.default_socket_path(),
                Path("/run/user/1000/wayland-vinput.sock"),
            )

        with mock.patch.dict(
            os.environ,
            {"WAYLAND_VINPUT_SOCKET": "", "XDG_RUNTIME_DIR": ""},
            clear=False,
        ):
            self.assertEqual(
                ipc_client.default_socket_path(),
                Path(f"/tmp/wayland-vinput-{os.geteuid()}.sock"),
            )

    def test_fetch_status_and_send_command_and_error_reply(self) -> None:
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            sock_path = Path(tmp) / "ipc.sock"
            received_cmds: list[dict] = []
            snapshot = {
                "enabled": True,
                "mode": "telex",
                "profile": "standard-vi",
                "app_id": "helium",
                "window_id": 7,
                "restore_double_tone_undo": False,
                "browser_safe_strategy": "space-backspace",
                "toggle_hotkey": "ctrl+shift",
            }
            server_ready = threading.Event()
            stop_server = threading.Event()

            def serve() -> None:
                with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as srv:
                    srv.bind(str(sock_path))
                    srv.listen(4)
                    srv.settimeout(0.1)
                    server_ready.set()
                    while not stop_server.is_set():
                        try:
                            conn, _ = srv.accept()
                        except TimeoutError:
                            continue
                        with conn:
                            conn.settimeout(1.0)
                            conn.sendall((json.dumps(snapshot) + "\n").encode("utf-8"))
                            try:
                                data = conn.recv(4096)
                            except TimeoutError:
                                continue
                            if not data:
                                continue
                            cmd = json.loads(data.decode("utf-8").strip())
                            received_cmds.append(cmd)
                            if cmd.get("cmd") == "toggle":
                                reply = dict(snapshot, enabled=False)
                            else:
                                reply = {"ok": False, "error": "unsupported command"}
                            conn.sendall((json.dumps(reply) + "\n").encode("utf-8"))

            thread = threading.Thread(target=serve, daemon=True)
            thread.start()
            self.assertTrue(server_ready.wait(2.0))
            try:
                status = ipc_client.fetch_status(sock_path)
                self.assertEqual(status, snapshot)

                toggled = ipc_client.send_command({"cmd": "toggle"}, sock_path)
                self.assertFalse(toggled["enabled"])
                self.assertEqual(received_cmds[-1], {"cmd": "toggle"})

                err_reply = ipc_client.send_command({"cmd": "bad"}, sock_path)
                self.assertEqual(
                    err_reply, {"ok": False, "error": "unsupported command"}
                )
            finally:
                stop_server.set()
                thread.join(timeout=2.0)

    def test_hotkey_capture_lease_acquire_and_release(self) -> None:
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            sock_path = Path(tmp) / "lease.sock"
            received_cmds: list[dict] = []
            release_seen = threading.Event()
            server_ready = threading.Event()
            snapshot = {"enabled": True, "toggle_hotkey": "ctrl+shift"}

            def serve() -> None:
                with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as srv:
                    srv.bind(str(sock_path))
                    srv.listen(2)
                    server_ready.set()
                    conn, _ = srv.accept()
                    with conn:
                        conn.settimeout(2.0)
                        conn.sendall((json.dumps(snapshot) + "\n").encode("utf-8"))
                        buf = bytearray()
                        first = ipc_client._read_json_line(conn, buf)
                        received_cmds.append(first)
                        conn.sendall((json.dumps(snapshot) + "\n").encode("utf-8"))
                        second = ipc_client._read_json_line(conn, buf)
                        received_cmds.append(second)
                        release_seen.set()

            thread = threading.Thread(target=serve, daemon=True)
            thread.start()
            self.assertTrue(server_ready.wait(2.0))

            lease = ipc_client.HotkeyCaptureLease(sock_path)
            try:
                self.assertFalse(lease.is_active)
                self.assertTrue(lease.acquire())
                self.assertTrue(lease.is_active)
                lease.release()
                self.assertFalse(lease.is_active)
                self.assertTrue(release_seen.wait(2.0))
                self.assertEqual(
                    received_cmds,
                    [
                        {"cmd": "set_hotkey_capture", "active": True},
                        {"cmd": "set_hotkey_capture", "active": False},
                    ],
                )
            finally:
                lease.release()
                thread.join(timeout=2.0)

            offline_lease = ipc_client.HotkeyCaptureLease(Path(tmp) / "missing.sock")
            self.assertFalse(offline_lease.acquire(timeout=0.2))
            self.assertFalse(offline_lease.is_active)

    def test_async_socket_watcher_partial_chunks_broadcast_and_eof(self) -> None:
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            sock_path = Path(tmp) / "watch.sock"
            server_ready = threading.Event()
            proceed_step2 = threading.Event()
            proceed_close = threading.Event()

            ev1 = {
                "enabled": True,
                "mode": "telex",
                "profile": "standard-vi",
                "app_id": "kitty",
                "window_id": 1,
                "restore_double_tone_undo": False,
                "browser_safe_strategy": "space-backspace",
                "toggle_hotkey": "ctrl+shift",
            }
            ev2 = dict(ev1, enabled=False, restore_double_tone_undo=True)
            line1 = (json.dumps(ev1) + "\n").encode("utf-8")
            line2 = (json.dumps(ev2) + "\n").encode("utf-8")
            split_at = len(line1) // 2

            def serve() -> None:
                with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as srv:
                    srv.bind(str(sock_path))
                    srv.listen(2)
                    server_ready.set()
                    conn, _ = srv.accept()
                    with conn:
                        conn.sendall(line1[:split_at])
                        self.assertTrue(proceed_step2.wait(2.0))
                        conn.sendall(line1[split_at:] + line2)
                        self.assertTrue(proceed_close.wait(2.0))

            thread = threading.Thread(target=serve, daemon=True)
            thread.start()
            self.assertTrue(server_ready.wait(2.0))

            watcher = ipc_client.AsyncSocketWatcher(sock_path)
            try:
                self.assertTrue(watcher.connect())
                self.assertIsInstance(watcher.fileno(), int)

                time.sleep(0.05)
                events, alive = watcher.drain_events()
                self.assertEqual(events, [])
                self.assertTrue(alive)

                proceed_step2.set()
                collected: list[dict] = []
                deadline = time.monotonic() + 2.0
                while len(collected) < 2 and time.monotonic() < deadline:
                    batch, alive = watcher.drain_events()
                    collected.extend(batch)
                    self.assertTrue(alive)
                    if len(collected) < 2:
                        time.sleep(0.02)
                self.assertEqual(collected, [ev1, ev2])

                proceed_close.set()
                deadline = time.monotonic() + 2.0
                still_alive = True
                while still_alive and time.monotonic() < deadline:
                    _, still_alive = watcher.drain_events()
                    if still_alive:
                        time.sleep(0.02)
                self.assertFalse(still_alive)
                self.assertIsNone(watcher.fileno())
            finally:
                proceed_step2.set()
                proceed_close.set()
                watcher.close()
                thread.join(timeout=2.0)


class TestGuiCssAndWindow(unittest.TestCase):
    def test_style_css_and_svg_meet_apple_design_rules(self) -> None:
        import gi

        gi.require_version("Gtk", "4.0")
        from gi.repository import Gtk

        css_path = GUI_DIR / "style.css"
        css_text = css_path.read_text(encoding="utf-8")

        errors: list[str] = []
        provider = Gtk.CssProvider()
        provider.connect(
            "parsing-error",
            lambda _prov, section, err: errors.append(
                f"{section.to_string()}: {err.message}"
            ),
        )
        provider.load_from_path(str(css_path))
        self.assertEqual(errors, [])

        self.assertNotIn("linear-gradient", css_text)
        self.assertNotIn("radial-gradient", css_text)
        self.assertIsNone(re.search(r"font-weight\s*:\s*500\b", css_text))
        for match in re.finditer(r"box-shadow\s*:\s*([^;]+);", css_text):
            self.assertEqual(match.group(1).strip(), "none")
        self.assertIn(":focus-visible", css_text)
        self.assertIn("outline-color: var(--vinput-accent);", css_text)
        self.assertIn("outline: none;", css_text)
        self.assertIn(".active-zh", css_text)
        self.assertIn(".active-en:hover", css_text)
        self.assertNotIn(".current-tab", css_text)
        self.assertIn(".mode-zh", css_text)
        self.assertIn("#c9342b", css_text)
        self.assertIn("#b52a22", css_text)
        self.assertIn("#ff7d75", css_text)
        self.assertIn("#ff6961", css_text)

        svg_path = REPO_ROOT / "packaging" / "wayland-vinput.svg"
        svg_text = svg_path.read_text(encoding="utf-8")
        self.assertIn("#0071E3", svg_text)
        self.assertNotIn("<text", svg_text.lower())
        self.assertNotIn("<image", svg_text.lower())
        import xml.etree.ElementTree as ET

        svg_root = ET.fromstring(svg_text)
        self.assertEqual(svg_root.attrib.get("viewBox"), "0 0 512 512")
        from gi.repository import Gdk

        texture = Gdk.Texture.new_from_filename(str(svg_path))
        self.assertEqual(texture.get_width(), 512)
        self.assertEqual(texture.get_height(), 512)

    def test_brand_logo_resolution_and_corrupt_svg_fallback(self) -> None:
        import ui_common
        import wayland_vinput_gui

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fake_gui = root / "installed" / "gui"
            fake_gui.mkdir(parents=True)
            xdg_data = root / "xdg_data"
            xdg_svg = (
                xdg_data
                / "icons"
                / "hicolor"
                / "scalable"
                / "apps"
                / "wayland-vinput.svg"
            )
            xdg_svg.parent.mkdir(parents=True)
            xdg_svg.write_bytes(
                (REPO_ROOT / "packaging" / "wayland-vinput.svg").read_bytes()
            )
            fallback_home = root / "home"
            stale_svg = (
                fallback_home
                / ".local"
                / "share"
                / "icons"
                / "hicolor"
                / "scalable"
                / "apps"
                / "wayland-vinput.svg"
            )
            stale_svg.parent.mkdir(parents=True)
            stale_svg.write_text("<svg/>", encoding="utf-8")

            found_xdg = wayland_vinput_gui._find_brand_svg_path(
                gui_dir=fake_gui,
                env={"XDG_DATA_HOME": str(xdg_data)},
                home=fallback_home,
            )
            self.assertEqual(found_xdg, xdg_svg)

            found_home = wayland_vinput_gui._find_brand_svg_path(
                gui_dir=fake_gui,
                env={},
                home=fallback_home,
            )
            self.assertEqual(found_home, stale_svg)

            ui_common.init_adwaita_cleanly()
            bad_svg = root / "corrupt.svg"
            bad_svg.write_text("not-an-svg", encoding="utf-8")
            fallback_img = wayland_vinput_gui._build_brand_logo(28, svg_path=bad_svg)
            self.assertEqual(fallback_img.get_pixel_size(), 28)
            self.assertEqual(fallback_img.get_icon_name(), "wayland-vinput")

            good_img = wayland_vinput_gui._build_brand_logo(28, svg_path=xdg_svg)
            self.assertEqual(good_img.get_pixel_size(), 28)
            self.assertIsNotNone(good_img.get_paintable())

    def test_shortcut_recorder_state_machine(self) -> None:
        import wayland_vinput_gui

        rec = wayland_vinput_gui.ShortcutRecorder()

        rec.start()
        self.assertEqual(
            rec.on_key_press("Control_L"),
            wayland_vinput_gui.RecorderResult(kind="preview", keycaps=("Ctrl",)),
        )
        self.assertEqual(
            rec.on_key_press("Shift_L"),
            wayland_vinput_gui.RecorderResult(
                kind="preview", keycaps=("Ctrl", "Shift")
            ),
        )
        self.assertEqual(
            rec.on_key_release("Shift_L"),
            wayland_vinput_gui.RecorderResult(
                kind="preview", keycaps=("Ctrl", "Shift")
            ),
        )
        self.assertEqual(
            rec.on_key_release("Control_L"),
            wayland_vinput_gui.RecorderResult(
                kind="commit", hotkey="ctrl+shift", keycaps=("Ctrl", "Shift")
            ),
        )
        self.assertFalse(rec.active)

        rec.start()
        rec.on_key_press("Shift_L")
        rec.on_key_press("Meta_L")
        rec.on_key_release("Shift_L")
        self.assertEqual(
            rec.on_key_release("Alt_L"),
            wayland_vinput_gui.RecorderResult(
                kind="commit", hotkey="alt+shift", keycaps=("Alt", "Shift")
            ),
        )

        rec.start()
        rec.on_key_press("Alt_L")
        self.assertEqual(
            rec.on_key_press("z"),
            wayland_vinput_gui.RecorderResult(
                kind="commit", hotkey="alt+z", keycaps=("Alt", "Z")
            ),
        )
        self.assertFalse(rec.active)

        rec.start()
        self.assertEqual(
            rec.on_key_press("F12"),
            wayland_vinput_gui.RecorderResult(
                kind="commit", hotkey="f12", keycaps=("F12",)
            ),
        )

        rec.start()
        self.assertEqual(
            rec.on_key_press("Escape"),
            wayland_vinput_gui.RecorderResult(kind="cancel"),
        )
        self.assertFalse(rec.active)

        rec.start()
        bare_res = rec.on_key_press("a")
        self.assertEqual(bare_res.kind, "error")
        self.assertTrue(rec.active)
        rec.on_key_press("Control_L")
        rec.on_key_press("Shift_L")
        rec.on_key_release("Shift_L")
        self.assertEqual(
            rec.on_key_release("Control_L").hotkey,
            "ctrl+shift",
        )

        rec.start()
        rec.on_key_press("Control_L")
        rec.on_key_press("Alt_L")
        rec.on_key_press("Shift_L")
        emerg_res = rec.on_key_press("Escape")
        self.assertEqual(emerg_res.kind, "error")
        self.assertTrue(rec.active)
        self.assertEqual(rec.on_key_release("Shift_L").kind, "none")
        self.assertEqual(rec.on_key_release("Alt_L").kind, "none")
        self.assertEqual(rec.on_key_release("Control_L").kind, "none")
        self.assertTrue(rec.active)

        rec.on_key_press("Shift_L")
        single_mod_res = rec.on_key_release("Shift_L")
        self.assertEqual(single_mod_res.kind, "error")
        self.assertTrue(rec.active)

        rec.start()
        rec.on_key_press("Control_L")
        rec.on_key_press("ISO_Level3_Shift")
        rec.on_key_release("ISO_Level3_Shift")
        self.assertEqual(
            rec.on_key_release("Control_L"),
            wayland_vinput_gui.RecorderResult(
                kind="commit", hotkey="ctrl+alt", keycaps=("Ctrl", "Alt")
            ),
        )

        rec.start()
        rec.on_key_press("Shift_L")
        rec.on_key_press("Shift_R")
        self.assertEqual(
            rec.on_key_release("Shift_L"),
            wayland_vinput_gui.RecorderResult(kind="preview", keycaps=("Shift",)),
        )
        rec.on_key_press("Control_L")
        rec.on_key_release("Shift_R")
        self.assertEqual(
            rec.on_key_release("Control_L"),
            wayland_vinput_gui.RecorderResult(
                kind="commit", hotkey="ctrl+shift", keycaps=("Ctrl", "Shift")
            ),
        )

        rec.start()
        rec.on_key_press("Alt_L")
        self.assertEqual(
            rec.on_key_press("dead_grave"),
            wayland_vinput_gui.RecorderResult(
                kind="commit", hotkey="alt+grave", keycaps=("Alt", "`")
            ),
        )

        rec.start()
        rec.on_key_press("Alt_L")
        self.assertEqual(
            rec.on_key_press("dead_perispomeni"),
            wayland_vinput_gui.RecorderResult(
                kind="commit", hotkey="alt+grave", keycaps=("Alt", "`")
            ),
        )

        rec.start()
        rec.on_key_press("Alt_L")
        kp_enter_res = rec.on_key_press("KP_Enter")
        self.assertEqual(kp_enter_res.kind, "error")
        self.assertTrue(rec.active)

    def test_gui_builds_all_pages_theme_sync_tabs_and_state(self) -> None:
        import ui_common
        import wayland_vinput_gui

        self.assertEqual(
            wayland_vinput_gui.format_macro_preview("ko", "không"),
            "ko → không · Ko → Không · KO → KHÔNG",
        )
        self.assertEqual(
            wayland_vinput_gui.format_macro_preview("k", "không"),
            "k → không · K → Không",
        )

        ui_common.init_adwaita_cleanly()
        with tempfile.TemporaryDirectory() as tmp:
            cfg_path = Path(tmp) / "config.toml"
            sock_path = Path(tmp) / "offline.sock"
            with mock.patch.object(
                config_store, "find_niri_hotkey_conflict", return_value=None
            ):
                win = wayland_vinput_gui.VinputWindow(
                    application=None,
                    config_path=cfg_path,
                    socket_path=sock_path,
                    connect_ipc=False,
                )
                try:
                    win.flush_background_tasks()
                    self.assertFalse(hasattr(win, "hero_card"))
                    self.assertFalse(hasattr(win, "diag_candidates_row"))
                    self.assertEqual(win.diag_tray_row.get_title(), "Tray & Overlay")
                    self.assertEqual(win.brand_icon.get_pixel_size(), 28)
                    self.assertIsNotNone(win.brand_icon.get_paintable())

                    win._sync_theme_class(False)
                    self.assertTrue(win.has_css_class("vinput-light"))
                    self.assertFalse(win.has_css_class("vinput-dark"))
                    win._sync_theme_class(True)
                    self.assertTrue(win.has_css_class("vinput-dark"))
                    self.assertFalse(win.has_css_class("vinput-light"))

                    for page_id in ("general", "profiles", "macros", "sandbox"):
                        self.assertTrue(win.select_page(page_id))
                        self.assertEqual(win.stack.get_visible_child_name(), page_id)
                    win.flush_background_tasks()

                    with mock.patch.object(ipc_client, "send_command") as mock_send:
                        win._apply_ipc_event(
                            {
                                "enabled": True,
                                "mode": "telex",
                                "profile": "browser-safe",
                                "app_id": "helium",
                                "window_id": 42,
                                "restore_double_tone_undo": True,
                                "browser_safe_strategy": "shift-left",
                                "toggle_hotkey": "alt+z",
                            }
                        )
                        self.assertTrue(win.seg_vi_btn.has_css_class("active-vi"))
                        self.assertFalse(win.seg_en_btn.has_css_class("active-en"))
                        self.assertEqual(win.conn_label.get_label(), "Running")
                        self.assertEqual(win.focus_app_label.get_label(), "helium")
                        self.assertEqual(
                            win.focus_profile_label.get_label(), "Browser-Safe"
                        )
                        self.assertEqual(
                            win.focus_mode_label.get_label(), "Vietnamese (Telex)"
                        )
                        self.assertEqual(win.config.toggle_hotkey, "alt+z")
                        self.assertEqual(
                            win.toggle_hotkey_row.get_subtitle(),
                            "Key shortcut (swallowed)",
                        )
                        self.assertFalse(win.strict_undo_row.get_active())
                        self.assertEqual(win.strategy_row.get_selected(), 1)
                        mock_send.assert_not_called()

                        win._apply_ipc_event(
                            {
                                "enabled": False,
                                "mode": "telex",
                                "profile": "auto-en",
                                "app_id": "kitty",
                                "window_id": 43,
                                "restore_double_tone_undo": False,
                                "browser_safe_strategy": "space-backspace",
                                "toggle_hotkey": "ctrl+shift",
                            }
                        )
                        self.assertFalse(win.seg_vi_btn.has_css_class("active-vi"))
                        self.assertTrue(win.seg_en_btn.has_css_class("active-en"))
                        self.assertEqual(win.focus_app_label.get_label(), "kitty")
                        self.assertEqual(win.focus_mode_label.get_label(), "English")
                        self.assertEqual(win.config.toggle_hotkey, "ctrl+shift")
                        self.assertEqual(
                            win.toggle_hotkey_row.get_subtitle(),
                            "Modifier tap-and-release",
                        )
                        self.assertTrue(win.strict_undo_row.get_active())
                        mock_send.assert_not_called()

                    win._apply_toggle_hotkey("ctrl+space")
                    win.flush_background_tasks()
                    saved_hotkey_cfg = config_store.load_config(cfg_path)
                    self.assertEqual(saved_hotkey_cfg.toggle_hotkey, "ctrl+space")
                    self.assertEqual(win.diag_hotkey_tag.get_label(), "Ctrl + Space")

                    win.macro_trigger_entry.set_text("mă")
                    win.macro_replacement_entry.set_text("mặc")
                    self.assertTrue(win.macro_validation_label.get_visible())
                    self.assertFalse(win.macro_add_btn.get_sensitive())
                    win._on_add_macro_clicked(None)
                    win.flush_background_tasks()
                    self.assertEqual(config_store.load_config(cfg_path).macros, {})

                    win.macro_trigger_entry.set_text("ko")
                    win.macro_replacement_entry.set_text("không")
                    self.assertFalse(win.macro_validation_label.get_visible())
                    self.assertTrue(win.macro_add_btn.get_sensitive())
                    win._on_add_macro_clicked(None)
                    win.macro_trigger_entry.set_text("Ko")
                    win.macro_replacement_entry.set_text("không mới")
                    self.assertEqual(win.macro_add_btn.get_label(), "Save")
                    win._on_add_macro_clicked(None)
                    win.macro_trigger_entry.set_text("rd")
                    win.macro_replacement_entry.set_text("R&D <vi>")
                    win._on_add_macro_clicked(None)
                    win.flush_background_tasks()
                    saved = config_store.load_config(cfg_path)
                    self.assertEqual(saved.macros, {"ko": "không mới", "rd": "R&D <vi>"})

                    self.assertTrue(win.select_profile_tab("browser-safe"))
                    self.assertTrue(
                        win.profile_tab_buttons["browser-safe"].has_css_class("active")
                    )
                    self.assertTrue(win.select_profile_tab("standard-vi"))
                    self.assertTrue(
                        win.profile_tab_buttons["standard-vi"].has_css_class("active")
                    )
                    win.profile_add_entry.set_text("org.*.firefox")
                    self.assertTrue(win.profile_validation_label.get_visible())
                    self.assertFalse(win.profile_add_btn.get_sensitive())
                    win._on_add_active_profile_pattern()
                    win.flush_background_tasks()
                    self.assertNotIn(
                        "org.*.firefox",
                        config_store.load_config(cfg_path).standard_vi_apps,
                    )

                    win.profile_add_entry.set_text("app&name")
                    self.assertFalse(win.profile_validation_label.get_visible())
                    self.assertTrue(win.profile_add_btn.get_sensitive())
                    win._on_add_active_profile_pattern()
                    win.flush_background_tasks()
                    saved_after_profile = config_store.load_config(cfg_path)
                    self.assertIn("app&name", saved_after_profile.standard_vi_apps)
                    self.assertIn(
                        "(1)", win.profile_tab_buttons["standard-vi"].get_label()
                    )
                    self.assertTrue(win.sim_scroller.get_propagate_natural_height())
                    self.assertEqual(
                        len(win._macro_trigger_size_group.get_widgets()), 2
                    )

                    win.select_page("general")
                    win.flush_background_tasks()
                    with mock.patch.object(
                        config_store,
                        "collect_diagnostics",
                        wraps=config_store.collect_diagnostics,
                    ) as mock_diag:
                        win.select_page("sandbox")
                        win.flush_background_tasks()
                        self.assertEqual(mock_diag.call_count, 1)

                    with mock.patch.object(
                        config_store,
                        "save_config_atomic",
                        side_effect=OSError("disk full"),
                    ):
                        win.default_profile_row.set_selected(2)
                        win.flush_background_tasks()
                        self.assertEqual(win.config.default_profile, "standard-vi")
                        self.assertEqual(win.default_profile_row.get_selected(), 0)

                        win.strict_undo_row.set_active(False)
                        win.flush_background_tasks()
                        self.assertFalse(win.config.restore_double_tone_undo)
                        self.assertTrue(win.strict_undo_row.get_active())
                finally:
                    win.destroy()

    def test_gui_appearance_selector_switches_and_persists_theme(self) -> None:
        import gi

        gi.require_version("Gtk", "4.0")
        gi.require_version("Adw", "1")
        from gi.repository import Adw

        import ui_common
        import wayland_vinput_gui

        ui_common.init_adwaita_cleanly()
        style_manager = Adw.StyleManager.get_default()

        def open_window(cfg_path: Path, sock_path: Path):
            from contextlib import contextmanager

            @contextmanager
            def _ctx():
                win = wayland_vinput_gui.VinputWindow(
                    application=None,
                    config_path=cfg_path,
                    socket_path=sock_path,
                    connect_ipc=False,
                )
                try:
                    yield win
                finally:
                    win.destroy()

            return _ctx()

        try:
            with tempfile.TemporaryDirectory() as tmp:
                cfg_path = Path(tmp) / "config.toml"
                sock_path = Path(tmp) / "offline.sock"
                prefs_path = cfg_path.parent / "gui.json"
                with mock.patch.object(
                    config_store, "find_niri_hotkey_conflict", return_value=None
                ):
                    with open_window(cfg_path, sock_path) as win:
                        self.assertEqual(win.gui_prefs_path, prefs_path)
                        self.assertEqual(
                            style_manager.get_color_scheme(),
                            Adw.ColorScheme.DEFAULT,
                        )
                        self.assertTrue(
                            win.theme_seg_buttons["system"].has_css_class("active")
                        )
                        self.assertFalse(
                            win.theme_seg_buttons["light"].has_css_class("active")
                        )
                        self.assertFalse(
                            win.theme_seg_buttons["dark"].has_css_class("active")
                        )

                        self.assertTrue(win.set_theme_preference("light"))
                        self.assertEqual(
                            style_manager.get_color_scheme(),
                            Adw.ColorScheme.FORCE_LIGHT,
                        )
                        self.assertTrue(win.has_css_class("vinput-light"))
                        self.assertFalse(win.has_css_class("vinput-dark"))
                        self.assertTrue(
                            win.theme_seg_buttons["light"].has_css_class("active")
                        )
                        self.assertFalse(
                            win.theme_seg_buttons["system"].has_css_class("active")
                        )
                        self.assertEqual(
                            config_store.load_gui_theme(prefs_path), "light"
                        )

                        self.assertTrue(win.set_theme_preference("dark"))
                        self.assertEqual(
                            style_manager.get_color_scheme(),
                            Adw.ColorScheme.FORCE_DARK,
                        )
                        self.assertTrue(win.has_css_class("vinput-dark"))
                        self.assertFalse(win.has_css_class("vinput-light"))
                        self.assertTrue(
                            win.theme_seg_buttons["dark"].has_css_class("active")
                        )
                        self.assertFalse(
                            win.theme_seg_buttons["light"].has_css_class("active")
                        )
                        self.assertEqual(
                            config_store.load_gui_theme(prefs_path), "dark"
                        )

                        win.theme_seg_buttons["system"].emit("clicked")
                        self.assertEqual(
                            style_manager.get_color_scheme(),
                            Adw.ColorScheme.DEFAULT,
                        )
                        self.assertTrue(
                            win.theme_seg_buttons["system"].has_css_class("active")
                        )
                        self.assertEqual(
                            config_store.load_gui_theme(prefs_path), "system"
                        )

                        self.assertFalse(win.set_theme_preference("sepia"))
                        self.assertEqual(
                            style_manager.get_color_scheme(),
                            Adw.ColorScheme.DEFAULT,
                        )

                        with mock.patch.object(
                            config_store,
                            "save_gui_theme_atomic",
                            side_effect=OSError("read-only fs"),
                        ):
                            self.assertFalse(win.set_theme_preference("dark"))
                            self.assertEqual(
                                style_manager.get_color_scheme(),
                                Adw.ColorScheme.FORCE_DARK,
                            )
                            self.assertTrue(win.has_css_class("vinput-dark"))

                        self.assertTrue(win.set_theme_preference("dark"))

                    style_manager.set_color_scheme(Adw.ColorScheme.FORCE_LIGHT)
                    with open_window(cfg_path, sock_path) as restored_dark:
                        self.assertEqual(
                            style_manager.get_color_scheme(),
                            Adw.ColorScheme.FORCE_DARK,
                        )
                        self.assertTrue(restored_dark.has_css_class("vinput-dark"))
                        self.assertFalse(restored_dark.has_css_class("vinput-light"))
                        self.assertTrue(
                            restored_dark.theme_seg_buttons["dark"].has_css_class(
                                "active"
                            )
                        )
                        self.assertFalse(
                            restored_dark.theme_seg_buttons["system"].has_css_class(
                                "active"
                            )
                        )
                        self.assertTrue(restored_dark.set_theme_preference("light"))

                    style_manager.set_color_scheme(Adw.ColorScheme.FORCE_DARK)
                    with open_window(cfg_path, sock_path) as restored_light:
                        self.assertEqual(
                            style_manager.get_color_scheme(),
                            Adw.ColorScheme.FORCE_LIGHT,
                        )
                        self.assertTrue(restored_light.has_css_class("vinput-light"))
                        self.assertFalse(restored_light.has_css_class("vinput-dark"))
                        self.assertTrue(
                            restored_light.theme_seg_buttons["light"].has_css_class(
                                "active"
                            )
                        )
        finally:
            style_manager.set_color_scheme(Adw.ColorScheme.DEFAULT)

    def test_gui_recording_lease_lifecycle_and_conflict_advisory(self) -> None:
        import gi

        gi.require_version("Gtk", "4.0")
        gi.require_version("Adw", "1")
        from gi.repository import Adw

        import ui_common
        import wayland_vinput_gui

        ui_common.init_adwaita_cleanly()
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            cfg_path = Path(tmp) / "config.toml"
            sock_path = Path(tmp) / "gui_rec.sock"
            received_cmds: list[dict] = []
            server_ready = threading.Event()
            stop_server = threading.Event()
            state = {
                "enabled": True,
                "mode": "telex",
                "profile": "standard-vi",
                "app_id": "helium",
                "window_id": 1,
                "restore_double_tone_undo": False,
                "browser_safe_strategy": "space-backspace",
                "toggle_hotkey": "ctrl+shift",
            }

            def handle_client(conn: socket.socket) -> None:
                with conn:
                    conn.settimeout(0.5)
                    try:
                        conn.sendall((json.dumps(state) + "\n").encode("utf-8"))
                    except OSError:
                        return
                    buf = bytearray()
                    while not stop_server.is_set():
                        try:
                            cmd = ipc_client._read_json_line(conn, buf)
                        except OSError:
                            break
                        received_cmds.append(cmd)
                        if cmd.get("cmd") == "set_toggle_hotkey":
                            state["toggle_hotkey"] = cmd["hotkey"]
                        try:
                            conn.sendall((json.dumps(state) + "\n").encode("utf-8"))
                        except OSError:
                            break

            def serve() -> None:
                with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as srv:
                    srv.bind(str(sock_path))
                    srv.listen(8)
                    srv.settimeout(0.1)
                    server_ready.set()
                    threads: list[threading.Thread] = []
                    while not stop_server.is_set():
                        try:
                            conn, _ = srv.accept()
                        except TimeoutError:
                            continue
                        t = threading.Thread(
                            target=handle_client, args=(conn,), daemon=True
                        )
                        t.start()
                        threads.append(t)
                    for t in threads:
                        t.join(timeout=1.0)

            server_thread = threading.Thread(target=serve, daemon=True)
            server_thread.start()
            self.assertTrue(server_ready.wait(2.0))

            try:
                with mock.patch.object(
                    config_store,
                    "find_niri_hotkey_conflict",
                    side_effect=lambda hk: (
                        "Conflicts with Niri bind (Mod+Space) in config.kdl"
                        if hk == "super+space"
                        else None
                    ),
                ) as mock_conflict:
                    win = wayland_vinput_gui.VinputWindow(
                        application=None,
                        config_path=cfg_path,
                        socket_path=sock_path,
                        connect_ipc=False,
                    )
                    try:
                        self.assertFalse(win.hotkey_advisory_row.get_visible())
                        initial_lookups = mock_conflict.call_count

                        win._on_record_hotkey_clicked(win.record_hotkey_btn)
                        win.flush_background_tasks()
                        self.assertTrue(win._recorder.active)
                        self.assertTrue(win._capture_lease.is_active)
                        self.assertIsNotNone(win._capture_timeout_source_id)
                        self.assertEqual(win.record_hotkey_btn.get_label(), "Cancel")

                        win._handle_recorder_result(
                            win._recorder.on_key_press("Control_L")
                        )
                        win._handle_recorder_result(
                            win._recorder.on_key_press("Shift_L")
                        )
                        self.assertEqual(mock_conflict.call_count, initial_lookups)

                        win._on_window_is_active_changed(win, None)
                        win.flush_background_tasks()
                        self.assertFalse(win._recorder.active)
                        self.assertFalse(win._capture_lease.is_active)
                        self.assertIsNone(win._capture_timeout_source_id)

                        win._on_record_hotkey_clicked(win.record_hotkey_btn)
                        win.flush_background_tasks()
                        self.assertTrue(win._capture_lease.is_active)
                        win._on_hotkey_capture_timeout()
                        win.flush_background_tasks()
                        self.assertFalse(win._recorder.active)
                        self.assertFalse(win._capture_lease.is_active)
                        self.assertIsNone(win._capture_timeout_source_id)

                        win._on_record_hotkey_clicked(win.record_hotkey_btn)
                        win.flush_background_tasks()
                        self.assertTrue(win._capture_lease.is_active)
                        win.select_page("macros")
                        win.flush_background_tasks()
                        self.assertFalse(win._recorder.active)
                        self.assertFalse(win._capture_lease.is_active)
                        self.assertEqual(win.record_hotkey_btn.get_label(), "Record...")

                        win.select_page("general")
                        win._on_record_hotkey_clicked(win.record_hotkey_btn)
                        win.flush_background_tasks()
                        self.assertTrue(win._capture_lease.is_active)
                        win._handle_recorder_result(
                            win._recorder.on_key_press("Super_L")
                        )
                        win._handle_recorder_result(
                            win._recorder.on_key_press("space")
                        )
                        win.flush_background_tasks()
                        self.assertFalse(win._recorder.active)
                        self.assertFalse(win._capture_lease.is_active)
                        self.assertIsNone(win._capture_timeout_source_id)
                        self.assertEqual(win.config.toggle_hotkey, "super+space")
                        self.assertTrue(win.hotkey_advisory_row.get_visible())
                        self.assertIn(
                            "Mod+Space", win.hotkey_advisory_label.get_label()
                        )
                    finally:
                        win.destroy()

                deadline = time.monotonic() + 2.0
                while time.monotonic() < deadline and not any(
                    c.get("cmd") == "set_toggle_hotkey" for c in received_cmds
                ):
                    time.sleep(0.02)

                self.assertIn(
                    {"cmd": "set_hotkey_capture", "active": True}, received_cmds
                )
                self.assertIn(
                    {"cmd": "set_hotkey_capture", "active": False}, received_cmds
                )
                self.assertIn(
                    {
                        "cmd": "set_toggle_hotkey",
                        "hotkey": "super+space",
                        "persist": True,
                    },
                    received_cmds,
                )
            finally:
                stop_server.set()
                server_thread.join(timeout=2.0)

    def test_run_simulate_executes_vinput_binary(self) -> None:
        debug_bin = REPO_ROOT / "target" / "debug" / "wayland-vinput"
        release_bin = REPO_ROOT / "target" / "release" / "wayland-vinput"
        binary = str(debug_bin) if debug_bin.is_file() else str(release_bin)
        if not Path(binary).is_file():
            self.skipTest("wayland-vinput binary not built yet")
        with tempfile.TemporaryDirectory() as tmp:
            with mock.patch.dict(os.environ, {"XDG_CONFIG_HOME": tmp}, clear=False):
                output = config_store.run_simulate(
                    "nhungw loook turrn ", binary=binary, engine="vi-telex"
                )
                self.assertIn("final: nhưng look turn ", output)
                zh_output = config_store.run_simulate(
                    "nihao1", binary=binary, engine="zh-pinyin"
                )
                self.assertIn("final: 你好", zh_output)
                with self.assertRaises(ValueError):
                    config_store.run_simulate("abc", binary=binary, engine="bogus")

    def test_candidate_payload_parsing_and_popup_window(self) -> None:
        import gi

        gi.require_version("Gtk", "4.0")
        gi.require_version("Adw", "1")
        from gi.repository import Adw

        import wayland_vinput_candidates

        parse = wayland_vinput_candidates.parse_candidate_payload
        self.assertIsNone(parse({}))
        self.assertIsNone(parse({"enabled": True, "mode": "telex"}))
        self.assertIsNone(parse({"candidate": None}))
        self.assertIsNone(parse({"candidate": {}}))
        self.assertIsNone(parse({"candidate": {"preedit": "", "candidates": []}}))

        parsed = parse(
            {
                "enabled": True,
                "active_engine": "zh-pinyin",
                "candidate": {
                    "engine_id": "zh-pinyin",
                    "preedit": "ni'hao",
                    "candidates": ["你好", "拟好", "泥嚎"],
                    "selected": 1,
                    "page": 0,
                    "total_pages": 3,
                },
            }
        )
        self.assertEqual(
            parsed,
            {
                "engine_id": "zh-pinyin",
                "badge": "ZH",
                "preedit": "ni'hao",
                "candidates": ["你好", "拟好", "泥嚎"],
                "selected": 1,
                "page": 0,
                "total_pages": 3,
                "page_label": "1 / 3",
            },
        )

        bare = parse(
            {
                "engine_id": "zh-pinyin",
                "preedit": "a<b&c",
                "candidates": [f"c{i}" for i in range(12)],
                "selected": 99,
                "page": 5,
                "total_pages": 2,
            }
        )
        self.assertIsNotNone(bare)
        assert bare is not None
        self.assertEqual(len(bare["candidates"]), 9)
        self.assertEqual(bare["selected"], 8)
        self.assertEqual(bare["page"], 1)
        self.assertEqual(bare["page_label"], "2 / 2")

        preedit_only = parse(
            {
                "active_engine": "zh-pinyin",
                "candidate": {
                    "preedit": "xyz",
                    "candidates": [],
                    "selected": True,
                    "page": False,
                    "total_pages": 0,
                },
            }
        )
        self.assertEqual(
            preedit_only,
            {
                "engine_id": "zh-pinyin",
                "badge": "ZH",
                "preedit": "xyz",
                "candidates": [],
                "selected": 0,
                "page": 0,
                "total_pages": 0,
                "page_label": "",
            },
        )

        import ui_common

        ui_common.init_adwaita_cleanly()
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            cfg_path = Path(tmp) / "config.toml"
            prefs_path = Path(tmp) / "gui.json"
            sock_path = Path(tmp) / "cand.sock"
            received_cmds: list[dict] = []
            cmd_received = threading.Event()
            server_ready = threading.Event()
            stop_server = threading.Event()
            snapshot = {"enabled": True, "active_engine": "zh-pinyin"}

            def serve() -> None:
                with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as srv:
                    srv.bind(str(sock_path))
                    srv.listen(4)
                    srv.settimeout(0.1)
                    server_ready.set()
                    while not stop_server.is_set():
                        try:
                            conn, _ = srv.accept()
                        except TimeoutError:
                            continue
                        with conn:
                            conn.settimeout(1.0)
                            conn.sendall((json.dumps(snapshot) + "\n").encode("utf-8"))
                            buf = bytearray()
                            try:
                                cmd = ipc_client._read_json_line(conn, buf)
                            except OSError:
                                continue
                            received_cmds.append(cmd)
                            conn.sendall((json.dumps(snapshot) + "\n").encode("utf-8"))
                            cmd_received.set()

            thread = threading.Thread(target=serve, daemon=True)
            thread.start()
            self.assertTrue(server_ready.wait(2.0))
            style_manager = Adw.StyleManager.get_default()
            try:
                config_store.save_gui_theme_atomic("dark", prefs_path)
                win = wayland_vinput_candidates.CandidateWindow(
                    application=None,
                    config_path=cfg_path,
                    socket_path=sock_path,
                    connect_ipc=False,
                    use_layer_shell=False,
                )
                try:
                    self.assertTrue(win.has_css_class("vinput-candidate-window"))
                    self.assertTrue(win.has_css_class("vinput-dark"))
                    self.assertFalse(win.badge_label.get_use_markup())
                    self.assertFalse(win.preedit_label.get_use_markup())
                    self.assertFalse(win.page_label.get_use_markup())
                    for _btn, idx_lbl, txt_lbl in win._candidate_slots:
                        self.assertFalse(idx_lbl.get_use_markup())
                        self.assertFalse(txt_lbl.get_use_markup())

                    win.apply_event(
                        {
                            "enabled": True,
                            "active_engine": "zh-pinyin",
                            "candidate": {
                                "engine_id": "zh-pinyin",
                                "preedit": "ni'hao & <ok>",
                                "candidates": ["你好", "拟<好>&"],
                                "selected": 1,
                                "page": 0,
                                "total_pages": 2,
                            },
                        }
                    )
                    self.assertTrue(win.get_visible())
                    self.assertEqual(win.badge_label.get_label(), "ZH")
                    self.assertEqual(win.preedit_label.get_label(), "ni'hao & <ok>")
                    self.assertEqual(win.page_label.get_label(), "1 / 2")
                    self.assertTrue(win._candidate_slots[0][0].get_visible())
                    self.assertFalse(
                        win._candidate_slots[0][0].has_css_class("selected")
                    )
                    self.assertTrue(win._candidate_slots[1][0].get_visible())
                    self.assertTrue(
                        win._candidate_slots[1][0].has_css_class("selected")
                    )
                    self.assertEqual(
                        win._candidate_slots[1][2].get_label(), "拟<好>&"
                    )
                    self.assertFalse(win._candidate_slots[2][0].get_visible())

                    self.assertEqual(win._candidate_clicks[1].get_button(), 1)
                    win._candidate_clicks[1].emit("pressed", 1, 4.0, 4.0)
                    self.assertTrue(cmd_received.wait(2.0))
                    self.assertEqual(
                        received_cmds,
                        [{"cmd": "select_candidate", "index": 1}],
                    )

                    cmd_received.clear()
                    win._candidate_slots[1][0].emit("clicked")
                    self.assertFalse(cmd_received.wait(0.15))
                    self.assertEqual(len(received_cmds), 1)

                    burst = [
                        {
                            "enabled": True,
                            "active_engine": "zh-pinyin",
                            "candidate": {
                                "engine_id": "zh-pinyin",
                                "preedit": "n",
                                "candidates": ["你"],
                                "selected": 0,
                                "page": 0,
                                "total_pages": 1,
                            },
                        },
                        {
                            "enabled": True,
                            "active_engine": "zh-pinyin",
                            "candidate": {
                                "engine_id": "zh-pinyin",
                                "preedit": "ni",
                                "candidates": ["你", "拟"],
                                "selected": 0,
                                "page": 0,
                                "total_pages": 1,
                            },
                        },
                    ]
                    from gi.repository import GLib

                    with (
                        mock.patch.object(
                            win._watcher,
                            "drain_events",
                            return_value=(burst, True),
                        ),
                        mock.patch.object(
                            win, "apply_event", wraps=win.apply_event
                        ) as mock_apply,
                    ):
                        self.assertTrue(win._on_ipc_io(0, GLib.IOCondition.IN))
                        mock_apply.assert_called_once_with(burst[-1])
                    self.assertEqual(win.preedit_label.get_label(), "ni")

                    win.apply_event({"enabled": True, "active_engine": "vi-telex"})
                    self.assertFalse(win.get_visible())

                    config_store.save_gui_theme_atomic("light", prefs_path)
                    win._apply_theme_from_prefs()
                    self.assertTrue(win.has_css_class("vinput-light"))
                    self.assertFalse(win.has_css_class("vinput-dark"))
                finally:
                    win.destroy()

                fresh_cfg_path = Path(tmp) / "fresh_profile" / "config.toml"
                self.assertFalse(fresh_cfg_path.parent.exists())
                fresh_win = wayland_vinput_candidates.CandidateWindow(
                    application=None,
                    config_path=fresh_cfg_path,
                    socket_path=sock_path,
                    connect_ipc=False,
                    use_layer_shell=False,
                )
                try:
                    self.assertTrue(fresh_cfg_path.parent.is_dir())
                    self.assertIsNotNone(fresh_win._prefs_monitor)
                finally:
                    fresh_win.destroy()

                sig_target = (
                    wayland_vinput_candidates.GLibUnix
                    if wayland_vinput_candidates.GLibUnix is not None
                    else GLib
                )
                sig_attr = (
                    "signal_add"
                    if wayland_vinput_candidates.GLibUnix is not None
                    else "unix_signal_add"
                )
                with (
                    mock.patch.object(
                        wayland_vinput_candidates,
                        "layer_shell_is_supported",
                        return_value=False,
                    ),
                    mock.patch.object(sig_target, sig_attr),
                    mock.patch.object(
                        wayland_vinput_candidates,
                        "CandidateApplication",
                    ) as mock_app_cls,
                ):
                    mock_app_cls.return_value.run.return_value = 0
                    rc = wayland_vinput_candidates.main(["--windowed"])
                    self.assertEqual(rc, 0)
                    mock_app_cls.assert_called_once()
                    self.assertTrue(mock_app_cls.call_args.kwargs["windowed"])
            finally:
                style_manager.set_color_scheme(Adw.ColorScheme.DEFAULT)
                stop_server.set()
                thread.join(timeout=2.0)

    def test_gui_multi_engine_header_switcher_and_input_languages_toggles(self) -> None:
        import gi

        gi.require_version("Gtk", "4.0")
        gi.require_version("Adw", "1")
        from gi.repository import Adw

        import ui_common
        import wayland_vinput_gui

        ui_common.init_adwaita_cleanly()
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            cfg_path = Path(tmp) / "config.toml"
            sock_path = Path(tmp) / "multi.sock"
            received_cmds: list[dict] = []
            reject_next = {"enabled": False}
            server_ready = threading.Event()
            stop_server = threading.Event()
            state: dict[str, object] = {
                "enabled": True,
                "mode": "telex",
                "profile": "standard-vi",
                "app_id": "helium",
                "window_id": 7,
                "restore_double_tone_undo": False,
                "browser_safe_strategy": "space-backspace",
                "toggle_hotkey": "ctrl+shift",
                "active_engine": "vi-telex",
                "enabled_engines": ["vi-telex"],
            }

            def serve() -> None:
                with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as srv:
                    srv.bind(str(sock_path))
                    srv.listen(8)
                    srv.settimeout(0.1)
                    server_ready.set()
                    while not stop_server.is_set():
                        try:
                            conn, _ = srv.accept()
                        except TimeoutError:
                            continue
                        with conn:
                            conn.settimeout(1.0)
                            conn.sendall((json.dumps(state) + "\n").encode("utf-8"))
                            buf = bytearray()
                            try:
                                cmd = ipc_client._read_json_line(conn, buf)
                            except OSError:
                                continue
                            received_cmds.append(cmd)
                            if reject_next["enabled"]:
                                reject_next["enabled"] = False
                                reply: dict[str, object] = {
                                    "ok": False,
                                    "error": "rejected by daemon",
                                }
                            elif cmd.get("cmd") == "set_enabled_engines":
                                engines = list(cmd["engines"])
                                state["enabled_engines"] = engines
                                if state["active_engine"] not in engines:
                                    state["active_engine"] = engines[0]
                                state["enabled"] = state["active_engine"] is not None
                                reply = dict(state)
                            elif cmd.get("cmd") == "set_active_engine":
                                eng = cmd.get("engine")
                                state["active_engine"] = eng
                                state["enabled"] = eng is not None
                                state["mode"] = (
                                    "telex"
                                    if eng in (None, "vi-telex")
                                    else str(eng)
                                )
                                reply = dict(state)
                            else:
                                reply = dict(state)
                            conn.sendall((json.dumps(reply) + "\n").encode("utf-8"))

            thread = threading.Thread(target=serve, daemon=True)
            thread.start()
            self.assertTrue(server_ready.wait(2.0))
            try:
                with mock.patch.object(
                    config_store, "find_niri_hotkey_conflict", return_value=None
                ):
                    win = wayland_vinput_gui.VinputWindow(
                        application=None,
                        config_path=cfg_path,
                        socket_path=sock_path,
                        connect_ipc=False,
                    )
                    try:
                        win.flush_background_tasks()
                        self.assertTrue(win.mode_segmented.get_homogeneous())
                        self.assertFalse(hasattr(win, "_set_live_enabled"))
                        win._apply_ipc_event(dict(state))
                        with (
                            mock.patch.object(
                                win,
                                "_sync_config_controls",
                                wraps=win._sync_config_controls,
                            ) as mock_sync_ctrl,
                            mock.patch.object(
                                win,
                                "_update_live_mode_ui",
                                wraps=win._update_live_mode_ui,
                            ) as mock_update_mode,
                        ):
                            win._apply_ipc_event(
                                {
                                    **state,
                                    "candidate": {
                                        "engine_id": "zh-pinyin",
                                        "preedit": "ni",
                                        "candidates": ["你"],
                                        "selected": 0,
                                        "page": 0,
                                        "total_pages": 1,
                                    },
                                }
                            )
                            win._apply_ipc_event(
                                {
                                    **state,
                                    "candidate": {
                                        "engine_id": "zh-pinyin",
                                        "preedit": "nihao",
                                        "candidates": ["你好"],
                                        "selected": 0,
                                        "page": 0,
                                        "total_pages": 1,
                                    },
                                }
                            )
                            mock_sync_ctrl.assert_not_called()
                            mock_update_mode.assert_not_called()

                            win._live_state = None
                            win._last_ipc_event = None
                            win._apply_ipc_event(dict(state))
                            mock_sync_ctrl.assert_called_once()
                            mock_update_mode.assert_called_once()

                        self.assertEqual(list(win.mode_seg_buttons.keys()), ["vi-telex"])
                        self.assertTrue(win.engine_switch_rows["vi-telex"].get_active())
                        self.assertFalse(
                            win.engine_switch_rows["vi-telex"].get_sensitive()
                        )
                        self.assertFalse(
                            win.engine_switch_rows["zh-pinyin"].get_active()
                        )
                        self.assertTrue(
                            win.engine_switch_rows["zh-pinyin"].get_sensitive()
                        )
                        self.assertEqual(
                            win.toggle_hotkey_row.get_title(),
                            "Toggle Vietnamese / English",
                        )

                        win.engine_switch_rows["zh-pinyin"].set_active(True)
                        win.flush_background_tasks()
                        self.assertEqual(
                            received_cmds[-1],
                            {
                                "cmd": "set_enabled_engines",
                                "engines": ["vi-telex", "zh-pinyin"],
                                "persist": True,
                            },
                        )
                        self.assertEqual(
                            list(win.mode_seg_buttons.keys()),
                            ["vi-telex", "zh-pinyin"],
                        )
                        self.assertTrue(
                            win.engine_switch_rows["vi-telex"].get_sensitive()
                        )
                        self.assertTrue(
                            win.engine_switch_rows["zh-pinyin"].get_sensitive()
                        )
                        self.assertEqual(
                            win.toggle_hotkey_row.get_title(),
                            "Cycle Input Language",
                        )

                        win.mode_seg_buttons["zh-pinyin"].emit("clicked")
                        win.flush_background_tasks()
                        self.assertEqual(
                            received_cmds[-1],
                            {"cmd": "set_active_engine", "engine": "zh-pinyin"},
                        )
                        self.assertTrue(
                            win.mode_seg_buttons["zh-pinyin"].has_css_class("active-zh")
                        )
                        self.assertFalse(
                            win.mode_seg_buttons["zh-pinyin"].has_css_class("active-vi")
                        )
                        self.assertFalse(
                            win.mode_seg_buttons["vi-telex"].has_css_class("active-vi")
                        )
                        self.assertEqual(
                            win.focus_mode_label.get_label(), "Chinese (Pinyin)"
                        )
                        self.assertTrue(win.focus_mode_label.has_css_class("mode-zh"))

                        win.seg_en_btn.emit("clicked")
                        win.flush_background_tasks()
                        self.assertEqual(
                            received_cmds[-1],
                            {"cmd": "set_active_engine", "engine": None},
                        )
                        self.assertTrue(win.seg_en_btn.has_css_class("active-en"))
                        self.assertEqual(win.focus_mode_label.get_label(), "English")
                        self.assertFalse(win.focus_mode_label.has_css_class("mode-zh"))

                        reject_next["enabled"] = True
                        win.engine_switch_rows["zh-pinyin"].set_active(False)
                        win.flush_background_tasks()
                        self.assertEqual(
                            win.config.enabled_engines, ["vi-telex", "zh-pinyin"]
                        )
                        self.assertTrue(
                            win.engine_switch_rows["zh-pinyin"].get_active()
                        )

                        diag_text = wayland_vinput_gui.format_diagnostics_text(
                            win._last_diagnostics,
                            win._live_state,
                            win.config.toggle_hotkey,
                        )
                        self.assertIn("Tray & overlay service:", diag_text)
                        self.assertNotIn("Candidate popup:", diag_text)
                        self.assertIn("engines=vi-telex,zh-pinyin", diag_text)
                    finally:
                        win.destroy()

                    offline_win = wayland_vinput_gui.VinputWindow(
                        application=None,
                        config_path=cfg_path,
                        socket_path=Path(tmp) / "missing.sock",
                        connect_ipc=False,
                    )
                    try:
                        offline_win.flush_background_tasks()
                        offline_win.engine_switch_rows["zh-pinyin"].set_active(True)
                        offline_win.flush_background_tasks()
                        saved_cfg = config_store.load_config(cfg_path)
                        self.assertEqual(
                            saved_cfg.enabled_engines, ["vi-telex", "zh-pinyin"]
                        )
                        with mock.patch.object(
                            config_store,
                            "save_config_atomic",
                            side_effect=OSError("disk full"),
                        ):
                            offline_win.engine_switch_rows["zh-pinyin"].set_active(
                                False
                            )
                            offline_win.flush_background_tasks()
                            self.assertEqual(
                                offline_win.config.enabled_engines,
                                ["vi-telex", "zh-pinyin"],
                            )
                            self.assertTrue(
                                offline_win.engine_switch_rows["zh-pinyin"].get_active()
                            )

                        offline_win.engine_switch_rows["zh-pinyin"].set_active(False)
                        offline_win.flush_background_tasks()
                        self.assertEqual(
                            config_store.load_config(cfg_path).enabled_engines,
                            ["vi-telex"],
                        )
                    finally:
                        offline_win.destroy()
                    with mock.patch.object(
                        config_store, "collect_diagnostics"
                    ) as mock_diag:
                        offline_win._refresh_diagnostics()
                        mock_diag.assert_not_called()
            finally:
                stop_server.set()
                thread.join(timeout=2.0)

    def test_p24_window_picker_sandbox_engine_custom_order_external_reload_and_zero_adw_warning(
        self,
    ) -> None:
        import subprocess
        import ui_common
        import wayland_vinput_gui

        ui_common.init_adwaita_cleanly()

        probe = subprocess.run(
            [
                sys.executable,
                "-c",
                "import sys; sys.path.insert(0, 'gui'); import ui_common; ui_common.init_adwaita_cleanly()",
            ],
            cwd=str(REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=10.0,
            check=False,
        )
        self.assertEqual(probe.returncode, 0, probe.stderr)
        self.assertNotIn("Adwaita-WARNING", probe.stderr)

        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            cfg_path = Path(tmp) / "config.toml"
            sock_path = Path(tmp) / "offline.sock"
            custom = config_store.DaemonConfig(
                enabled_engines=["zh-pinyin", "vi-telex"],
                standard_vi_apps=["org.telegram.desktop"],
            )
            config_store.save_config_atomic(custom, cfg_path)

            with mock.patch.object(
                config_store, "find_niri_hotkey_conflict", return_value=None
            ):
                win = wayland_vinput_gui.VinputWindow(
                    application=None,
                    config_path=cfg_path,
                    socket_path=sock_path,
                    connect_ipc=False,
                )
                try:
                    win.flush_background_tasks()
                    self.assertEqual(
                        list(win.mode_seg_buttons.keys()),
                        ["zh-pinyin", "vi-telex"],
                    )

                    win.engine_switch_rows["vi-telex"].set_active(False)
                    win.flush_background_tasks()
                    self.assertEqual(win.config.enabled_engines, ["zh-pinyin"])
                    win.engine_switch_rows["vi-telex"].set_active(True)
                    win.flush_background_tasks()
                    self.assertEqual(
                        win.config.enabled_engines, ["zh-pinyin", "vi-telex"]
                    )

                    win.select_profile_tab("standard-vi")
                    fake_windows = [
                        {
                            "app_id": config_store.SETTINGS_APP_ID,
                            "title": "VINput Settings",
                            "is_focused": True,
                        },
                        {"app_id": "kitty", "title": "Term", "is_focused": False},
                        {"app_id": "helium", "title": "Web", "is_focused": False},
                        {
                            "app_id": "org.telegram.desktop",
                            "title": "Chat",
                            "is_focused": False,
                        },
                    ]
                    with mock.patch.object(
                        config_store, "list_niri_windows", return_value=fake_windows
                    ):
                        win._refresh_window_picker(win.window_picker_popover)
                        win.flush_background_tasks()

                    cards: list[tuple[str, list[str]]] = []
                    child = win.window_picker_box.get_first_child()
                    while child is not None:
                        if child.has_css_class("vinput-picker-row"):
                            app_id_txt = ""
                            matched_btns: list[str] = []
                            inner = child.get_first_child()
                            while inner is not None:
                                sub = inner.get_first_child()
                                while sub is not None:
                                    if sub.has_css_class("vinput-focus-app"):
                                        app_id_txt = sub.get_label()
                                    if sub.has_css_class("matched-profile"):
                                        matched_btns.append(sub.get_label())
                                    sub = sub.get_next_sibling()
                                inner = inner.get_next_sibling()
                            cards.append((app_id_txt, matched_btns))
                        child = child.get_next_sibling()

                    self.assertEqual(
                        cards,
                        [
                            ("kitty", ["Auto-EN"]),
                            ("helium", ["Browser-Safe"]),
                            ("org.telegram.desktop", ["Standard VI"]),
                        ],
                    )

                    win.macro_trigger_entry.set_text("wip")
                    win.profile_add_entry.set_text("typing-in-progress")
                    ext_cfg = config_store.load_config(cfg_path)
                    config_store.set_app_profile(ext_cfg, "discord", "standard-vi")
                    config_store.save_config_atomic(ext_cfg, cfg_path)
                    win._apply_ipc_event(
                        {
                            "enabled": True,
                            "mode": "telex",
                            "profile": "standard-vi",
                            "app_id": "discord",
                            "window_id": 99,
                            "restore_double_tone_undo": False,
                            "browser_safe_strategy": "space-backspace",
                            "toggle_hotkey": "ctrl+shift",
                            "enabled_engines": ["zh-pinyin", "vi-telex"],
                            "active_engine": "vi-telex",
                        }
                    )
                    self.assertIn("discord", win.config.standard_vi_apps)
                    self.assertEqual(win.macro_trigger_entry.get_text(), "wip")
                    self.assertEqual(
                        win.profile_add_entry.get_text(), "typing-in-progress"
                    )

                    self.assertTrue(win.select_simulate_engine("zh-pinyin"))
                    self.assertTrue(
                        win.sim_engine_buttons["zh-pinyin"].has_css_class("active")
                    )
                    self.assertEqual(win.sim_entry.get_text(), "nihao1 shijie1")

                    sim_calls: list[tuple[str, str]] = []

                    def fake_sim(keys: str, engine: str = "vi-telex") -> str:
                        sim_calls.append((keys, engine))
                        return f"engine={engine}\nfinal: ok\n"

                    with mock.patch.object(
                        config_store, "run_simulate", side_effect=fake_sim
                    ):
                        win._on_simulate_clicked(None)
                        win.flush_background_tasks()
                    self.assertEqual(sim_calls, [("nihao1 shijie1", "zh-pinyin")])
                    buf = win.sim_output_view.get_buffer()
                    text = buf.get_text(buf.get_start_iter(), buf.get_end_iter(), False)
                    self.assertIn("engine=zh-pinyin", text)

                    stale_req = win._sim_req_id
                    win._sim_req_id += 1
                    win._apply_simulate_result(stale_req, "STALE_OUTPUT", None)
                    text_after = buf.get_text(
                        buf.get_start_iter(), buf.get_end_iter(), False
                    )
                    self.assertNotIn("STALE_OUTPUT", text_after)
                finally:
                    win.destroy()

        app = wayland_vinput_gui.VinputApplication()
        fake_win = mock.Mock()
        app.window = fake_win
        app._on_window_destroyed(fake_win)
        self.assertIsNone(app.window)

    def test_p24_background_subprocesses_do_not_block_main_thread(self) -> None:
        import ui_common
        import wayland_vinput_gui

        ui_common.init_adwaita_cleanly()
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            cfg_path = Path(tmp) / "config.toml"
            sock_path = Path(tmp) / "offline.sock"
            started = threading.Event()
            release = threading.Event()

            def slow_windows() -> list[dict]:
                started.set()
                release.wait(2.0)
                return [{"app_id": "kitty", "title": "Term", "is_focused": True}]

            with mock.patch.object(
                config_store, "find_niri_hotkey_conflict", return_value=None
            ):
                win = wayland_vinput_gui.VinputWindow(
                    application=None,
                    config_path=cfg_path,
                    socket_path=sock_path,
                    connect_ipc=False,
                )
                try:
                    win.flush_background_tasks()
                    with mock.patch.object(
                        config_store, "list_niri_windows", side_effect=slow_windows
                    ):
                        t0 = time.monotonic()
                        win._refresh_window_picker(win.window_picker_popover)
                        elapsed = time.monotonic() - t0
                        self.assertLess(elapsed, 0.2)
                        self.assertTrue(started.wait(1.0))
                        release.set()
                        win.flush_background_tasks()
                finally:
                    release.set()
                    win.destroy()

                self.assertFalse(
                    win._apply_simulate_result(win._sim_req_id, "IGNORED", None)
                )
                self.assertFalse(
                    win._apply_window_picker_results(win._picker_req_id, [])
                )
                self.assertFalse(
                    win._apply_diagnostics_result(
                        win._diag_req_id, {}, False, None
                    )
                )

    def test_p24_audit_regressions_lifecycle_config_gen_and_async(self) -> None:
        import gi

        gi.require_version("Gtk", "4.0")
        gi.require_version("Adw", "1")
        from gi.repository import Gio, GLib

        import ui_common
        import wayland_vinput_gui

        ui_common.init_adwaita_cleanly()
        self.assertFalse(hasattr(wayland_vinput_gui, "_GDK_MODIFIER_BY_NAME"))

        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            fresh_cfg_path = Path(tmp) / "fresh_subdir" / "config.toml"
            sock_path = Path(tmp) / "offline.sock"
            self.assertFalse(fresh_cfg_path.parent.exists())

            with mock.patch.object(
                config_store, "find_niri_hotkey_conflict", return_value=None
            ):
                win = wayland_vinput_gui.VinputWindow(
                    application=None,
                    config_path=fresh_cfg_path,
                    socket_path=sock_path,
                    connect_ipc=False,
                )
                try:
                    self.assertFalse(hasattr(win, "_sim_has_run"))
                    self.assertTrue(fresh_cfg_path.parent.is_dir())
                    self.assertIsNotNone(win._config_monitor)
                    win.flush_background_tasks()

                    win.macro_trigger_entry.set_text("ko")
                    win.macro_replacement_entry.set_text("không")
                    win._on_add_macro_clicked(None)
                    win._on_reload_clicked(None)
                    win.flush_background_tasks()
                    self.assertEqual(win.config.macros, {"ko": "không"})
                    self.assertEqual(
                        config_store.load_config(fresh_cfg_path).macros,
                        {"ko": "không"},
                    )

                    win._on_reload_clicked(None)
                    win.macro_trigger_entry.set_text("tks")
                    win.macro_replacement_entry.set_text("cảm ơn")
                    win._on_add_macro_clicked(None)
                    win.flush_background_tasks()
                    self.assertEqual(
                        win.config.macros,
                        {"ko": "không", "tks": "cảm ơn"},
                    )
                    self.assertEqual(
                        config_store.load_config(fresh_cfg_path).macros,
                        {"ko": "không", "tks": "cảm ơn"},
                    )

                    good_stat = win._last_config_stat
                    stale_gen = win._config_gen
                    win._begin_config_op()
                    win._on_persist_mutation_done(
                        stale_gen,
                        "Stale",
                        None,
                        config_store.DaemonConfig(default_profile="auto-en"),
                        (999, 999, 999),
                        None,
                        True,
                        None,
                    )
                    self.assertEqual(win._last_config_stat, good_stat)
                    self.assertEqual(win.config.default_profile, "standard-vi")
                    win._pending_config_writes = 0

                    base_zh_event = {
                        "enabled": True,
                        "mode": "zh-pinyin",
                        "profile": "standard-vi",
                        "app_id": "kitty",
                        "window_id": 12,
                        "restore_double_tone_undo": False,
                        "browser_safe_strategy": "space-backspace",
                        "toggle_hotkey": "ctrl+shift",
                        "enabled_engines": ["vi-telex", "zh-pinyin"],
                        "active_engine": "zh-pinyin",
                    }
                    win._apply_ipc_event(
                        dict(base_zh_event, candidate={"preedit": "ni", "candidates": ["你"]})
                    )

                    fresh_cfg_path.unlink()
                    with (
                        mock.patch.object(
                            win, "_sync_config_controls", wraps=win._sync_config_controls
                        ) as spy_sync,
                        mock.patch.object(
                            win, "_update_live_mode_ui", wraps=win._update_live_mode_ui
                        ) as spy_mode,
                    ):
                        win._apply_ipc_event(
                            dict(
                                base_zh_event,
                                candidate={"preedit": "nih", "candidates": ["你好"]},
                            )
                        )
                        self.assertIsNone(win._last_config_stat)
                        spy_sync.reset_mock()
                        spy_mode.reset_mock()
                        win._apply_ipc_event(
                            dict(
                                base_zh_event,
                                candidate={"preedit": "niha", "candidates": ["你好"]},
                            )
                        )
                        spy_sync.assert_not_called()
                        spy_mode.assert_not_called()

                    fresh_cfg_path.write_text("default_profile = [\n", encoding="utf-8")
                    with (
                        mock.patch.object(
                            win, "_sync_config_controls", wraps=win._sync_config_controls
                        ) as spy_sync,
                        mock.patch.object(
                            win, "_update_live_mode_ui", wraps=win._update_live_mode_ui
                        ) as spy_mode,
                    ):
                        win._apply_ipc_event(
                            dict(
                                base_zh_event,
                                candidate={"preedit": "nihao", "candidates": ["你好"]},
                            )
                        )
                        self.assertEqual(
                            win._last_config_stat,
                            config_store.stat_config_file(fresh_cfg_path),
                        )
                        spy_sync.reset_mock()
                        spy_mode.reset_mock()
                        win._apply_ipc_event(
                            dict(
                                base_zh_event,
                                candidate={"preedit": "nihao1", "candidates": ["你好"]},
                            )
                        )
                        spy_sync.assert_not_called()
                        spy_mode.assert_not_called()

                    diag_gate = threading.Event()
                    diag_calls = 0

                    def gated_diag(_sock: Path, _cfg: Path) -> dict:
                        nonlocal diag_calls
                        diag_calls += 1
                        diag_gate.wait(2.0)
                        return {
                            "daemon": {"active_state": "active", "sub_state": "running"},
                            "tray": {"active_state": "active", "sub_state": "running"},
                            "socket_path": str(sock_path),
                            "socket_exists": False,
                            "config_path": str(fresh_cfg_path),
                            "config_exists": True,
                        }

                    completed_diags: list[dict] = []
                    with mock.patch.object(
                        config_store, "collect_diagnostics", side_effect=gated_diag
                    ):
                        win._refresh_diagnostics(
                            on_complete=lambda d: completed_diags.append(d)
                        )
                        win._refresh_diagnostics()
                        diag_gate.set()
                        win.flush_background_tasks()
                    self.assertEqual(len(completed_diags), 1)
                    self.assertEqual(diag_calls, 2)

                    newer_cancel = Gio.Cancellable()
                    win._restart_req_id += 1
                    stale_restart_id = win._restart_req_id
                    win._restart_req_id += 1
                    win._restart_cancellable = newer_cancel
                    fake_proc = mock.Mock()
                    fake_proc.wait_finish.return_value = True
                    fake_proc.get_successful.return_value = True
                    win._on_restart_daemon_finished(
                        fake_proc, mock.Mock(), stale_restart_id
                    )
                    self.assertIs(win._restart_cancellable, newer_cancel)

                    win._start_hotkey_recording()
                finally:
                    win.destroy()

                win._on_window_is_active_changed(win, None)
                win._stop_hotkey_recording()
                self.assertFalse(win._on_hotkey_capture_timeout())
                self.assertFalse(win._on_ipc_io(0, GLib.IOCondition.IN))


if __name__ == "__main__":
    unittest.main()
