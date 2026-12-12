"""Show the Dmon Launch toast (bottom-right loading/ready indicator) for apps and actions."""
from __future__ import annotations

import json
import os
from pathlib import Path
import re
import shutil
import subprocess

RUNNER = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "sway" / "dmon-run.sh"
_GENERIC_WORDS = {"app", "application", "browser", "desktop", "for", "new", "open", "system", "the", "web"}


def _window_snapshot() -> tuple[str, int] | None:
    """Return existing container IDs and the focused container before launch."""
    if not os.environ.get("WAYLAND_DISPLAY") or not shutil.which("swaymsg"):
        return None
    try:
        out = subprocess.check_output(["swaymsg", "-t", "get_tree"], stderr=subprocess.DEVNULL, text=True, timeout=0.25)
        tree = json.loads(out)
    except (OSError, subprocess.SubprocessError, ValueError):
        return None
    ids = []
    focused = 0
    stack = [tree]
    while stack:
        node = stack.pop()
        if node.get("type") in ("con", "floating_con") and node.get("id") is not None:
            ids.append(str(node["id"]))
            if node.get("focused"):
                focused = node["id"]
        stack.extend(node.get("nodes") or ())
        stack.extend(node.get("floating_nodes") or ())
    return ",".join(ids), focused


def _spawn_toast(
    name: str,
    *,
    icon: str = "",
    match: str = "",
    pid: int = 0,
    sub: str = "Opening",
    done: str = "Ready",
    timeout: float = 30.0,
    delay: float = 0.0,
    before_ids: str | None = None,
    single_instance_id: str = "",
) -> subprocess.Popen | None:
    """Show the launch toast, detached. Never raises."""
    try:
        if not RUNNER.is_file() or not os.environ.get("WAYLAND_DISPLAY"):
            return None
        before_focus = None
        if before_ids is None and pid <= 0 and (snapshot := _window_snapshot()) is not None:
            before_ids, before_focus = snapshot
        argv = [
            str(RUNNER), "launch-toast",
            "--icon", icon or "",
            "--match", match or "",
            "--sub", sub,
            "--done", done,
            "--timeout", str(timeout),
        ]
        if before_ids is not None:
            argv += ["--before-ids", before_ids]
        if before_focus is not None:
            argv += ["--before-focus", str(before_focus)]
        if single_instance_id:
            argv += ["--single-instance-id", single_instance_id]
            delay = max(delay, 0.15)
        if pid > 0:
            argv += ["--pid", str(pid)]
        if delay > 0:
            argv += ["--delay", str(delay)]
        argv += ["--", name]
        return subprocess.Popen(
            argv,
            start_new_session=True,
            close_fds=True,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    except Exception:
        return None


def _tokens_for_app(app_info) -> str:
    tokens: set[str] = set()
    app_id = (app_info.get_id() or "").removesuffix(".desktop")
    if app_id:
        tokens.add(app_id.split(".")[-1] if app_id.count(".") >= 2 else app_id)
        tokens.add(app_id)
    wm = getattr(app_info, "get_startup_wm_class", lambda: None)()
    if wm:
        tokens.add(wm)
    exe = app_info.get_executable() or ""
    if exe:
        tokens.add(Path(exe).name)
        resolved = shutil.which(exe) or exe
        try:
            target = Path(resolved).resolve()
            tokens.add(target.name)
            tokens.add(target.stem)
            if target.stem.endswith("-launcher"):
                tokens.add(target.stem.removesuffix("-launcher"))
        except OSError:
            pass
    cmd = getattr(app_info, "get_commandline", lambda: None)() or ""
    for m in re.finditer(r"--(?:class|app-id)=([^\s\"']+)", cmd):
        tokens.add(m.group(1))
    for field in (app_info.get_name() or "", getattr(app_info, "get_display_name", lambda: "")() or ""):
        if field:
            tokens.add(field)
            for word in re.findall(r"[A-Za-z0-9_-]{3,}", field):
                if word.lower() not in _GENERIC_WORDS:
                    tokens.add(word)
    return ",".join(sorted(t for t in tokens if t and len(t) >= 3))


def announce(app_info, *, delay: float = 0.0) -> None:
    """app_info: a Gio.AppInfo. Never raises - the toast is only decoration."""
    try:
        app_id = (app_info.get_id() or "").removesuffix(".desktop")
        icon = app_info.get_icon()
        single_instance = getattr(app_info, "get_boolean", lambda _key: False)("X-Dmon-SingleInstance")
        _spawn_toast(
            app_info.get_display_name() or app_id or "Application",
            icon=(icon.to_string() if icon else ""),
            match=_tokens_for_app(app_info),
            delay=delay,
            single_instance_id=app_id if single_instance is True else "",
        )
    except Exception:
        pass


def announce_cmd(name: str, *, icon: str = "", match: str = "", pid: int = 0, delay: float = 0.0) -> None:
    """Show the loader for a command or tool that opens a window."""
    _spawn_toast(name, icon=icon, match=match, pid=pid, sub="Opening", done="Ready", delay=delay)


def announce_action(
    name: str,
    *,
    icon: str = "system-run-symbolic",
    pid: int = 0,
    sub: str = "Working",
    done: str = "Done",
    timeout: float = 30.0,
    delay: float = 0.12,
) -> None:
    """Show a loader for a background command/action tracked by process ID."""
    if pid <= 0:
        return
    _spawn_toast(name, icon=icon, match="", pid=pid, sub=sub, done=done, timeout=timeout, delay=delay)


def announce_uri(target: str, label: str = "", *, delay: float = 0.0) -> None:
    """Show the loader when opening a file, folder, or URL with its default handler."""
    try:
        from gi.repository import Gio
        handler = None
        if "://" in target and not target.startswith("file://"):
            scheme = target.split("://", 1)[0]
            handler = Gio.AppInfo.get_default_for_uri_scheme(scheme)
            fallback_name = label or target.split("://", 1)[1].split("/", 1)[0] or "Link"
            fallback_icon = "web-browser"
        else:
            path = Path(target.removeprefix("file://"))
            if path.is_dir():
                handler = Gio.AppInfo.get_default_for_type("inode/directory", False)
            else:
                ctype, _ = Gio.content_type_guess(str(path), None)
                if ctype:
                    handler = Gio.AppInfo.get_default_for_type(ctype, False)
            fallback_name = label or path.name or "File"
            fallback_icon = "folder" if path.is_dir() else "text-x-generic"
        if handler is not None:
            icon = handler.get_icon()
            _spawn_toast(
                label or handler.get_display_name() or fallback_name,
                icon=(icon.to_string() if icon else fallback_icon),
                match=_tokens_for_app(handler),
                delay=delay,
            )
        else:
            _spawn_toast(fallback_name, icon=fallback_icon, match=fallback_name, delay=delay)
    except Exception:
        pass
