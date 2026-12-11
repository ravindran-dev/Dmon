"""Dmon cursor theme: a neon arrow whose colours come from the active theme.

build(colors, mode, dest) writes an Xcursor theme (dest/cursors/*, index.theme)
without needing xcursorgen. Shapes are drawn with cairo at several sizes:
  body   = accent (glossy, lighter on top)      outline = dark
  rim    = theme foreground with a soft glow
"""
from __future__ import annotations

import math
import struct
from pathlib import Path

import cairo

SIZES = (24, 32, 48, 64, 96)
DESIGN = 128.0
WAIT_FRAMES = 12
WAIT_DELAY = 80  # ms

# canonical file -> names that link to it
ALIASES = {
    "default": ["left_ptr", "arrow", "top_left_arrow", "context-menu", "copy", "alias",
                "dnd-copy", "dnd-link", "zoom-in", "zoom-out", "right_ptr", "center_ptr"],
    "help": ["question_arrow", "whats_this", "left_ptr_help"],
    "text": ["xterm", "ibeam", "vertical-text"],
    "pointer": ["hand2", "hand1", "pointing_hand", "grab", "openhand", "grabbing",
                "closedhand", "dnd-move"],
    "wait": ["watch"],
    "progress": ["left_ptr_watch", "half-busy"],
    "move": ["fleur", "all-scroll", "size_all"],
    "ew-resize": ["sb_h_double_arrow", "h_double_arrow", "size_hor", "col-resize", "split_h",
                  "e-resize", "w-resize", "left_side", "right_side"],
    "ns-resize": ["sb_v_double_arrow", "v_double_arrow", "size_ver", "row-resize", "split_v",
                  "n-resize", "s-resize", "top_side", "bottom_side"],
    "nwse-resize": ["size_fdiag", "nw-resize", "se-resize", "bd_double_arrow",
                    "top_left_corner", "bottom_right_corner"],
    "nesw-resize": ["size_bdiag", "ne-resize", "sw-resize", "fd_double_arrow",
                    "top_right_corner", "bottom_left_corner"],
    "crosshair": ["cross", "tcross", "cross_reverse", "diamond_cross", "plus", "cell"],
    "not-allowed": ["crossed_circle", "forbidden", "no-drop", "circle", "dnd-no-drop"],
}


def _rgb(h: str, a: float = 1.0):
    h = h.lstrip("#")
    return (int(h[0:2], 16) / 255, int(h[2:4], 16) / 255, int(h[4:6], 16) / 255, a)


def _mix(a: str, b: str, t: float) -> str:
    ra, rb = _rgb(a), _rgb(b)
    return "#" + "".join(f"{round((x + (y - x) * t) * 255):02X}" for x, y in zip(ra[:3], rb[:3]))


class Palette:
    def __init__(self, colors: dict, mode: str):
        if mode == "light":
            # Black body with a crisp white border for light themes (e.g. Frost).
            self.body = "#0B0D10"
            self.hi = "#222730"
            self.lo = "#040507"
            self.rim = "#FFFFFF"
            self.line = "#FFFFFF"
        else:
            self.body = colors["accent"]
            self.hi = colors.get("accent_hover", self.body)
            self.lo = _mix(self.body, "#000000", 0.30)
            self.rim = colors.get("fg", "#FFFFFF")  # thin light hairline so it reads on dark and light
            self.line = colors["bg0"]
        self.tick = colors.get("magenta", colors.get("info", self.body))
        self.error = colors.get("error", "#F87171")


# ---------------------------------------------------------------- shapes
def _rrect(c, x, y, w, h, r):
    c.new_sub_path()
    c.arc(x + w - r, y + r, r, -math.pi / 2, 0)
    c.arc(x + w - r, y + h - r, r, 0, math.pi / 2)
    c.arc(x + r, y + h - r, r, math.pi / 2, math.pi)
    c.arc(x + r, y + r, r, math.pi, 1.5 * math.pi)
    c.close_path()


def _poly(c, pts):
    c.new_sub_path()
    c.move_to(*pts[0])
    for p in pts[1:]:
        c.line_to(*p)
    c.close_path()


