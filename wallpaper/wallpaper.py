#!/usr/bin/env python3
"""GRAPHITE wallpaper backend for sway (awww = the renamed swww).

    wallpaper.py list                 -> JSON list of wallpapers
    wallpaper.py set <path> [--mono|--color]
    wallpaper.py random [--mono|--color]
    wallpaper.py restore              -> re-apply the saved choice (login)
    wallpaper.py thumbs               -> pre-generate thumbnails (background)

Same transition as the Hyprland picker (WallpaperSelect.sh): random effect,
60 fps, 2 s, bezier .43,1.19,1,.4. "--mono" applies the GRAPHITE filter
(greyscale, dimmed like the default wallpaper) so any image matches the theme.
Each change also regenerates the blurred lock-screen image.
"""
import hashlib
import json
import os
import random
import subprocess
import sys
import time
from pathlib import Path

WALL_DIR = Path.home() / "Pictures/wallpapers"
CACHE = Path.home() / ".cache/graphite-wallpapers"
THUMBS = CACHE / "thumbs"
MONO = CACHE / "mono"
STATE = Path.home() / ".config/sway/graphite/wallpaper.json"
LOCKSCREEN = Path.home() / ".config/sway/graphite/lockscreen.png"
EXTS = {".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif"}
THUMB_W, THUMB_H = 440, 248            # 2x of the 220x124 tile
TRANSITION = ["--transition-fps", "60", "--transition-type", "any",
              "--transition-duration", "2", "--transition-bezier", ".43,1.19,1,.4"]


def wallpapers():
    out = []
    for p in sorted(WALL_DIR.rglob("*"), key=lambda p: (len(p.relative_to(WALL_DIR).parts), str(p).lower())):
        if p.is_file() and p.suffix.lower() in EXTS:
            rel = p.relative_to(WALL_DIR)
            group = " / ".join(rel.parts[:-1])
            out.append({"path": str(p), "name": " ".join(p.stem.replace("_", " ").replace("-", " ").split()), "group": group})
    return out


def _key(path):
    st = os.stat(path)
    return hashlib.sha1(f"{path}:{st.st_mtime_ns}:{st.st_size}".encode()).hexdigest()[:16]


def thumb(path):
    """Cached 440x248 JPEG thumbnail (center-cropped), generated on demand."""
    THUMBS.mkdir(parents=True, exist_ok=True)
    t = THUMBS / f"{_key(path)}.jpg"
    if not t.exists():
        tmp = t.with_suffix(".tmp.jpg")
        subprocess.run(["magick", f"{path}[0]", "-thumbnail", f"{THUMB_W}x{THUMB_H}^", "-gravity", "center",
                        "-extent", f"{THUMB_W}x{THUMB_H}", "-quality", "86", str(tmp)],
                       check=True, capture_output=True)
        tmp.replace(t)
    return str(t)


def output_size():
    try:
        outs = json.loads(subprocess.run(["swaymsg", "-t", "get_outputs"], capture_output=True,
                                         text=True).stdout)
        o = next(o for o in outs if o.get("active"))
        m = o["current_mode"]
        return m["width"], m["height"]
    except Exception:
        return 1920, 1080


def mono(path):
    """GRAPHITE-filtered copy: greyscale, levels like the default wallpaper,
    pulled down ~35% so bright areas never glare."""
    MONO.mkdir(parents=True, exist_ok=True)
    w, h = output_size()
    m = MONO / f"{_key(path)}-{w}x{h}.png"
    if not m.exists():
        tmp = m.with_suffix(".tmp.png")
        subprocess.run(["magick", f"{path}[0]", "-colorspace", "Gray", "-resize", f"{w}x{h}^",
                        "-gravity", "center", "-extent", f"{w}x{h}", "-level", "0%,140%",
                        "-modulate", "65", str(tmp)], check=True, capture_output=True)
        tmp.replace(m)
    return str(m)


def state():
    try:
        return json.loads(STATE.read_text())
    except (OSError, ValueError):
        return {}


def _ensure_daemon():
    if subprocess.run(["awww", "query"], capture_output=True).returncode == 0:
        return
    # --no-cache: in sway the choice lives in STATE; awww's own cache would
    # restore whatever Hyprland showed last over it
    subprocess.Popen(["awww-daemon", "--format", "argb", "--no-cache"], stdout=subprocess.DEVNULL,
                     stderr=subprocess.DEVNULL, start_new_session=True)
    for _ in range(50):
        if subprocess.run(["awww", "query"], capture_output=True).returncode == 0:
            return
        time.sleep(0.1)


def _lockscreen(image):
    """Blurred, darkened copy for swaylock (background, never blocks)."""
    LOCKSCREEN.parent.mkdir(parents=True, exist_ok=True)
    tmp = LOCKSCREEN.with_suffix(".tmp.png")
    subprocess.Popen(["sh", "-c", 'magick "$1" -resize 1920x1080^ -gravity center -extent 1920x1080 '
                      '-blur 0x28 -modulate 55 "$2" && mv "$2" "$3"', "_", image, str(tmp), str(LOCKSCREEN)],
                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)


def apply(path, use_mono=None, transition=True):
    if use_mono is None:
        use_mono = state().get("mono", False)
    image = mono(path) if use_mono else path
    _ensure_daemon()
    subprocess.run(["awww", "img", image, *(TRANSITION if transition else ["--transition-type", "none"])],
                   check=True, capture_output=True)
    STATE.parent.mkdir(parents=True, exist_ok=True)
    STATE.write_text(json.dumps({"path": path, "mono": use_mono, "image": image}, indent=2) + "\n")
    _lockscreen(image)
    return image


def main(argv):
    cmd = argv[1] if len(argv) > 1 else "restore"
    flag = True if "--mono" in argv else False if "--color" in argv else None
    if cmd == "list":
        print(json.dumps(wallpapers(), indent=1))
    elif cmd == "set" and len(argv) > 2:
        apply(argv[2], flag)
    elif cmd == "random":
        cur = state().get("path")
        choices = [w["path"] for w in wallpapers() if w["path"] != cur] or [cur]
        apply(random.choice(choices), flag)
    elif cmd == "restore":
        st = state()
        if st.get("path") and os.path.exists(st["path"]):
            apply(st["path"], st.get("mono", False), transition=False)
        else:
            # first run: the theme's default monochrome render
            default = Path.home() / ".config/sway/graphite/wallpaper.png"
            if default.exists():
                _ensure_daemon()
                subprocess.run(["awww", "img", str(default), "--transition-type", "none"], capture_output=True)
    elif cmd == "thumbs":
        for w in wallpapers():
            try:
                thumb(w["path"])
            except subprocess.CalledProcessError:
                pass
    else:
        print(__doc__)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
