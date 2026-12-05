#!/usr/bin/env python3
"""Build every Dmon logo asset from branding/logo.py.

    scripts/build-brand.py            -> assets/brand/{svg,png,ascii}/

Needs rsvg-convert (librsvg) and ImageMagick 7 (`magick`) for PNG/ICO export.
Output is deterministic, so re-running only changes files when logo.py does.
"""
from __future__ import annotations

import shutil
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "branding"))
import logo  # noqa: E402

OUT = REPO / "assets" / "brand"
SVG = OUT / "svg"
PNG = OUT / "png"
ASCII = OUT / "ascii"
SIZES = [16, 24, 32, 48, 64, 128, 256, 512, 1024]
SMALL_MAX = 32          # at or below this, use the simplified mark


def write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    if not path.exists() or path.read_text() != text:
        path.write_text(text)


def raster(svg: Path, png: Path, width: int, height: int | None = None) -> None:
    png.parent.mkdir(parents=True, exist_ok=True)
    cmd = ["rsvg-convert", "-w", str(width)]
    if height:
        cmd += ["-h", str(height)]
    subprocess.run(cmd + [str(svg), "-o", str(png)], check=True)


def small_app_icon_svg() -> str:
    """App tile for 16-32 px: same tile, heavier simplified mark."""
    x0, y0, x1, y1 = logo.bbox(small=True)
    w, h = x1 - x0, y1 - y0
    s = max(w, h) * 1.30
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    vx, vy = cx - s / 2, cy - s / 2
    inner = (f'<rect x="{vx:.1f}" y="{vy:.1f}" width="{s:.1f}" height="{s:.1f}" rx="{s*0.22:.1f}" fill="#101419"/>\n  '
             + logo.mark_group("dark", small=True))
    return logo._svg((vx, vy, s, s), inner, "Dmon")


def awakening_svg() -> str:
    """Animated mark (CSS keyframes) mirroring the Dmon Awakening boot intro.

    Honors prefers-reduced-motion by showing the finished mark immediately.
    """
    x0, y0, x1, y1 = logo.bbox()
    s = max(x1 - x0, y1 - y0) * 1.2
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    vx, vy = cx - s / 2, cy - s / 2
    tiles = ""
    for i, (x, y, acc) in enumerate(logo.tile_rects()):
        fill = logo.LIME if acc else logo.SLATE
        tiles += (f'<rect class="tile t{i}" x="{x:.1f}" y="{y:.1f}" width="{logo.TILE:.0f}" '
                  f'height="{logo.TILE:.0f}" rx="{logo.TILE_R:.0f}" fill="{fill}"/>')
    css = """
  .pt{transform-box:fill-box;transform-origin:center;animation:pt 1.9s ease-in-out both}
  .tile{transform-box:fill-box;transform-origin:center;animation:tile .55s cubic-bezier(.4,0,.2,1) both}
  .t0{animation-delay:.35s;--dx:60px;--dy:60px}.t1{animation-delay:.42s;--dx:-60px;--dy:60px}
  .t2{animation-delay:.49s;--dx:60px;--dy:-60px}.t3{animation-delay:.56s;--dx:-60px;--dy:-60px}
  .body{animation:body .7s cubic-bezier(.4,0,.2,1) .7s both}
  .tab{animation:tab .45s cubic-bezier(.4,0,.2,1) 1.25s both}
  .sweep{animation:sweep .7s ease-in-out 1.5s both}
  @keyframes pt{0%{opacity:0;transform:scale(.3)}12%{opacity:1;transform:scale(1)}22%{transform:scale(1.6)}32%{opacity:1;transform:scale(1)}48%{opacity:0}100%{opacity:0}}
  @keyframes tile{from{opacity:0;transform:translate(var(--dx),var(--dy)) scale(.4)}to{opacity:1;transform:none}}
  @keyframes body{from{opacity:0;stroke-dashoffset:2400}to{opacity:1;stroke-dashoffset:0}}
  @keyframes tab{from{opacity:0;transform:translateY(-40px)}to{opacity:1;transform:none}}
  @keyframes sweep{from{transform:translateX(-900px)}to{transform:translateX(900px)}}
  @media (prefers-reduced-motion:reduce){.pt,.sweep{display:none}.tile,.body,.tab{animation:none}}
"""
    inner = (f'<defs><style>{css}</style>'
             f'<clipPath id="bodyclip"><path d="{logo.body_path()}"/></clipPath>'
             f'<linearGradient id="sw" x1="0" x2="1"><stop offset="0" stop-color="#fff" stop-opacity="0"/>'
             f'<stop offset=".5" stop-color="#fff" stop-opacity=".55"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></linearGradient>'
             f'<radialGradient id="glow"><stop offset="0" stop-color="{logo.LIME}"/><stop offset="1" stop-color="{logo.LIME}" stop-opacity="0"/></radialGradient></defs>\n  '
             f'<circle class="pt" cx="0" cy="0" r="46" fill="url(#glow)"/>\n  '
             f'{tiles}\n  '
             f'<path class="body" d="{logo.body_path()}" fill="{logo.WHITE}" stroke="{logo.WHITE}" '
             f'stroke-width="2" stroke-dasharray="2400"/>\n  '
             f'<path class="tab" d="{logo.tab_path()}" fill="{logo.LIME}"/>\n  '
             f'<g clip-path="url(#bodyclip)"><rect class="sweep" x="-420" y="-600" width="220" height="1200" '
             f'fill="url(#sw)" transform="rotate(18)"/></g>')
    return logo._svg((vx, vy, s, s), inner, "Dmon")


