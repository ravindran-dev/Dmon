"""File metadata and asynchronous desktop operations for Dmon Files."""
import json
import os
import shutil
import subprocess
from collections import deque
from concurrent.futures import ThreadPoolExecutor
from functools import lru_cache
from pathlib import Path
from threading import Lock

from gi.repository import Gdk, GdkPixbuf, Gio, GLib, Gtk

CONFIG = Path(GLib.get_user_config_dir())
DATA = Path(GLib.get_user_data_dir())
HERE = Path(__file__).resolve().parent
HOME = Gio.File.new_for_path(GLib.get_home_dir())
ATTRIBUTES = ("standard::name,standard::display-name,standard::type,standard::is-hidden,"
              "standard::size,standard::icon,standard::content-type,standard::target-uri,"
              "access::can-write,time::modified,time::created,thumbnail::path")
SEARCH_ATTRIBUTES = ("standard::name,standard::display-name,standard::type,"
                     "standard::is-hidden,standard::is-symlink")
POOL = ThreadPoolExecutor(max_workers=4)
PREVIEWS = ThreadPoolExecutor(max_workers=2)
ICONS = Gtk.IconTheme.new()
MIME_ICONS = {
    ".c": "text-x-csrc", ".cpp": "text-x-c++src", ".h": "text-x-source",
    ".hpp": "text-x-c++src", ".py": "text-x-source", ".rs": "text-x-source",
    ".js": "text-x-source", ".sh": "text-x-script", ".md": "text-markdown",
    ".pdf": "application-pdf", ".doc": "x-office-document", ".docx": "x-office-document",
    ".odt": "x-office-document", ".xlsx": "x-office-spreadsheet", ".xls": "x-office-spreadsheet",
    ".ods": "x-office-spreadsheet", ".csv": "x-office-spreadsheet",
    ".pptx": "x-office-presentation", ".ppt": "x-office-presentation",
    ".odp": "x-office-presentation", ".zip": "package-x-generic", ".gz": "package-x-generic",
    ".xz": "package-x-generic", ".7z": "package-x-generic", ".rar": "package-x-generic",
}
PLACES = (
    ("Desktop", "folder", GLib.UserDirectory.DIRECTORY_DESKTOP),
    ("Documents", "document", GLib.UserDirectory.DIRECTORY_DOCUMENTS),
    ("Music", "music", GLib.UserDirectory.DIRECTORY_MUSIC),
    ("Pictures", "picture", GLib.UserDirectory.DIRECTORY_PICTURES),
    ("Videos", "video", GLib.UserDirectory.DIRECTORY_VIDEOS),
    ("Downloads", "download", GLib.UserDirectory.DIRECTORY_DOWNLOAD),
)
FOLDER_ICONS = {
    "Home": "user-home", "Desktop": "user-desktop", "Downloads": "folder-download", "Documents": "folder-documents",
    "Music": "folder-music", "Pictures": "folder-pictures", "Videos": "folder-videos",
    "Public": "folder-publicshare", "Templates": "folder-templates",
    "Projects": "folder-projects", "Work": "folder-work", "Study": "folder-study",
    "Personal": "folder-personal", "Archive": "folder-archive", "Archives": "folder-archive",
}
LOCATIONS = {"recent:///": "Recent", "starred:///": "Starred", "trash:///": "Trash",
             "computer:///": "Computer", "network:///": "Network"}
FOLDER_ACCENT = ("#B8F53D", "#0B1003")


def mix_color(first, second, weight):
    channels = []
    for index in (1, 3, 5):
        start = int(first[index:index + 2], 16)
        end = int(second[index:index + 2], 16)
        channels.append(f"{round(start + (end - start) * weight):02x}")
    return "#" + "".join(channels)


def set_folder_accent(accent, glyph):
    global FOLDER_ACCENT
    if (accent, glyph) != FOLDER_ACCENT:
        FOLDER_ACCENT = accent, glyph
        folder_pixbuf.cache_clear()


