from __future__ import annotations

import json
import os
from pathlib import Path
import socket

MAX_LINE_BYTES = 65536


class IpcError(OSError):
    pass


def default_socket_path() -> Path:
    raw = os.environ.get("WAYLAND_VINPUT_SOCKET")
    if raw:
        return Path(raw)
    runtime_dir = os.environ.get("XDG_RUNTIME_DIR")
    if runtime_dir:
        return Path(runtime_dir) / "wayland-vinput.sock"
    return Path(f"/tmp/wayland-vinput-{os.geteuid()}.sock")


def _read_json_line(sock: socket.socket, buf: bytearray) -> dict:
    while True:
        newline_idx = buf.find(b"\n")
        if newline_idx != -1:
            raw_line = bytes(buf[:newline_idx])
            del buf[: newline_idx + 1]
            try:
                decoded = raw_line.decode("utf-8").strip()
                parsed = json.loads(decoded)
            except (UnicodeDecodeError, json.JSONDecodeError) as err:
                raise IpcError(f"malformed IPC JSON line: {err}") from err
            if not isinstance(parsed, dict):
                raise IpcError("IPC JSON reply must be an object")
            return parsed

        if len(buf) > MAX_LINE_BYTES:
            raise IpcError("IPC response line exceeded maximum size")

        chunk = sock.recv(4096)
        if not chunk:
            raise IpcError("IPC socket closed unexpectedly")
        buf.extend(chunk)


def fetch_status(
    socket_path: Path | None = None,
    timeout: float = 2.0,
) -> dict:
    target = socket_path if socket_path is not None else default_socket_path()
    buf = bytearray()
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(timeout)
        sock.connect(str(target))
        return _read_json_line(sock, buf)


def _encode_command(cmd: dict) -> bytes:
    return (json.dumps(cmd, separators=(",", ":")) + "\n").encode("utf-8")


def send_command(
    cmd: dict,
    socket_path: Path | None = None,
    timeout: float = 2.0,
) -> dict:
    target = socket_path if socket_path is not None else default_socket_path()
    payload = _encode_command(cmd)
    buf = bytearray()
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(timeout)
        sock.connect(str(target))
        _read_json_line(sock, buf)
        sock.sendall(payload)
        return _read_json_line(sock, buf)


class AsyncSocketWatcher:
    def __init__(self, socket_path: Path | None = None) -> None:
        self.socket_path: Path = (
            socket_path if socket_path is not None else default_socket_path()
        )
        self._sock: socket.socket | None = None
        self._buf = bytearray()

    def connect(self) -> bool:
        self.close()
        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            sock.settimeout(0.5)
            sock.connect(str(self.socket_path))
            sock.setblocking(False)
        except OSError:
            sock.close()
            return False
        self._sock = sock
        return True

    def fileno(self) -> int | None:
        if self._sock is None:
            return None
        fd = self._sock.fileno()
        return fd if fd >= 0 else None

    def drain_events(self) -> tuple[list[dict], bool]:
        if self._sock is None:
            return ([], False)

        alive = True
        while True:
            try:
                chunk = self._sock.recv(4096)
            except BlockingIOError:
                break
            except InterruptedError:
                continue
            except OSError:
                alive = False
                break

            if not chunk:
                alive = False
                break

            self._buf.extend(chunk)
            if len(self._buf) > MAX_LINE_BYTES and b"\n" not in self._buf:
                alive = False
                break

        events: list[dict] = []
        while True:
            newline_idx = self._buf.find(b"\n")
            if newline_idx == -1:
                break
            raw_line = bytes(self._buf[:newline_idx])
            del self._buf[: newline_idx + 1]
            try:
                text = raw_line.decode("utf-8").strip()
            except UnicodeDecodeError:
                continue
            if not text:
                continue
            try:
                parsed = json.loads(text)
            except json.JSONDecodeError:
                continue
            if isinstance(parsed, dict):
                events.append(parsed)

        if not alive:
            self.close()

        return (events, alive)

    def close(self) -> None:
        if self._sock is not None:
            try:
                self._sock.close()
            except OSError:
                pass
            self._sock = None
        self._buf.clear()


class HotkeyCaptureLease:
    def __init__(self, socket_path: Path | None = None) -> None:
        self.socket_path: Path = (
            socket_path if socket_path is not None else default_socket_path()
        )
        self._sock: socket.socket | None = None

    @property
    def is_active(self) -> bool:
        return self._sock is not None

    def acquire(
        self,
        socket_path: Path | None = None,
        timeout: float = 1.0,
    ) -> bool:
        self.release()
        target = socket_path if socket_path is not None else self.socket_path
        payload = _encode_command({"cmd": "set_hotkey_capture", "active": True})
        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        buf = bytearray()
        try:
            sock.settimeout(timeout)
            sock.connect(str(target))
            _read_json_line(sock, buf)
            sock.sendall(payload)
            reply = _read_json_line(sock, buf)
            if reply.get("ok") is False:
                sock.close()
                return False
        except OSError:
            try:
                sock.close()
            except OSError:
                pass
            return False
        self._sock = sock
        return True

    def release(self) -> None:
        if self._sock is None:
            return
        sock = self._sock
        self._sock = None
        payload = _encode_command({"cmd": "set_hotkey_capture", "active": False})
        try:
            sock.settimeout(0.5)
            sock.sendall(payload)
        except OSError:
            pass
        finally:
            try:
                sock.close()
            except OSError:
                pass
