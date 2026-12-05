"""Dmon logo geometry: the single source for every logo asset.

The mark is a lowercase "d" built from four parts, traced from the reference
artwork (~/logo) and redrawn as clean geometry:

  bowl  - a thick ring, opened at the top right by a vertical cut
  stem  - the right-hand upright, tangent to the bowl, with a slanted top
  tab   - the lime parallelogram floating above the stem (the "spark")
  tiles - a 2x2 grid of rounded tiles inside the bowl (tiled windows);
          the top-right tile is lime

All coordinates are in "mark units" with the bowl centre at (0, 0) and +y
pointing down. ``mark_svg`` and friends return plain SVG strings; nothing here
touches the filesystem.
"""
from __future__ import annotations

import math

# ---------------------------------------------------------------- geometry
R = 270.0          # bowl outer radius
T = 108.0          # stroke weight (bowl ring == stem width)
r = R - T          # bowl inner radius
GAP = 36.0         # the cut between bowl end / stem / tab
SLOPE = 0.5        # rise of every slanted edge (tab + stem top)
TAB_OVER = 52.0    # how far the tab overhangs the stem on the right
TAB_H = 128.0      # vertical edge height of the tab
TAB_ROUND = 24.0   # rounding of the tab's top-left / bottom-right corners
TILE = 104.0
TILE_GAP = 24.0
TILE_R = 18.0
TILE_ORIGIN = (-108.0, -108.0)   # top-left of the 2x2 grid

# small-size mark (16-32 px): heavier stroke, no inner grey tiles
SMALL = dict(R=270.0, T=128.0, GAP=44.0, TAB_H=140.0)

# Palette (Dmon Void) -- brand constants, not theme tokens.
WHITE = "#F4F6F8"
INK = "#090B0E"
LIME = "#B8F53D"
LIME_DEEP = "#5E8A00"   # lime that keeps >= 3:1 on white
SLATE = "#4A5463"       # tile grey on dark
SLATE_LIGHT = "#A4ADB8" # tile grey on light


def _f(v: float) -> str:
    s = f"{v:.2f}".rstrip("0").rstrip(".")
    return "0" if s == "-0" else s


def body_path(R=R, T=T, GAP=GAP, **_) -> str:
    """Bowl + stem as one closed outline (even-odd not needed)."""
    r = R - T
    xe = r - GAP                                   # x of the vertical cut
    p1 = (xe, -math.sqrt(R * R - xe * xe))        # outer arc end
    p2 = (xe, -math.sqrt(r * r - xe * xe))        # inner arc end
    top_r = -R - 13.0
    top_l = top_r + T * SLOPE
    return (
        f"M{_f(p1[0])} {_f(p1[1])}"
        f"A{_f(R)} {_f(R)} 0 1 0 {_f(R)} 0"          # long way round, via the left
        f"V{_f(top_r)}"
        f"L{_f(r)} {_f(top_l)}"
        f"V0"
        f"A{_f(r)} {_f(r)} 0 1 1 {_f(p2[0])} {_f(p2[1])}"
        f"Z"
    )


def _rounded_poly(pts, radii) -> str:
    """Closed polygon with per-corner quadratic rounding (radius 0 = sharp)."""
    out = []
    n = len(pts)
    for i in range(n):
        p0, p, p1 = pts[i - 1], pts[i], pts[(i + 1) % n]
        rad = radii[i]
        if rad <= 0:
            out.append(("L", p))
            continue
        def toward(a, b, d):
            dx, dy = b[0] - a[0], b[1] - a[1]
            ln = math.hypot(dx, dy)
            return (a[0] + dx / ln * d, a[1] + dy / ln * d)
        a = toward(p, p0, rad)
        b = toward(p, p1, rad)
        out.append(("L", a))
        out.append(("Q", p, b))
    d = ""
    for j, seg in enumerate(out):
        if seg[0] == "L":
            d += ("M" if j == 0 else "L") + f"{_f(seg[1][0])} {_f(seg[1][1])}"
        else:
            d += f"Q{_f(seg[1][0])} {_f(seg[1][1])} {_f(seg[2][0])} {_f(seg[2][1])}"
    return d + "Z"