@lru_cache(maxsize=64)
def folder_pixbuf(name, pixels):
    match = ICONS.lookup_icon(name, pixels, Gtk.IconLookupFlags.FORCE_SVG)
    filename = match.get_filename() if match else None
    if filename and filename.endswith(".svg"):
        source = Path(filename).read_text()
        accent, glyph = FOLDER_ACCENT
        for previous, color in (
            ("#8fba43", mix_color(accent, "#000000", 0.20)),
            ("#c9f36d", mix_color(accent, "#ffffff", 0.18)),
            ("#518722", accent),
            ("#c6f173", mix_color(accent, "#ffffff", 0.12)),
            ("#e4ffad", mix_color(accent, "#ffffff", 0.49)),
            ("#366719", mix_color(accent, "#000000", 0.36)),
            ("#f2ffe3", glyph),
        ):
            source = source.replace(previous, color)
        loader = GdkPixbuf.PixbufLoader.new_with_type("svg")
        loader.set_size(pixels, pixels)
        loader.write(source.encode("utf-8"))
        loader.close()
        return loader.get_pixbuf()
    return ICONS.load_icon(name, pixels, Gtk.IconLookupFlags.FORCE_SIZE)


def folder_image(title, pixels):
    name = FOLDER_ICONS.get(title, "folder")
    try:
        return Gtk.Image.new_from_pixbuf(folder_pixbuf(name, pixels))
    except (GLib.Error, OSError):
        return Gtk.Image.new_from_icon_name(name, Gtk.IconSize.DIALOG)


@lru_cache(maxsize=192)
def file_pixbuf(icon_name, pixels):
    icon = Gio.Icon.new_for_string(icon_name)
    match = ICONS.lookup_by_gicon(icon, pixels, Gtk.IconLookupFlags.FORCE_SIZE)
    return match.load_icon() if match else None


@lru_cache(maxsize=64)
def sidebar_glyph(name, color):
    match = ICONS.lookup_icon("dmon-sidebar-" + name, 18, Gtk.IconLookupFlags.FORCE_SVG)
    filename = match.get_filename() if match else None
    if filename:
        try:
            vector = Path(filename).read_bytes().replace(b"currentColor", color.encode("ascii"))
            return Gio.BytesIcon.new(GLib.Bytes.new(vector))
        except OSError:
            pass
    return Gio.ThemedIcon.new("folder-symbolic")


def size(amount):
    return GLib.format_size_full(amount, GLib.FormatSizeFlags.IEC_UNITS)


def count(amount):
    return f"{amount:,} {'item' if amount == 1 else 'items'}"


def location_name(file):
    uri = file.get_uri()
    if uri in LOCATIONS:
        return LOCATIONS[uri]
    if file.equal(HOME):
        return "Home"
    path = file.get_path()
    if path:
        for title, _, directory in PLACES:
            if path == GLib.get_user_special_dir(directory):
                return title
    return file.get_basename() or file.get_parse_name()


def work(task, callback, *, preview=False, priority=GLib.PRIORITY_DEFAULT_IDLE):
    executor = PREVIEWS if preview else POOL
    result = executor.submit(task)

    def deliver(future):
        # Deliver data and errors on the GTK main thread.
        if future.cancelled():
            return
        value, error = None, future.exception()
        if error is None:
            value = future.result()
        GLib.idle_add(callback, value, error, priority=priority)

    result.add_done_callback(deliver)
    return result


class State:
    def __init__(self):
        self.path = CONFIG / "dmon/files.json"
        try:
            data = json.loads(self.path.read_text())
        except (OSError, ValueError):
            data = {}
        self.stars = set(data.get("stars", []))
        self.tags = data.get("tags", {})
        self.bookmarks = data.get("bookmarks", {})
        self.mode = data.get("mode", "grid")
        self.details = data.get("show_details", False)
        self.hidden = data.get("hidden", False)
        self.sort = data.get("sort", "name")

    def save(self):
        self.path.parent.mkdir(parents=True, exist_ok=True)
        data = {"stars": sorted(self.stars), "tags": self.tags, "bookmarks": self.bookmarks,
                "mode": self.mode, "show_details": self.details, "hidden": self.hidden, "sort": self.sort}
        GLib.file_set_contents(str(self.path), (json.dumps(data, indent=2) + "\n").encode())

    def relabel(self, old, new):
        if old in self.stars:
            self.stars.remove(old)
            self.stars.add(new)
        if old in self.tags:
            self.tags[new] = self.tags.pop(old)


