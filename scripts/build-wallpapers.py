#!/usr/bin/env python3
"""Dmon wallpaper collection - original, generated, resolution-exact.

    scripts/build-wallpapers.py OUTDIR [--sizes 2560x1440,1920x1080] [--all]

Collections (each in a branded and a logo-free variant):
  void      dark architectural tiling, one lime tile
  geometry  field of 2x2 tile clusters radiating from a focal point
  minimal   quiet gradient; branded variant carries a faint mark

--all renders every standard size: 1920x1080 2560x1440 3840x2160
3440x1440 (ultrawide) 1080x1920 (portrait). Default: the sizes of the
connected outputs (via swaymsg) or 2560x1440.
"""
from __future__ import annotations

import argparse
import json
import random
import shutil
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "branding"))
import logo  # noqa: E402

ALL = ["1920x1080", "2560x1440", "3840x2160", "3440x1440", "1080x1920"]
BG0, BG1, SURF, LIME = "#090B0E", "#101419", "#181D24", logo.LIME


def grad_bg(w, h, fx=0.32, fy=0.28):
    return (f'<defs><radialGradient id="bg" cx="{fx}" cy="{fy}" r="{max(w, h) / min(w, h) * 0.9:.2f}" '
            f'gradientUnits="objectBoundingBox"><stop offset="0" stop-color="#151B22"/>'
            f'<stop offset=".55" stop-color="{BG1}"/><stop offset="1" stop-color="{BG0}"/></radialGradient>'
            f'<radialGradient id="glow"><stop offset="0" stop-color="{LIME}" stop-opacity=".22"/>'
            f'<stop offset="1" stop-color="{LIME}" stop-opacity="0"/></radialGradient></defs>'
            f'<rect width="{w}" height="{h}" fill="url(#bg)"/>')


def split(rng, x, y, w, h, depth, out, minsz):
    if depth == 0 or (w < minsz * 2 and h < minsz * 2):
        out.append((x, y, w, h))
        return
    horiz = w > h if rng.random() > 0.2 else w <= h
    r = rng.choice([0.5, 0.382, 0.618, 0.5])
    if horiz and w >= minsz * 2:
        a = w * r
        split(rng, x, y, a, h, depth - 1, out, minsz)
        split(rng, x + a, y, w - a, h, depth - 1, out, minsz)
    elif h >= minsz * 2:
        a = h * r
        split(rng, x, y, w, a, depth - 1, out, minsz)
        split(rng, x, y + a, w, h - a, depth - 1, out, minsz)
    else:
        out.append((x, y, w, h))


def void(w, h, branded):
    s = min(w, h) / 1440
    rng = random.Random(7)
    portrait = h > w
    # the tiled structure occupies the right (or lower) region; generous negative space elsewhere
    rx, ry = (0.06 * w, 0.40 * h) if portrait else (0.46 * w, 0.14 * h)
    rw, rh = (0.88 * w, 0.50 * h) if portrait else (0.48 * w, 0.72 * h)
    tiles = []
    split(rng, rx, ry, rw, rh, 4, tiles, 120 * s)
    gap = 14 * s
    parts = [grad_bg(w, h, 0.72 if not portrait else 0.5, 0.40 if not portrait else 0.62)]
    # accent: the smallest tile in the upper half of the structure
    upper = [i for i, t in enumerate(tiles) if t[1] + t[3] / 2 < ry + rh / 2] or list(range(len(tiles)))
    acc = min(upper, key=lambda i: tiles[i][2] * tiles[i][3])
    for i, (x, y, tw, th) in enumerate(tiles):
        x, y, tw, th = x + gap / 2, y + gap / 2, tw - gap, th - gap
        a = 0.025 + 0.05 * rng.random()
        if i == acc:
            parts.append(f'<circle cx="{x + tw / 2:.1f}" cy="{y + th / 2:.1f}" r="{max(tw, th) * 1.1:.1f}" fill="url(#glow)" opacity=".7"/>')
            parts.append(f'<rect x="{x:.1f}" y="{y:.1f}" width="{tw:.1f}" height="{th:.1f}" rx="{10 * s:.1f}" '
                         f'fill="{LIME}" fill-opacity=".72"/>')
            continue
        parts.append(f'<rect x="{x:.1f}" y="{y:.1f}" width="{tw:.1f}" height="{th:.1f}" rx="{10 * s:.1f}" '
                     f'fill="#FFFFFF" fill-opacity="{a:.3f}" stroke="#FFFFFF" stroke-opacity=".06" '
                     f'stroke-width="{max(1, 1.2 * s):.1f}"/>')
    if branded:
        parts.append(_mark(w, h, s, "corner"))
    return parts


