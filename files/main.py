"""Dmon Files desktop window."""
import json
import os
import re
import shutil
import subprocess
import sys

import gi
from gi.repository import GLib

GLib.set_prgname("org.dmon.Files")
gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
gi.require_version("GdkPixbuf", "2.0")
gi.require_version("Pango", "1.0")
from gi.repository import Gdk, GdkPixbuf, Gio, Gtk, Pango

import files_model as model

CONFIG, HERE, HOME = model.CONFIG, model.HERE, model.HOME
STARRED = Gio.File.new_for_uri("starred:///")
TRASH = Gio.File.new_for_uri("trash:///")
RECENT = Gio.File.new_for_uri("recent:///")
HORIZONTAL, VERTICAL = Gtk.Orientation.HORIZONTAL, Gtk.Orientation.VERTICAL
FILL, CENTER = Gtk.Align.FILL, Gtk.Align.CENTER
PAGE_SIZE = 180


def classes(widget, *names):
    for name in names:
        widget.get_style_context().add_class(name)
    return widget


def box(orientation=VERTICAL, spacing=0, style=None):
    widget = Gtk.Box(orientation=orientation, spacing=spacing)
    return classes(widget, style) if style else widget


def label(text, style=None, center=False):
    widget = Gtk.Label(label=text, xalign=0.5 if center else 0)
    widget.set_ellipsize(Pango.EllipsizeMode.END)
    return classes(widget, style) if style else widget


def icon(name, pixels=19):
    widget = Gtk.Image.new_from_icon_name(name, Gtk.IconSize.BUTTON)
    widget.set_pixel_size(pixels)
    return widget


def button(title, symbol, callback=None, text=None, style=None, toggle=False):
    widget = Gtk.ToggleButton() if toggle else Gtk.Button()
    widget.set_tooltip_text(title)
    widget.get_accessible().set_name(title)
    content = box(HORIZONTAL, 9)
    if symbol:
        content.pack_start(icon(symbol), False, False, 0)
    if text is not None:
        content.pack_start(label(text), True, True, 0)
    widget.add(content)
    if callback:
        widget.action_id = widget.connect("clicked", lambda *_: callback())
    return classes(widget, style or "tool")


def button_state(widget, active):
    with widget.handler_block(widget.action_id):
        widget.set_active(active)

def clear(container):
    for child in container.get_children():
        child.destroy()


def scroll(content):
    view = Gtk.ScrolledWindow()
    view.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
    view.add(content)
    return view


def menu(actions, anchor, event=None):
    popup = classes(Gtk.Menu(), "dmon-files-menu")
    popup.attach_to_widget(anchor, None)
    for title, callback in actions:
        item = Gtk.MenuItem(label=title) if title else Gtk.SeparatorMenuItem()
        if title:
            item.connect("activate", lambda _item, action=callback: action())
        popup.append(item)
    popup.connect("selection-done", lambda widget: widget.destroy())
    popup.show_all()
    if event:
        popup.popup_at_pointer(event)
    else:
        popup.popup_at_widget(anchor, Gdk.Gravity.SOUTH_WEST, Gdk.Gravity.NORTH_WEST, None)