def tab_path(R=R, T=T, GAP=GAP, TAB_H=TAB_H, **_) -> str:
    r = R - T
    top_r = -R - 13.0
    top_l = top_r + T * SLOPE
    x0, x1 = r, R + TAB_OVER
    yb0 = top_l - GAP * 1.0                       # bottom-left
    yb1 = yb0 - (x1 - x0) * SLOPE                 # bottom-right
    pts = [(x0, yb0 - TAB_H), (x1, yb1 - TAB_H), (x1, yb1), (x0, yb0)]
    return _rounded_poly(pts, [TAB_ROUND, 6, TAB_ROUND, 4])


def tile_rects():
    """[(x, y, accent?), ...] for the 2x2 grid; top-right is the lime one."""
    x0, y0 = TILE_ORIGIN
    out = []
    for row in range(2):
        for col in range(2):
            out.append((x0 + col * (TILE + TILE_GAP), y0 + row * (TILE + TILE_GAP),
                        row == 0 and col == 1))
    return out


def bbox(small=False):
    g = SMALL if small else {}
    Rr = g.get("R", R)
    Tt = g.get("T", T)
    gap = g.get("GAP", GAP)
    th = g.get("TAB_H", TAB_H)
    rr = Rr - Tt
    top_r = -Rr - 13.0
    top_l = top_r + Tt * SLOPE
    yb1 = top_l - gap - (Rr + TAB_OVER - rr) * SLOPE
    return (-Rr, yb1 - th, Rr + TAB_OVER, Rr)    # x0, y0, x1, y1


# ---------------------------------------------------------------- wordmark
# Geometric lowercase built from strokes that share the mark's proportions:
# x-height 200, stroke 56, ascender of the "d" 92 above x-height.
WM_X = 200.0
WM_W = 56.0
WM_ASC = 92.0
WM_TRACK = 44.0


def wordmark_paths():
    """Return (stroke-path, width). Stroke with WM_W, butt caps."""
    h, w = WM_X, WM_W
    ro = (h - w) / 2                    # bowl/arch centre-line radius (72)
    x = 0.0
    d = ""
    # d: bowl + stem reaching the ascender
    cx = x + w / 2 + ro
    d += f"M{_f(cx)} {_f(w/2)}A{_f(ro)} {_f(ro)} 0 1 0 {_f(cx)} {_f(h - w/2)}" \
         f"A{_f(ro)} {_f(ro)} 0 0 0 {_f(cx)} {_f(w/2)}"
    sx = cx + ro
    d += f"M{_f(sx)} {_f(-WM_ASC)}V{_f(h)}"
    x = sx + w / 2 + WM_TRACK
    # m: stem + two arches
    a = (h - w / 2) / 1.0
    sx0 = x + w / 2
    arch_r = ro * 0.9
    d += f"M{_f(sx0)} {_f(h)}V{_f(0)}"
    for k in range(2):
        xa = sx0 + k * 2 * arch_r
        d += f"M{_f(xa)} {_f(h)}V{_f(w/2 + arch_r)}" \
             f"A{_f(arch_r)} {_f(arch_r)} 0 0 1 {_f(xa + 2*arch_r)} {_f(w/2 + arch_r)}V{_f(h)}"
    x = sx0 + 4 * arch_r + w / 2 + WM_TRACK
    # o
    cx = x + w / 2 + ro
    d += f"M{_f(cx)} {_f(w/2)}A{_f(ro)} {_f(ro)} 0 1 0 {_f(cx)} {_f(h - w/2)}" \
         f"A{_f(ro)} {_f(ro)} 0 0 0 {_f(cx)} {_f(w/2)}"
    x = cx + ro + w / 2 + WM_TRACK
    # n
    sx0 = x + w / 2
    d += f"M{_f(sx0)} {_f(h)}V0"
    d += f"M{_f(sx0)} {_f(h)}V{_f(w/2 + ro)}" \
         f"A{_f(ro)} {_f(ro)} 0 0 1 {_f(sx0 + 2*ro)} {_f(w/2 + ro)}V{_f(h)}"
    width = sx0 + 2 * ro + w / 2
    return d, width