class Entry:
    def __init__(self, file, info):
        self.file = file
        self.info = info
        self.uri = file.get_uri()
        self.name = info.get_display_name()
        self.search_name = self.name.casefold()
        self.name_key = GLib.utf8_collate_key_for_filename(self.name, -1)
        self.folder = info.get_file_type() == Gio.FileType.DIRECTORY
        self.content = info.get_content_type() or "application/octet-stream"
        self.hidden = info.get_is_hidden()
        self.bytes = 0 if self.folder else info.get_size()

    @property
    def caption(self):
        if self.folder:
            return "Folder"
        return size(self.bytes)

    def picture(self, pixels):
        if self.folder:
            return folder_image(location_name(self.file), pixels)
        icon = self.info.get_icon() or Gio.ThemedIcon.new("text-x-generic")
        preferred = MIME_ICONS.get(Path(self.name).suffix.lower())
        for name in (preferred, icon.to_string()):
            if not name:
                continue
            try:
                pixbuf = file_pixbuf(name, pixels)
            except GLib.Error:
                continue
            if pixbuf is not None:
                return Gtk.Image.new_from_pixbuf(pixbuf)
        image = Gtk.Image.new_from_gicon(icon, Gtk.IconSize.DIALOG)
        image.set_pixel_size(pixels)
        return image

    def thumbnail(self, pixels):
        thumbnail = self.info.get_attribute_byte_string("thumbnail::path")
        path = self.file.get_path()
        if not thumbnail and path and self.content.startswith("image/") and self.bytes < 30 * 1024**2:
            thumbnail = path
        if thumbnail:
            return GdkPixbuf.Pixbuf.new_from_file_at_scale(thumbnail, pixels, pixels, True)
        if path and self.content.startswith("video/") and shutil.which("ffmpeg"):
            frame = subprocess.run(
                ["ffmpeg", "-nostdin", "-v", "error", "-protocol_whitelist", "file,pipe", "-i", path,
                 "-map", "0:v:0", "-frames:v", "1", "-vf",
                 f"scale={pixels}:{pixels}:force_original_aspect_ratio=decrease", "-threads", "1",
                 "-f", "image2pipe", "-c:v", "png", "pipe:1"],
                capture_output=True, timeout=3,
            )
            if frame.returncode == 0 and frame.stdout:
                loader = GdkPixbuf.PixbufLoader.new_with_type("png")
                loader.write(frame.stdout)
                loader.close()
                return loader.get_pixbuf()
        return None

    def children(self):
        if not self.file.is_native():
            return None, None
        children = self.file.enumerate_children("standard::is-hidden,standard::type,standard::size",
                                               Gio.FileQueryInfoFlags.NOFOLLOW_SYMLINKS, None)
        amount, total = 0, 0
        try:
            for child in children:
                if not child.get_is_hidden():
                    amount += 1
                    if child.get_file_type() == Gio.FileType.REGULAR:
                        total += child.get_size()
        finally:
            children.close(None)
        return amount, total


def load_directory(file, request=None):
    entries = []
    iterator = file.enumerate_children(ATTRIBUTES, Gio.FileQueryInfoFlags.NONE, request)
    try:
        while (info := iterator.next_file(request)) is not None:
            target = info.get_attribute_string("standard::target-uri")
            child = iterator.get_child(info)
            if file.get_uri_scheme() == "recent" and target:
                actual = Gio.File.new_for_uri(target)
                try:
                    info = actual.query_info(ATTRIBUTES, Gio.FileQueryInfoFlags.NONE, request)
                except GLib.Error:
                    continue
                child = actual
            entries.append(Entry(child, info))
    finally:
        iterator.close(None)
    return entries


def matches_terms(folded_name, terms):
    return all(term in folded_name for term in terms)


