#!/usr/bin/env python3
"""Offline preview of Dmon Awakening: replays the dmon.script timeline with
pycairo using the generated layers, and writes PNG frames (and a GIF if
ImageMagick is available).

This checks assets, layout and timing. It does NOT exercise Plymouth's
script interpreter; for that use `dmon boot preview` once Plymouth is
installed (runs plymouthd in a test session).

    boot/plymouth/preview.py OUTDIR [--width 1920 --height 1080] [--gif]
"""
from __future__ import annotations

import argparse
import math
import shutil
import subprocess
from pathlib import Path

import cairo

THEME = Path(__file__).resolve().parent / "dmon"


def clamp01(v): return max(0.0, min(1.0, v))
def ease(v): v = clamp01(v); return v * v * (3 - 2 * v)
def span(t, a, b): return clamp01((t - a) / (b - a))


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--width", type=int, default=1920)
    ap.add_argument("--height", type=int, default=1080)
    ap.add_argument("--frames", type=int, default=190)
    ap.add_argument("--gif", action="store_true")
    a = ap.parse_args()
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    W, H = a.width, a.height
    k, pre = (2, "x2-") if H >= 1800 else (1, "")
    cache = {}

    def img(name):
        if name not in cache:
            cache[name] = cairo.ImageSurface.create_from_png(str(THEME / f"{pre}{name}.png"))
        return cache[name]

    script = (THEME / "dmon.script").read_text()
    offs = {}
    for ln in script.splitlines():
        if ln.startswith("tile_dx["):
            parts = ln.replace(";", "").split()
            i = int(ln[8])
            offs[i] = (float(parts[2]), float(parts[5]))
    C = img("static").get_width()
    cx = W / 2
    my = H / 2 - 56 * k
    mx0, my0 = cx - C / 2, my - C / 2
    wm = img("wordmark")
    wm_x, wm_y = cx - wm.get_width() / 2, my + C * 0.37 + 26 * k
    seg = img("seg-off")
    sw, sg = seg.get_width(), 6 * k
    lx = cx - (4 * sw + 3 * sg) / 2
    ly = wm_y + wm.get_height() + 30 * k

    for t in range(1, a.frames + 1):
        s = cairo.ImageSurface(cairo.FORMAT_RGB24, W, H)
        cr = cairo.Context(s)
        cr.set_source_rgb(0.035, 0.043, 0.055)
        cr.paint()

        def put(name, x, y, op):
            if op <= 0:
                return
            cr.set_source_surface(img(name), x, y)
            cr.paint_with_alpha(min(op, 1.0))

        g = ease(span(t, 62, 74)) * 0.6 - ease(span(t, 74, 92)) * 0.38
        put("glow", mx0, my0, clamp01(g))
        li = int(span(t, 10, 28) * 9)
        put(f"lines-{li}", mx0, my0, ease(span(t, 10, 14)) * (1 - ease(span(t, 32, 46))))
        p = ease(span(t, 0, 10)) * (1 + 0.25 * math.sin(span(t, 8, 22) * math.pi)) * (1 - ease(span(t, 30, 46)))
        put("point", mx0, my0, clamp01(p))
        for i in range(4):
            e = ease(span(t, 18 + 3 * i, 40 + 3 * i))
            put(f"tile-{i}", mx0 + offs[i][0] * k * (1 - e), my0 + offs[i][1] * k * (1 - e), e)
        if t >= 36:
            put("body" if t >= 62 else f"reveal-{int(span(t, 36, 62) * 23)}", mx0, my0, 1)
        e = ease(span(t, 58, 70))
        put("tab", mx0, my0 - 12 * k * (1 - e), e)
        if 66 <= t < 84:
            put(f"sweep-{int(span(t, 66, 83) * 11)}", mx0, my0, 1)
        e = ease(span(t, 74, 92))
        put("wordmark", wm_x, wm_y + 10 * k * (1 - e), e)
        fade = ease(span(t, 86, 100))
        head = (t % 70) / 70 * 5 - 0.5
        for i in range(4):
            v = clamp01(1 - abs(head - i) / 1.25)
            put("seg-off", lx + i * (sw + sg), ly, fade)
            put("seg-on", lx + i * (sw + sg), ly, v * v * fade)
        s.write_to_png(str(out / f"f{t:04d}.png"))

    if a.gif and shutil.which("magick"):
        frames = sorted(out.glob("f*.png"))[::2]          # 25 fps
        subprocess.run(["magick", "-delay", "4", "-loop", "0", *map(str, frames),
                        "-resize", "50%", "-layers", "Optimize", str(out / "awakening.gif")], check=True)
        print(out / "awakening.gif")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
