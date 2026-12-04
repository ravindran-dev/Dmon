#!/usr/bin/env python3
"""Smooth SwayFX window & workspace fades via direct Sway IPC.

Uses the native SWAYSOCK binary protocol (no subprocess per frame), quartic
ease-out, progress taken from the clock:
  - window::new      0.35 -> target opacity over 180 ms
  - workspace::focus 0.55 -> target opacity for its windows over 150 ms
Disabled in power-saver.
"""
import fcntl
import json
import os
import socket
import struct
import sys
import threading
import time

RUN = os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")
LOCK_PATH = f"{RUN}/sway-animations.lock"

MAGIC = b"i3-ipc"
HDR = struct.Struct("<6sII")
IPC_COMMAND = 0
IPC_SUBSCRIBE = 2


def _ipc_send(sock, msg_type, payload):
    data = payload.encode("utf-8") if isinstance(payload, str) else payload
    sock.sendall(HDR.pack(MAGIC, len(data), msg_type) + data)


def _ipc_recv(sock):
    hdr = b""
    while len(hdr) < HDR.size:
        chunk = sock.recv(HDR.size - len(hdr))
        if not chunk:
            raise EOFError
        hdr += chunk
    _magic, length, msg_type = HDR.unpack(hdr)
    body = b""
    while len(body) < length:
        chunk = sock.recv(length - len(body))
        if not chunk:
            raise EOFError
        body += chunk
    return msg_type, json.loads(body.decode("utf-8", "replace"))


class SwayCmd:
    def __init__(self, sock_path):
        self.sock_path = sock_path
        self.lock = threading.Lock()
        self.sock = None

    def run(self, cmd):
        with self.lock:
            for _ in range(2):
                try:
                    if self.sock is None:
                        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                        self.sock.connect(self.sock_path)
                    _ipc_send(self.sock, IPC_COMMAND, cmd)
                    _ipc_recv(self.sock)
                    return
                except OSError:
                    try:
                        if self.sock:
                            self.sock.close()
                    except OSError:
                        pass
                    self.sock = None


def _target_opacity(con):
    app = (con.get("app_id") or "").lower()
    title = con.get("name") or ""
    if app == "firefox":
        return 0.82
    if app == "kitty" and title in ("btop", "Calendar", "fastfetch-popup"):
        return 0.94
    return 1.0


def _containers_in(node):
    out = []
    stack = [node]
    while stack:
        n = stack.pop()
        if n.get("type") in ("con", "floating_con") and n.get("id") and (n.get("nodes") == [] and n.get("floating_nodes") == []):
            out.append(n)
        else:
            stack.extend(n.get("nodes", []) + n.get("floating_nodes", []))
    return out


_active_gen = {}
_gen_lock = threading.Lock()


def _animate(ipc, targets, start_op, duration, steps):
    """targets: list of (con_id, target_opacity) with quintic ease-out."""
    if not targets:
        return
    with _gen_lock:
        gen_ids = {}
        for cid, _t in targets:
            g = _active_gen.get(cid, 0) + 1
            _active_gen[cid] = g
            gen_ids[cid] = g

    frame = duration / steps
    t0 = time.monotonic()
    while True:
        # progress follows the clock, so a slow frame skips ahead instead of
        # stretching the animation
        t = min(1.0, (time.monotonic() - t0) / duration)
        e = 1.0 - (1.0 - t) ** 4
        cmds = []
        with _gen_lock:
            for cid, target in targets:
                if _active_gen.get(cid) != gen_ids[cid]:
                    continue
                op = min(target, start_op + (target - start_op) * e)
                cmds.append(f"[con_id={cid}] opacity {op:.3f}")
        if not cmds:
            return
        ipc.run("; ".join(cmds))
        if t >= 1.0:
            return
        time.sleep(frame)


def main():
    lock = open(LOCK_PATH, "w")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        return 0

    sock_path = os.environ.get("SWAYSOCK")
    if not sock_path:
        return 1

    ipc = SwayCmd(sock_path)

    while True:
        sub = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            sub.connect(sock_path)
            _ipc_send(sub, IPC_SUBSCRIBE, '["window","workspace"]')
            _ipc_recv(sub)
            while True:
                _mtype, ev = _ipc_recv(sub)
                if os.path.exists(f"{RUN}/graphite-saver"):
                    continue            # power-saver: no per-frame redraws
                change = ev.get("change")
                if change == "new" and isinstance(ev.get("container"), dict):
                    c = ev["container"]
                    if c.get("id"):
                        threading.Thread(
                            target=_animate,
                            args=(ipc, [(c["id"], _target_opacity(c))], 0.35, 0.18, 24),
                            daemon=True,
                        ).start()
                elif change == "focus" and isinstance(ev.get("current"), dict):
                    cons = _containers_in(ev["current"])
                    targets = [(c["id"], _target_opacity(c)) for c in cons]
                    if targets:
                        threading.Thread(
                            target=_animate,
                            args=(ipc, targets, 0.55, 0.15, 20),
                            daemon=True,
                        ).start()
        except (OSError, EOFError, ValueError):
            try:
                sub.close()
            except OSError:
                pass
            time.sleep(1)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        pass
