#!/usr/bin/env python3
"""Build the Dmon Awakening Plymouth theme (boot/plymouth/dmon/).

Every layer is rendered from branding/logo.py, so the boot splash can never
drift from the logo. Two scales are produced: 1x (<1800 px tall outputs)
and 2x (4K). Needs rsvg-convert.

    boot/plymouth/build.py           # writes boot/plymouth/dmon/
"""
from __future__ import annotations

import math
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
sys.path.insert(0, str(REPO / "branding"))
import logo  # noqa: E402

OUT = HERE / "dmon"
CANVAS_1X = 256          # px, square canvas shared by every mark layer
REVEAL_FRAMES = 24
SWEEP_FRAMES = 12
LINE_FRAMES = 10
GRID_C = (logo.TILE_ORIGIN[0] + logo.TILE + logo.TILE_GAP / 2,
          logo.TILE_ORIGIN[1] + logo.TILE + logo.TILE_GAP / 2)


def view():
    x0, y0, x1, y1 = logo.bbox()
    s = max(x1 - x0, y1 - y0) * 1.36          # room for the tab glow
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    return (cx - s / 2, cy - s / 2, s, s)


VIEW = view()


def svg(inner: str, defs: str = "") -> str:
    x, y, w, h = VIEW
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{x:.2f} {y:.2f} {w:.2f} {h:.2f}">'
            f'<defs>{defs}</defs>{inner}</svg>')


def wedge(deg: float, start: float = -62.0, r: float = 2000.0) -> str:
    """Pie wedge from `start` sweeping `deg` clockwise (screen coords)."""
    if deg >= 359.9:
        return f'<rect x="-3000" y="-3000" width="6000" height="6000"/>'
    a0 = math.radians(start)
    a1 = math.radians(start + deg)
    large = 1 if deg > 180 else 0
    return (f'<path d="M0 0 L{r*math.cos(a0):.1f} {r*math.sin(a0):.1f} '
            f'A{r} {r} 0 {large} 1 {r*math.cos(a1):.1f} {r*math.sin(a1):.1f} Z"/>')


def raster(text: str, name: str, scale: int, width: int | None = None) -> None:
    w = width if width else CANVAS_1X
    tmp = OUT / f".{name}.svg"
    tmp.write_text(text)
    prefix = "" if scale == 1 else "x2-"
    subprocess.run(["rsvg-convert", "-w", str(w * scale), str(tmp), "-o", str(OUT / f"{prefix}{name}.png")],
                   check=True)
    tmp.unlink()


def build(scale: int) -> None:
    body = logo.body_path()
    tab = logo.tab_path()
    W = logo.WHITE
    L = logo.LIME
    # body reveal: angular wipe around the bowl, starting at the stem
    for i in range(REVEAL_FRAMES):
        e = (i + 1) / REVEAL_FRAMES
        e = e * e * (3 - 2 * e)
        raster(svg(f'<path d="{body}" fill="{W}" mask="url(#m)"/>',
                   f'<mask id="m"><g fill="#fff">{wedge(360 * e)}</g></mask>'),
               f"reveal-{i}", scale)
    raster(svg(f'<path d="{body}" fill="{W}"/>'), "body", scale)
    raster(svg(f'<path d="{tab}" fill="{L}"/>'), "tab", scale)
    raster(svg(f'<path d="{tab}" fill="{L}" filter="url(#b)"/>'
               f'<rect x="{logo.TILE_ORIGIN[0] + logo.TILE + logo.TILE_GAP}" y="{logo.TILE_ORIGIN[1]}" '
               f'width="{logo.TILE}" height="{logo.TILE}" rx="{logo.TILE_R}" fill="{L}" filter="url(#b)"/>',
               '<filter id="b" x="-1" y="-1" width="3" height="3"><feGaussianBlur stdDeviation="34"/></filter>'),
           "glow", scale)
    for i, (x, y, acc) in enumerate(logo.tile_rects()):
        raster(svg(f'<rect x="{x}" y="{y}" width="{logo.TILE}" height="{logo.TILE}" rx="{logo.TILE_R}" '
                   f'fill="{L if acc else logo.SLATE}"/>'), f"tile-{i}", scale)
    # light sweep, clipped to body + tab
    for i in range(SWEEP_FRAMES):
        x = -560 + 1120 * i / (SWEEP_FRAMES - 1)
        raster(svg(f'<g clip-path="url(#c)"><rect x="{x - 90:.1f}" y="-900" width="180" height="1800" '
                   f'fill="url(#g)" transform="rotate(20)"/></g>',
                   f'<clipPath id="c"><path d="{body}"/><path d="{tab}"/></clipPath>'
                   '<linearGradient id="g" x1="0" x2="1"><stop offset="0" stop-color="#fff" stop-opacity="0"/>'
                   '<stop offset=".5" stop-color="#fff" stop-opacity=".5"/>'
                   '<stop offset="1" stop-color="#fff" stop-opacity="0"/></linearGradient>'),
               f"sweep-{i}", scale)
    # initialization point + formation lines (through the tile-grid gaps)
    gx, gy = GRID_C
    raster(svg(f'<circle cx="{gx}" cy="{gy}" r="70" fill="url(#p)"/>'
               f'<circle cx="{gx}" cy="{gy}" r="9" fill="#F7FFE6"/>',
               f'<radialGradient id="p"><stop offset="0" stop-color="{L}" stop-opacity=".9"/>'
               f'<stop offset=".35" stop-color="{L}" stop-opacity=".35"/>'
               f'<stop offset="1" stop-color="{L}" stop-opacity="0"/></radialGradient>'), "point", scale)
    for i in range(LINE_FRAMES):
        e = (i + 1) / LINE_FRAMES
        e = 1 - (1 - e) ** 3
        ln = 150 * e
        raster(svg(f'<g stroke="{L}" stroke-width="5" stroke-linecap="round" stroke-opacity=".85">'
                   f'<path d="M{gx - ln:.1f} {gy}H{gx + ln:.1f}M{gx} {gy - ln:.1f}V{gy + ln:.1f}"/></g>'),
               f"lines-{i}", scale)
    # static final mark (reduced motion, shutdown, fallback)
    raster(svg(logo.mark_group("dark")), "static", scale)
    # wordmark
    d, ww = logo.wordmark_paths()
    pad = 8
    wm = (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{-pad} {-logo.WM_ASC - pad} '
          f'{ww + 2 * pad} {logo.WM_X + logo.WM_ASC + 2 * pad}"><path d="{d}" fill="none" '
          f'stroke="{W}" stroke-width="{logo.WM_W}"/></svg>')
    raster(wm, "wordmark", scale, width=138)
    # loader segments (four tiles in a row)
    for name, fill, op in (("seg-off", logo.WHITE, 0.10), ("seg-on", L, 1.0)):
        raster(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 28 6"><rect width="28" height="6" rx="3" '
               f'fill="{fill}" fill-opacity="{op}"/></svg>', name, scale, width=28)
    # password field
    raster('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 260 40"><rect x=".5" y=".5" width="259" '
           'height="39" rx="12" fill="#101419" stroke="#2A323C"/></svg>', "entry", scale, width=260)
    raster(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><circle cx="5" cy="5" r="4" '
           f'fill="{logo.WHITE}"/></svg>', "bullet", scale, width=10)