class FolderSearch:
    """Reuse directory listings and result metadata as the query changes."""
    def __init__(self, root, show_hidden):
        self.root = root
        self.show_hidden = show_hidden
        self.pending = deque([root])
        self.names = []
        self.details = {}
        self.directory_stamps = {}
        self.lock = Lock()

    @staticmethod
    def directory_stamp(path):
        try:
            stat = os.stat(path)
            return stat.st_mtime_ns, stat.st_ctime_ns
        except OSError:
            return None

    def read_folder(self, directory, request):
        names, folders = [], []
        include_names = not directory.equal(self.root)
        children = directory.enumerate_children(SEARCH_ATTRIBUTES, Gio.FileQueryInfoFlags.NONE, request)
        try:
            while (info := children.next_file(request)) is not None:
                if not self.show_hidden and info.get_is_hidden():
                    continue
                child = children.get_child(info)
                if info.get_file_type() == Gio.FileType.DIRECTORY and not info.get_is_symlink():
                    folders.append(child)
                if include_names:
                    names.append((info.get_display_name().casefold(), child))
        finally:
            children.close(None)
        return names, folders

    def matching_names(self, terms, request):
        for name, file in self.names:
            if request.is_cancelled():
                return
            if matches_terms(name, terms):
                yield file
        while self.pending and not request.is_cancelled():
            directory = self.pending[0]
            path = directory.get_path()
            stamp = self.directory_stamp(path)
            try:
                names, folders = self.read_folder(directory, request)
            except GLib.Error:
                if request.is_cancelled():
                    return
                if directory.equal(self.root):
                    raise
                self.pending.popleft()
                continue
            self.pending.popleft()
            self.directory_stamps[path] = stamp
            self.pending.extend(folders)
            self.names.extend(names)
            for name, file in names:
                if request.is_cancelled():
                    return
                if matches_terms(name, terms):
                    yield file

    def search(self, terms, request, page_size, publish):
        # A cancelled query leaves its completed directory listings available
        # to the next one. Only one worker advances the shared walk.
        with self.lock:
            if request.is_cancelled():
                return []
            if any(self.directory_stamp(path) != stamp for path, stamp in self.directory_stamps.items()):
                self.pending = deque([self.root])
                self.names.clear()
                self.details.clear()
                self.directory_stamps.clear()
            results = []
            for file in self.matching_names(terms, request):
                entry = self.details.get(file)
                if entry is None:
                    try:
                        info = file.query_info(ATTRIBUTES, Gio.FileQueryInfoFlags.NONE, request)
                    except GLib.Error:
                        if request.is_cancelled():
                            break
                        continue
                    entry = self.details[file] = Entry(file, info)
                results.append(entry)
                # Show an early page, then let the scan finish without
                # constantly rebuilding the grid while the user types.
                if len(results) in (1, page_size):
                    publish(results.copy())
            return results


def load_stars(uris, request=None):
    entries = []
    for uri in uris:
        if request is not None and request.is_cancelled():
            break
        file = Gio.File.new_for_uri(uri)
        try:
            entries.append(Entry(file, file.query_info(ATTRIBUTES, Gio.FileQueryInfoFlags.NONE, request)))
        except GLib.Error:
            continue
    return entries


def thunar(method, signature, values, on_error, interface="FileManager"):
    def started(bus, pending):
        try:
            bus.call_finish(pending)
        except GLib.Error as error:
            on_error(str(error))

    try:
        bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        bus.call("org.xfce.Thunar", "/org/xfce/FileManager", "org.xfce." + interface, method,
                 GLib.Variant(signature, values), None, Gio.DBusCallFlags.NONE, -1, None, started)
    except GLib.Error as error:
        on_error(str(error))


def transfer(files, destination, move, on_error):
    if not files:
        return
    method = "MoveInto" if move else "CopyInto"
    thunar(method, "(sassss)", ("", files, destination.get_uri(), "", ""), on_error)


def clipboard_files(data, gnome):
    if not data:
        return None
    lines = data.decode("utf-8", errors="replace").strip("\0\r\n").splitlines()
    move = False
    if gnome:
        if not lines or lines[0] not in ("copy", "cut"):
            return None
        move = lines.pop(0) == "cut"
    uris = [line for line in lines if GLib.uri_parse_scheme(line)]
    return (uris, move) if uris else None


def wayland_clipboard():
    # A failed GTK SelectionData read can expose a negative length to GI.
    # Read Wayland's native file clipboard types directly on the worker instead.
    for mime in ("x-special/gnome-copied-files", "text/uri-list"):
        result = subprocess.run(["wl-paste", "--no-newline", "--type", mime],
                                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=3)
        if result.returncode == 0:
            payload = clipboard_files(result.stdout, gnome=mime != "text/uri-list")
            if payload:
                return payload
    return None


def remember(entry):
    Gtk.RecentManager.get_default().add_item(entry.uri)


def display_date(value):
    return value.to_local().format("%b %d, %Y, %I:%M %p") if value else "—"


def drag_source(widget, files):
    widget.drag_source_set(Gdk.ModifierType.BUTTON1_MASK, [], Gdk.DragAction.COPY | Gdk.DragAction.MOVE)
    widget.drag_source_add_uri_targets()
    widget.connect("drag-data-get", lambda _w, _c, data, _i, _t: data.set_uris(files()))
