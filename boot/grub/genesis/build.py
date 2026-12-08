#!/usr/bin/env python3
"""Build a self-contained Dmon Genesis theme from local artwork."""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import xml.etree.ElementTree as ET

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
SOURCES = HERE / "sources"
FONTS = REPO / "branding/fonts/inter"
PROFILES = {"compact": (0.78, 62, 32, 41), "standard": (1, 48, 32, 41),
            "hidpi": (1.75, 48, 32, 41)}
ICONS = {
    "archlinux": ("#46C8E9", ("arch", "archlinux")),
    "ubuntu": ("#FF865E", ("ubuntu",)),
    "debian": ("#FF759F", ("debian",)),
    "fedora": ("#8DD1FF", ("fedora",)),
    "linuxmint": ("#A7E883", ("linuxmint", "mint")),
    "opensuse": ("#92E175", ("opensuse", "suse")),
    "endeavouros": ("#DF9DFF", ("endeavouros", "endeavour")),
    "linux": ("#F4F6F8", ("linux", "gnu-linux", "gnu", "os", "unknown")),
}


def run(*args):
    subprocess.run(args, check=True)


def raster(svg, out, width, height, env=None):
    subprocess.run(["rsvg-convert", "-w", str(width), "-h", str(height), "-o", str(out)],
                   input=svg.encode(), check=True, env=env)


def svg(body, width, height):
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}">{body}</svg>'


def sliced(out, name, width, height, cap_x, cap_y, body):
    master = out / f".{name}.png"
    raster(svg(body, width, height), master, width, height)
    cols = [(0, cap_x), (cap_x, width - 2 * cap_x), (width - cap_x, cap_x)]
    rows = [(0, cap_y), (cap_y, height - 2 * cap_y), (height - cap_y, cap_y)]
    suffixes = (("nw", "n", "ne"), ("w", "c", "e"), ("sw", "s", "se"))
    for row, (y, h) in enumerate(rows):
        for col, (x, w) in enumerate(cols):
            run("magick", str(master), "-crop", f"{w}x{h}+{x}+{y}", "+repage",
                f"PNG32:{out / (name + '_' + suffixes[row][col] + '.png')}")
    master.unlink()


def rounded(width, height, radius, fill, border, opacity, stroke=1):
    return (f'<rect x="{stroke / 2}" y="{stroke / 2}" width="{width - stroke}" '
            f'height="{height - stroke}" rx="{radius}" fill="{fill}" fill-opacity="{opacity}" '
            f'stroke="{border}" stroke-width="{stroke}"/>')


def draw_icons(out):
    directory = out / "icons"
    directory.mkdir()
    for logo, (color, aliases) in ICONS.items():
        source = ET.parse(SOURCES / "icons" / f"{logo}.svg").getroot()
        paths = "".join(f'<path d="{path.attrib["d"]}"/>' for path in source.iter()
                        if path.tag.endswith("}path"))
        badge = rounded(48, 48, 14, "#222831", "#46505C", 0.83)
        body = f'{badge}<g transform="translate(11 11) scale(1.083)" fill="{color}">{paths}</g>'
        raster(svg(body, 48, 48), directory / f"{aliases[0]}.png", 96, 96)
        for alias in aliases[1:]:
            shutil.copyfile(directory / f"{aliases[0]}.png", directory / f"{alias}.png")

    symbols = {
        "windows": '<path fill="#54DBF1" d="M11 14l12-2v11H11zm14-2 12-2v13H25zm-14 13h12v11l-12-2zm14 0h12v13l-12-2z"/>',
        "advanced": '<path d="M12 17h24M12 24h24M12 31h24M18 14v6m13 1v6m-9 1v6"/>',
        "recovery": '<path d="M14 21a11 11 0 1 1 3 12M14 14v8h8"/>',
        "uefi": '<path d="M24 12v12m-6-9a11 11 0 1 0 12 0"/>',
    }
    aliases = {"windows": ("windows", "osx-windows"), "advanced": ("advanced", "submenu"),
               "recovery": ("recovery", "rescue"), "uefi": ("uefi", "uefi-firmware", "firmware")}
    for icon, body in symbols.items():
        badge = rounded(48, 48, 14, "#222831", "#46505C", 0.83)
        if icon != "windows":
            body = f'<g stroke="#F4F6F8" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" fill="none">{body}</g>'
        for alias in aliases[icon]:
            raster(svg(badge + body, 48, 48), directory / f"{alias}.png", 96, 96)


