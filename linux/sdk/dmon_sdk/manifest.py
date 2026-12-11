"""Dmon extension manifest (dmon-extension.json), version 1, and theme
validation. Mirrors schemas/extension-manifest-v1.json and schemas/theme-v1.json;
implemented here without third-party libraries.
"""
from __future__ import annotations

import json
import re
from pathlib import Path

MANIFEST = "dmon-extension.json"
TYPES = ("theme", "widget", "service", "app")
ID_RE = re.compile(r"^[a-z][a-z0-9]*(\.[a-z0-9][a-z0-9-]*)+$")      # reverse-DNS style
SEMVER_RE = re.compile(r"^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$")
API_RE = re.compile(r"^(>=)?1(\.\d+)?$")
SCOPES = ("theme.read", "theme.write", "config.read", "sway.read", "sway.command", "system.read",
          "notify", "task", "events")
THEME_KEYS = ("bg0", "bg1", "surface", "elevated", "border", "faint", "fg", "fg2", "fg3", "accent",
              "accent_hover", "on_accent", "success", "warning", "error", "info", "magenta", "cyan",
              "overlay", "shadow")
HEX = re.compile(r"^#[0-9A-Fa-f]{6}$")


def load(project: Path) -> dict:
    path = project / MANIFEST
    try:
        data = json.loads(path.read_text())
    except FileNotFoundError:
        raise ValueError(f"{path} not found (run `dmon sdk init` or `dmon sdk new ...`)")
    except json.JSONDecodeError as e:
        raise ValueError(f"{path}: invalid JSON ({e})")
    if not isinstance(data, dict):
        raise ValueError(f"{path}: must be a JSON object")
    return data


def _inside(project: Path, rel: str) -> bool:
    try:
        return (project / rel).resolve().is_relative_to(project.resolve()) and not Path(rel).is_absolute()
    except (OSError, ValueError):
        return False


def validate(project: Path, m: dict) -> list[str]:
    errs: list[str] = []
    allowed = {"manifest_version", "id", "name", "version", "type", "api", "description", "author", "license",
               "entry", "theme", "permissions", "panel", "desktop", "homepage"}
    for k in sorted(set(m) - allowed):
        errs.append(f"unknown field {k!r}")
    if m.get("manifest_version") != 1:
        errs.append("manifest_version must be 1")
    if not isinstance(m.get("id"), str) or not ID_RE.match(m["id"]):
        errs.append("id must be reverse-DNS style, e.g. org.example.weather")
    if not isinstance(m.get("name"), str) or not 1 <= len(m.get("name", "")) <= 64:
        errs.append("name is required (1-64 characters)")
    if not isinstance(m.get("version"), str) or not SEMVER_RE.match(m["version"]):
        errs.append("version must be semantic (1.2.3)")
    if m.get("type") not in TYPES:
        errs.append(f"type must be one of {', '.join(TYPES)}")
    if not isinstance(m.get("api"), str) or not API_RE.match(m["api"]):
        errs.append('api must name Dmon Core API 1, e.g. "1" or ">=1.0"')
    if not isinstance(m.get("license"), str) or not m.get("license"):
        errs.append("license is required (SPDX identifier, e.g. MIT)")
    perms = m.get("permissions", [])
    if not isinstance(perms, list) or any(p not in SCOPES for p in perms):
        errs.append(f"permissions must be a list of: {', '.join(SCOPES)}")
    t = m.get("type")
    if t in ("widget", "service", "app"):
        entry = m.get("entry")
        if not isinstance(entry, str) or not entry:
            errs.append(f"{t} extensions need an entry file")
        elif not _inside(project, entry):
            errs.append("entry must be a relative path inside the project")
        elif not (project / entry).is_file():
            errs.append(f"entry file {entry} does not exist")
    if t == "theme":
        theme = m.get("theme")
        if not isinstance(theme, str) or not _inside(project, theme) or not (project / theme).is_file():
            errs.append("theme extensions need a theme file inside the project")
        else:
            try:
                errs += [f"{theme}: {e}" for e in validate_theme(json.loads((project / theme).read_text()))]
            except json.JSONDecodeError as e:
                errs.append(f"{theme}: invalid JSON ({e})")
    if t == "widget":
        panel = m.get("panel", {})
        iv = panel.get("interval") if isinstance(panel, dict) else None
        if not (iv == "continuous" or (isinstance(iv, int) and 1 <= iv <= 86400)):
            errs.append('widget panel.interval must be seconds (1-86400) or "continuous"')
    if t == "app":
        desk = m.get("desktop", {})
        if not isinstance(desk, dict) or not desk.get("name"):
            errs.append("app extensions need desktop.name")
    for path in project.rglob("*"):
        if path.is_symlink():
            errs.append(f"symlinks are not allowed in extensions: {path.relative_to(project)}")
    return errs


def _lum(hex_: str) -> float:
    def ch(c: int) -> float:
        c /= 255
        return c / 12.92 if c <= 0.03928 else ((c + 0.055) / 1.055) ** 2.4
    r, g, b = (int(hex_[i:i + 2], 16) for i in (1, 3, 5))
    return 0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)


def contrast(a: str, b: str) -> float:
    la, lb = sorted((_lum(a), _lum(b)), reverse=True)
    return (la + 0.05) / (lb + 0.05)


def validate_theme(t: dict) -> list[str]:
    errs = []
    if not isinstance(t, dict):
        return ["theme must be a JSON object"]
    if not isinstance(t.get("id"), str) or not re.match(r"^[a-z][a-z0-9-]{1,31}$", t["id"]):
        errs.append("id must be 2-32 lowercase letters, digits or '-'")
    if not t.get("name"):
        errs.append("name is required")
    if t.get("mode") not in ("dark", "light"):
        errs.append("mode must be dark or light")
    colors = t.get("colors")
    if not isinstance(colors, dict):
        return errs + ["colors is required"]
    missing = [k for k in THEME_KEYS if k not in colors]
    if missing:
        errs.append(f"colors missing: {', '.join(missing)}")
    for k, v in colors.items():
        if k not in THEME_KEYS:
            errs.append(f"unknown colour token {k!r}")
        elif not isinstance(v, str) or not HEX.match(v):
            errs.append(f"{k} must be #RRGGBB")
    if not missing and all(isinstance(colors[k], str) and HEX.match(colors[k]) for k in THEME_KEYS):
        for fg, bg in (("fg", "bg0"), ("fg", "surface"), ("fg2", "bg0"), ("on_accent", "accent")):
            ratio = contrast(colors[fg], colors[bg])
            if ratio < 4.5:
                errs.append(f"contrast {fg} on {bg} is {ratio:.2f}:1; WCAG AA needs 4.5:1")
    wp = t.get("wallpaper")
    if wp is not None and wp != "original" and not (
            isinstance(wp, list) and 2 <= len(wp) <= 4 and all(isinstance(c, str) and HEX.match(c) for c in wp)):
        errs.append('wallpaper must be "original" or 2-4 #RRGGBB gradient stops')
    return errs
