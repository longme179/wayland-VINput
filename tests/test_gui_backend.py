from __future__ import annotations

import json
import os
from pathlib import Path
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
        self.assertEqual(tuple(cfg.auto_en_apps), config_store.DEFAULT_AUTO_EN_APPS)
        self.assertEqual(
            tuple(cfg.browser_safe_apps), config_store.DEFAULT_BROWSER_SAFE_APPS
        )
        self.assertEqual(cfg.standard_vi_apps, [])
        self.assertEqual(cfg.macros, {})
        self.assertIn("kitty", cfg.auto_en_apps)
        self.assertIn("steam_app_*", cfg.auto_en_apps)
        self.assertIn("helium", cfg.browser_safe_apps)
        self.assertIn("firefox", cfg.browser_safe_apps)

    def test_default_config_path_uses_xdg_then_home(self) -> None:
        with mock.patch.dict(os.environ, {"XDG_CONFIG_HOME": "/tmp/custom-xdg"}, clear=False):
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
        self.assertEqual(cfg.standard_vi_apps, ["org.telegram.desktop"])
        self.assertEqual(cfg.macros["ko"], "không")
        self.assertEqual(cfg.macros["vn"], "Việt Nam")

    def test_serialize_and_parse_round_trip_unicode_and_escapes(self) -> None:
        cfg = config_store.DaemonConfig(
            default_profile="browser-safe",
            browser_safe_strategy="shift-left",
            restore_double_tone_undo=True,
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

        macro_section = serialized.split("[macros]\n", 1)[1].strip().splitlines()
        macro_keys = [line.split(" = ", 1)[0] for line in macro_section]
        self.assertEqual(macro_keys, ['"a.b"', "dc", "ko", "vn", "z_key"])

        reparsed = config_store.parse_config_str(serialized)
        self.assertEqual(reparsed, cfg)

    def test_save_config_atomic_creates_dirs_and_leaves_no_temp_files(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / "nested" / "dir" / "config.toml"
            cfg = config_store.DaemonConfig(
                default_profile="auto-en",
                restore_double_tone_undo=True,
                macros={"ko": "không", "tks": "cảm ơn"},
            )
            saved_path = config_store.save_config_atomic(cfg, target)
            self.assertEqual(saved_path, target)
            self.assertEqual(sorted(p.name for p in target.parent.iterdir()), ["config.toml"])
            self.assertEqual(config_store.load_config(target), cfg)

            cfg.macros["vn"] = "Việt Nam"
            config_store.save_config_atomic(cfg, target)
            self.assertEqual(sorted(p.name for p in target.parent.iterdir()), ["config.toml"])
            self.assertEqual(config_store.load_config(target), cfg)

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
    def test_style_css_parses_without_errors_or_warnings(self) -> None:
        import gi

        gi.require_version("Gtk", "4.0")
        from gi.repository import Gtk

        errors: list[str] = []
        provider = Gtk.CssProvider()
        provider.connect(
            "parsing-error",
            lambda _prov, section, err: errors.append(
                f"{section.to_string()}: {err.message}"
            ),
        )
        provider.load_from_path(str(GUI_DIR / "style.css"))
        self.assertEqual(errors, [])

    def test_gui_builds_all_pages_and_syncs_state(self) -> None:
        import gi

        gi.require_version("Gtk", "4.0")
        gi.require_version("Adw", "1")
        from gi.repository import Adw

        import wayland_vinput_gui

        self.assertEqual(
            wayland_vinput_gui.format_macro_preview("ko", "không"),
            "ko → không · Ko → Không · KO → KHÔNG",
        )

        Adw.init()
        with tempfile.TemporaryDirectory() as tmp:
            cfg_path = Path(tmp) / "config.toml"
            sock_path = Path(tmp) / "offline.sock"
            win = wayland_vinput_gui.VinputWindow(
                application=None,
                config_path=cfg_path,
                socket_path=sock_path,
                connect_ipc=False,
            )
            try:
                for page_id in ("general", "profiles", "macros", "sandbox"):
                    self.assertTrue(win.select_page(page_id))
                    self.assertEqual(win.stack.get_visible_child_name(), page_id)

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
                        }
                    )
                    self.assertEqual(win.sidebar_mode_btn.get_label(), "VI")
                    self.assertEqual(win.hero_title.get_label(), "Vietnamese · Telex")
                    self.assertIn("helium", win.hero_subtitle.get_label())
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
                        }
                    )
                    self.assertEqual(win.sidebar_mode_btn.get_label(), "EN")
                    self.assertEqual(
                        win.hero_title.get_label(), "English · Passthrough"
                    )
                    self.assertTrue(win.strict_undo_row.get_active())
                    mock_send.assert_not_called()

                win.macro_trigger_entry.set_text("ko")
                win.macro_replacement_entry.set_text("không")
                win._on_add_macro_clicked(None)
                win.macro_trigger_entry.set_text("rd")
                win.macro_replacement_entry.set_text("R&D <vi>")
                win._on_add_macro_clicked(None)
                saved = config_store.load_config(cfg_path)
                self.assertEqual(saved.macros, {"ko": "không", "rd": "R&D <vi>"})

                win._profile_entries["standard-vi"].set_text("app&name")
                win._on_add_profile_pattern("standard-vi")
                saved_after_profile = config_store.load_config(cfg_path)
                self.assertIn("app&name", saved_after_profile.standard_vi_apps)
            finally:
                win.destroy()

    def test_run_simulate_executes_vinput_binary(self) -> None:
        debug_bin = REPO_ROOT / "target" / "debug" / "wayland-vinput"
        release_bin = REPO_ROOT / "target" / "release" / "wayland-vinput"
        binary = str(release_bin) if release_bin.is_file() else str(debug_bin)
        if not Path(binary).is_file():
            self.skipTest("wayland-vinput binary not built yet")
        output = config_store.run_simulate("nhungw loook turrn ", binary=binary)
        self.assertIn("final: nhưng look turn ", output)


if __name__ == "__main__":
    unittest.main()
