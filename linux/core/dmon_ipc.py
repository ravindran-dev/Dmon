"""Dmon Core IPC, API 1 - protocol constants and a small synchronous client.

Transport: a Unix stream socket at $XDG_RUNTIME_DIR/dmon/core.sock (directory
mode 0700; the server also checks SO_PEERCRED and refuses other users).
Framing: one JSON object per line (UTF-8, "\\n" terminated).

    request   {"id": 1, "method": "theme.get", "params": {}}
    response  {"id": 1, "result": {...}}
              {"id": 1, "error": {"code": -32601, "message": "unknown method"}}
    event     {"event": "theme.changed", "data": {...}}   (after events.subscribe)

The full contract is docs/sdk/ipc.md and schemas/ipc-v1.json.

    from dmon_ipc import Client
    with Client() as c:
        print(c.call("theme.get"))
        for ev in c.subscribe(["theme"]):
            print(ev)
"""
from __future__ import annotations

import json
import os
import socket
from pathlib import Path
from typing import Iterator

API_VERSION = "1.0"
API_MAJOR = 1

# JSON-RPC style error codes
PARSE_ERROR = -32700
INVALID_REQUEST = -32600
METHOD_NOT_FOUND = -32601
INVALID_PARAMS = -32602
INTERNAL_ERROR = -32603
PERMISSION_DENIED = -32001
UNAVAILABLE = -32002          # e.g. sway not running

TOPICS = ("theme", "config", "sway.workspace", "sway.window", "sway.output", "task")

# Permission scopes an extension may declare (enforced for token-bearing
# clients; see docs/sdk/extensions.md for what this does and does not protect).
SCOPES = {
    "theme.read": "read the active theme and theme list",
    "theme.write": "switch the desktop theme",
    "config.read": "read ~/.config/dmon/config.toml",
    "sway.read": "read workspaces, outputs and windows",
    "sway.command": "run sway commands (move, focus, exec, ...)",
    "system.read": "read battery, power profile and host status",
    "notify": "show desktop notifications",
    "task": "report progress to Dmon Pulse",
    "events": "subscribe to desktop events",
}


def socket_path() -> Path:
    env = os.environ.get("DMON_CORE_SOCKET")
    if env:
        return Path(env)
    runtime = os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{os.getuid()}"
    return Path(runtime) / "dmon" / "core.sock"


class IPCError(Exception):
    def __init__(self, code: int, message: str, data=None):
        super().__init__(f"{message} ({code})")
        self.code, self.message, self.data = code, message, data


class Client:
    """Blocking client. One request at a time; events only after subscribe()."""

    def __init__(self, path: str | os.PathLike | None = None, timeout: float | None = 5.0,
                 token: str | None = None):
        self.path = Path(path) if path else socket_path()
        self.timeout = timeout
        self.token = token if token is not None else os.environ.get("DMON_CORE_TOKEN")
        self._sock: socket.socket | None = None
        self._buf = b""
        self._next = 1

    def __enter__(self) -> "Client":
        self.connect()
        return self

    def __exit__(self, *exc) -> None:
        self.close()

    def connect(self) -> None:
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.settimeout(self.timeout)
        try:
            s.connect(str(self.path))
        except OSError as e:
            s.close()
            raise IPCError(UNAVAILABLE, f"dmon-core is not running at {self.path} ({e.strerror})") from e
        self._sock = s

    def close(self) -> None:
        if self._sock:
            self._sock.close()
            self._sock = None

    def _send(self, obj: dict) -> None:
        assert self._sock, "not connected"
        self._sock.sendall(json.dumps(obj, separators=(",", ":")).encode() + b"\n")

    def _recv(self) -> dict:
        assert self._sock, "not connected"
        while b"\n" not in self._buf:
            chunk = self._sock.recv(65536)
            if not chunk:
                raise IPCError(UNAVAILABLE, "dmon-core closed the connection")
            self._buf += chunk
        line, self._buf = self._buf.split(b"\n", 1)
        return json.loads(line)

    def call(self, method: str, params: dict | None = None):
        req = {"id": self._next, "method": method, "params": params or {}}
        if self.token:
            req["token"] = self.token
        self._next += 1
        self._send(req)
        while True:
            msg = self._recv()
            if "event" in msg:          # an event raced ahead of our reply
                continue
            if msg.get("id") != req["id"]:
                continue
            if "error" in msg:
                e = msg["error"]
                raise IPCError(e.get("code", INTERNAL_ERROR), e.get("message", "error"), e.get("data"))
            return msg.get("result")

    def subscribe(self, topics: list[str]) -> Iterator[dict]:
        self.call("events.subscribe", {"topics": topics})
        assert self._sock
        self._sock.settimeout(None)
        while True:
            msg = self._recv()
            if "event" in msg:
                yield msg
