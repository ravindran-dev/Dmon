#!/usr/bin/env python3
"""Show Dmon loaders for accessible file-operation windows."""

import fcntl
import json
import os
from pathlib import Path
import signal
import sys

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, Gio, GLib  # noqa: E402

data = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share") / "dmon"
sys.path[:0] = [str(data / "lib"), str(Path(__file__).resolve().parents[1] / "core/lib")]
from dmon_progress import Progress  # noqa: E402

ARCHIVE_APPS = {"archive manager", "file-roller", "org.gnome.fileroller", "ark", "org.kde.ark",
                "xarchiver", "engrampa"}
ARCHIVE_ACTIONS = ("extract", "compress", "progress", "add files", "adding files", "create archive", "creating archive")


def operation(app, name):
    app, name = (app or "").casefold(), (name or "").casefold()
    if app == "thunar" and name == "file operation progress":
        return "File operations", "Thunar", "system-file-manager-symbolic"
    if app in ARCHIVE_APPS and any(part in name for part in ARCHIVE_ACTIONS):
        return "Archive operation", "Working on archive", "package-x-generic-symbolic"
    return None


def progress_bars(window):
    values = []
    pending = [window]
    for _ in range(160):
        if not pending:
            break
        widget = pending.pop()
        if widget.get_role() == Atspi.Role.PROGRESS_BAR:
            value = widget.get_value_iface()
            if value is not None:
                minimum, maximum = value.get_minimum_value(), value.get_maximum_value()
                current = value.get_current_value()
                values.append((current - minimum) / (maximum - minimum) if maximum > minimum else None)
        else:
            for index in range(min(widget.get_child_count(), 32)):
                child = widget.get_child_at_index(index)
                if child is not None:
                    pending.append(child)
    return values


class FileOperations:
    def __init__(self):
        self.jobs = {}
        self.timer = 0
        self.archive_scans = set()
        self.listener = Atspi.EventListener.new(self.on_event)

    def open_window(self, window, target=None):
        if window in self.jobs:
            return
        try:
            if target is None:
                app = window.get_application()
                target = operation(app.get_name(), window.get_name()) if app is not None else None
            if target is None:
                return
            title, subtitle, icon = target
            self.jobs[window] = Progress(title, subtitle, icon=icon)
            if not self.timer:
                self.timer = GLib.timeout_add(350, self.refresh)
        except GLib.Error:
            return

    def on_event(self, event):
        if event.type == "window:destroy":
            job = self.jobs.pop(event.source, None)
            if job is not None:
                job.close()
        else:
            self.open_window(event.source)

    def on_sway_window(self, stream, result):
        try:
            line, _ = stream.read_line_finish_utf8(result)
        except GLib.Error:
            return
        if line is None:
            return
        try:
            event = json.loads(line)
            window = event.get("container") or {}
            pid = window.get("pid")
            app_id = window.get("app_id") or ""
            target = operation(app_id, window.get("name")) if app_id.casefold() in ARCHIVE_APPS else None
            if event.get("change") in {"new", "title", "focus"} and pid and target and pid not in self.archive_scans:
                self.archive_scans.add(pid)
                GLib.timeout_add(140, self.find_archive_window, pid, target)
        except (AttributeError, ValueError):
            pass
        stream.read_line_async(GLib.PRIORITY_DEFAULT, None, self.on_sway_window)

    def find_archive_window(self, pid, target):
        self.archive_scans.discard(pid)
        desktop = Atspi.get_desktop(0)
        for index in range(desktop.get_child_count()):
            try:
                app = desktop.get_child_at_index(index)
                if app is None or app.get_process_id() != pid:
                    continue
                for child_index in range(app.get_child_count()):
                    window = app.get_child_at_index(child_index)
                    if window is not None:
                        self.open_window(window, target)
            except GLib.Error:
                continue
        return GLib.SOURCE_REMOVE

    def refresh(self):
        for window, job in list(self.jobs.items()):
            try:
                if window.get_state_set().contains(Atspi.StateType.DEFUNCT):
                    raise LookupError
                values = progress_bars(window)
            except (GLib.Error, LookupError):
                self.jobs.pop(window).close()
                continue
            if not values:
                continue
            fraction = values[0] if len(values) == 1 else None
            message = f"{len(values)} operations" if len(values) > 1 else job.subtitle
            job.update(fraction if fraction and 0 < fraction <= 1 else None, message)
        if self.jobs:
            return GLib.SOURCE_CONTINUE
        self.timer = 0
        return GLib.SOURCE_REMOVE

    def run(self):
        events = ("window:create", "window:activate", "window:destroy")
        for event in events:
            self.listener.register(event)
        desktop = Atspi.get_desktop(0)
        for index in range(desktop.get_child_count()):
            try:
                app = desktop.get_child_at_index(index)
                for child_index in range(app.get_child_count() if app is not None else 0):
                    window = app.get_child_at_index(child_index)
                    if window is not None:
                        self.open_window(window)
            except GLib.Error:
                continue
        # Some GTK 4 archives map their progress window without AT-SPI window events.
        try:
            sway = Gio.Subprocess.new(["swaymsg", "-m", "-t", "subscribe", '["window"]'],
                                      Gio.SubprocessFlags.STDOUT_PIPE | Gio.SubprocessFlags.STDERR_SILENCE)
            stream = Gio.DataInputStream.new(sway.get_stdout_pipe())
            stream.read_line_async(GLib.PRIORITY_DEFAULT, None, self.on_sway_window)
        except GLib.Error:
            sway = None
        loop = GLib.MainLoop()
        GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGTERM, lambda: (loop.quit(), False)[1])
        try:
            loop.run()
        finally:
            if sway is not None:
                sway.force_exit()
            for event in events:
                self.listener.deregister(event)
            for job in self.jobs.values():
                job.close()


def main():
    runtime = os.environ.get("XDG_RUNTIME_DIR")
    if not runtime or not os.environ.get("WAYLAND_DISPLAY"):
        return
    with (Path(runtime) / "dmon-file-progress.lock").open("w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return
        if Atspi.init() in (0, 1):
            Atspi.set_timeout(500, 1000)
            FileOperations().run()


if __name__ == "__main__":
    main()
