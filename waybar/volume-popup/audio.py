"""
PulseAudio/PipeWire volume control via pactl - same situation as
bluetooth.py had (no GI-introspectable binding like libnm exists for audio
on this system), so this shells out rather than pretending a native
binding is available. Signal-driven via `pactl subscribe` (confirmed live:
reliably emits "Event 'change' on sink #N" for every volume/mute change,
regardless of source - media keys, this popup, or any other app) instead
of polling.
"""
import os
import re
import subprocess

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import GLib, GObject

SINK = "@DEFAULT_SINK@"


class Audio(GObject.Object):
    __gsignals__ = {"changed": (GObject.SignalFlags.RUN_FIRST, None, ())}

    def __init__(self):
        super().__init__()
        self._subscribe_proc = None
        self._watch_id = None
        self._buf = bytearray()
        self._start_subscribe_watch()

    def _handle_subscribe_bytes(self, chunk):
        if not chunk:
            return False
        self._buf.extend(chunk)
        relevant = False
        while True:
            nl = self._buf.find(b"\n")
            if nl < 0:
                break
            line = self._buf[:nl].decode("utf-8", errors="replace")
            del self._buf[:nl + 1]
            if "on sink #" in line or "on server" in line:   # not sink-inputs
                relevant = True
        if relevant:
            self.emit("changed")
        return True

    def _start_subscribe_watch(self):
        try:
            self._subscribe_proc = subprocess.Popen(
                ["pactl", "subscribe"],
                stdout=subprocess.PIPE, bufsize=0,
            )
        except FileNotFoundError:
            return

        fd = self._subscribe_proc.stdout.fileno()
        os.set_blocking(fd, False)

        def _on_data(_source, condition):
            eof = False
            while True:
                try:
                    chunk = os.read(fd, 4096)
                except BlockingIOError:
                    break
                except OSError:
                    eof = True
                    break
                if not chunk:
                    eof = True
                    break
                self._handle_subscribe_bytes(chunk)
            if eof or (condition & (GLib.IO_HUP | GLib.IO_ERR)):
                self._watch_id = None
                return False
            return True

        self._watch_id = GLib.io_add_watch(
            fd, GLib.IO_IN | GLib.IO_HUP | GLib.IO_ERR, _on_data
        )

    def stop(self):
        if self._watch_id is not None:
            GLib.source_remove(self._watch_id)
            self._watch_id = None
        if self._subscribe_proc is not None:
            self._subscribe_proc.terminate()
            try:
                self._subscribe_proc.wait(timeout=1)
            except subprocess.TimeoutExpired:
                self._subscribe_proc.kill()
            if self._subscribe_proc.stdout is not None:
                try:
                    self._subscribe_proc.stdout.close()
                except OSError:
                    pass
            self._subscribe_proc = None

    # ---- state -----------------------------------------------------

    def get_volume(self):
        """0-100, read from the first channel - this system's sinks aren't
        independently panned, all channels track together in practice."""
        try:
            out = subprocess.run(
                ["pactl", "get-sink-volume", SINK],
                capture_output=True, text=True, timeout=5, check=True,
            ).stdout
            m = re.search(r"(\d+)%", out)
            return int(m.group(1)) if m else 0
        except Exception:
            return 0

    def is_muted(self):
        try:
            out = subprocess.run(
                ["pactl", "get-sink-mute", SINK],
                capture_output=True, text=True, timeout=5, check=True,
            ).stdout
            return "yes" in out
        except Exception:
            return False

    # ---- actions -----------------------------------------------------
    # Synchronous, deliberately: a slider needs to feel instant as it's
    # dragged, and `pactl set-sink-volume` is a fast local call (no network,
    # no slow hardware negotiation like the hotspot's nmcli calls) - the
    # async-with-callback pattern used elsewhere in these popups exists to
    # keep the UI thread free during genuinely slow operations, which this
    # isn't.

    def set_volume(self, pct):
        pct = max(0, min(100, int(pct)))
        subprocess.run(["pactl", "set-sink-volume", SINK, f"{pct}%"],
                        capture_output=True, timeout=5)

    def set_muted(self, muted):
        subprocess.run(["pactl", "set-sink-mute", SINK, "1" if muted else "0"],
                        capture_output=True, timeout=5)

    def toggle_mute(self):
        subprocess.run(["pactl", "set-sink-mute", SINK, "toggle"],
                        capture_output=True, timeout=5)