class FilesWindow(Gtk.ApplicationWindow):
    def __init__(self, app, start):
        super().__init__(application=app, title="Dmon Files", icon_name="dmon-files")
        classes(self, "dmon-files")
        self.set_default_size(1460, 900)
        self.set_size_request(690, 480)
        self.state = app.state
        self.location = None
        self.history = []
        self.history_index = -1
        self.entries = []
        self.generation = 0
        self.monitor = None
        self.refresh_timer = 0
        self.rendering = False
        self.closed = False
        self.details_open = self.state.details
        self.sidebar_open = True
        self.volume_monitor = Gio.VolumeMonitor.get()
        self.volume_handlers = [self.volume_monitor.connect(signal, lambda *_: self.update_sidebar())
                                for signal in ("mount-added", "mount-removed", "volume-added", "volume-removed")]
        self.connect("destroy", self.shutdown)
        self.connect("key-press-event", self.keypress)
        self.build()
        self.show_all()
        self.navigate(start)
        self.connect("size-allocate", self.resize_panels)

    def shutdown(self, *_):
        self.closed = True
        if self.monitor:
            self.monitor.cancel()
        if self.refresh_timer:
            GLib.source_remove(self.refresh_timer)
        for handler in self.volume_handlers:
            self.volume_monitor.disconnect(handler)

    def build(self):
        header = classes(Gtk.HeaderBar(show_close_button=True), "files-titlebar")
        header.set_decoration_layout(":minimize,maximize,close")
        brand = box(HORIZONTAL, 10)
        logo = HERE / "brand.svg"
        if not logo.is_file():
            logo = HERE.parent / "assets/brand/svg/dmon-app-icon.svg"
        brand.pack_start(Gtk.Image.new_from_pixbuf(GdkPixbuf.Pixbuf.new_from_file_at_scale(str(logo), 30, 30, True)),
                         False, False, 0)
        brand.pack_start(label("Dmon Files", "brand"), False, False, 0)
        header.pack_start(brand)
        self.set_titlebar(header)

        body = box(HORIZONTAL, 10, "files-body")
        self.add(body)
        self.sidebar = box(VERTICAL, 6, "files-sidebar")
        self.sidebar.set_size_request(220, -1)
        sidebar_scroll = scroll(self.sidebar)
        classes(sidebar_scroll, "sidebar-scroll")
        self.sidebar_view = sidebar_scroll
        body.pack_start(sidebar_scroll, False, False, 0)

        workspace = box(VERTICAL, 10)
        body.pack_start(workspace, True, True, 0)
        self.build_toolbar(workspace)

        panes = box(HORIZONTAL, 10)
        workspace.pack_start(panes, True, True, 0)
        content = box(VERTICAL, 12, "browser")
        panes.pack_start(content, True, True, 0)
        self.build_browser(content)

        self.details = box(VERTICAL, 13, "details")
        self.details_view = scroll(self.details)
        self.details_view.set_size_request(306, -1)
        classes(self.details_view, "details-scroll")
        panes.pack_start(self.details_view, False, False, 0)

    def build_toolbar(self, workspace):
        toolbar = box(HORIZONTAL, 7, "toolbar")
        workspace.pack_start(toolbar, False, False, 0)
        self.back = button("Back (Alt+Left)", "go-previous-symbolic", lambda: self.step(-1))
        self.forward = button("Forward (Alt+Right)", "go-next-symbolic", lambda: self.step(1))
        self.up = button("Parent folder (Alt+Up)", "go-up-symbolic", self.up_folder)
        for control in (self.back, self.forward, self.up):
            toolbar.pack_start(control, False, False, 0)

        self.location_view = Gtk.Stack()
        self.location_view.set_hhomogeneous(False)
        self.breadcrumbs = box(HORIZONTAL, 2, "breadcrumbs")
        self.location_entry = classes(Gtk.Entry(), "location-entry")
        self.location_entry.set_width_chars(9)
        self.location_entry.connect("activate", self.enter_location)
        self.location_view.add_named(self.breadcrumbs, "crumbs")
        self.location_view.add_named(self.location_entry, "entry")
        toolbar.pack_start(self.location_view, True, True, 0)

        search_box = box(HORIZONTAL, 4, "search-field")
        self.search = classes(Gtk.SearchEntry(), "search")
        self.search.set_placeholder_text("Search files and folders…")
        self.search.set_tooltip_text("Filter the current location (Ctrl+F)")
        self.search.set_width_chars(19)
        self.search.connect("stop-search", lambda entry: entry.set_text(""))
        self.search.connect("search-changed", lambda *_: self.render())
        search_box.pack_start(self.search, True, True, 0)
        hint = label("Ctrl+F", "shortcut")
        hint.set_valign(CENTER)
        search_box.pack_end(hint, False, False, 4)
        toolbar.pack_start(search_box, True, True, 0)

        views = box(HORIZONTAL, 2, "view-switcher")
        self.grid_button = button("Grid view", "dmon-files-grid-symbolic", lambda: self.view("grid"), toggle=True)
        self.list_button = button("List view", "view-list-symbolic", lambda: self.view("list"), toggle=True)
        views.pack_start(self.grid_button, False, False, 0)
        views.pack_start(self.list_button, False, False, 0)
        toolbar.pack_start(views, False, False, 0)
        self.more_button = button("More options", "view-more-symbolic", self.more)
        toolbar.pack_start(self.more_button, False, False, 0)

    def build_browser(self, content):
        heading = box(HORIZONTAL, 9, "directory-header")
        content.pack_start(heading, False, False, 0)
        title = box(VERTICAL, 4)
        self.folder_title = label("", "folder-title")
        self.folder_summary = label("", "muted")
        title.pack_start(self.folder_title, False, False, 0)
        title.pack_start(self.folder_summary, False, False, 0)
        heading.pack_start(title, True, True, 0)
        self.new_button = button("New", "list-add-symbolic", self.new_menu, "New", "primary")
        self.cut_button = button("Cut (Ctrl+X)", "edit-cut-symbolic", lambda: self.copy(True))
        self.copy_button = button("Copy (Ctrl+C)", "edit-copy-symbolic", self.copy)
        self.trash_button = button("Move to Trash (Delete)", "user-trash-symbolic", self.trash_selection)
        self.info_button = button("Show or hide details (Ctrl+I)", "dmon-files-info-symbolic",
                                  self.toggle_details, toggle=True)
        for control in (self.new_button, self.cut_button, self.copy_button, self.trash_button, self.info_button):
            control.set_valign(CENTER)
            heading.pack_start(control, False, False, 0)

        listing = box(VERTICAL, 10)
        self.flow = Gtk.FlowBox(selection_mode=Gtk.SelectionMode.MULTIPLE,
                                activate_on_single_click=False, column_spacing=12, row_spacing=12,
                                homogeneous=True, min_children_per_line=1, max_children_per_line=5)
        self.flow.set_valign(Gtk.Align.START)
        self.flow.connect("child-activated", lambda _flow, child: self.open_entry(child.entry))
        self.flow.connect("selected-children-changed", lambda *_: self.update_selection())
        listing.pack_start(self.flow, False, False, 0)
        self.empty = label("", "empty", center=True)
        listing.pack_start(self.empty, False, False, 0)
        self.more_items = button("Show more items", "view-more-symbolic", self.show_more, "Show more")
        self.more_items.set_halign(CENTER)
        listing.pack_start(self.more_items, False, False, 0)
        self.file_scroll = scroll(listing)
        self.flow.set_vadjustment(self.file_scroll.get_vadjustment())
        content.pack_start(self.file_scroll, True, True, 0)
        self.drop_target(self.file_scroll, lambda: self.location)

    def resize_panels(self, _window, allocation):
        self.sidebar_view.set_visible(self.sidebar_open and allocation.width >= 920)
        self.details_view.set_visible(self.details_open and allocation.width >= 1120)

    def keypress(self, _window, event):
        key, modifiers = event.keyval, event.state
        control = bool(modifiers & Gdk.ModifierType.CONTROL_MASK)
        alt = bool(modifiers & Gdk.ModifierType.MOD1_MASK)
        if alt and key in (Gdk.KEY_Left, Gdk.KEY_Right, Gdk.KEY_Up):
            {Gdk.KEY_Left: lambda: self.step(-1), Gdk.KEY_Right: lambda: self.step(1),
             Gdk.KEY_Up: self.up_folder}[key]()
            return True
        if key == Gdk.KEY_Escape:
            if self.location_view.get_visible_child_name() == "entry":
                self.location_view.set_visible_child_name("crumbs")
            elif self.search.get_text():
                self.search.set_text("")
                self.flow.grab_focus()
            else:
                return False
            return True
        if control:
            shortcuts = {Gdk.KEY_f: self.search.grab_focus, Gdk.KEY_l: self.edit_location,
                         Gdk.KEY_i: self.toggle_details, Gdk.KEY_h: self.toggle_hidden,
                         Gdk.KEY_n: lambda: self.get_application().show_location(self.location)}
            if not isinstance(self.get_focus(), Gtk.Entry):
                shortcuts.update({Gdk.KEY_c: self.copy, Gdk.KEY_x: lambda: self.copy(True),
                                  Gdk.KEY_v: self.paste, Gdk.KEY_a: self.flow.select_all})
            action = shortcuts.get(Gdk.keyval_to_lower(key))
            if action:
                action()
                return True
        if key == Gdk.KEY_F5:
            self.reload()
            return True
        if not isinstance(self.get_focus(), Gtk.Entry):
            shortcuts = {Gdk.KEY_Delete: self.trash_selection, Gdk.KEY_F2: self.rename_selected}
            if key in shortcuts:
                shortcuts[key]()
                return True
        return False

    def navigate(self, location, remember=True):
        if remember and (self.location is None or not location.equal(self.location)):
            del self.history[self.history_index + 1:]
            self.history.append(location)
            self.history_index = len(self.history) - 1
        if self.monitor:
            self.monitor.cancel()
            self.monitor = None
        self.location = location
        self.entries = []
        self.search.set_text("")
        self.location_view.set_visible_child_name("crumbs")
        self.update_breadcrumbs()
        self.update_sidebar()
        self.file_scroll.get_vadjustment().set_value(0)
        self.begin_load()
        if not location.equal(STARRED):
            try:
                self.monitor = location.monitor_directory(Gio.FileMonitorFlags.WATCH_MOVES, None)
                self.monitor.connect("changed", self.directory_changed)
            except GLib.Error:
                pass

    def directory_changed(self, *_):
        if self.refresh_timer:
            GLib.source_remove(self.refresh_timer)
        self.refresh_timer = GLib.timeout_add(200, self.reload)

    def reload(self):
        self.refresh_timer = 0
        self.begin_load(quiet=True)
        return GLib.SOURCE_REMOVE

    def begin_load(self, quiet=False):
        self.generation += 1
        generation = self.generation
        location = self.location
        if not quiet:
            self.folder_title.set_text(model.location_name(location))
            self.folder_summary.set_text("Loading…")
            self.render(message="Loading…")

        def loaded(entries, error):
            if self.closed or generation != self.generation:
                return
            self.entries = entries or []
            self.render(message=error.message if isinstance(error, GLib.Error) else str(error) if error else None)

        if location.equal(STARRED):
            stars = tuple(self.state.stars)
            model.work(lambda: model.load_stars(stars), loaded)
        else:
            model.work(lambda: model.load_directory(location), loaded)

    def step(self, distance):
        cursor = self.history_index + distance
        if 0 <= cursor < len(self.history):
            self.history_index = cursor
            self.navigate(self.history[cursor], remember=False)

    def up_folder(self):
        parent = self.location.get_parent()
        if parent:
            self.navigate(parent)

    def edit_location(self):
        self.location_entry.set_text(self.location.get_parse_name())
        self.location_view.set_visible_child_name("entry")
        self.location_entry.grab_focus()
        self.location_entry.select_region(0, -1)

    def enter_location(self, entry):
        value = entry.get_text().strip()
        if not value:
            return
        if "://" in value or value.startswith(("/", "~")):
            target = Gio.File.new_for_commandline_arg(os.path.expanduser(value))
        else:
            target = self.location.resolve_relative_path(value)
        self.navigate(target)

    def update_breadcrumbs(self):
        clear(self.breadcrumbs)
        self.back.set_sensitive(self.history_index > 0)
        self.forward.set_sensitive(self.history_index + 1 < len(self.history))
        self.up.set_sensitive(self.location.get_parent() is not None)
        trail, entry = [], self.location
        while entry:
            trail.insert(0, entry)
            if entry.equal(HOME):
                break
            entry = entry.get_parent()
        if len(trail) > 3:
            omitted = trail[:-2]
            overflow = button("Earlier folders", "view-more-symbolic", style="crumb")
            overflow.connect("clicked", lambda *_: menu([
                (model.location_name(f), lambda f=f: self.navigate(f)) for f in omitted
            ], overflow))
            self.breadcrumbs.pack_start(overflow, False, False, 0)
            trail = trail[-2:]
        for index, entry in enumerate(trail):
            if index:
                self.breadcrumbs.pack_start(icon("go-next-symbolic", 12), False, False, 0)
            home = "user-home-symbolic" if entry.equal(HOME) else None
            crumb = button(entry.get_parse_name(), home, lambda entry=entry: self.navigate(entry),
                           model.location_name(entry), "crumb")
            self.breadcrumbs.pack_start(crumb, index == len(trail) - 1, index == len(trail) - 1, 0)
        self.breadcrumbs.pack_end(button("Edit location (Ctrl+L)", "document-edit-symbolic",
                                       self.edit_location, style="crumb"), False, False, 0)
        self.breadcrumbs.show_all()

    def update_sidebar(self):
        clear(self.sidebar)

        def place(title, glyph, destination):
            row = button(title, glyph, lambda: self.navigate(destination), title, "place")
            if destination.equal(self.location):
                classes(row, "current")
            self.sidebar.pack_start(row, False, False, 0)
            if destination.is_native():
                self.drop_target(row, lambda: destination)
            return row

        place("Recent", "document-open-recent-symbolic", RECENT)
        place("Starred", "non-starred-symbolic", STARRED)
        place("Home", "user-home-symbolic", HOME)
        for title, glyph, directory in model.PLACES:
            path = GLib.get_user_special_dir(directory) or HOME.get_child(title).get_path()
            if path and path != HOME.get_path():
                place(title, glyph, Gio.File.new_for_path(path))
        place("Trash", "user-trash-symbolic", TRASH)

        saved = dict(self.state.bookmarks)
        try:
            for line in (CONFIG / "gtk-3.0/bookmarks").read_text().splitlines():
                uri, _, title = line.partition(" ")
                if uri:
                    saved.setdefault(uri, title)
        except OSError:
            pass
        if saved:
            self.sidebar.pack_start(Gtk.Separator(), False, False, 4)
            self.sidebar.pack_start(label("Locations", "section-label"), False, False, 0)
            for uri, title in saved.items():
                destination = Gio.File.new_for_uri(uri)
                place(title or model.location_name(destination), "folder-symbolic", destination)

        self.sidebar.pack_start(Gtk.Separator(), False, False, 4)
        self.sidebar.pack_start(label("Devices", "section-label"), False, False, 0)
        device = Gio.File.new_for_path("/")
        self.device_row("File System", device)
        for mount in self.volume_monitor.get_mounts():
            root = mount.get_root()
            if not mount.is_shadowed() and not root.equal(device):
                self.device_row(mount.get_name(), root, mount)
        for volume in self.volume_monitor.get_volumes():
            if volume.get_mount() is None and volume.can_mount():
                name = volume.get_name()
                control = button(name, "drive-removable-media-symbolic",
                                 lambda volume=volume: self.mount(volume), name, "place")
                self.sidebar.pack_start(control, False, False, 0)
        self.sidebar.pack_start(Gtk.Box(vexpand=True), True, True, 0)
        self.sidebar.pack_start(button("Add a location", "list-add-symbolic", self.add_location,
                                       "Add location", "add-location"), False, False, 0)
        self.sidebar.show_all()

    def device_row(self, title, destination, mount=None):
        row = box(HORIZONTAL, 0)
        control = button(title, "drive-harddisk-symbolic", lambda: self.navigate(destination), title, "place")
        if destination.equal(self.location):
            classes(control, "current")
        row.pack_start(control, True, True, 0)
        self.drop_target(control, lambda: destination)
        if mount and mount.can_unmount():
            eject = button("Unmount " + title, "media-eject-symbolic", lambda: self.unmount(mount), style="crumb")
            row.pack_end(eject, False, False, 0)
        self.sidebar.pack_start(row, False, False, 0)
        if not destination.is_native():
            return
        capacity = box(VERTICAL, 4, "capacity")
        used = Gtk.ProgressBar()
        free = label("", "small")
        capacity.pack_start(used, False, False, 0)
        capacity.pack_start(free, False, False, 0)
        self.sidebar.pack_start(capacity, False, False, 0)
        capacity.set_no_show_all(True)

        def received(usage, error):
            if usage and not error and capacity.get_parent():
                unused, total = usage
                if total:
                    used.set_fraction(max(0, 1 - unused / total))
                    free.set_text(f"{model.size(unused)} free of {model.size(total)}")
                    capacity.set_no_show_all(False)
                    capacity.show_all()

        model.work(lambda: model.local_usage(destination), received)

    def mount(self, volume):
        def ready(source, result):
            try:
                source.mount_finish(result)
                mount = source.get_mount()
                if mount:
                    self.navigate(mount.get_root())
            except GLib.Error as error:
                self.alert(error.message)
        volume.mount(Gio.MountMountFlags.NONE, Gtk.MountOperation.new(self), None, ready)

    def unmount(self, mount):
        def ready(source, result):
            try:
                source.unmount_with_operation_finish(result)
                if source.get_root().equal(self.location) or self.location.has_prefix(source.get_root()):
                    self.navigate(HOME)
            except GLib.Error as error:
                self.alert(error.message)
        mount.unmount_with_operation(Gio.MountUnmountFlags.NONE, Gtk.MountOperation.new(self), None, ready)

    def add_location(self):
        current = self.location.get_parse_name() if self.location.is_native() else HOME.get_parse_name()
        value = self.ask("Add location", "Folder path or network address", current)
        if not value:
            return
        destination = Gio.File.new_for_commandline_arg(os.path.expanduser(value))
        self.state.bookmarks[destination.get_uri()] = model.location_name(destination)
        self.save()
        self.update_sidebar()

    def view(self, mode):
        if mode != self.state.mode:
            self.state.mode = mode
            self.save()
            self.render()
        button_state(self.grid_button, mode == "grid")
        button_state(self.list_button, mode == "list")

    def toggle_details(self):
        if self.get_allocated_width() < 1120:
            selected = self.selected()
            if len(selected) == 1:
                self.properties(selected[0])
            button_state(self.info_button, self.details_open)
            return
        self.details_open = not self.details_open
        self.state.details = self.details_open
        button_state(self.info_button, self.details_open)
        self.resize_panels(self, self.get_allocation())
        self.save()

    def toggle_hidden(self):
        self.state.hidden = not self.state.hidden
        self.save()
        self.render()

    def sorting(self, by):
        self.state.sort = by
        self.save()
        self.render()

    def more(self):
        menu([
            ("Paste · Ctrl+V", self.paste), ("Show hidden files · Ctrl+H", self.toggle_hidden),
            ("Sort by name", lambda: self.sorting("name")), ("Sort by modified date", lambda: self.sorting("date")),
            ("Sort by size", lambda: self.sorting("size")), (None, None),
            ("New window", lambda: self.get_application().show_location(self.location)),
            ("Show sidebar" if not self.sidebar_open else "Hide sidebar", self.toggle_sidebar),
            ("Use lime dark appearance" if self.state.follow_theme else "Follow Dmon appearance", self.toggle_appearance),
            ("Connect to server…", self.connect_server), ("Open in Thunar", self.classic),
        ], self.more_button)

    def toggle_appearance(self):
        self.state.follow_theme = not self.state.follow_theme
        self.save()
        self.get_application().load_style()

    def toggle_sidebar(self):
        self.sidebar_open = not self.sidebar_open
        self.sidebar_view.set_visible(self.sidebar_open)

    def render(self, message=None, reset=True):
        if self.location is None or self.rendering:
            return
        self.rendering = True
        selected = {entry.uri for entry in self.selected()}
        if reset:
            self.limit = PAGE_SIZE
        terms = self.search.get_text().casefold().split()
        visible = [entry for entry in self.entries
                   if (self.state.hidden or not entry.hidden)
                   and all(word in entry.name.casefold() for word in terms)]
        order = {"name": lambda _: 0, "size": lambda e: -e.bytes,
                 "date": lambda e: -e.info.get_attribute_uint64("time::modified")}[self.state.sort]
        visible.sort(key=lambda e: (not e.folder, order(e), GLib.utf8_collate_key_for_filename(e.name, -1)))
        grid = self.state.mode == "grid"
        self.flow.set_max_children_per_line(5 if grid else 1)
        self.flow.get_style_context().remove_class("tiles" if not grid else "rows")
        classes(self.flow, "tiles" if grid else "rows")
        button_state(self.grid_button, grid)
        button_state(self.list_button, not grid)
        button_state(self.info_button, self.details_open)
        clear(self.flow)
        for index, entry in enumerate(visible[:self.limit]):
            item = Gtk.FlowBoxChild()
            item.entry = entry
            item.set_tooltip_text(entry.name)
            item.add(self.file_card(entry, grid, index))
            item.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
            item.connect("button-press-event", self.card_menu)
            model.drag_source(item, lambda entry=entry: [item.uri for item in self.selected()] or [entry.uri])
            if entry.folder:
                self.drop_target(item, lambda entry=entry: entry.file)
            self.flow.add(item)
            item.show_all()
            if entry.uri in selected:
                self.flow.select_child(item)
        total = sum(entry.bytes for entry in visible)
        self.folder_summary.set_text(f"{model.count(len(visible))}  •  {model.size(total)}" if total else model.count(len(visible)))
        self.empty.set_text(message or ("No matches" if terms else "This folder is empty"))
        self.empty.set_visible(not visible)
        self.more_items.set_visible(len(visible) > self.limit)
        self.rendering = False
        self.update_selection()
        self.resize_panels(self, self.get_allocation())

    def show_more(self):
        self.limit += PAGE_SIZE
        self.render(reset=False)

    def file_card(self, entry, grid, index):
        pixels = 78 if grid else 34
        content = box(VERTICAL if grid else HORIZONTAL, 8 if grid else 12, "card")
        content.set_size_request(126 if grid else -1, 164 if grid else 49)
        content.set_valign(CENTER if grid else FILL)
        picture = entry.picture(pixels)
        picture.set_size_request(pixels, pixels)
        name = label(entry.name, "file-name", center=grid)
        if grid:
            name.set_line_wrap(True)
            name.set_line_wrap_mode(Pango.WrapMode.WORD_CHAR)
            name.set_lines(2)
        caption = label(entry.caption, "muted", center=grid)
        content.pack_start(picture, False, False, 0)
        content.pack_start(name, not grid, not grid, 0)
        content.pack_start(caption, False, False, 0)
        if not grid:
            changed = label(model.display_date(entry.info.get_modification_date_time()), "muted")
            changed.set_size_request(155, -1)
            content.pack_end(changed, False, False, 12)
        if index < 36:
            if entry.folder and entry.amount is None:
                def counted(result, error):
                    if not error and result[0] is not None and caption.get_parent():
                        entry.amount = result[0]
                        caption.set_text(entry.caption)
                model.work(entry.children, counted)
            elif grid:
                self.load_preview(picture, entry, 98)
        return content

    @staticmethod
    def load_preview(picture, entry, pixels):
        if not entry.content.startswith(("image/", "video/")) and not entry.info.get_attribute_byte_string("thumbnail::path"):
            return

        def ready(preview, error):
            if not error and preview is not None and picture.get_parent():
                picture.set_from_pixbuf(preview)

        model.work(lambda: entry.thumbnail(pixels), ready)

    def selected(self):
        return [item.entry for item in self.flow.get_selected_children()]

    def update_selection(self):
        if self.rendering:
            return
        selected = self.selected()
        self.cut_button.set_sensitive(bool(selected) and not self.location.equal(TRASH))
        self.copy_button.set_sensitive(bool(selected))
        self.trash_button.set_sensitive(bool(selected) and not self.location.equal(TRASH))
        self.new_button.set_sensitive(self.is_writable_location())
        clear(self.details)
        if len(selected) == 1:
            self.inspect(selected[0])
        elif selected:
            self.details.pack_start(label(f"{len(selected)} selected", "details-title"), False, False, 0)
            self.details.pack_start(label(model.size(sum(entry.bytes for entry in selected)), "muted"), False, False, 0)
        else:
            self.overview()
        self.details.show_all()

    def overview(self):
        name = model.location_name(self.location)
        glyph = "folder"
        if self.location.equal(STARRED):
            glyph = "starred-symbolic"
        elif self.location.equal(TRASH):
            glyph = "user-trash-symbolic"
        elif self.location.equal(RECENT):
            glyph = "document-open-recent-symbolic"
        elif self.location.equal(HOME):
            glyph = "user-home"
        else:
            glyph = model.FOLDER_ICONS.get(name, "folder")
        preview = icon(glyph, 114)
        self.hero(preview, name, self.folder_summary.get_text())
        self.detail_row("Location", self.location.get_parse_name())
        self.details.pack_start(Gtk.Separator(), False, False, 0)
        self.details.pack_start(label("Select an item to see its details.", "muted"), False, False, 0)

    def hero(self, preview, name, caption, summary=None):
        top = box(VERTICAL, 7, "preview-hero")
        preview.set_halign(CENTER)
        preview.set_size_request(-1, 142)
        top.pack_start(preview, False, False, 0)
        title = label(name, "details-title")
        title.set_tooltip_text(name)
        top.pack_start(title, False, False, 0)
        top.pack_start(label(caption, "muted"), False, False, 0)
        if summary is not None:
            top.pack_start(summary, False, False, 0)
        self.details.pack_start(top, False, False, 0)

    def inspect(self, entry):
        preview = entry.picture(142)
        description = "Folder" if entry.folder else Gio.content_type_get_description(entry.content)
        summary = label(entry.caption, "summary")
        self.hero(preview, entry.name, description, summary)
        if entry.folder:
            def counted(result, error):
                if not error and result[0] is not None and summary.get_parent():
                    amount, direct_size = result
                    summary.set_text(model.count(amount) + (f"  •  {model.size(direct_size)}" if direct_size else ""))
            model.work(entry.children, counted)
        else:
            self.load_preview(preview, entry, 224)
        self.details.pack_start(Gtk.Separator(), False, False, 0)
        parent = entry.file.get_parent()
        self.detail_row("Location", parent.get_parse_name() if parent else entry.file.get_parse_name())
        self.detail_row("Modified", model.display_date(entry.info.get_modification_date_time()))
        self.detail_row("Created", model.display_date(entry.info.get_creation_date_time()))
        self.detail_row("Permissions", "Read and write" if entry.info.get_attribute_boolean("access::can-write") else "Read only")
        self.details.pack_start(Gtk.Separator(), False, False, 0)
        star = box(HORIZONTAL, 9)
        star.pack_start(icon("starred-symbolic"), False, False, 0)
        star.pack_start(label("Starred"), True, True, 0)
        switch = Gtk.Switch(active=entry.uri in self.state.stars, valign=CENTER)
        switch.get_accessible().set_name("Starred")
        switch.connect("state-set", lambda _widget, active: self.set_star(entry, active))
        star.pack_end(switch, False, False, 0)
        self.details.pack_start(star, False, False, 0)
        self.details.pack_start(Gtk.Separator(), False, False, 0)

        tagbar = box(HORIZONTAL, 9)
        tagbar.pack_start(label("Tags"), True, True, 0)
        tagbar.pack_end(button("Add tag", "list-add-symbolic", lambda: self.add_tag(entry), style="crumb"), False, False, 0)
        self.details.pack_start(tagbar, False, False, 0)
        tags = Gtk.FlowBox(selection_mode=Gtk.SelectionMode.NONE, max_children_per_line=3, row_spacing=4, column_spacing=5)
        for tag in self.state.tags.get(entry.uri, []):
            tags.add(button("Remove tag " + tag, None, lambda tag=tag: self.remove_tag(entry, tag),
                            tag + "  ×", "tag"))
        self.details.pack_start(tags, False, False, 0)

    def detail_row(self, title, text):
        row = box(HORIZONTAL, 12)
        row.pack_start(label(title, "muted"), False, False, 0)
        value = label(text)
        value.set_xalign(1)
        value.set_tooltip_text(text)
        row.pack_start(value, True, True, 0)
        self.details.pack_start(row, False, False, 0)

    def set_star(self, entry, active):
        if active:
            self.state.stars.add(entry.uri)
        else:
            self.state.stars.discard(entry.uri)
        self.save()
        self.get_application().refresh_stars()
        return False

    def add_tag(self, entry):
        tag = self.ask("Add tag", "Tag name")
        if tag and tag not in self.state.tags.get(entry.uri, []):
            self.state.tags.setdefault(entry.uri, []).append(tag)
            self.save()
            self.update_selection()

    def remove_tag(self, entry, tag):
        self.state.tags[entry.uri].remove(tag)
        if not self.state.tags[entry.uri]:
            del self.state.tags[entry.uri]
        self.save()
        self.update_selection()

    def card_menu(self, child, event):
        if event.button != 3:
            return False
        if not child.is_selected():
            self.flow.unselect_all()
            self.flow.select_child(child)
        entry = child.entry
        actions = [
            ("Open", lambda: self.open_entry(entry)),
            ("Open with…", lambda: model.thunar("DisplayApplicationChooserDialog", "(sbbss)",
                                                (entry.uri, True, False, "", ""), self.alert)),
        ]
        if entry.folder:
            actions.append(("Open in new window", lambda: self.get_application().show_location(entry.file)))
        if self.location.equal(TRASH):
            actions.append(("Manage Trash in Thunar", self.classic))
        else:
            actions.extend([("Rename…", self.rename_selected), ("Cut", lambda: self.copy(True))])
        actions.extend([("Copy", self.copy), ("Copy location", lambda: self.copy_location(entry)),
                        ("Remove star" if entry.uri in self.state.stars else "Star",
                         lambda: self.star_from_menu(entry)),
                        ("Properties", lambda: self.properties(entry))])
        if not entry.folder and entry.file.is_native() and not self.location.equal(TRASH):
            actions.append(("Convert format…", self.format_selection))
        if not self.location.equal(TRASH):
            actions.append(("Move to Trash", self.trash_selection))
        menu(actions, child, event)
        return True

    def star_from_menu(self, entry):
        self.set_star(entry, entry.uri not in self.state.stars)
        self.update_selection()

    def open_entry(self, entry):
        if entry.folder:
            self.navigate(entry.file)
        elif entry.uri.startswith("trash:"):
            self.classic()
        else:
            context = self.get_display().get_app_launch_context()
            try:
                Gio.AppInfo.launch_default_for_uri(entry.uri, context)
                model.remember(entry)
            except GLib.Error:
                model.thunar("Launch", "(sss)", (entry.uri, "", ""), self.alert)

    def properties(self, entry):
        model.thunar("DisplayFileProperties", "(sss)", (entry.uri, "", ""), self.alert)

    def format_selection(self):
        paths = [entry.file.get_path() for entry in self.selected()]
        runner = CONFIG / "sway/dmon-run.sh"
        if paths and all(paths) and runner.is_file():
            self.spawn(str(runner), "format-wheel", *paths)
        else:
            self.alert("The Dmon Format Wheel needs local files and an active Dmon installation.")

    def spawn(self, *args):
        try:
            Gio.Subprocess.new(args, Gio.SubprocessFlags.NONE)
        except GLib.Error as error:
            self.alert(error.message)

    def classic(self):
        self.spawn("dmon-files", "--classic", self.location.get_uri() if not self.location.equal(STARRED) else HOME.get_uri())

    def connect_server(self):
        address = self.ask("Connect to server", "Server address (smb://, sftp://, or davs://)")
        if not address:
            return
        if "://" not in address:
            self.alert("Enter a server address starting with a protocol such as smb://.")
            return

        def ready(file, result):
            try:
                file.mount_enclosing_volume_finish(result)
            except GLib.Error as error:
                if not error.matches(Gio.io_error_quark(), Gio.IOErrorEnum.ALREADY_MOUNTED):
                    self.alert(error.message)
                    return
            self.navigate(file)

        Gio.File.new_for_uri(address).mount_enclosing_volume(
            Gio.MountMountFlags.NONE, Gtk.MountOperation.new(self), None, ready)

    def is_writable_location(self):
        return self.location.get_uri_scheme() not in ("trash", "recent", "starred", "computer")

    def drop_target(self, widget, destination):
        widget.drag_dest_set(Gtk.DestDefaults.ALL, [], Gdk.DragAction.COPY | Gdk.DragAction.MOVE)
        widget.drag_dest_add_uri_targets()

        def dropped(_widget, context, _x, _y, data, _info, time):
            uris = data.get_uris()
            target = destination()
            valid = bool(uris and target.get_uri_scheme() not in ("trash", "recent", "starred", "computer"))
            if valid:
                model.transfer(uris, target, context.get_selected_action() == Gdk.DragAction.MOVE, self.alert)
            Gtk.drag_finish(context, valid, False, time)

        widget.connect("drag-data-received", dropped)

    def new_menu(self):
        menu([("New folder…", lambda: self.create(True)), ("New text file…", lambda: self.create(False)),
              ("Paste", self.paste)], self.new_button)

    def create(self, folder):
        title = "New folder" if folder else "New text file"
        name = self.ask(title, "Name", "" if folder else "Untitled.txt")
        if not self.valid_name(name):
            return
        file = self.location.get_child(name)
        try:
            if folder:
                file.make_directory(None)
            else:
                stream = file.create(Gio.FileCreateFlags.NONE, None)
                stream.close(None)
            self.reload()
        except GLib.Error as error:
            self.alert(error.message)

    def valid_name(self, name):
        if not name:
            return False
        if name in (".", "..") or "/" in name:
            self.alert("Enter a name without a slash.")
            return False
        return True

    def rename_selected(self):
        selected = self.selected()
        if not selected or self.location.equal(TRASH):
            return
        if len(selected) > 1:
            model.thunar("BulkRename", "(sasbss)", ("", [e.uri for e in selected], True, "", ""), self.alert, "Thunar")
            return
        entry = selected[0]
        name = self.ask("Rename", "New name", entry.name)
        if not self.valid_name(name) or name == entry.name:
            return
        try:
            renamed = entry.file.set_display_name(name, None)
            self.state.relabel(entry.uri, renamed.get_uri())
            self.save()
            self.reload()
        except GLib.Error as error:
            self.alert(error.message)

    def trash_selection(self):
        selected = self.selected()
        if selected and not self.location.equal(TRASH):
            model.thunar("MoveToTrash", "(asss)", ([entry.uri for entry in selected], "", ""), self.alert, "Trash")

    def copy(self, move=False):
        selected = self.selected()
        if not selected:
            return
        uris = [entry.uri for entry in selected]
        self.get_application().clipboard = (uris, move)
        payload = ("cut" if move else "copy") + "\n" + "\n".join(uris)
        if self.get_display().get_name().startswith("wayland") and shutil.which("wl-copy"):
            try:
                process = subprocess.Popen(["wl-copy", "-t", "x-special/gnome-copied-files"], stdin=subprocess.PIPE)
                with process.stdin:
                    process.stdin.write(payload.encode("utf-8"))
            except OSError as error:
                self.alert(str(error))
        else:
            Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).set_text("\n".join(uris), -1)

    def copy_location(self, entry):
        self.get_application().clipboard = None
        Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).set_text(entry.file.get_parse_name(), -1)

    def paste(self):
        if not self.is_writable_location():
            return
        destination = self.location
        if self.get_display().get_name().startswith("wayland") and shutil.which("wl-paste"):
            def received(payload, error):
                if not error and payload and not self.closed:
                    uris, move = payload
                    model.transfer(uris, destination, move, self.alert)
            model.work(model.wayland_clipboard, received)
            return
        clipboard = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)

        def read_uris(board, uris):
            if uris:
                model.transfer(list(uris), destination, False, self.alert)
            elif not self.get_display().get_name().startswith("wayland"):
                internal = self.get_application().clipboard
                if internal:
                    model.transfer(internal[0], destination, internal[1], self.alert)
                    if internal[1]:
                        self.get_application().clipboard = None

        def read_files(board, data):
            if data.get_length() > 0:
                payload = model.clipboard_files(data.get_data(), gnome=True)
                if payload:
                    uris, move = payload
                    model.transfer(uris, destination, move, self.alert)
                    return
            board.request_uris(read_uris)

        clipboard.request_contents(Gdk.Atom.intern("x-special/gnome-copied-files", False), read_files)

    def ask(self, title, hint, value=""):
        dialog = classes(Gtk.Dialog(title=title, transient_for=self, modal=True), "dmon-files-dialog")
        dialog.add_buttons("Cancel", Gtk.ResponseType.CANCEL, "Save", Gtk.ResponseType.OK)
        dialog.set_default_response(Gtk.ResponseType.OK)
        field = Gtk.Entry(text=value, placeholder_text=hint, activates_default=True, width_chars=34)
        field.get_accessible().set_name(hint)
        field.set_margin_start(16)
        field.set_margin_end(16)
        field.set_margin_top(12)
        field.set_margin_bottom(12)
        dialog.get_content_area().add(field)
        dialog.show_all()
        answer = field.get_text().strip() if dialog.run() == Gtk.ResponseType.OK else None
        dialog.destroy()
        return answer

    def alert(self, message):
        if self.closed:
            return
        dialog = classes(Gtk.MessageDialog(transient_for=self, modal=True, buttons=Gtk.ButtonsType.CLOSE,
                                           message_type=Gtk.MessageType.ERROR, text=message), "dmon-files-dialog")
        dialog.connect("response", lambda window, _: window.destroy())
        dialog.show_all()

    def save(self):
        try:
            self.state.save()
        except (OSError, GLib.Error) as error:
            self.alert(str(error))


