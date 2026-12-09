"""Theme adapters for apps with independent configuration formats."""
from __future__ import annotations

import json
import os
import re
import stat
import subprocess
import tempfile
from pathlib import Path


def render(config: Path, tokens: dict, write) -> None:
    colors = tokens["colors"]
    write(config / "dmon/theme/arkfm.toml", "".join(
        f'{name} = "{color}"\n' for name, color in {"id": tokens["id"], **colors}.items()))

    rofi = config / "rofi"
    if not (rofi / "config.rasi").is_file():
        return
    palette_path = rofi / "dmon-colors.rasi"
    palette = {
        "background": colors["bg1"], "foreground": colors["fg"],
        "background-color": colors["bg1"], "border-color": colors["border"],
        "normal-background": colors["bg1"], "normal-foreground": colors["fg"],
        "color0": colors["surface"], "color11": colors["accent_hover"],
        "color12": colors["accent"], "color13": colors["warning"],
    }
    for index, color in enumerate(tokens["ansi"]):
        palette.setdefault(f"color{index}", color)
    write(palette_path, "* {\n" + "".join(f"    {key}: {value};\n" for key, value in palette.items()) + "}\n")
    # Follow the selected layout. Wallust can continue writing its own palette.
    selected = re.search(r'^@theme\s+"([^"]+)"', (rofi / "config.rasi").read_text(), re.M)
    if not selected:
        return
    setting = selected[1]
    layout = rofi / setting.removeprefix("~/.config/rofi/")
    if layout.parent != rofi / "themes" or not layout.is_file() or layout.is_symlink():
        return
    style = layout.read_text()
    old_import = '@theme "~/.config/rofi/wallust/colors-rofi.rasi"'
    if old_import in style:
        write(layout, style.replace(old_import, f'@theme "{palette_path}"', 1))


def follow_system_in_browsers(config: Path) -> None:
    for folder, process in (("google-chrome", "chrome"), ("BraveSoftware/Brave-Browser", "brave"),
                            ("chromium", "chromium"), ("microsoft-edge", "msedge")):
        root = config / folder
        if not root.is_dir() or subprocess.run(["pgrep", "-u", str(os.getuid()), "-x", process],
                                                stdout=subprocess.DEVNULL).returncode == 0:
            continue
        lock = root / "SingletonLock"
        if lock.is_symlink():
            continue
        for path in root.glob("*/Preferences"):
            update_chromium_preference(path)


def update_chromium_preference(path: Path) -> None:
    if path.is_symlink():
        return
    try:
        prefs = json.loads(path.read_text())
        theme = prefs.get("browser", {}).get("theme", {})
        if theme.get("color_scheme2") not in (1, 2):
            return
        theme["color_scheme2"] = 0  # Chromium BrowserColorScheme::kSystem
        # Atomic replacement in the profile directory, preserving private permissions.
        with tempfile.NamedTemporaryFile("w", dir=path.parent, delete=False) as file:
            temporary = Path(file.name)
            try:
                os.fchmod(file.fileno(), stat.S_IMODE(path.stat().st_mode))
                json.dump(prefs, file, ensure_ascii=False, separators=(",", ":"))
                file.flush()
                temporary.replace(path)
            finally:
                temporary.unlink(missing_ok=True)
    except (OSError, ValueError, AttributeError):
        return


def update_foot(ansi: list[str], colors: dict) -> None:
    # Foot accepts palette updates as terminal output. Only send them to PTYs
    # owned by a Foot process from this user, including its server mode.
    output = "".join(f"\x1b]4;{i};{color}\x1b\\" for i, color in enumerate(ansi))
    output += "".join(f"\x1b]{code};{colors[name]}\x1b\\" for code, name in (
        (10, "fg"), (11, "bg0"), (12, "accent"), (17, "accent"), (19, "on_accent")))
    pids = subprocess.run(["pgrep", "-u", str(os.getuid()), "-x", "foot"],
                          capture_output=True, text=True).stdout.split()
    terminals = set()
    for pid in pids:
        for info in Path(f"/proc/{pid}/fdinfo").glob("[0-9]*"):
            try:
                index = re.search(r"^tty-index:\s*(\d+)$", info.read_text(), re.M)
                if index:
                    terminals.add(Path("/dev/pts") / index[1])
            except OSError:
                continue
    for path in terminals:
        try:
            fd = os.open(path, os.O_WRONLY | os.O_NOCTTY | os.O_NONBLOCK | os.O_NOFOLLOW)
            try:
                if os.fstat(fd).st_uid == os.getuid() and os.isatty(fd):
                    os.write(fd, output.encode("ascii"))
            finally:
                os.close(fd)
        except OSError:
            continue