def _glossy(c, p: Palette, y0, y1, path_fn):
    path_fn()
    g = cairo.LinearGradient(0, y0, 0, y1)
    g.add_color_stop_rgba(0, *_rgb(p.hi))
    g.add_color_stop_rgba(0.5, *_rgb(p.body))
    g.add_color_stop_rgba(1, *_rgb(p.lo))
    c.set_source(g)
    c.fill()


def _edge_glow(c, p, path_fn, width):
    for extra, alpha in ((14, 0.09), (9, 0.16), (5, 0.23), (2, 0.30)):
        path_fn()
        c.set_source_rgba(*_rgb(p.rim, alpha))
        c.set_line_width(width + extra)
        c.stroke()


def _layers(c, p: Palette, path_fn, y0, y1, rim=True, width=9.0, grow=0.0):
    """Soft shadow, subtle glow, light hairline, dark outline, glossy accent body.

    grow > 0 rounds every corner: the body is stroked as well as filled, so the
    polygon is the *inner* shape and grow/2 is the corner radius."""
    c.set_line_join(cairo.LINE_JOIN_ROUND)
    c.set_line_cap(cairo.LINE_CAP_ROUND)
    dark = grow + width
    for extra, alpha in ((7, 0.07), (4, 0.10), (1, 0.14)):
        c.save()
        c.translate(1.5, 3.5)
        path_fn()
        c.set_source_rgba(0, 0, 0, alpha)
        c.set_line_width(dark + 5 + extra)
        c.stroke()
        c.restore()
    _edge_glow(c, p, path_fn, dark + 5 if rim else dark)
    if rim:
        path_fn()
        c.set_source_rgba(*_rgb(p.rim, 0.95))
        c.set_line_width(dark + 5)
        c.stroke()
    path_fn()
    c.set_source_rgba(*_rgb(p.line))
    c.set_line_width(dark)
    c.stroke()
    _glossy(c, p, y0, y1, path_fn)
    if grow:
        g = cairo.LinearGradient(0, y0, 0, y1)
        g.add_color_stop_rgba(0, *_rgb(p.hi))
        g.add_color_stop_rgba(0.5, *_rgb(p.body))
        g.add_color_stop_rgba(1, *_rgb(p.lo))
        path_fn()
        c.set_source(g)
        c.set_line_width(grow)
        c.stroke()


# Chunky rounded pointer: upright left edge, long right wing, notched tail.
ARROW = [(27, 17), (98, 80), (58, 82), (33, 106)]
ARROW_HOT = (20, 10)


def draw_arrow(c, p: Palette, scale=1.0, ox=0.0, oy=0.0):
    c.save()
    c.translate(ox, oy)
    c.scale(scale, scale)
    path = lambda: _poly(c, ARROW)
    _layers(c, p, path, 10, 112, width=8, grow=16)
    # glint down the left edge and across the wing
    c.set_line_cap(cairo.LINE_CAP_ROUND)
    c.new_path()
    c.move_to(26, 36)
    c.line_to(30, 88)
    c.set_source_rgba(1, 1, 1, 0.5)
    c.set_line_width(4)
    c.stroke()
    c.new_path()
    c.move_to(40, 34)
    c.line_to(70, 58)
    c.set_source_rgba(1, 1, 1, 0.28)
    c.set_line_width(3)
    c.stroke()
    c.restore()


def _double_arrow():
    return [(10, 64), (42, 36), (42, 54), (86, 54), (86, 36), (118, 64),
            (86, 92), (86, 74), (42, 74), (42, 92)]


def draw_resize(c, p, deg):
    _layers_rot(c, p, deg)  # rotating inside the path keeps the gradient vertical


def _layers_rot(c, p, deg):
    def path():
        c.save()
        c.translate(64, 64)
        c.rotate(math.radians(deg))
        c.translate(-64, -64)
        _poly(c, _double_arrow())
        c.restore()
    _layers(c, p, path, 20, 108, rim=False)