def build(out, profile, wallpaper, style="panel"):
    scale, menu_width, top, height = PROFILES[profile]
    spotlight = style == "spotlight"
    if spotlight:
        menu_width, top, height = (62 if profile == "compact" else 36), 36, 38
    # Row height and icon size. The spotlight style trades the panel for large icons.
    row, icon = (72, 68) if spotlight else (42, 38)
    px = lambda n: round(n * scale)
    out.mkdir()
    original = REPO / "session/sddm/dmon-gate/wallpaper.jpg"
    if wallpaper == "void":
        background = SOURCES / "void.svg"
    else:
        background = original if wallpaper == "genesis" else Path(wallpaper).resolve(strict=True)
    if not background.is_file():
        raise SystemExit(f"Wallpaper is missing: {background}")
    glow = spotlight and wallpaper == "genesis"
    if glow:
        # rsvg renders the radial gradients faithfully; ImageMagick may not.
        run("rsvg-convert", "-o", str(out / ".spotlight.png"), str(SOURCES / "spotlight.svg"))
        background = out / ".spotlight.png"
    run("magick", f"{background}[0]", "-auto-orient", "-resize", "2560x1440>",
        "-colorspace", "sRGB", "-fill", "#090B0E", "-colorize", "0%" if glow else "34%" if spotlight else "14%", "-strip",
        "-interlace", "none", "-quality", "92" if spotlight else "87", str(out / "background.jpg"))
    (out / ".spotlight.png").unlink(missing_ok=True)

    font_config = out / ".fonts.conf"
    font_config.write_text(f'<fontconfig><dir>{FONTS}</dir></fontconfig>')
    font_env = dict(os.environ, FONTCONFIG_FILE=str(font_config))
    logo_path = REPO / "assets/brand/svg/dmon-lockup-horizontal.svg"
    run("rsvg-convert", "-w", str(px(308)), "-o", str(out / "brand.png"), str(logo_path))
    logo_dims = subprocess.check_output(["magick", "identify", "-format", "%w %h", str(out / "brand.png")], text=True)
    logo_w, logo_h = map(int, logo_dims.split())
    tagline = ('<path stroke="#B8F53D" stroke-width="2" d="M14 15H40M260 15H286"/>'
               '<text x="150" y="21" text-anchor="middle" fill="#F4F6F8" font-family="Inter" '
               'font-size="18" letter-spacing="3">Own your space.</text>')
    raster(svg(tagline, 300, 32), out / "tagline.png", px(300), px(32), env=font_env)

    w, h = px(108), px(82)
    sliced(out, "panel", w, h, px(27), px(26),
           rounded(w, h, px(25), "#181D24", "#65717B", 0.81, px(2)))
    w, h = px(122), px(66)
    arrow = (f'<path fill="#E8FFBF" d="M{w-px(24)} {h//2-px(6)} '
             f'v{px(12)} l{px(8)} -{px(6)}z"/>')
    sliced(out, "selected", w, h, px(31), px(12),
           rounded(w, h, px(12), "#263B25", "#B8F53D", 0.95, px(3)) + arrow)
    w, h = px(30), px(28)
    sliced(out, "row", w, h, px(6), px(2),
           f'<path stroke="#404A4D" stroke-opacity=".40" d="M2 {h-2}H{w-2}"/>')
    if spotlight:
        # Middle slices match the row height, so the marker is not stretched.
        w, h = px(122), px(row) + 2 * px(12)
        marker = (f'<path fill="#B8F53D" d="M{px(9)} {h//2-px(9)} '
                  f'v{px(18)} l{px(12)} -{px(9)}z"/>')
        sliced(out, "selected", w, h, px(31), px(12),
               rounded(w, h, px(18), "#F4F6F8", "#F4F6F8", 0.09, 1) + marker)
        sliced(out, "row", w, h, px(31), px(12), "")
    for name, color in (("track", "#222831"), ("fill", "#B8F53D")):
        sliced(out, name, 10, 9, 3, 3, rounded(10, 9, 4, color, color, 1))
    sliced(out, "clear", 7, 7, 2, 2, '<rect width="7" height="7" fill="none"/>')
    for name, color in (("scroll", "#222831"), ("thumb", "#94BD49")):
        sliced(out, name, 8, 10, 2, 3, rounded(8, 10, 4, color, color, 1))

    footer = []
    for x, key, label, key_w in ((2, "↑ ↓", "Navigate", 48), (142, "Enter", "Boot selected", 64),
                                  (335, "E", "Edit entry", 38), (470, "C", "Command line", 38)):
        footer.append(f'<rect x="{x}" y="3" width="{key_w}" height="32" rx="11" '
                      'fill="#181D24" fill-opacity=".88" stroke="#52605F"/>')
        footer.append(f'<text x="{x + key_w / 2}" y="24" text-anchor="middle" fill="#CCFF65">{key}</text>')
        footer.append(f'<text x="{x + key_w + 11}" y="24" fill="#DFE6E6">{label}</text>')
    raster(svg('<g font-family="Inter" font-size="15">' + "".join(footer) + "</g>", 632, 38),
           out / "footer.png", px(632), px(38), env=font_env)
    font_config.unlink()
    draw_icons(out)

    for role, size in (("menu", px(24)), ("small", px(17))):
        run("grub-mkfont", "-a", "-n", "Inter Medium", "-s", str(size), "-o", str(out / f"inter-{role}.pf2"),
            str(FONTS / "Inter-Medium.ttf"))
    shutil.copyfile(FONTS / "Inter-OFL.txt", out / "Inter-OFL.txt")
    left = (100 - menu_width) // 2
    menu_box = "clear_*.png" if spotlight else "panel_*.png"
    (out / "theme.txt").write_text(f'''# Dmon Genesis | {profile}
title-text: ""
desktop-image: "background.jpg"
desktop-image-scale-method: "crop"
desktop-color: "#090B0E"
terminal-font: "Inter Medium Regular {px(17)}"
terminal-box: "panel_*.png"

+ image {{ left = 50%-{logo_w//2} top = 9% width = {logo_w} height = {logo_h} file = "brand.png" }}
+ image {{ left = 50%-{px(150)} top = 9%+{logo_h+px(7)} width = {px(300)} height = {px(32)} file = "tagline.png" }}

+ boot_menu {{
    left = {left}%
    top = {top}%
    width = {menu_width}%
    height = {height}%
    item_font = "Inter Medium Regular {px(24)}"
    item_color = "#E3E8EC"
    selected_item_color = "#F4F6F8"
    icon_width = {px(icon)}
    icon_height = {px(icon)}
    item_height = {px(row)}
    item_padding = {px(9)}
    item_icon_space = {px(28 if spotlight else 18)}
    item_spacing = {2 * px(12) + px(2)}
    menu_pixmap_style = "{menu_box}"
    item_pixmap_style = "row_*.png"
    selected_item_pixmap_style = "selected_*.png"
    scrollbar = true
    scrollbar_width = {px(8)}
    scrollbar_frame = "scroll_*.png"
    scrollbar_thumb = "thumb_*.png"
}}

+ progress_bar {{
    id = "__timeout__"
    left = 39%
    top = 76%
    width = 22%
    height = {px(9)}
    bar_style = "track_*.png"
    highlight_style = "fill_*.png"
}}

+ progress_bar {{
    id = "__timeout__"
    left = 20%
    top = 79%
    width = 60%
    height = {px(22)}
    font = "Inter Medium Regular {px(17)}"
    text_color = "#DFE6E6"
    text = "Booting in %d s"
    bar_style = "clear_*.png"
    highlight_style = "clear_*.png"
}}

+ image {{ left = 50%-{px(316)} top = 88% width = {px(632)} height = {px(38)} file = "footer.png" }}
''')
    for filename in re.findall(r'"([^"]+\.(?:jpg|png))"', (out / "theme.txt").read_text()):
        names = [filename.replace("*", section) for section in ("nw", "n", "ne", "w", "c", "e", "sw", "s", "se")] if "*" in filename else [filename]
        for name in names:
            if not (out / name).is_file():
                raise RuntimeError(f"Missing theme asset: {name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--profile", choices=PROFILES, default="standard")
    parser.add_argument("--wallpaper", default="genesis", help="genesis, void, or a local image path")
    parser.add_argument("--style", choices=("panel", "spotlight"), default="panel",
                        help="spotlight: large icons, no menu panel, dark glow unless --wallpaper is given")
    args = parser.parse_args()
    for program in ("magick", "rsvg-convert", "grub-mkfont"):
        if not shutil.which(program):
            parser.error(f"{program} is required")
    output = args.output.absolute()
    output.parent.mkdir(parents=True, exist_ok=True)
    if output.exists():
        parser.error(f"output already exists: {output}")
    with tempfile.TemporaryDirectory(prefix=".genesis-", dir=output.parent) as work:
        theme = Path(work) / "theme"
        build(theme, args.profile, args.wallpaper, args.style)
        theme.rename(output)


if __name__ == "__main__":
    main()
