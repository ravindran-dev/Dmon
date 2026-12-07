#!/usr/bin/env python3
"""Stage Dmon Gate with a palette and the official Dmon logo assets."""
import argparse
import json
from pathlib import Path
import re
import shutil

REPO = Path(__file__).resolve().parents[2]
THEMES = REPO / "branding/themes"
SOURCE = REPO / "session/sddm/dmon-gate"
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("destination", type=Path)
parser.add_argument("--theme", choices=["arch-rise", *sorted(p.stem for p in THEMES.glob("*.json"))], default="arch-rise")
parser.add_argument("--reduced-motion", action="store_true")
parser.add_argument("--wallpaper", type=Path, help="copy a local wallpaper into the greeter")
parser.add_argument("--accent", help="override the accent with a #RRGGBB color")
args = parser.parse_args()

palette_name = "void" if args.theme == "arch-rise" else args.theme
palette = json.loads((THEMES / f"{palette_name}.json").read_text())
colors = palette["colors"]
if args.theme == "arch-rise":
    colors.update(bg0="#080D17", bg1="#101927", surface="#182437", elevated="#22344A",
                  border="#32475C", fg="#EDF5FC", fg2="#A7BAD0", accent="#63C6EC",
                  accent_hover="#88DAF8", on_accent="#081522", error="#F598A0")
elif args.theme == "void":
    colors["border"] = "#303740"
if args.accent:
    colors["accent"] = args.accent
tokens = ("bg0", "bg1", "surface", "elevated", "border", "fg", "fg2", "accent",
          "accent_hover", "on_accent", "error", "shadow")
if any(not re.fullmatch(r"#[0-9a-fA-F]{6}", colors[token]) for token in tokens):
    parser.error("invalid palette color")

args.destination.mkdir(parents=True, exist_ok=True)
for source in SOURCE.iterdir():
    if source.is_file():
        shutil.copyfile(source, args.destination / source.name)

font_assets = REPO / "branding/fonts/inter"
for name in ("Inter-Regular.ttf", "Inter-SemiBold.ttf", "Inter-OFL.txt"):
    shutil.copyfile(font_assets / name, args.destination / name)

suffix = "-light" if palette["mode"] == "light" else ""
for layout in ("vertical", "horizontal"):
    asset = REPO / f"assets/brand/svg/dmon-lockup-{layout}{suffix}.svg"
    shutil.copyfile(asset, args.destination / f"logo-{layout}.svg")

properties = [f'    readonly property color {token}: "{colors[token]}"' for token in tokens]
(args.destination / "GatePalette.qml").write_text("import QtQuick\n\nQtObject {\n"
    + "\n".join(properties) + "\n}\n")
settings = args.destination / "theme.conf"
configuration = settings.read_text()
if args.reduced_motion:
    configuration = configuration.replace("ReducedMotion=false", "ReducedMotion=true")
if args.wallpaper:
    suffix = args.wallpaper.suffix.lower()
    if not args.wallpaper.is_file() or suffix not in {".jpg", ".jpeg", ".png", ".webp"}:
        parser.error("wallpaper must be a local JPEG, PNG or WebP image")
    wallpaper = "custom-wallpaper" + suffix
    shutil.copyfile(args.wallpaper, args.destination / wallpaper)
    configuration = re.sub(r"(?m)^Wallpaper=.*$", lambda _: f"Wallpaper={wallpaper}", configuration)
settings.write_text(configuration)