def draw_move(c, p):
    arm = [(64, 6), (90, 34), (73, 34), (73, 55), (55, 55), (55, 34), (38, 34)]

    def path():
        for deg in (0, 90, 180, 270):
            c.save()
            c.translate(64, 64)
            c.rotate(math.radians(deg))
            c.translate(-64, -64)
            _poly(c, arm)
            c.restore()
        _rrect(c, 54, 54, 20, 20, 3)
    _layers(c, p, path, 6, 122, rim=False)


def draw_text(c, p):
    def path():
        _rrect(c, 36, 12, 56, 15, 5)
        _rrect(c, 56, 20, 16, 88, 3)
        _rrect(c, 36, 101, 56, 15, 5)
    _layers(c, p, path, 12, 116, rim=True, width=8)


def draw_cross(c, p):
    def path():
        _rrect(c, 58, 8, 12, 112, 5)
        _rrect(c, 8, 58, 112, 12, 5)
    _layers(c, p, path, 8, 120, rim=True, width=8)


def draw_hand(c, p):
    def path():
        _rrect(c, 38, 8, 22, 76, 11)      # index
        _rrect(c, 60, 40, 21, 50, 10)
        _rrect(c, 80, 46, 20, 46, 10)
        _rrect(c, 99, 56, 18, 40, 9)
        _rrect(c, 24, 62, 94, 56, 22)     # palm
        _rrect(c, 12, 66, 28, 30, 13)     # thumb
    _layers(c, p, path, 8, 118, rim=True, width=8)


def draw_forbidden(c, p):
    c.set_line_cap(cairo.LINE_CAP_ROUND)
    def ring():
        c.new_path()
        c.arc(64, 64, 42, 0, 2 * math.pi)
    def slash():
        c.new_path()
        c.move_to(34, 34)
        c.line_to(94, 94)
    _edge_glow(c, p, ring, 24)
    for fn in (ring, slash):
        fn()
        c.set_source_rgba(*_rgb(p.line))
        c.set_line_width(24)
        c.stroke()
    for fn in (ring, slash):
        fn()
        c.set_source_rgba(*_rgb(p.error))
        c.set_line_width(12)
        c.stroke()


def draw_ring(c, p, cx, cy, r, w, frame, frames=WAIT_FRAMES, segs=10):
    c.set_line_cap(cairo.LINE_CAP_ROUND)
    step = 2 * math.pi / segs
    spin = 2 * math.pi * frame / frames
    for i in range(segs):
        a0 = spin + i * step

        def segment():
            c.new_path()
            c.arc(cx, cy, r, a0, a0 + step * 0.52)

        _edge_glow(c, p, segment, w + 8)
        for width, col in ((w + 8, p.line), (w, None)):
            segment()
            if col:
                c.set_source_rgba(*_rgb(col))
            else:
                t = i / (segs - 1)
                c.set_source_rgba(*_rgb(_mix(p.body, p.rim, t), 1 - 0.3 * t))
            c.set_line_width(width)
            c.stroke()


def draw_help(c, p):
    draw_arrow(c, p, 0.82, 0, 0)
    c.save()
    c.translate(94, 94)

    def badge():
        c.new_path()
        c.arc(0, 0, 21, 0, 2 * math.pi)

    _edge_glow(c, p, badge, 0)
    badge()
    c.set_source_rgba(*_rgb(p.line))
    c.fill()
    c.set_source_rgba(*_rgb(p.body))
    c.select_font_face("sans-serif", cairo.FONT_SLANT_NORMAL, cairo.FONT_WEIGHT_BOLD)
    c.set_font_size(32)
    ext = c.text_extents("?")
    c.move_to(-ext.width / 2 - ext.x_bearing, ext.height / 2)
    c.show_text("?")
    c.restore()


