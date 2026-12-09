#!/usr/bin/env python3
"""GRAPHITE center popup: current window info + notification center (mako).

Opened from the center Waybar window title (`custom/window`).
Usage:
  notifications_popup.py --toggle-dnd  Toggle mako do-not-disturb mode
  notifications_popup.py --clear       Dismiss all active notifications
  notifications_popup.py --serve       Warm-start FIFO server
  notifications_popup.py               Open/close the popup
"""
import fcntl
import json
import os
import shutil
import signal
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPTS = os.path.join(os.path.dirname(HERE), "scripts")
sys.path.insert(0, HERE)
sys.path.insert(0, SCRIPTS)

RUN = os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")
LOCK_PATH = f"{RUN}/notifications-popup.lock"
PID_PATH = f"{RUN}/notifications-popup.pid"
CLEARED_PATH = f"{RUN}/notifications-cleared.json"
CSS_PATH = os.path.join(HERE, "styles.css")
DMON = shutil.which("dmon") or os.path.expanduser("~/.local/bin/dmon")

BAR_HEIGHT = 34 + 8 + 6


def _mako(args):
    try:
        res = subprocess.run(["makoctl"] + args, capture_output=True, text=True, timeout=2)
        return res.returncode == 0, res.stdout
    except Exception:
        return False, ""


def _mako_json(cmd):
    ok, out = _mako([cmd, "-j"])
    if not ok or not out.strip():
        return []
    try:
        parsed = json.loads(out)
        if isinstance(parsed, dict):
            data = parsed.get("data") or []
            return data[0] if data and isinstance(data[0], list) else (data if isinstance(data, list) else [])
        if isinstance(parsed, list):
            return parsed[0] if parsed and isinstance(parsed[0], list) else parsed
    except (ValueError, IndexError, TypeError):
        pass
    return []


def _field(item, *keys, default=""):
    for k in keys:
        if k in item and item[k] is not None:
            v = item[k]
            return v.get("data", default) if isinstance(v, dict) else v
    return default


def _is_dnd():
    ok, out = _mako(["mode"])
    return ok and "do-not-disturb" in out.splitlines()


def _is_muted():
    try:
        res = subprocess.run(["wpctl", "get-volume", "@DEFAULT_AUDIO_SINK@"],
                             capture_output=True, text=True, timeout=1.5)
        return res.returncode == 0 and "[MUTED]" in res.stdout
    except Exception:
        return False