def geometry(w, h, branded):
    s = min(w, h) / 1440
    cell = 64 * s
    t = 26 * s
    g = 6 * s
    fx, fy = (0.68 * w, 0.46 * h) if w >= h else (0.5 * w, 0.6 * h)
    parts = [grad_bg(w, h, fx / w, fy / h)]
    rng = random.Random(3)
    maxd = (w * w + h * h) ** 0.5 * 0.42
    lit = None
    for gy in range(int(h // cell) + 1):
        for gx in range(int(w // cell) + 1):
            cx, cy = gx * cell + cell / 2, gy * cell + cell / 2
            d = ((cx - fx) ** 2 + (cy - fy) ** 2) ** 0.5
            a = max(0.0, 1 - d / maxd) ** 2.2 * 0.16
            if a < 0.008:
                continue
            for k, (dx, dy) in enumerate(((0, 0), (1, 0), (0, 1), (1, 1))):
                x = cx - t - g / 2 + dx * (t + g)
                y = cy - t - g / 2 + dy * (t + g)
                aa = a * (0.6 + 0.4 * rng.random())
                parts.append(f'<rect x="{x:.1f}" y="{y:.1f}" width="{t:.1f}" height="{t:.1f}" rx="{5 * s:.1f}" '
                             f'fill="#FFFFFF" fill-opacity="{aa:.3f}"/>')
            if lit is None and d < cell:
                lit = (cx + g / 2, cy - t - g / 2)
    if lit:
        x, y = lit
        parts.append(f'<circle cx="{x + t / 2:.1f}" cy="{y + t / 2:.1f}" r="{t * 5:.1f}" fill="url(#glow)"/>')
        parts.append(f'<rect x="{x:.1f}" y="{y:.1f}" width="{t:.1f}" height="{t:.1f}" rx="{5 * s:.1f}" fill="{LIME}"/>')
    if branded:
        parts.append(_mark(w, h, s, "corner"))
    return parts


def minimal(w, h, branded):
    s = min(w, h) / 1440
    parts = [grad_bg(w, h, 0.5, 0.42)]
    if branded:
        parts.append(_mark(w, h, s, "center"))
    return parts


def _mark(w, h, s, where):
    x0, y0, x1, y1 = logo.bbox()
    mh = (y1 - y0)
    if where == "corner":
        size = 46 * s
        k = size / mh
        tx = w - 64 * s - (x1 - x0) * k
        ty = h - 64 * s - size
        op = 0.55
    else:
        size = 220 * s
        k = size / mh
        tx = w / 2 - (x1 + x0) / 2 * k
        ty = h * 0.44 - size / 2
        op = 0.10
    return (f'<g opacity="{op}" transform="translate({tx - x0 * k:.1f} {ty - y0 * k:.1f}) scale({k:.5f})">'
            f'{logo.mark_group("dark")}</g>')


COLLECTIONS = {"void": void, "geometry": geometry, "minimal": minimal}


def output_sizes() -> list[str]:
    try:
        outs = json.loads(subprocess.run(["swaymsg", "-t", "get_outputs"], capture_output=True,
                                         text=True, check=True).stdout)
        sizes = []
        for o in outs:
            m = o.get("current_mode") or {}
            if m.get("width"):
                t = o.get("transform", "normal")
                wh = (m["height"], m["width"]) if t in ("90", "270", "flipped-90", "flipped-270") else (m["width"], m["height"])
                sizes.append(f"{wh[0]}x{wh[1]}")
        return sorted(set(sizes)) or ["2560x1440"]
    except (OSError, subprocess.CalledProcessError, ValueError):
        return ["2560x1440"]


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--sizes")
    ap.add_argument("--all", action="store_true")
    a = ap.parse_args()
    if not shutil.which("rsvg-convert"):
        print("build-wallpapers: rsvg-convert is required", file=sys.stderr)
        return 1
    sizes = ALL if a.all else (a.sizes.split(",") if a.sizes else output_sizes())
    out = Path(a.out).expanduser()
    out.mkdir(parents=True, exist_ok=True)
    n = 0
    for size in sizes:
        w, h = map(int, size.lower().split("x"))
        for name, fn in COLLECTIONS.items():
            for branded in (False, True):
                body = "".join(fn(w, h, branded))
                svg = f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">{body}</svg>'
                stem = f"dmon-{name}{'' if branded else '-clean'}-{w}x{h}"
                tmp = out / f".{stem}.svg"
                tmp.write_text(svg)
                subprocess.run(["rsvg-convert", str(tmp), "-o", str(out / f"{stem}.png")], check=True)
                tmp.unlink()
                n += 1
    print(f"{n} wallpapers in {out} ({', '.join(sizes)})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
