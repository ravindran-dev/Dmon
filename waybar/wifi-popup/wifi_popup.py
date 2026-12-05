#!/usr/bin/env python3
"""Entry point: toggles the Wi-Fi popup (2nd click/invocation closes it),
matching waybar's usual click-to-toggle module behavior."""
import fcntl
import os
import signal
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import Gtk, GLib

import network
import warm
import ui

LOCK_PATH = os.path.join(warm.RUN, "wifi-popup.lock")
PID_PATH = os.path.join(warm.RUN, "wifi-popup.pid")


def _close_wofi_prompt():
    try:
        # timeout=: confirmed live on this system that `pkill -f <pattern>`
        # can take far longer than expected to return (isolated the exact
        # same call hanging well past 10s, both here and independently in
        # sway's own exec_always) - `-f` has to read and regex-match every
        # process's full cmdline, and with this many heavyweight processes
        # running (browser content processes, several JVMs, ...) that scan
        # isn't as cheap as it looks. Without a timeout this could block
        # the popup from ever opening; with one, worst case is just a stale
        # wofi window staying open an extra moment.
        __import__("threading").Thread(  # background + reaped (warm popups re-exec, never exit)
            target=subprocess.run, daemon=True,
            args=(["pkill", "-u", os.environ.get("USER", ""), "-f", "wofi.*--prompt"],),
            kwargs={"stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}).start()
    except (FileNotFoundError, subprocess.TimeoutExpired):
        pass


def main():
    existing = warm.active_pid(PID_PATH)
    if existing:
        # Second click: ask the running instance to close itself and exit -
        # matches the old wofi script's "invoke again to dismiss" behavior.
        os.kill(existing, signal.SIGUSR1)
        return

    _close_wofi_prompt()

    lock_fd = os.open(LOCK_PATH, os.O_CREAT | os.O_RDWR)
    try:
        fcntl.flock(lock_fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        return  # another instance won the race


    net = network.Network()

    def quit_app():
        # NOT Gtk.main_quit(): confirmed live (repeatedly, with a stack
        # trace showing 10 threads blocked in futex_do_wait) that Gtk.main()
        # can simply never return even after main_quit() succeeds - some
        # libnm/GDBus-internal native worker thread that the GLib main loop
        # or Python's interpreter shutdown ends up waiting on. Observed
        # hangs ranged from a few seconds to 2+ minutes. This is the single
        # callback every close path (Escape, click-outside, selecting a
        # network, the SIGUSR1 second-click toggle) already funnels through
        # via popup.close_popup() -> on_closed - fixing it once here covers
        # all of them, rather than special-casing the signal path alone.
        try:
            os.remove(PID_PATH)
        except FileNotFoundError:
            pass
        fcntl.flock(lock_fd, fcntl.LOCK_UN)
        os.close(lock_fd)
        warm.finish()

    popup = ui.WifiPopup(net, on_closed=quit_app)

    def _on_sigusr1():
        popup.close_popup()
        return GLib.SOURCE_REMOVE

    # NOT signal.signal(): CPython only runs those handlers between bytecode
    # instructions, and Gtk.main() blocks in C - the signal would sit pending
    # until some unrelated Python callback fired (observed as zombie instances
    # whose window was gone but whose process never exited). unix_signal_add
    # registers it as a GLib main-loop source, so it fires immediately.
    GLib.unix_signal_add(GLib.PRIORITY_HIGH, signal.SIGUSR1, _on_sigusr1)
    warm.present(popup, PID_PATH)

    Gtk.main()


if __name__ == "__main__":
    warm.serve_or_run(main)