def _launch_detaching(pid_path, cmd, *, close_window, flush_events, on_closed):
    """Tear down the popup and unlink its PID before spawning a follow-up action.

    on_closed() triggers warm.finish() (os.execv / os._exit), which never returns,
    and leaving PID_PATH behind causes a target popup's warm.present() to
    SIGUSR1-kill the newly re-exec'd --serve loop.
    """
    close_window()
    try:
        os.remove(pid_path)
    except FileNotFoundError:
        pass
    flush_events()
    try:
        subprocess.Popen(
            cmd,
            start_new_session=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    except OSError:
        pass
    on_closed()


_APP_FAMILIES = (
    ("browsers", "Web Browsers", (
        "firefox", "librewolf", "zen", "waterfox", "chromium", "google-chrome",
        "chrome", "brave", "vivaldi", "opera", "edge", "microsoft-edge", "epiphany",
    )),
    ("terminals", "Terminals & Agents", (
        "kitty", "foot", "alacritty", "wezterm", "ghostty", "konsole",
        "gnome-terminal", "tmux", "claude", "claude-code", "opencode", "codex",
        "gemini", "aider", "antigravity",
    )),
    ("editors", "Code & Editors", (
        "code", "code-oss", "vscode", "visual-studio-code", "vscodium",
        "codium", "cursor", "zed", "neovim", "nvim", "pycharm", "idea",
    )),
    ("chat", "Messages & Mail", (
        "discord", "vesktop", "webcord", "slack", "telegram", "signal",
        "element", "riot", "teams", "microsoft-teams", "thunderbird",
        "whatsapp", "outlook",
    )),
    ("media", "Media & Audio", (
        "spotify", "vlc", "mpv", "rhythmbox", "clementine", "amberol",
        "elisa", "pavucontrol", "easyeffects", "obs", "obs-studio",
    )),
    ("system", "System & Files", (
        "thunar", "nautilus", "dolphin", "nemo", "pcmanfm", "dmon",
        "networkmanager", "nm-applet", "blueman", "udiskie", "pacman", "yay",
        "battery", "power", "screenshot", "volume", "brightness", "wifi",
        "bluetooth", "ai usage",
    )),
)


def _normalize_app_token(app, desk):
    raw = (desk or app or "").strip().lower()
    if raw.endswith(".desktop"):
        raw = raw[:-8]
    if "." in raw and raw.count(".") >= 2:
        # Reverse-DNS desktop IDs like org.mozilla.firefox -> firefox
        parts = [p for p in raw.split(".") if p and p not in ("org", "com", "net", "io", "app", "desktop")]
        if parts:
            raw = parts[-1]
    for suffix in ("-nightly", "-beta", "-dev", " developer edition", " (pwa)", " desktop", " client"):
        raw = raw.replace(suffix, "")
    return raw.strip().replace(" ", "-")


def _group_info(app, desk, summary):
    """Return (group_key, family_title_or_None) grouping same and similar apps."""
    tok = _normalize_app_token(app, desk)
    app_l = (app or "").strip().lower()
    sum_l = (summary or "").strip().lower()

    # Generic notify-send / Notification senders: infer family from summary if possible
    if tok in ("", "notification", "notify-send", "dunstify", "system"):
        for fam_key, fam_title, keywords in _APP_FAMILIES:
            if any(k.replace("-", " ") in sum_l or k in sum_l for k in keywords):
                return f"family:{fam_key}", fam_title
        return "family:system", "System & Alerts"

    for fam_key, fam_title, keywords in _APP_FAMILIES:
        if any(tok == k or tok.startswith(k + "-") or k in tok or k.replace("-", " ") in app_l for k in keywords):
            return f"family:{fam_key}", fam_title

    return f"app:{tok or app_l}", None


def _mako_instance():
    """Changes when mako restarts (its notification ids start again at 1)."""
    for p in os.listdir("/proc"):
        if p.isdigit():
            try:
                with open(f"/proc/{p}/stat") as f:
                    stat = f.read()
            except OSError:
                continue
            if "(mako)" in stat:
                return f"{p}:{stat.rsplit(')', 1)[1].split()[19]}"   # pid:start time
    return ""


def _load_cleared():
    try:
        with open(CLEARED_PATH) as f:
            d = json.load(f)
        if d.get("mako") != _mako_instance():
            return set(), 0
        return set(d.get("ids") or []), int(d.get("before_id") or 0)
    except (OSError, ValueError, TypeError):
        return set(), 0


def _save_cleared(ids, before_id):
    try:
        with open(CLEARED_PATH, "w") as f:
            json.dump({"ids": sorted(ids)[-200:], "before_id": before_id, "mako": _mako_instance()}, f)
    except OSError:
        pass


def _focused_window():
    """Return metadata for the currently focused sway window, or None."""
    try:
        tree = json.loads(subprocess.run(["swaymsg", "-t", "get_tree"], capture_output=True, text=True, timeout=2).stdout)
    except Exception:
        return None

    def walk(node, ws_name=None):
        if node.get("type") == "workspace":
            ws_name = node.get("name")
        if node.get("focused") and node.get("type") in ("con", "floating_con"):
            props = node.get("window_properties") or {}
            app = node.get("app_id") or props.get("class") or props.get("instance") or "Unknown app"
            rect = node.get("rect") or {}
            return {
                "app": app,
                "title": node.get("name") or "",
                "workspace": ws_name,
                "floating": node.get("type") == "floating_con",
                "xwayland": bool(props),
                "pid": node.get("pid"),
                "width": rect.get("width"),
                "height": rect.get("height"),
            }
        for child in node.get("nodes", []) + node.get("floating_nodes", []):
            found = walk(child, ws_name)
            if found is not None:
                return found
        return None

    return walk(tree)


def _focus_notification_window(app_name, desktop_entry="", summary="", nid=None, is_history=False):
    """Focus the Sway window corresponding to a notification (or invoke mako action)."""
    app_l = (app_name or "").strip().lower()
    desk_l = (desktop_entry or "").strip().lower()
    sum_l = (summary or "").strip().lower()

    if not is_history and nid is not None:
        _mako(["invoke", "-n", str(nid), "default"])

    if app_l == "ai usage":
        subprocess.Popen([os.path.expanduser("~/.local/bin/ai-usage-popup")],
                         start_new_session=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return True

    try:
        tree = json.loads(subprocess.run(["swaymsg", "-t", "get_tree"], capture_output=True, text=True, timeout=2).stdout)
    except Exception:
        return False

    windows = []
    def walk(node, ws=None):
        if node.get("type") == "workspace":
            ws = node.get("name")
        if node.get("type") in ("con", "floating_con") and node.get("id") and (node.get("nodes") == [] and node.get("floating_nodes") == []):
            props = node.get("window_properties") or {}
            windows.append({
                "id": node["id"],
                "ws": ws,
                "app": (node.get("app_id") or props.get("class") or props.get("instance") or "").lower(),
                "title": (node.get("name") or "").lower(),
            })
        for child in node.get("nodes", []) + node.get("floating_nodes", []):
            walk(child, ws)
    walk(tree)

    tokens = [t for t in (desk_l, app_l) if t and t not in ("notification", "notify-send", "system")]
    if app_l:
        tokens.extend([w for w in app_l.replace("-", " ").split() if len(w) >= 3])

    best = None
    best_score = 0
    for w in windows:
        score = 0
        for tok in tokens:
            if w["app"] == tok:
                score += 10
            elif tok in w["app"] or (w["app"] and w["app"] in tok):
                score += 6
            if tok in w["title"]:
                score += 3
        if sum_l and len(sum_l) >= 4 and sum_l in w["title"]:
            score += 5
        if score > best_score:
            best_score = score
            best = w

    if best is not None:
        cmd = f"workspace \"{best['ws']}\"; [con_id={best['id']}] focus" if best.get("ws") else f"[con_id={best['id']}] focus"
        subprocess.run(["swaymsg", cmd], capture_output=True, text=True, timeout=1.5)
        return True
    return False

def main():
    import warm
    import gi

    gi.require_version("Gtk", "3.0")
    gi.require_version("Gdk", "3.0")
    gi.require_version("GtkLayerShell", "0.1")
    from gi.repository import Gdk, Gio, GLib, Gtk, GtkLayerShell, Pango
    import animations
    from media_island import DynamicIslandPlayer

    def _label(text, *classes, xalign=0.0, wrap=False):
        lbl = Gtk.Label(label=text)
        lbl.set_xalign(xalign)
        if wrap:
            lbl.set_line_wrap(True)
            lbl.set_max_width_chars(40)
        else:
            lbl.set_ellipsize(Pango.EllipsizeMode.END)
            lbl.set_max_width_chars(38)
        for c in classes:
            lbl.get_style_context().add_class(c)
        return lbl

    def _icon_btn(glyph, tip, cb, *classes):
        b = Gtk.Button(label=glyph)
        b.set_tooltip_text(tip)
        for c in classes:
            b.get_style_context().add_class(c)
        b.connect("clicked", lambda *_: cb())
        return b

    _icon_cache = {}

    def _app_icon(app, desk, app_icon, size=18):
        """Originating application's icon: desktop entry -> notification
        icon -> icon theme by app name. None if nothing resolves."""
        key = (app, desk, app_icon, size)
        if key in _icon_cache:
            return _icon_cache[key]
        theme = Gtk.IconTheme.get_default()
        pix = None
        gicon = None
        for d in filter(None, (desk, app.lower().replace(" ", "-") if app else "")):
            try:
                info = Gio.DesktopAppInfo.new(d if d.endswith(".desktop") else d + ".desktop")
            except TypeError:
                info = None
            if info and info.get_icon():
                gicon = info.get_icon()
                break
        try:
            if gicon is not None:
                ii = theme.lookup_by_gicon(gicon, size, Gtk.IconLookupFlags.FORCE_SIZE)
                pix = ii.load_icon() if ii else None
            if pix is None and app_icon:
                if app_icon.startswith("file://"):
                    app_icon = app_icon[7:]
                if os.path.isabs(app_icon) and os.path.exists(app_icon):
                    from gi.repository import GdkPixbuf
                    pix = GdkPixbuf.Pixbuf.new_from_file_at_size(app_icon, size, size)
                elif theme.has_icon(app_icon):
                    pix = theme.load_icon(app_icon, size, Gtk.IconLookupFlags.FORCE_SIZE)
            if pix is None and app and theme.has_icon(app.lower()):
                pix = theme.load_icon(app.lower(), size, Gtk.IconLookupFlags.FORCE_SIZE)
        except GLib.Error:
            pix = None
        _icon_cache[key] = pix
        return pix

    class CenterPopup(Gtk.Window):
        def __init__(self, on_closed):
            super().__init__(type=Gtk.WindowType.TOPLEVEL)
            self.on_closed = on_closed

            self.get_style_context().add_class("wifi-popup")
            self.set_decorated(False)
            visual = self.get_screen().get_rgba_visual()
            if visual:
                self.set_visual(visual)
            self.set_app_paintable(True)

            GtkLayerShell.init_for_window(self)
            GtkLayerShell.set_namespace(self, "wifi-popup")
            GtkLayerShell.set_layer(self, GtkLayerShell.Layer.OVERLAY)
            for edge in (
                GtkLayerShell.Edge.TOP,
                GtkLayerShell.Edge.RIGHT,
                GtkLayerShell.Edge.BOTTOM,
                GtkLayerShell.Edge.LEFT,
            ):
                GtkLayerShell.set_anchor(self, edge, True)
            GtkLayerShell.set_keyboard_mode(self, GtkLayerShell.KeyboardMode.ON_DEMAND)

            self.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
            self.connect("button-press-event", self._on_outside_click)
            self.connect("key-press-event", self._on_key)
            self.connect("realize", self._load_css)

            self._root = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
            self._root.get_style_context().add_class("wifi-popup-panel")
            self._root.get_style_context().add_class("notif-panel")
            self._root.set_halign(Gtk.Align.CENTER)
            self._root.set_valign(Gtk.Align.START)
            self._root.set_margin_end(56)
            self.add(self._root)

            # ---- Current Window Info -----------------------------------------
            self._win_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
            self._win_box.get_style_context().add_class("win-section")
            self._root.pack_start(self._win_box, False, False, 0)

            # ---- JaKooLit Quick Action Buttons Grid --------------------------
            self._quick_grid = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
            self._quick_grid.set_homogeneous(True)
            self._quick_grid.get_style_context().add_class("jak-buttons-grid")
            self._dnd_quick_btn = _icon_btn("󰂛", "Do Not Disturb", self._toggle_dnd, "jak-quick-btn")
            self._mute_quick_btn = _icon_btn("󰝟", "Mute Audio", self._toggle_mute, "jak-quick-btn")
            quick_specs = (
                _icon_btn("󰌾", "Lock Screen", lambda: self._launch_tool([DMON, "lock"]), "jak-quick-btn"),
                self._dnd_quick_btn,
                self._mute_quick_btn,
                _icon_btn("󰖩", "Wi-Fi", lambda: self._launch_popup("wifi"), "jak-quick-btn"),
                _icon_btn("󰂯", "Bluetooth", lambda: self._launch_popup("bluetooth"), "jak-quick-btn"),
                _icon_btn("󰐥", "Power Menu", lambda: self._launch_popup("power"), "jak-quick-btn", "danger"),
            )
            for qb in quick_specs:
                self._quick_grid.pack_start(qb, True, True, 0)
            self._root.pack_start(self._quick_grid, False, False, 0)

            # ---- Dynamic Island Media Controls -------------------------------
            self._media_island = DynamicIslandPlayer(
                compact=True, on_focus=self.close_popup,
                on_visibility=lambda v: getattr(self, "_island_sep", None) and self._island_sep.set_visible(v))
            self._media_island.set_margin_start(12)
            self._media_island.set_margin_end(12)
            self._media_island.set_margin_top(6)
            self._media_island.set_margin_bottom(2)
            self._root.pack_start(self._media_island, False, False, 0)

            sep2 = Gtk.Separator()
            sep2.get_style_context().add_class("notif-sep")
            sep2.set_no_show_all(True)          # follows the island (hidden while idle)
            sep2.set_visible(self._media_island.get_visible())
            self._island_sep = sep2
            self._root.pack_start(sep2, False, False, 0)

            # ---- Notification Center -----------------------------------------
            head = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
            head.get_style_context().add_class("wifi-header")
            head.get_style_context().add_class("jak-title-bar")
            title = _label("Notifications", "title")
            head.pack_start(title, False, False, 0)
            self._count_lbl = _label("", "notif-count-pill")
            head.pack_start(self._count_lbl, False, False, 0)
            head.pack_start(Gtk.Box(), True, True, 0)
            self._expanded = set()
            self._clear_btn = Gtk.Button(label="Clear")
            self._clear_btn.set_tooltip_text("Clear all notifications")
            self._clear_btn.get_style_context().add_class("jak-clear-btn")
            self._clear_btn.connect("clicked", lambda *_: self._clear_all())
            close_btn = _icon_btn("󰅖", "Close (Esc)", self.close_popup, "notif-icon-btn")
            head.pack_start(self._clear_btn, False, False, 0)
            head.pack_start(close_btn, False, False, 0)
            self._root.pack_start(head, False, False, 0)

            scroll = Gtk.ScrolledWindow()
            scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
            scroll.set_max_content_height(380)
            scroll.set_propagate_natural_height(True)
            self._list = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
            self._list.get_style_context().add_class("notif-list")
            scroll.add(self._list)
            self._root.pack_start(scroll, True, True, 0)

            self._last_win = None
            self._media_anim_id = GLib.timeout_add(120, self._media_island.tick)
            self._media_poll_id = GLib.timeout_add_seconds(1, lambda: (self._media_island.refresh(), True)[1])
            self._reload()

        def _load_css(self, *_):
            provider = Gtk.CssProvider()
            try:
                provider.load_from_path(CSS_PATH)
                Gtk.StyleContext.add_provider_for_screen(
                    Gdk.Screen.get_default(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
                )
            except GLib.Error:
                pass

        def _reload_window(self):
            for c in self._win_box.get_children():
                self._win_box.remove(c)
            win = _focused_window()
            if win is not None:
                self._last_win = win
            else:
                win = self._last_win
            top = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
            top.pack_start(_label("ACTIVE WINDOW", "win-kicker"), True, True, 0)
            if win and win.get("workspace"):
                top.pack_start(_label(f"ws {win['workspace']}", "notif-badge"), False, False, 0)
            if win and win.get("floating"):
                top.pack_start(_label("floating", "notif-badge"), False, False, 0)
            self._win_box.pack_start(top, False, False, 0)

            if not win:
                self._win_box.pack_start(_label("Desktop (no focused window)", "win-title"), False, False, 0)
            else:
                self._win_box.pack_start(_label(win["app"], "win-app"), False, False, 0)
                if win["title"]:
                    self._win_box.pack_start(_label(win["title"], "win-title", wrap=True), False, False, 0)
                bits = []
                if win.get("width") and win.get("height"):
                    bits.append(f"{win['width']}×{win['height']}")
                if win.get("pid"):
                    bits.append(f"PID {win['pid']}")
                if win.get("xwayland"):
                    bits.append("XWayland")
                if bits:
                    self._win_box.pack_start(_label(" · ".join(bits), "win-meta"), False, False, 0)
            self._win_box.show_all()

        def _reload(self):
            self._reload_window()
            for c in self._list.get_children():
                self._list.remove(c)
            dnd = _is_dnd()
            ctx = self._dnd_quick_btn.get_style_context()
            (ctx.add_class if dnd else ctx.remove_class)("active")
            self._dnd_quick_btn.set_label("󰂛" if dnd else "󰂚")
            self._dnd_quick_btn.set_tooltip_text(
                "Do Not Disturb: ON (click to turn off)" if dnd else "Do Not Disturb: OFF (click to turn on)"
            )

            muted = _is_muted()
            mctx = self._mute_quick_btn.get_style_context()
            (mctx.add_class if muted else mctx.remove_class)("active")
            self._mute_quick_btn.set_label("󰝟" if muted else "󰕾")
            self._mute_quick_btn.set_tooltip_text("Audio Muted (click to unmute)" if muted else "Mute Audio")

            active = _mako_json("list")
            history = _mako_json("history")
            cleared_ids, before_id = _load_cleared()

            def _keep(item):
                nid = _field(item, "id", default=None)
                if nid is None:
                    return True
                try:
                    n = int(nid)
                    return n > before_id and n not in cleared_ids
                except (TypeError, ValueError):
                    return True

            active = [i for i in active if _keep(i)]
            history = [i for i in history if _keep(i)]

            total = len(active) + min(len(history), 30)
            self._count_lbl.set_text(str(total) if total else "0")
            self._count_lbl.set_visible(bool(total))
            self._clear_btn.set_sensitive(bool(total))
            if not total:
                empty = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
                empty.get_style_context().add_class("notif-empty-box")
                empty.pack_start(_label("󰂚", "notif-empty-icon", xalign=0.5), False, False, 0)
                empty.pack_start(_label("All caught up", "notif-empty", xalign=0.5), False, False, 0)
                empty.pack_start(_label("New notifications will appear here", "notif-empty-sub", xalign=0.5), False, False, 0)
                self._list.pack_start(empty, False, False, 0)
            else:
                # Group same and similar applications together; newest group first,
                # unread (active) notifications lead each stack.
                groups = {}
                order = []
                for item, unread in [(i, True) for i in active] + [(i, False) for i in history[:30]]:
                    app = str(_field(item, "app_name", "app-name", default="Notification") or "Notification")
                    desk = str(_field(item, "desktop_entry", "desktop-entry", default="") or "")
                    summary = str(_field(item, "summary", default="") or "")
                    key, fam_title = _group_info(app, desk, summary)
                    if key not in groups:
                        groups[key] = {
                            "app": app,
                            "desk": desk,
                            "icon": str(_field(item, "app_icon", "app-icon", default="") or ""),
                            "family": fam_title,
                            "apps": [],
                            "items": [],
                        }
                        order.append(key)
                    if app not in groups[key]["apps"]:
                        groups[key]["apps"].append(app)
                    groups[key]["items"].append((item, unread, app, desk))
                for key in order:
                    self._list.pack_start(self._make_group(key, groups[key]), False, False, 0)
            self._list.show_all()

        @staticmethod
        def _cluster_items(items):
            """Collapse identical/similar repeat messages inside one app stack."""
            clusters = []
            by_sig = {}
            for item, unread, app, desk in items:
                summary = " ".join(str(_field(item, "summary", default="") or "").split())
                body = " ".join(str(_field(item, "body", default="") or "").split())
                sig = (summary.lower(), body.lower())
                nid = _field(item, "id", default=None)
                pair = (nid, not unread)
                if sig in by_sig:
                    entry = by_sig[sig]
                    entry["ids"].append(pair)
                    entry["unread"] = entry["unread"] or unread
                else:
                    entry = {
                        "item": item,
                        "unread": unread,
                        "app": app,
                        "desk": desk,
                        "ids": [pair],
                    }
                    by_sig[sig] = entry
                    clusters.append(entry)
            return clusters

        def _make_group(self, key, g):
            raw_items = g["items"]
            clusters = self._cluster_items(raw_items)
            multi_apps = len(g["apps"]) > 1
            title_text = g["family"] if (multi_apps and g["family"]) else g["app"]
            app, desk = g["app"], g["desk"]

            is_stacked = len(clusters) > 1 or len(raw_items) > 1
            expanded = key in self._expanded
            has_unread = any(c["unread"] for c in clusters)

            outer = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
            outer.get_style_context().add_class("notif-stack-wrap")

            box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
            box.get_style_context().add_class("notif-group")
            if has_unread:
                box.get_style_context().add_class("unread")

            head = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
            head.get_style_context().add_class("notif-group-head")
            pix = _app_icon(app, desk, g["icon"])
            if pix is not None:
                head.pack_start(Gtk.Image.new_from_pixbuf(pix), False, False, 0)
            else:
                head.pack_start(_label(title_text[:1].upper(), "notif-app-fallback", xalign=0.5), False, False, 0)
            head.pack_start(_label(title_text, "notif-app"), False, False, 0)
            if is_stacked:
                chevron = "▴" if expanded else "▾"
                stack_btn = Gtk.Button(label=f"{len(raw_items)} {chevron}")
                stack_btn.get_style_context().add_class("notif-badge-btn")
                if has_unread:
                    stack_btn.get_style_context().add_class("unread")
                stack_btn.set_tooltip_text("Collapse stack" if expanded else f"Expand {len(raw_items)} notifications")
                stack_btn.connect("clicked", lambda *_a, k=key: self._toggle_group(k))
                head.pack_start(stack_btn, False, False, 0)
            head.pack_start(Gtk.Box(), True, True, 0)
            ids = [(_field(i, "id", default=None), not u) for i, u, _a, _d in raw_items]
            head.pack_start(_icon_btn("󰅖", f"Clear {title_text}", lambda ids=ids: self._dismiss_many(ids),
                                      "notif-dismiss", "jak-close"), False, False, 0)
            box.pack_start(head, False, False, 0)

            visible = clusters if (expanded or len(clusters) <= 1) else clusters[:1]
            for c in visible:
                src = c["app"] if (multi_apps and c["app"].lower() != title_text.lower()) else None
                box.pack_start(
                    self._make_item(c["app"], c["desk"], c["item"], c["unread"],
                                    cluster_ids=c["ids"], source_app=src),
                    False, False, 0,
                )

            outer.pack_start(box, False, False, 0)
            if len(clusters) > 1 and not expanded:
                # Layered card-deck edges peeking beneath the top card
                layers = ("notif-stack-layer-1", "notif-stack-layer-2") if len(clusters) >= 3 else ("notif-stack-layer-1",)
                for layer_cls in layers:
                    layer = Gtk.Box()
                    layer.set_size_request(-1, 5)
                    ctx_l = layer.get_style_context()
                    ctx_l.add_class(layer_cls)
                    if has_unread:
                        ctx_l.add_class("unread")
                    outer.pack_start(layer, False, False, 0)
            return outer

        def _make_item(self, app, desk, item, unread, *, cluster_ids=None, source_app=None):
            nid = _field(item, "id", default=None)
            summary = str(_field(item, "summary", default="") or "")
            body = str(_field(item, "body", default="") or "").strip()
            urgency = _field(item, "urgency", default="normal")
            critical = urgency in (2, "critical")
            repeat_count = len(cluster_ids) if cluster_ids else 1
            dismiss_ids = cluster_ids or [(nid, not unread)]

            row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=0)
            ctx = row.get_style_context()
            ctx.add_class("notif-item")
            if critical:
                ctx.add_class("critical")

            dot = Gtk.Box()
            dot.set_valign(Gtk.Align.START)
            dot.get_style_context().add_class("notif-dot")
            if critical:
                dot.get_style_context().add_class("critical")
            elif unread:
                dot.get_style_context().add_class("unread")
            row.pack_start(dot, False, False, 0)

            open_btn = Gtk.Button()
            open_btn.get_style_context().add_class("notif-open-btn")
            open_btn.set_tooltip_text(f"Go to {app}")
            col = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
            if summary or source_app or repeat_count > 1:
                sum_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
                if summary:
                    lbl = _label(summary, "notif-summary", wrap=True)
                    lbl.set_lines(2)
                    lbl.set_ellipsize(Pango.EllipsizeMode.END)
                    sum_row.pack_start(lbl, True, True, 0)
                if source_app:
                    sum_row.pack_end(_label(source_app, "notif-src-pill"), False, False, 0)
                if repeat_count > 1:
                    sum_row.pack_end(_label(f"×{repeat_count}", "notif-repeat-pill"), False, False, 0)
                col.pack_start(sum_row, False, False, 0)
            if body:
                lbl = _label(body, "notif-body", wrap=True)
                lbl.set_lines(3)
                lbl.set_ellipsize(Pango.EllipsizeMode.END)
                col.pack_start(lbl, False, False, 0)
            if len(summary) + len(body) > 120:
                open_btn.set_tooltip_text(f"{summary}\n\n{body}".strip())
            open_btn.add(col)
            open_btn.connect("clicked", lambda *_a, i=nid, u=unread, s=summary:
                             self._open_notif(app, desk, s, i, not u))

            inner = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
            inner.pack_start(open_btn, False, False, 0)
            # real freedesktop actions (only live notifications can be invoked)
            actions = item.get("actions") or {}     # plain {key: label}; _field would unwrap it
            if isinstance(actions, dict) and "data" in actions:
                actions = actions["data"] or {}
            if unread and nid is not None and isinstance(actions, dict):
                acts = [(k, v) for k, v in actions.items() if k != "default" and v]
                if acts:
                    bar = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
                    for k, v in acts[:3]:
                        b = Gtk.Button(label=str(v))
                        b.get_style_context().add_class("notif-action")
                        b.connect("clicked", lambda *_a, i=nid, k=k: self._invoke(i, k))
                        bar.pack_start(b, False, False, 0)
                    inner.pack_start(bar, False, False, 0)
            row.pack_start(inner, True, True, 0)

            if any(i is not None for i, _h in dismiss_ids):
                x = _icon_btn("󰅖", "Clear", lambda ids=dismiss_ids: self._dismiss_many(ids),
                              "notif-dismiss", "item", "jak-close")
                x.set_valign(Gtk.Align.START)
                row.pack_start(x, False, False, 0)
            return row

        def _toggle_mute(self):
            subprocess.run(["wpctl", "set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"],
                           capture_output=True, timeout=1.5)
            self._reload()

        def _launch_and_close(self, cmd):
            def _flush():
                while Gtk.events_pending():
                    Gtk.main_iteration_do(False)

            _launch_detaching(
                PID_PATH,
                cmd,
                close_window=lambda: self.close_popup(quit_now=False),
                flush_events=_flush,
                on_closed=self.on_closed,
            )

        def _launch_tool(self, cmd):
            self._launch_and_close(cmd)

        def _launch_popup(self, name):
            script = os.path.join(SCRIPTS, "popup.sh")
            self._launch_and_close([script, name])

        def _toggle_group(self, key):
            (self._expanded.discard if key in self._expanded else self._expanded.add)(key)
            self._reload()

        def _invoke(self, nid, action):
            _mako(["invoke", "-n", str(nid), action])
            self.close_popup()

        def _dismiss_many(self, ids):
            cleared_ids, before_id = _load_cleared()
            for nid, is_history in ids:
                if nid is None:
                    continue
                if not is_history:
                    _mako(["dismiss", "-n", str(nid)])
                try:
                    cleared_ids.add(int(nid))
                except (TypeError, ValueError):
                    pass
            _save_cleared(cleared_ids, before_id)
            self._reload()

        def _open_notif(self, app_name, desktop_entry, summary, nid, is_history):
            self.hide()
            while Gtk.events_pending():
                Gtk.main_iteration_do(False)
            _focus_notification_window(app_name, desktop_entry, summary, nid, is_history)
            self.close_popup()

        def _dismiss_one(self, nid, is_history=False):
            if not is_history:
                _mako(["dismiss", "-n", str(nid)])
            cleared_ids, before_id = _load_cleared()
            try:
                cleared_ids.add(int(nid))
            except (TypeError, ValueError):
                pass
            _save_cleared(cleared_ids, before_id)
            self._reload()

        def _clear_all(self):
            _mako(["dismiss", "--all"])
            all_ids = [
                int(_field(i, "id", default=0))
                for i in (_mako_json("list") + _mako_json("history"))
                if _field(i, "id", default=None) is not None
            ]
            cleared_ids, before_id = _load_cleared()
            _save_cleared(set(), max([before_id] + all_ids))
            self._reload()

        def _toggle_dnd(self):
            _mako(["mode", "-t", "do-not-disturb"])
            self._reload()

        def show_animated(self):
            GtkLayerShell.set_exclusive_zone(self, -1)
            animations.show_centered(self, self._root, BAR_HEIGHT, below_bar=True)

        def _on_outside_click(self, _w, event):
            target = Gtk.get_event_widget(event)
            if target is None:
                return False
            x, y = target.translate_coordinates(self, event.x, event.y)
            if x is None:
                return False
            a = self._root.get_allocation()
            if not (a.x <= x < a.x + a.width and a.y <= y < a.y + a.height):
                self.close_popup()
            return False

        def _on_key(self, _w, event):
            if event.keyval == Gdk.KEY_Escape:
                self.close_popup()
                return True
            return False

        def close_popup(self, quit_now=True):
            for attr in ("_media_anim_id", "_media_poll_id"):
                sid = getattr(self, attr, None)
                if sid:
                    GLib.source_remove(sid)
                    setattr(self, attr, None)
            self.destroy()
            if quit_now:
                self.on_closed()
            return False

    def run_popup():
        existing = warm.active_pid(PID_PATH)
        if existing:
            os.kill(existing, signal.SIGUSR1)
            return
        lock_fd = os.open(LOCK_PATH, os.O_CREAT | os.O_RDWR)
        try:
            fcntl.flock(lock_fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            return

        def quit_app():
            try:
                os.remove(PID_PATH)
            except FileNotFoundError:
                pass
            try:
                fcntl.flock(lock_fd, fcntl.LOCK_UN)
                os.close(lock_fd)
            except OSError:
                pass
            warm.finish()

        popup = CenterPopup(quit_app)
        GLib.unix_signal_add(
            GLib.PRIORITY_HIGH, signal.SIGUSR1, lambda: (popup.close_popup(), GLib.SOURCE_REMOVE)[1]
        )
        warm.present(popup, PID_PATH)
        Gtk.main()

    import warnings
    warnings.filterwarnings("ignore", category=DeprecationWarning)
    warm.serve_or_run(run_popup)


if __name__ == "__main__":
    if "--toggle-dnd" in sys.argv:
        _mako(["mode", "-t", "do-not-disturb"])
    elif "--clear" in sys.argv:
        _mako(["dismiss", "--all"])
    else:
        main()