# ---------------------------------------------------------------- SVG output
SCHEMES = {
    #           body      tiles        tab+accent tile
    "dark":    (WHITE,    SLATE,       LIME),
    "light":   (INK,      SLATE_LIGHT, LIME_DEEP),
    "white":   ("#FFFFFF", None,       "#FFFFFF"),    # monochrome: tiles knocked out
    "black":   ("#000000", None,       "#000000"),
    "accent":  (LIME,     None,        LIME),
    "symbolic": ("currentColor", None, "currentColor"),
}


def mark_group(scheme="dark", small=False) -> str:
    body, tiles, accent = SCHEMES[scheme]
    g = SMALL if small else {}
    parts = [f'<path fill="{body}" d="{body_path(**g)}"/>',
             f'<path fill="{accent}" d="{tab_path(**g)}"/>']
    for x, y, is_acc in tile_rects():
        if small and not is_acc:
            continue
        if tiles is None and not is_acc and scheme not in ("white", "black", "symbolic", "accent"):
            continue
        if is_acc:
            fill = accent
        elif tiles is None:
            # monochrome: keep the grid readable as outlined tiles
            parts.append(f'<rect x="{_f(x+14)}" y="{_f(y+14)}" width="{_f(TILE-28)}" '
                         f'height="{_f(TILE-28)}" rx="{_f(TILE_R-6)}" fill="none" '
                         f'stroke="{body}" stroke-width="20"/>')
            continue
        else:
            fill = tiles
        if small and is_acc:
            # one bold tile centred in the bowl
            parts.append(f'<rect x="-78" y="-78" width="156" height="156" rx="26" fill="{fill}"/>')
            continue
        parts.append(f'<rect x="{_f(x)}" y="{_f(y)}" width="{_f(TILE)}" height="{_f(TILE)}" '
                     f'rx="{_f(TILE_R)}" fill="{fill}"/>')
    return "\n  ".join(parts)


def _svg(view, inner, title, bg=None) -> str:
    x, y, w, h = view
    bgrect = f'\n  <rect x="{_f(x)}" y="{_f(y)}" width="{_f(w)}" height="{_f(h)}" fill="{bg}"/>' if bg else ""
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{_f(x)} {_f(y)} {_f(w)} {_f(h)}" '
            f'role="img" aria-label="{title}">\n  <title>{title}</title>{bgrect}\n  {inner}\n</svg>\n')


def mark_svg(scheme="dark", small=False, pad=0.08, bg=None, square=True) -> str:
    x0, y0, x1, y1 = bbox(small)
    w, h = x1 - x0, y1 - y0
    if square:
        s = max(w, h) * (1 + 2 * pad)
        cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
        view = (cx - s / 2, cy - s / 2, s, s)
    else:
        p = max(w, h) * pad
        view = (x0 - p, y0 - p, w + 2 * p, h + 2 * p)
    return _svg(view, mark_group(scheme, small), "Dmon", bg)


def app_icon_svg() -> str:
    """Rounded-square app tile, Void background, the full mark inside."""
    x0, y0, x1, y1 = bbox()
    w, h = x1 - x0, y1 - y0
    s = max(w, h) * 1.42
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    vx, vy = cx - s / 2, cy - s / 2
    rad = s * 0.225
    inner = (f'<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1">'
             f'<stop offset="0" stop-color="#151a20"/><stop offset="1" stop-color="#090B0E"/>'
             f'</linearGradient></defs>\n  '
             f'<rect x="{_f(vx)}" y="{_f(vy)}" width="{_f(s)}" height="{_f(s)}" rx="{_f(rad)}" fill="url(#g)"/>\n  '
             f'<rect x="{_f(vx+3)}" y="{_f(vy+3)}" width="{_f(s-6)}" height="{_f(s-6)}" rx="{_f(rad-3)}" '
             f'fill="none" stroke="#FFFFFF" stroke-opacity=".08" stroke-width="6"/>\n  '
             + mark_group("dark"))
    return _svg((vx, vy, s, s), inner, "Dmon")