# name -> (hotspot in design units, [frame painter(c, p, frame)])
def _specs():
    still = lambda fn: [lambda c, p, f, fn=fn: fn(c, p)]
    return {
        "default": (ARROW_HOT, still(lambda c, p: draw_arrow(c, p))),
        "help": (ARROW_HOT, still(draw_help)),
        "text": ((64, 64), still(draw_text)),
        "pointer": ((49, 8), still(draw_hand)),
        "move": ((64, 64), still(draw_move)),
        "ew-resize": ((64, 64), still(lambda c, p: draw_resize(c, p, 0))),
        "ns-resize": ((64, 64), still(lambda c, p: draw_resize(c, p, 90))),
        "nwse-resize": ((64, 64), still(lambda c, p: draw_resize(c, p, 45))),
        "nesw-resize": ((64, 64), still(lambda c, p: draw_resize(c, p, -45))),
        "crosshair": ((64, 64), still(draw_cross)),
        "not-allowed": ((64, 64), still(draw_forbidden)),
        "wait": ((64, 64), [lambda c, p, f: draw_ring(c, p, 64, 64, 40, 14, f)] * WAIT_FRAMES),
        "progress": (ARROW_HOT, [lambda c, p, f: (draw_arrow(c, p, 0.8),
                                                draw_ring(c, p, 92, 92, 18, 8, f))] * WAIT_FRAMES),
    }


def render_frame(painter, p, hot, size, frame):
    surf = cairo.ImageSurface(cairo.FORMAT_ARGB32, size, size)
    c = cairo.Context(surf)
    c.set_antialias(cairo.ANTIALIAS_BEST)
    k = size / DESIGN
    c.scale(k, k)
    painter(c, p, frame)
    surf.flush()
    return surf, (min(size - 1, round(hot[0] * k)), min(size - 1, round(hot[1] * k)))


def encode(frames_by_size, delay):
    """frames_by_size: {nominal: [(surface, (xhot, yhot)), ...]} -> Xcursor bytes."""
    chunks = []
    for nominal, frames in frames_by_size.items():
        for surf, (xh, yh) in frames:
            w, h = surf.get_width(), surf.get_height()
            data = bytes(surf.get_data())
            chunks.append((nominal, struct.pack("<9I", 36, 0xFFFD0002, nominal, 1, w, h, xh, yh,
                                                delay if len(frames) > 1 else 0) + data))
    head = 16 + 12 * len(chunks)
    out = [struct.pack("<4s3I", b"Xcur", 16, 0x10000, len(chunks))]
    pos = head
    for nominal, blob in chunks:
        out.append(struct.pack("<3I", 0xFFFD0002, nominal, pos))
        pos += len(blob)
    out += [blob for _, blob in chunks]
    return b"".join(out)


def build(colors: dict, mode: str, dest: Path, name: str = "Dmon") -> Path:
    dest = Path(dest)
    cur = dest / "cursors"
    cur.mkdir(parents=True, exist_ok=True)
    p = Palette(colors, mode)
    for canon, (hot, painters) in _specs().items():
        by_size = {}
        for size in SIZES:
            by_size[size] = [render_frame(fn, p, hot, size, i) for i, fn in enumerate(painters)]
        target = cur / canon
        tmp = cur / (canon + ".tmp")
        tmp.write_bytes(encode(by_size, WAIT_DELAY))
        tmp.replace(target)
        for alias in ALIASES.get(canon, []):
            link = cur / alias
            if link.is_symlink() or link.exists():
                link.unlink()
            link.symlink_to(canon)
    (dest / "index.theme").write_text(f"[Icon Theme]\nName={name}\nComment=Dmon neon cursor\nInherits=Adwaita\n")
    return dest


def preview(colors: dict, mode: str, out: Path) -> None:
    """A contact sheet of every cursor on dark and light grounds (for checking)."""
    p = Palette(colors, mode)
    specs = _specs()
    cell = 160
    names = list(specs)
    sheet = cairo.ImageSurface(cairo.FORMAT_ARGB32, cell * len(names), cell * 2)
    c = cairo.Context(sheet)
    for row, ground in enumerate(((0.10, 0.11, 0.13), (0.86, 0.87, 0.9))):
        c.rectangle(0, row * cell, cell * len(names), cell)
        c.set_source_rgb(*ground)
        c.fill()
        for i, n in enumerate(names):
            surf, _ = render_frame(specs[n][1][0], p, specs[n][0], 128, 0)
            c.set_source_surface(surf, i * cell + 16, row * cell + 16)
            c.paint()
    sheet.write_to_png(str(out))
