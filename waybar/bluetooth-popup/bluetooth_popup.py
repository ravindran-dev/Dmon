#!/usr/bin/env python3
"""Entry point: toggles the Bluetooth popup (2nd click/invocation closes it).
Mirrors wifi_popup.py's structure, including its hard-won shutdown fix - see
the comment on quit_app() below before touching the close sequence."""
import fcntl
import os
import signal
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import warm  # noqa: E402  (warm-start, see warm.py)

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import Gtk, GLib

import bluetooth
import ui

LOCK_PATH = os.path.join(warm.RUN, "bluetooth-popup.lock")
PID_PATH = os.path.join(warm.RUN, "bluetooth-popup.pid")


def _close_wofi_prompt():
    try:
        # timeout=: see the matching comment in wifi_popup.py - `pkill -f`
        # confirmed live to sometimes take far longer than expected to
        # return on this system, which without a timeout could block this
        # popup from ever opening.
        __import__("threading").Thread(  # background + reaped (warm popups re-exec, never exit)
            target=subprocess.run, daemon=True,
            args=(["pkill", "-u", os.environ.get("USER", ""), "-f", "wofi.*--prompt"],),
            kwargs={"stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}).start()
    except (FileNotFoundError, subprocess.TimeoutExpired):
        pass


def main():
    existing = warm.active_pid(PID_PATH)
    if existing:
        os.kill(existing, signal.SIGUSR1)
        return

    _close_wofi_prompt()

    lock_fd = os.open(LOCK_PATH, os.O_CREAT | os.O_RDWR)
    try:
        fcntl.flock(lock_fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        return


    bt = bluetooth.Bluetooth()

    def quit_app():
        # NOT Gtk.main_quit(): confirmed live on the Wi-Fi popup (stack
        # trace showed 10 threads blocked in futex_do_wait) that Gtk.main()
        # can simply never return even after main_quit() succeeds - a
        # native D-Bus worker thread the loop/interpreter shutdown ends up
        # waiting on, for up to 2+ minutes. Do our own cleanup directly and
        # hard-exit instead; no GTK teardown needed since the whole process
        # is about to disappear regardless. Applied here from the start
        # rather than re-discovering the same bug independently.
        try:
            os.remove(PID_PATH)
        except FileNotFoundError:
            pass
        fcntl.flock(lock_fd, fcntl.LOCK_UN)
        os.close(lock_fd)
        warm.finish()

    popup = ui.BluetoothPopup(bt, on_closed=quit_app)

    def _on_sigusr1():
        popup.close_popup()
        return GLib.SOURCE_REMOVE

    # NOT signal.signal(): see wifi_popup.py for why (Gtk.main() blocks in
    # C; a plain Python signal handler would sit pending indefinitely).
    GLib.unix_signal_add(GLib.PRIORITY_HIGH, signal.SIGUSR1, _on_sigusr1)
    warm.present(popup, PID_PATH)

    Gtk.main()


if __name__ == "__main__":
    warm.serve_or_run(main)