def wordmark_svg(color=WHITE, pad=24.0) -> str:
    d, width = wordmark_paths()
    y0 = -WM_ASC - pad
    h = WM_X + WM_ASC + 2 * pad
    inner = (f'<path d="{d}" fill="none" stroke="{color}" stroke-width="{_f(WM_W)}" '
             f'stroke-linecap="butt" stroke-linejoin="round"/>')
    return _svg((-pad, y0, width + 2 * pad, h), inner, "dmon")


def lockup_svg(scheme="dark", layout="horizontal", bg=None, tagline=False) -> str:
    body = SCHEMES[scheme][0]
    accent = SCHEMES[scheme][2]
    x0, y0, x1, y1 = bbox()
    mw, mh = x1 - x0, y1 - y0
    d, ww = wordmark_paths()
    wh = WM_X + WM_ASC
    mark = mark_group(scheme)
    if layout == "horizontal":
        # wordmark x-height = 0.62 * mark height, baseline on the bowl bottom
        k = (mh * 0.44) / wh
        gap = mw * 0.22
        tx = x1 + gap
        ty = y1 - WM_X * k
        word = (f'<g transform="translate({_f(tx)} {_f(ty)}) scale({k:.4f})">'
                f'<path d="{d}" fill="none" stroke="{body}" stroke-width="{_f(WM_W)}"/></g>')
        pad = mh * 0.12
        view = (x0 - pad, y0 - pad, (tx + ww * k) - x0 + 2 * pad, mh + 2 * pad)
    else:  # vertical
        k = (mw * 1.15) / ww
        tx = (x0 + x1) / 2 - ww * k / 2
        ty = y1 + mh * 0.20 + WM_ASC * k
        word = (f'<g transform="translate({_f(tx)} {_f(ty)}) scale({k:.4f})">'
                f'<path d="{d}" fill="none" stroke="{body}" stroke-width="{_f(WM_W)}"/></g>')
        bottom = ty + WM_X * k
        extra = ""
        if tagline:
            ly = bottom + mh * 0.22
            fs, ls, txt = mh * 0.065, mh * 0.032, "OWN YOUR SPACE."
            tw = len(txt) * fs * 0.6 + (len(txt) - 1) * ls
            mid = (x0 + x1) / 2
            dash_w, dash_h, gap = mh * 0.09, mh * 0.012, mh * 0.06
            dy = ly - fs * 0.36 - dash_h / 2
            extra = (f'<text x="{_f(mid + ls/2)}" y="{_f(ly)}" text-anchor="middle" '
                     f'font-family="JetBrains Mono, monospace" font-size="{_f(fs)}" '
                     f'letter-spacing="{_f(ls)}" fill="{SLATE_LIGHT if scheme=="dark" else SLATE}">{txt}</text>'
                     f'<rect x="{_f(mid - tw/2 - gap - dash_w)}" y="{_f(dy)}" width="{_f(dash_w)}" height="{_f(dash_h)}" fill="{accent}"/>'
                     f'<rect x="{_f(mid + tw/2 + gap)}" y="{_f(dy)}" width="{_f(dash_w)}" height="{_f(dash_h)}" fill="{accent}"/>')
            bottom = ly + mh * 0.02
            tagline_half = tw / 2 + gap + dash_w
        word += extra
        half = max((x1 - x0) / 2, ww * k / 2, tagline_half if tagline else 0)
        left, right = (x0 + x1) / 2 - half, (x0 + x1) / 2 + half
        pad = mh * 0.14
        view = (left - pad, y0 - pad, right - left + 2 * pad, bottom - y0 + 2 * pad)
    return _svg(view, mark + "\n  " + word, "Dmon", bg)
