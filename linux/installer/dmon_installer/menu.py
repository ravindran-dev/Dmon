"""Arrow-key menu in the archinstall style, standard library only.

Up/Down (or j/k) move the highlight, Enter selects, "/" searches, and typing an
item's number jumps to it. Without a real terminal the caller uses line input.
"""
from __future__ import annotations

import os
import select as _select
import shutil
import sys
import termios
import tty

BAR, DIM, OFF = "\033[7;38;2;184;245;61m", "\033[2m", "\033[0m"
KEYS = {b"\x1b[A": "up", b"\x1bOA": "up", b"\x1b[B": "down", b"\x1bOB": "down",
        b"\x1b[H": "home", b"\x1b[1~": "home", b"\x1b[F": "end", b"\x1b[4~": "end",
        b"\r": "enter", b"\n": "enter", b"\x7f": "back", b"\x08": "back", b"\x1b": "esc"}


def interactive() -> bool:
    return (sys.stdin.isatty() and sys.stdout.isatty() and os.environ.get("TERM", "dumb") != "dumb"
            and os.environ.get("DMON_PLAIN_MENU") != "1")


class State:
    """What is highlighted, separate from drawing so it can be tested."""

    def __init__(self, labels: list[str], start: int = 0):
        self.labels = labels
        self.index = start if 0 <= start < len(labels) else 0
        self.query: str | None = None          # None: not searching
        self.number = ""

    def visible(self) -> list[int]:
        q = (self.query or "").lower()
        return [i for i, label in enumerate(self.labels) if q in label.lower()]

    def press(self, key: str) -> int | None:
        """Apply one key; returns the chosen index on Enter."""
        shown = self.visible()
        if key == "enter":
            return self.index if self.index in shown else None
        if key in ("up", "down", "home", "end") or (self.query is None and key in ("j", "k")):
            self.number = ""
            if shown:
                at = shown.index(self.index) if self.index in shown else 0
                at = {"up": at - 1, "k": at - 1, "down": at + 1, "j": at + 1, "home": 0, "end": -1}[key]
                self.index = shown[at % len(shown)]
            return None
        if key == "esc":
            self.query, self.number = None, ""
        elif self.query is None and key == "/":
            self.query, self.number = "", ""
        elif self.query is None and key.isdigit():
            number = self.number + key
            if not 1 <= int(number) <= len(self.labels):
                number = key
            if 1 <= int(number) <= len(self.labels):
                self.number, self.index = number, int(number) - 1
        elif self.query is not None:
            if key == "back":
                self.query = self.query[:-1] if self.query else None
            elif len(key) == 1 and key.isprintable():
                self.query += key
            shown = self.visible()
            if shown and self.index not in shown:
                self.index = shown[0]
        return None


def read_key(fd: int) -> str:
    data = os.read(fd, 1)
    if not data:
        raise SystemExit(1)
    if data == b"\x1b":                        # an arrow key arrives as one burst
        while len(data) < 6 and _select.select([fd], [], [], 0.05)[0]:
            data += os.read(fd, 1)
            if len(data) > 2 and (data[-1:].isalpha() or data.endswith(b"~")):
                break
    return KEYS.get(data) or data.decode("latin-1")


def draw_lines(state: State, values: list[tuple[str, str]], height: int, width: int) -> list[str]:
    shown = state.visible()
    at = shown.index(state.index) if state.index in shown else 0
    first = max(0, min(at - height // 2, len(shown) - height))
    lines = []
    for i in shown[first:first + height]:
        label, (value, colour) = state.labels[i], values[i]
        number = f"{i + 1:>2}) "
        room = max(0, width - 2 - len(number) - 20 - 1)
        if i == state.index:
            lines.append(f"{BAR}> {number}{label:<18} {value[:room]:<{min(room, 24)}}{OFF}")
        else:
            lines.append(f"  {number}{label:<18} {colour}{value[:room]}{OFF}")
    if not shown:
        lines.append(f"  {DIM}nothing matches{OFF}")
    hint = f"search: {state.query}_   (Esc to clear)" if state.query is not None else \
        "Up/Down move   Enter select   / search   or type a number"
    lines.append(f"{DIM}  {hint[:width - 2]}{OFF}")
    return lines


def select(labels: list[str], values: list[tuple[str, str]], start: int = 0) -> int:
    """Show the menu under the cursor and return the chosen index."""
    fd = sys.stdin.fileno()
    saved = termios.tcgetattr(fd)
    state, drawn = State(labels, start), 0
    try:
        tty.setcbreak(fd)
        sys.stdout.write("\033[?25l")
        while True:
            size = shutil.get_terminal_size()
            lines = draw_lines(state, values, max(3, size.lines - 3), size.columns - 1)
            if drawn:
                sys.stdout.write(f"\033[{drawn}F")
            sys.stdout.write("\033[J" + "\n".join(lines) + "\n")
            sys.stdout.flush()
            drawn = len(lines)
            chosen = state.press(read_key(fd))
            if chosen is not None:
                return chosen
    finally:
        sys.stdout.write("\033[?25h")
        sys.stdout.flush()
        termios.tcsetattr(fd, termios.TCSADRAIN, saved)


def clear() -> None:
    if interactive():
        sys.stdout.write("\033[2J\033[H")
        sys.stdout.flush()
