#!/usr/bin/env python3
"""Trace the Dmon lion into vector layers for dmon-build.

    scripts/trace-lion.py   (needs python3-pil, python3-numpy and potrace)

Reads assets/brand/source/dmon-lion.png (transparent background, black, white
and lime artwork) and writes rust/dmon-build/assets/lion.svg. Every logo asset
is drawn from that file by `rust/dmon-build/run.sh brand`, so run this only
when the source artwork changes.

Layers, in source pixels with (0, 0) at the centre of the lion's box:
  silhouette, white, lime   the full-colour lion, painted in that order
  light                     white and lime as one shape (one colour on dark)
  dark                      black and lime as one shape (one colour on light)
  small-*                   the same for 16-32 px: slivers thinner than about
                            half a pixel at 24 px are dropped, gaps closed
"""
import re
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image, ImageFilter

REPO = Path(__file__).resolve().parent.parent
SOURCE = REPO / "assets/brand/source/dmon-lion.png"
TARGET = REPO / "rust/dmon-build/assets/lion.svg"
# the lion's own colours
INK, WHITE, LIME = "#0A090B", "#FFFFFF", "#B7F907"
SMALL_RADIUS = 7  # source pixels


def masks(path):
    rgba = np.asarray(Image.open(path).convert("RGBA")).astype(int)
    r, g, b, a = (rgba[..., i] for i in range(4))
    opaque = a > 127
    lime = opaque & (g > 150) & (g - b > 90) & (r < g + 10)
    white = opaque & ~lime & (r > 150) & (g > 150) & (b > 150)
    return opaque, white, lime


def picture(mask):
    return Image.fromarray(np.where(mask, 255, 0).astype("uint8"))


def opened(im, size):
    return im.filter(ImageFilter.MinFilter(size)).filter(ImageFilter.MaxFilter(size))


def closed(im, size):
    return im.filter(ImageFilter.MaxFilter(size)).filter(ImageFilter.MinFilter(size))


def parse(d):
    """Potrace's relative path data -> absolute commands."""
    tokens = re.findall(r"[MmLlCcZz]|-?\d+(?:\.\d+)?", d)
    out, i, cmd = [], 0, None
    x = y = sx = sy = 0.0

    def number():
        nonlocal i
        i += 1
        return float(tokens[i - 1])

    while i < len(tokens):
        if tokens[i] in "MmLlCcZz":
            cmd = tokens[i]
            i += 1
            if cmd in "Zz":
                out.append(("Z",))
                x, y = sx, sy
                continue
        if cmd in "Mm":
            px, py = number(), number()
            x, y = (x + px, y + py) if cmd == "m" else (px, py)
            sx, sy = x, y
            out.append(("M", x, y))
            cmd = "l" if cmd == "m" else "L"
        elif cmd in "Ll":
            px, py = number(), number()
            x, y = (x + px, y + py) if cmd == "l" else (px, py)
            out.append(("L", x, y))
        else:
            p = [number() for _ in range(6)]
            if cmd == "c":
                p = [v + (x if k % 2 == 0 else y) for k, v in enumerate(p)]
            x, y = p[4], p[5]
            out.append(("C", *p))
    return out


def number_text(v):
    text = f"{v:.1f}".rstrip("0").rstrip(".")
    return "0" if text == "-0" else text


def trace(image, height, centre, work, speckle, smooth):
    pbm = work / "layer.pbm"
    image.point(lambda v: 0 if v > 127 else 255).convert("1").save(pbm)
    svg = work / "layer.svg"
    subprocess.run(["potrace", "-b", "svg", "--flat", "-u", "10", "-t", str(speckle), "-a", str(smooth),
                    "-O", "0.4", "-o", str(svg), str(pbm)], check=True)
    d = " ".join(re.findall(r'd="([^"]+)"', svg.read_text(), re.S))
    cx, cy = centre
    parts = []
    for c in parse(d):
        if c[0] == "Z":
            parts.append("Z")
            continue
        points = [(c[k] * 0.1 - cx, height - c[k + 1] * 0.1 - cy) for k in range(1, len(c), 2)]
        parts.append(c[0] + " ".join(f"{number_text(a)} {number_text(b)}" for a, b in points))
    return "".join(parts)


def main():
    opaque, white, lime = masks(SOURCE)
    height = opaque.shape[0]
    x0, y0, x1, y1 = picture(opaque).getbbox()
    centre = ((x0 + x1) / 2, (y0 + y1) / 2)
    size = 2 * SMALL_RADIUS + 1
    small = {
        "silhouette": closed(picture(opaque), size),
        "white": opened(picture(white), size),
        "lime": opened(picture(lime), size),
    }
    small["light"] = Image.fromarray(np.maximum(np.asarray(small["white"]), np.asarray(small["lime"])))
    small["dark"] = Image.fromarray(np.where(np.asarray(small["white"]) > 127, 0, np.asarray(small["silhouette"])).astype("uint8"))
    layers = {
        "silhouette": picture(opaque), "white": picture(white), "lime": picture(lime),
        "light": picture(white | lime), "dark": picture(opaque & ~white),
    }
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        paths = {name: trace(im, height, centre, work, 6, 1.0) for name, im in layers.items()}
        paths |= {f"small-{name}": trace(im, height, centre, work, 40, 1.2) for name, im in small.items()}
    hw, hh = (x1 - x0) / 2, (y1 - y0) / 2
    fills = {"silhouette": INK, "white": WHITE, "lime": LIME}
    shown = "\n  ".join(f'<path id="{n}" fill="{fills[n]}" d="{paths[n]}"/>' for n in fills)
    hidden = "\n    ".join(f'<path id="{n}" d="{d}"/>' for n, d in paths.items() if n not in fills)
    TARGET.write_text(
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{number_text(-hw)} {number_text(-hh)} '
        f'{number_text(2 * hw)} {number_text(2 * hh)}" data-box="{number_text(hw)} {number_text(hh)}">\n'
        f"  <!-- GENERATED by scripts/trace-lion.py from assets/brand/source/dmon-lion.png -->\n"
        f'  {shown}\n  <g display="none">\n    {hidden}\n  </g>\n</svg>\n'
    )
    print(f"{TARGET.relative_to(REPO)}: {TARGET.stat().st_size // 1024} KiB, box {2 * hw:g} x {2 * hh:g}")


if __name__ == "__main__":
    sys.exit(main())