class FilesApp(Gtk.Application):
    def __init__(self):
        super().__init__(application_id="org.dmon.Files", flags=Gio.ApplicationFlags.HANDLES_OPEN)
        self.state = model.State()
        self.clipboard = None

    def do_startup(self):
        Gtk.Application.do_startup(self)
        GLib.set_application_name("Dmon Files")
        icons = model.ICONS
        icons.prepend_search_path(str(model.DATA / "icons"))
        icons.set_custom_theme("DmonFiles")
        settings = Gtk.Settings.get_default()
        settings.set_property("gtk-icon-theme-name", "DmonFiles")
        self.provider = Gtk.CssProvider()
        Gtk.StyleContext.add_provider_for_screen(Gdk.Screen.get_default(), self.provider,
                                                Gtk.STYLE_PROVIDER_PRIORITY_USER + 1)
        self.appearance = None
        self.load_style()
        GLib.timeout_add(850, self.load_style)

    def load_style(self):
        try:
            palette = json.loads((CONFIG / "dmon/theme/tokens.json").read_text())
        except (OSError, ValueError):
            palette = {}
        light = self.state.follow_theme and palette.get("mode") == "light"
        colors = palette.get("colors", {}) if self.state.follow_theme else {}
        if self.appearance != (light, colors):
            self.appearance = (light, colors)
            Gtk.Settings.get_default().set_property("gtk-application-prefer-dark-theme", not light)
            css = (HERE / "style.css").read_text()
            for name, color in colors.items():
                if isinstance(color, str) and re.fullmatch(r"#[0-9a-fA-F]{6}", color):
                    css = re.sub(r"(@define-color df_" + re.escape(name) + r") #[0-9a-fA-F]{6};",
                                 lambda match: f"{match[1]} {color};", css)
            self.provider.load_from_data(css.encode("utf-8"))
        return GLib.SOURCE_CONTINUE

    def do_activate(self):
        self.show_location(HOME)

    def do_open(self, files, _amount, _hint):
        for target in files:
            self.show_location(target)

    def show_location(self, target):
        if target.get_uri_scheme() in ("file", "smb", "sftp", "dav", "davs", "mtp"):
            # File arguments from launchers can be given as well as directories.
            def file_type():
                return target.query_file_type(Gio.FileQueryInfoFlags.NONE, None)

            def ready(kind, _error):
                if kind == Gio.FileType.REGULAR:
                    context = Gdk.Display.get_default().get_app_launch_context()
                    try:
                        Gio.AppInfo.launch_default_for_uri(target.get_uri(), context)
                        Gtk.RecentManager.get_default().add_item(target.get_uri())
                    except GLib.Error:
                        window = FilesWindow(self, target.get_parent() or HOME)
                        window.present()
                else:
                    FilesWindow(self, target).present()
                self.release()

            self.hold()
            model.work(file_type, ready)
        else:
            FilesWindow(self, target).present()

    def refresh_stars(self):
        for window in self.get_windows():
            if window.location.equal(STARRED):
                window.reload()


if __name__ == "__main__":
    sys.exit(FilesApp().run(sys.argv))