def main() -> int:
    if not shutil.which("rsvg-convert"):
        print("build.py: rsvg-convert is required", file=sys.stderr)
        return 1
    if OUT.exists():
        for p in OUT.glob("*.png"):
            p.unlink()
    OUT.mkdir(parents=True, exist_ok=True)
    for scale in (1, 2):
        build(scale)
    # geometry the script needs, in 1x pixels
    k = CANVAS_1X / VIEW[2]
    tile_off = []
    for x, y, _ in logo.tile_rects():
        cx, cy = x + logo.TILE / 2, y + logo.TILE / 2
        tile_off.append(((GRID_C[0] - cx) * k, (GRID_C[1] - cy) * k))
    # UKI stub splash (dmon boot install --fast): keep a finished Dmon lockup
    # visible in the small hand-off gaps before Plymouth starts and after it
    # exits. The mark and wordmark use the same positions as the final Plymouth
    # frame, so the transition does not leave a lone accent dot on black.
    if not shutil.which("magick"):
        print("build.py: ImageMagick is required", file=sys.stderr)
        return 1
    wordmark_x = (CANVAS_1X - 138) // 2
    subprocess.run(["magick", "-size", f"{CANVAS_1X}x{CANVAS_1X + 112}", "xc:#090B0E",
                    str(OUT / "static.png"), "-geometry", "+0+0", "-composite",
                    str(OUT / "wordmark.png"), "-geometry", f"+{wordmark_x}+249", "-composite",
                    "-alpha", "off", "-type", "TrueColor",
                    f"BMP3:{OUT / 'dmon-stub.bmp'}"], check=True)
    script = (HERE / "dmon.script.in").read_text()
    script = script.replace("@TILE_OFFSETS@", "\n".join(
        f"tile_dx[{i}] = {dx:.1f}; tile_dy[{i}] = {dy:.1f};" for i, (dx, dy) in enumerate(tile_off)))
    script = script.replace("@REVEAL_FRAMES@", str(REVEAL_FRAMES))
    script = script.replace("@SWEEP_FRAMES@", str(SWEEP_FRAMES))
    script = script.replace("@LINE_FRAMES@", str(LINE_FRAMES))
    (OUT / "dmon.script").write_text(script)
    shutil.copy(HERE / "dmon.plymouth", OUT / "dmon.plymouth")
    size = sum(p.stat().st_size for p in OUT.iterdir())
    print(f"Dmon Awakening: {len(list(OUT.iterdir()))} files, {size // 1024} KiB in {OUT.relative_to(REPO)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
