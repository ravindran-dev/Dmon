"""Dmon design tokens for Python components (Dmon Core).

Reads the active theme that `dmon theme set` renders to
$XDG_CONFIG_HOME/dmon/theme/tokens.json. Falls back to Dmon Void so a
component never crashes because the theme was not generated yet.

    from dmon_theme import tokens, hex_, rgb
    rgb("accent")        -> (0.72, 0.96, 0.24)
    hex_("fg2")          -> "#A4ADB8"
    gtk_import()         -> '@import url("file:///.../colors.css");'
"""
from __future__ import annotations

import json
import os
from functools import lru_cache
from pathlib import Path

VOID = {
    "bg0": "#090B0E", "bg1": "#101419", "surface": "#181D24", "elevated": "#222831",
    "border": "#2A323C", "faint": "#46505C", "fg": "#F4F6F8", "fg2": "#A4ADB8",
    "fg3": "#747E8A", "accent": "#B8F53D", "accent_hover": "#CCFF65", "on_accent": "#0B1003",
    "success": "#48D597", "warning": "#F5C451", "error": "#F87171", "info": "#79AAFF",
    "magenta": "#C49BFF", "cyan": "#5FD7E6", "overlay": "#FFFFFF", "shadow": "#000000",
}


def theme_dir() -> Path:
    base = os.environ.get("XDG_CONFIG_HOME") or os.path.expanduser("~/.config")
    return Path(base) / "dmon" / "theme"


@lru_cache(maxsize=1)
def tokens() -> dict:
    try:
        data = json.loads((theme_dir() / "tokens.json").read_text())
        return {**VOID, **data.get("colors", {})}
    except (OSError, ValueError):
        return dict(VOID)


def hex_(name: str) -> str:
    return tokens().get(name, VOID.get(name, "#FF00FF"))


def rgb(name: str) -> tuple[float, float, float]:
    h = hex_(name).lstrip("#")
    return tuple(int(h[i:i + 2], 16) / 255 for i in (0, 2, 4))  # type: ignore[return-value]


def gtk_import() -> str:
    """CSS @import of the generated GTK colour definitions (for inline CSS)."""
    return f'@import url("file://{theme_dir() / "colors.css"}");'