def ascii_logo(svg: Path, cols: int = 24) -> tuple[str, str]:
    """Half-block rendering of the mark: (plain, fastfetch-coloured).

    Each character cell is two pixels tall. Pixels are classified as body,
    accent (lime) or tile (slate); fastfetch colours: $1 body, $2 accent, $3 tile.
    """
    out = subprocess.run(["rsvg-convert", "-w", str(cols), str(svg)], capture_output=True, check=True).stdout
    txt = subprocess.run(["magick", "png:-", "-depth", "8", "txt:-"], input=out,
                         capture_output=True, check=True).stdout.decode()
    px = {}
    w = h = 0
    for line in txt.splitlines()[1:]:
        pos, _, rest = line.partition(":")
        x, y = map(int, pos.split(","))
        vals = rest.split("(")[1].split(")")[0].split(",")
        rr, gg, bb, aa = (float(v.rstrip("%")) for v in vals[:4])
        if aa < 120:
            cls = 0
        elif gg > rr + 25 and gg > bb + 60:
            cls = 2
        elif rr > 150:
            cls = 1
        else:
            cls = 3
        px[x, y] = cls
        w, h = max(w, x + 1), max(h, y + 1)
    plain, colour = [], []
    for y in range(0, h, 2):
        pl, co, cur = "", "", None
        for x in range(w):
            t, b = px.get((x, y), 0), px.get((x, y + 1), 0)
            if not t and not b:
                ch, c = " ", None
            elif t and b:
                ch, c = "█", t if t == b else max(t, b, key=lambda k: (k == 2, k == 1))
            elif t:
                ch, c = "▀", t
            else:
                ch, c = "▄", b
            pl += ch
            if c and c != cur:
                co += f"${c}"
                cur = c
            co += ch
        plain.append(pl.rstrip())
        colour.append(co.rstrip())
    while plain and not plain[-1]:
        plain.pop(); colour.pop()
    while plain and not plain[0]:
        plain.pop(0); colour.pop(0)
    return "\n".join(plain) + "\n", "\n".join(colour) + "\n"



def main() -> int:
    for tool in ("rsvg-convert", "magick"):
        if not shutil.which(tool):
            print(f"build-brand: {tool} is required", file=sys.stderr)
            return 1

    masters = {
        "dmon-mark.svg": logo.mark_svg("dark"),
        "dmon-mark-light.svg": logo.mark_svg("light"),
        "dmon-mark-white.svg": logo.mark_svg("white"),
        "dmon-mark-black.svg": logo.mark_svg("black"),
        "dmon-mark-accent.svg": logo.mark_svg("accent"),
        "dmon-mark-small.svg": logo.mark_svg("dark", small=True),
        "dmon-mark-small-light.svg": logo.mark_svg("light", small=True),
        "dmon-symbolic.svg": logo.mark_svg("symbolic", small=True, pad=0.02),
        "dmon-app-icon.svg": logo.app_icon_svg(),
        "dmon-app-icon-small.svg": small_app_icon_svg(),
        "dmon-wordmark.svg": logo.wordmark_svg(logo.WHITE),
        "dmon-wordmark-light.svg": logo.wordmark_svg(logo.INK),
        "dmon-lockup-horizontal.svg": logo.lockup_svg("dark", "horizontal"),
        "dmon-lockup-horizontal-light.svg": logo.lockup_svg("light", "horizontal"),
        "dmon-lockup-vertical.svg": logo.lockup_svg("dark", "vertical"),
        "dmon-lockup-vertical-light.svg": logo.lockup_svg("light", "vertical"),
        "dmon-lockup-vertical-tagline.svg": logo.lockup_svg("dark", "vertical", tagline=True),
        "dmon-awakening.svg": awakening_svg(),
    }
    for name, text in masters.items():
        write(SVG / name, text)
    # favicon = small app tile
    write(SVG / "favicon.svg", masters["dmon-app-icon-small.svg"])

    # square PNG sets
    for size in SIZES:
        small = size <= SMALL_MAX
        raster(SVG / ("dmon-app-icon-small.svg" if small else "dmon-app-icon.svg"),
               PNG / "app-icon" / f"dmon-{size}.png", size)
        raster(SVG / ("dmon-mark-small.svg" if small else "dmon-mark.svg"),
               PNG / "mark" / f"dmon-mark-{size}.png", size)
        raster(SVG / ("dmon-mark-small-light.svg" if small else "dmon-mark-light.svg"),
               PNG / "mark-light" / f"dmon-mark-light-{size}.png", size)
    for size in (16, 22, 24, 32):   # tray: white symbolic
        sym = (SVG / "dmon-symbolic.svg").read_text().replace("currentColor", "#F4F6F8")
        tmp = PNG / "tray" / ".tmp.svg"
        write(tmp, sym)
        raster(tmp, PNG / "tray" / f"dmon-tray-{size}.png", size)
        tmp.unlink()
    for name in ("white", "black", "accent"):
        raster(SVG / f"dmon-mark-{name}.svg", PNG / "mono" / f"dmon-mark-{name}-1024.png", 1024)
    # wide lockups
    for name in ("lockup-horizontal", "lockup-horizontal-light", "lockup-vertical",
                 "lockup-vertical-light", "lockup-vertical-tagline", "wordmark", "wordmark-light"):
        for w in (1024, 2048):
            raster(SVG / f"dmon-{name}.svg", PNG / "lockup" / f"dmon-{name}-{w}.png", w)
    # favicon.ico (16/32/48)
    subprocess.run(["magick", str(PNG / "app-icon/dmon-16.png"), str(PNG / "app-icon/dmon-32.png"),
                    str(PNG / "app-icon/dmon-48.png"), str(OUT / "favicon.ico")], check=True)

    ASCII.mkdir(parents=True, exist_ok=True)
    tight = ASCII / ".mark.svg"
    write(tight, logo.mark_svg("dark", pad=0.0, square=False))
    plain, coloured = ascii_logo(tight, cols=26)
    tight.unlink()
    write(ASCII / "dmon.txt", plain)
    write(ASCII / "dmon-fastfetch.txt", coloured)
    n = sum(1 for _ in OUT.rglob("*") if _.is_file())
    print(f"brand assets: {n} files in {OUT.relative_to(REPO)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
