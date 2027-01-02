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
from gi.repository import Gdk, Gio, Gtk, Pango

import files_model as model

CONFIG, HERE, HOME = model.CONFIG, model.HERE, model.HOME
STARRED = Gio.File.new_for_uri("starred:///")
TRASH = Gio.File.new_for_uri("trash:///")
RECENT = Gio.File.new_for_uri("recent:///")
NETWORK = Gio.File.new_for_uri("network:///")
HORIZONTAL, VERTICAL = Gtk.Orientation.HORIZONTAL, Gtk.Orientation.VERTICAL
CENTER = Gtk.Align.CENTER
PAGE_SIZE = 180
SIDEBAR_WIDTH = 180
SIDEBAR_BREAKPOINT = 620
GRID_CELL_WIDTH = 94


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


def icon(name, pixels=16):
    widget = Gtk.Image.new_from_icon_name(name, Gtk.IconSize.BUTTON)
    widget.set_pixel_size(pixels)
    return widget


def button(title, symbol, callback=None, text=None, style=None, toggle=False):
    widget = Gtk.ToggleButton() if toggle else Gtk.Button()
    widget.set_tooltip_text(title)
    widget.get_accessible().set_name(title)
    content = box(HORIZONTAL, 9)
    if symbol:
        widget.glyph = symbol if isinstance(symbol, Gtk.Image) else icon(symbol)
        content.pack_start(widget.glyph, False, False, 0)
    if text is not None:
        content.pack_start(label(text), True, True, 0)
    widget.add(content)
    if callback:
        widget.action_id = widget.connect("clicked", lambda *_: callback())
    return classes(widget, style or "tool")


def toolbar_button(title, symbol, callback=None, *, toggle=False):
    widget = button(title, symbol, callback, style="toolbar-icon", toggle=toggle)
    widget.set_valign(CENTER)
    widget.get_child().set_halign(CENTER)
    widget.get_child().set_valign(CENTER)
    return widget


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


class QuickLook:
    """Dmon's preview of the selected file, the one GNOME Files uses too."""
    NAME, PATH = "org.gnome.NautilusPreviewer", "/org/gnome/NautilusPreviewer"
    INTERFACE = "org.gnome.NautilusPreviewer2"

    def __init__(self, move, alert):
        self.move, self.alert = move, alert
        self.bus = None
        self.subscription = 0
        self.handle = f"dmon-files:{os.getpid()}:{id(self)}"
        self.shown = ""

    def show(self, uri, toggle):
        try:
            self.bus = self.bus or Gio.bus_get_sync(Gio.BusType.SESSION)
        except GLib.Error as error:
            return self.alert(error.message)
        if not self.subscription:
            # the arrow keys are pressed in the preview, but the files are here
            self.subscription = self.bus.signal_subscribe(
                self.NAME, None, None, self.PATH, None, Gio.DBusSignalFlags.NONE, self.told)
        self.shown = self.handle

        def answered(bus, result):
            try:
                bus.call_finish(result)
            except GLib.Error as error:
                Gio.DBusError.strip_remote_error(error)
                self.alert(f"The preview did not open: {error.message}")

        self.bus.call(self.NAME, self.PATH, self.INTERFACE, "ShowFile",
                      GLib.Variant("(ssbs)", (uri, self.handle, toggle, "")), None,
                      Gio.DBusCallFlags.NONE, 10000, None, answered)

    def told(self, _bus, _sender, _path, _interface, signal, values):
        if signal == "PropertiesChanged":
            self.shown = values.unpack()[1].get("ParentHandle", self.shown)
        elif signal == "SelectionEvent" and self.shown == self.handle:
            self.move(values.unpack()[0])

    def close(self):
        if self.subscription:
            self.bus.signal_unsubscribe(self.subscription)
            self.subscription = 0


class FilesWindow(Gtk.ApplicationWindow):
    def __init__(self, app, start):
        super().__init__(application=app, title="Dmon Files", icon_name="dmon-files")
        classes(self, "dmon-files")
        self.set_default_size(900, 640)
        self.set_size_request(480, 350)
        self.state = app.state
        self.location = None
        self.history = []
        self.history_index = -1
        self.entries = []
        self.generation = 0
        self.monitor = None
        self.location_request = None
        self.folder_search = None
        self.search_request = None
        self.search_results = {}
        self.search_timer = 0
        self.search_update = 0
        self.refresh_timer = 0
        self.preview_jobs = set()
        self.rendering = False
        self.closed = False
        self.quick_look = QuickLook(self.preview_next, self.alert)
        self.details_open = self.state.details
        self.sidebar_open = True
        self.volume_monitor = None
        self.volume_handlers = []
        self.connect("destroy", self.shutdown)
        self.connect("key-press-event", self.keypress)
        self.build()
        self.show_all()
        self.navigate(start)
        self.connect("size-allocate", self.resize_panels)
        GLib.idle_add(self.discover_volumes, priority=GLib.PRIORITY_LOW)

    def shutdown(self, *_):
        self.closed = True
        self.quick_look.close()
        self.stop_directory_watch()
        self.cancel_search()
        self.cancel_previews()
        for handler in self.volume_handlers:
            self.volume_monitor.disconnect(handler)

    def discover_volumes(self):
        if not self.closed:
            self.volume_monitor = Gio.VolumeMonitor.get()
            self.volume_handlers = [self.volume_monitor.connect(signal, lambda *_: self.update_sidebar())
                                    for signal in ("mount-added", "mount-removed", "volume-added", "volume-removed")]
            self.update_sidebar()
        return GLib.SOURCE_REMOVE

    def build(self):
        header = classes(Gtk.HeaderBar(show_close_button=True), "files-titlebar")
        header.set_decoration_layout(":minimize,maximize,close")
        chrome = box(HORIZONTAL)
        header.set_custom_title(chrome)
        chrome.set_hexpand(True)
        self.sidebar_header = box(HORIZONTAL, 1, "sidebar-header")
        self.search_button = toolbar_button("Search (Ctrl+F)", "system-search-symbolic", self.toggle_search)
        self.sidebar_header.pack_start(self.search_button, False, False, 0)
        self.brand = label("Files", "brand", center=True)
        self.sidebar_header.pack_start(self.brand, True, True, 0)
        self.more_button = toolbar_button("Files menu", "open-menu-symbolic", self.more)
        self.sidebar_header.pack_end(self.more_button, False, False, 0)
        chrome.pack_start(self.sidebar_header, False, False, 0)
        self.build_toolbar(chrome)
        self.set_titlebar(header)

        body = box(HORIZONTAL)
        self.add(body)
        self.sidebar = box(VERTICAL, 2, "files-sidebar")
        sidebar_scroll = scroll(self.sidebar)
        sidebar_scroll.set_size_request(SIDEBAR_WIDTH, -1)
        classes(sidebar_scroll, "sidebar-scroll")
        self.sidebar_view = sidebar_scroll
        body.pack_start(sidebar_scroll, False, False, 0)

        content = box(VERTICAL, 3, "browser")
        body.pack_start(content, True, True, 0)
        self.build_browser(content)

        self.details = box(VERTICAL, 10, "details")
        self.details_view = scroll(self.details)
        self.details_view.set_size_request(236, -1)
        classes(self.details_view, "details-scroll")
        body.pack_start(self.details_view, False, False, 0)

    def build_toolbar(self, chrome):
        toolbar = box(HORIZONTAL, 3, "toolbar")
        chrome.pack_start(toolbar, True, True, 0)
        self.back = toolbar_button("Back (Alt+Left)", "go-previous-symbolic", lambda: self.step(-1))
        self.forward = toolbar_button("Forward (Alt+Right)", "go-next-symbolic", lambda: self.step(1))
        for control in (self.back, self.forward):
            toolbar.pack_start(control, False, False, 0)

        self.location_view = Gtk.Stack()
        self.location_view.set_hhomogeneous(False)
        path = box(HORIZONTAL, 2, "breadcrumbs")
        self.breadcrumbs = box(HORIZONTAL, 2)
        path.pack_start(self.breadcrumbs, True, True, 0)
        self.location_menu = toolbar_button("Folder actions", "view-more-symbolic", self.folder_menu)
        path.pack_end(self.location_menu, False, False, 0)
        self.location_entry = classes(Gtk.Entry(), "location-entry")
        self.location_entry.set_width_chars(9)
        self.location_entry.connect("activate", self.enter_location)
        self.location_view.add_named(path, "crumbs")
        self.location_view.add_named(self.location_entry, "entry")
        toolbar.pack_start(self.location_view, True, True, 0)

        self.search = classes(Gtk.SearchEntry(), "search")
        self.search.set_placeholder_text("Search this folder…")
        self.search.set_tooltip_text("Search by name (Ctrl+F)")
        self.search.set_width_chars(10)
        self.search.connect("stop-search", lambda *_: self.close_search())
        self.search.connect("changed", self.queue_search)
        self.search.connect("activate", self.focus_search_result)
        self.location_view.add_named(self.search, "search")

        self.info_button = toolbar_button("Show or hide details (Ctrl+I)", "dmon-files-info-symbolic",
                                          self.toggle_details, toggle=True)
        toolbar.pack_start(self.info_button, False, False, 0)
        views = box(HORIZONTAL, 0, "view-switcher")
        self.view_button = toolbar_button("List view", "view-list-symbolic", self.switch_view)
        views.pack_start(self.view_button, False, False, 0)
        views.pack_start(Gtk.Separator(orientation=VERTICAL), False, False, 0)
        self.view_menu = toolbar_button("View options", "go-down-symbolic", self.view_options)
        views.pack_start(self.view_menu, False, False, 0)
        toolbar.pack_start(views, False, False, 0)

    def build_browser(self, content):
        self.folder_summary = ""
        listing = box(VERTICAL, 6)
        self.flow = Gtk.FlowBox(selection_mode=Gtk.SelectionMode.MULTIPLE,
                                activate_on_single_click=False, column_spacing=7, row_spacing=5,
                                homogeneous=True, min_children_per_line=1)
        self.flow.set_valign(Gtk.Align.START)
        self.flow.connect("child-activated", lambda _flow, child: self.open_entry(child.entry))
        self.flow.connect("selected-children-changed", lambda *_: self.update_selection())
        self.drag_files = []
        self.drag_started = False
        self.drag_targets = Gtk.TargetList.new([])
        self.drag_targets.add_uri_targets(0)
        self.flow.connect("drag-data-get", lambda _w, _c, data, _i, _t: data.set_uris(self.drag_files))
        self.file_drag = Gtk.GestureDrag.new(self)
        self.file_drag.set_button(Gdk.BUTTON_PRIMARY)
        self.file_drag.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
        self.file_drag.connect("drag-begin", self.prepare_file_drag)
        self.file_drag.connect("drag-update", self.start_file_drag)
        self.drop_item = None
        # GtkFlowBox owns the pointer window for its tiles and rows.
        self.flow.connect("button-press-event", self.browser_press)
        self.drop_target(self.flow, self.drop_folder)
        self.flow.connect("drag-motion", self.highlight_drop_folder)
        self.flow.connect("drag-leave", lambda *_: self.set_drop_item(None))
        self.hovered_item = None
        self.flow.add_events(Gdk.EventMask.POINTER_MOTION_MASK | Gdk.EventMask.ENTER_NOTIFY_MASK |
                             Gdk.EventMask.LEAVE_NOTIFY_MASK)
        self.item_pointer = Gtk.EventControllerMotion.new(self.flow)
        self.item_pointer.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
        self.item_pointer.connect("enter", self.hover_at)
        self.item_pointer.connect("motion", self.hover_at)
        self.item_pointer.connect("leave", lambda *_: self.set_item_hover(None))
        listing.pack_start(self.flow, False, False, 0)
        self.empty = label("", "empty", center=True)
        listing.pack_start(self.empty, False, False, 0)
        self.more_items = button("Show more items", "view-more-symbolic", self.show_more, "Show more")
        self.more_items.set_halign(CENTER)
        listing.pack_start(self.more_items, False, False, 0)
        self.file_scroll = scroll(listing)
        adjustment = self.file_scroll.get_vadjustment()
        self.flow.set_vadjustment(adjustment)
        adjustment.connect("value-changed", self.refresh_item_hover)
        self.flow.connect_after("size-allocate", self.refresh_item_hover)
        browser = Gtk.EventBox(visible_window=False)
        browser.add(self.file_scroll)
        content.pack_start(browser, True, True, 0)
        browser.connect("button-press-event", self.browser_press)
        self.drop_target(browser, lambda _x, _y: self.location)
        self.connect("button-press-event", self.background_press)

    def browser_press(self, widget, event):
        if event.button != Gdk.BUTTON_SECONDARY:
            return False
        child = self.flow.get_child_at_pos(int(event.x), int(event.y)) if widget == self.flow else None
        if child is not None:
            self.card_menu(child, event)
        else:
            self.folder_menu_at(widget, event)
        return True

    def prepare_file_drag(self, _gesture, x, y):
        self.drag_files = []
        self.drag_started = False
        position = self.translate_coordinates(self.flow, int(x), int(y))
        if position is not None:
            child = self.flow.get_child_at_pos(*position)
            if child is not None:
                self.drag_files = ([entry.uri for entry in self.selected()] if child.is_selected()
                                   else [child.entry.uri])

    def start_file_drag(self, gesture, dx, dy):
        if self.drag_started or not self.drag_files:
            return
        started, x, y = gesture.get_start_point()
        if started and self.drag_check_threshold(int(x), int(y), int(x + dx), int(y + dy)):
            event = gesture.get_last_event(gesture.get_current_sequence())
            self.drag_started = True
            self.flow.drag_begin_with_coordinates(self.drag_targets, Gdk.DragAction.COPY | Gdk.DragAction.MOVE,
                                                  Gdk.BUTTON_PRIMARY, event, -1, -1)

    def background_press(self, _widget, event):
        if event.button != Gdk.BUTTON_SECONDARY or event.window != self.get_window():
            return False
        position = self.translate_coordinates(self.file_scroll, int(event.x), int(event.y))
        if position is None:
            return False
        x, y = position
        size = self.file_scroll.get_allocation()
        if 0 <= x < size.width and 0 <= y < size.height:
            self.folder_menu_at(self.file_scroll, event)
            return True
        return False

    def drop_folder(self, x, y):
        child = self.flow.get_child_at_pos(x, y)
        return child.entry.file if child is not None and child.entry.folder else self.location

    def highlight_drop_folder(self, _widget, _context, x, y, _time):
        child = self.flow.get_child_at_pos(x, y)
        self.set_drop_item(child if child is not None and child.entry.folder else None)
        return False

    def set_drop_item(self, item):
        if self.drop_item is item:
            return
        if self.drop_item is not None:
            self.drop_item.get_style_context().remove_class("drag-highlight")
        self.drop_item = item
        if item is not None:
            classes(item, "drag-highlight")

    def hover_at(self, _controller, x, y):
        self.set_item_hover(self.flow.get_child_at_pos(int(x), int(y)))

    def set_item_hover(self, item):
        if self.hovered_item is item:
            return
        if self.hovered_item is not None:
            self.hovered_item.unset_state_flags(Gtk.StateFlags.PRELIGHT)
        self.hovered_item = item
        if item is not None:
            item.set_state_flags(Gtk.StateFlags.PRELIGHT, False)

    def refresh_item_hover(self, *_):
        # Scrolling or reflow can move an item without generating pointer motion.
        window = self.flow.get_window()
        seat = self.get_display().get_default_seat()
        pointer = seat.get_pointer() if seat is not None else None
        if window is not None and pointer is not None:
            under, x, y = pointer.get_window_at_position()
            if under == window:
                self.hover_at(None, x, y)
                return
        self.set_item_hover(None)

    def resize_panels(self, _window, allocation):
        sidebar_visible = self.sidebar_open and (allocation.width >= SIDEBAR_BREAKPOINT or not self.details_open)
        self.sidebar_view.set_visible(sidebar_visible)
        self.sidebar_header.set_size_request(SIDEBAR_WIDTH if sidebar_visible else -1, -1)
        self.brand.set_visible(sidebar_visible)
        self.details_view.set_visible(self.details_open)

    def keypress(self, _window, event):
        key, modifiers = event.keyval, event.state
        focused = self.get_focus()
        control = bool(modifiers & Gdk.ModifierType.CONTROL_MASK)
        alt = bool(modifiers & Gdk.ModifierType.MOD1_MASK)
        if alt and key in (Gdk.KEY_Left, Gdk.KEY_Right, Gdk.KEY_Up):
            {Gdk.KEY_Left: lambda: self.step(-1), Gdk.KEY_Right: lambda: self.step(1),
             Gdk.KEY_Up: self.up_folder}[key]()
            return True
        if key == Gdk.KEY_Escape:
            if self.location_view.get_visible_child_name() == "entry":
                self.location_view.set_visible_child_name("crumbs")
            elif self.location_view.get_visible_child_name() == "search":
                self.close_search()
            else:
                return False
            return True
        if control:
            shortcuts = {Gdk.KEY_f: self.open_search, Gdk.KEY_l: self.edit_location,
                         Gdk.KEY_i: self.toggle_details, Gdk.KEY_h: self.toggle_hidden,
                         Gdk.KEY_n: lambda: self.get_application().show_location(self.location)}
            if not isinstance(focused, Gtk.Entry):
                shortcuts.update({Gdk.KEY_c: self.copy, Gdk.KEY_x: lambda: self.copy(True),
                                  Gdk.KEY_v: self.paste, Gdk.KEY_a: self.flow.select_all})
            action = shortcuts.get(Gdk.keyval_to_lower(key))
            if action:
                action()
                return True
        if key == Gdk.KEY_F5:
            self.reload()
            return True
        if focused == self.search and key in (Gdk.KEY_Down, Gdk.KEY_Return, Gdk.KEY_KP_Enter):
            return self.focus_search_result()
        if isinstance(focused, Gtk.FlowBoxChild) and key in (Gdk.KEY_Return, Gdk.KEY_KP_Enter):
            self.open_entry(focused.entry)
            return True
        if key == Gdk.KEY_space and not control and isinstance(focused, Gtk.FlowBoxChild):
            self.preview(focused.entry)
            return True
        if not isinstance(focused, Gtk.Entry):
            shortcuts = {Gdk.KEY_Delete: self.trash_selection, Gdk.KEY_F2: self.rename_selected}
            if key in shortcuts:
                shortcuts[key]()
                return True
            if self.location_view.get_visible_child_name() == "crumbs" and self.search.handle_event(event):
                self.open_search()
                return True
        return False

    def navigate(self, location, remember=True):
        if remember and (self.location is None or not location.equal(self.location)):
            del self.history[self.history_index + 1:]
            self.history.append(location)
            self.history_index = len(self.history) - 1
        self.stop_directory_watch()
        self.cancel_search()
        request = Gio.Cancellable()
        self.location_request = request
        self.location = location
        self.entries = []
        if self.search.get_text():
            self.search.set_text("")
        self.location_view.set_visible_child_name("crumbs")
        self.update_breadcrumbs()
        self.update_sidebar()
        self.file_scroll.get_vadjustment().set_value(0)
        self.begin_load()
        if not location.equal(STARRED):
            def watched(monitor, _error):
                if monitor is None:
                    return
                if request.is_cancelled():
                    monitor.cancel()
                else:
                    self.monitor = monitor
                    self.monitor.connect("changed", self.directory_changed)

            model.work(lambda: location.monitor_directory(Gio.FileMonitorFlags.WATCH_MOVES, request), watched)

    def stop_directory_watch(self):
        if self.location_request is not None:
            self.location_request.cancel()
        if self.monitor:
            self.monitor.cancel()
            self.monitor = None
        if self.refresh_timer:
            GLib.source_remove(self.refresh_timer)
            self.refresh_timer = 0

    def directory_changed(self, *_):
        if self.refresh_timer:
            GLib.source_remove(self.refresh_timer)
        self.refresh_timer = GLib.timeout_add(200, self.reload)

    def reload(self):
        self.refresh_timer = 0
        self.begin_load(quiet=True)
        if self.search.get_text().strip():
            self.restart_search()
        else:
            self.folder_search = None
        return GLib.SOURCE_REMOVE

    def begin_load(self, quiet=False):
        self.generation += 1
        generation = self.generation
        location = self.location
        request = self.location_request
        if not quiet:
            self.render(message="Loading…")

        def loaded(entries, error):
            if self.closed or generation != self.generation:
                return
            self.entries = entries or []
            self.render(message=error.message if isinstance(error, GLib.Error) else str(error) if error else None)

        if location.equal(STARRED):
            stars = tuple(self.state.stars)
            model.work(lambda: model.load_stars(stars, request), loaded, priority=GLib.PRIORITY_HIGH_IDLE)
        else:
            model.work(lambda: model.load_directory(location, request), loaded, priority=GLib.PRIORITY_HIGH_IDLE)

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
        self.cancel_search()
        self.search.set_text("")
        self.location_entry.set_text(self.location.get_parse_name())
        self.location_view.set_visible_child_name("entry")
        self.location_entry.grab_focus()
        self.location_entry.select_region(0, -1)
        self.render()

    def open_search(self):
        self.location_view.set_visible_child_name("search")
        self.search.grab_focus_without_selecting()

    def close_search(self):
        self.cancel_search()
        self.search.set_text("")
        self.location_view.set_visible_child_name("crumbs")
        self.render()
        self.flow.grab_focus()

    def cancel_search(self):
        self.stop_search_worker()
        if self.search_update:
            GLib.source_remove(self.search_update)
            self.search_update = 0
        self.folder_search = None
        self.search_results.clear()

    def stop_search_worker(self):
        if self.search_timer:
            GLib.source_remove(self.search_timer)
            self.search_timer = 0
        if self.search_request is not None:
            self.search_request.cancel()
        self.search_request = None

    def restart_search(self):
        self.cancel_search()
        self.queue_search()

    def queue_search(self, *_):
        if not self.search_update:
            self.search_update = GLib.idle_add(self.search_changed)

    def search_changed(self, *_):
        self.search_update = 0
        self.stop_search_worker()
        terms = self.search.get_text().casefold().split()
        location = self.location
        if self.closed or location is None or self.location_view.get_visible_child_name() != "search":
            return
        if terms and location.is_native():
            request = self.search_request = Gio.Cancellable()
            if self.folder_search is None or self.folder_search.show_hidden != self.state.hidden:
                self.folder_search = model.FolderSearch(location, self.state.hidden)
            folder_search = self.folder_search

            def receive(entries, error=None, complete=False):
                if self.closed or self.search_request is not request or terms != self.search.get_text().casefold().split():
                    return
                matches = {entry.uri: entry for entry in entries or []}
                if complete:
                    self.search_results = matches
                    self.search_request = None
                else:
                    self.search_results.update(matches)
                self.render(message=error.message if isinstance(error, GLib.Error) else str(error) if error else None,
                            reset=False, reuse=True)

            def start():
                self.search_timer = 0
                model.work(lambda: folder_search.search(terms, request, PAGE_SIZE,
                                                        lambda batch: GLib.idle_add(receive, batch)),
                           lambda entries, error: receive(entries, error, complete=True))
                return GLib.SOURCE_REMOVE

            self.search_timer = GLib.timeout_add(70, start)
        self.file_scroll.get_vadjustment().set_value(0)
        self.render(reuse=True)

    def focus_search_result(self, *_):
        terms = self.search.get_text().casefold().split()
        first = next((child for child in self.flow.get_children()
                      if model.matches_terms(child.entry.search_name, terms)), None)
        if first is None:
            return False
        self.flow.unselect_all()
        self.flow.select_child(first)
        first.grab_focus()
        return True

    def toggle_search(self):
        if self.location_view.get_visible_child_name() == "search":
            self.close_search()
        else:
            self.open_search()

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
        trail, entry = [], self.location
        while entry:
            trail.insert(0, entry)
            if entry.equal(HOME):
                break
            entry = entry.get_parent()
        if len(trail) > 3:
            omitted = trail[:-2]
            overflow = toolbar_button("Earlier folders", "view-more-symbolic")
            overflow.connect("clicked", lambda *_: menu([
                (model.location_name(f), lambda f=f: self.navigate(f)) for f in omitted
            ], overflow))
            self.breadcrumbs.pack_start(overflow, False, False, 0)
            trail = trail[-2:]
        for index, entry in enumerate(trail):
            if index:
                self.breadcrumbs.pack_start(icon("go-next-symbolic", 12), False, False, 0)
            glyph = "user-home-symbolic" if entry.equal(HOME) else None
            current = index == len(trail) - 1
            crumb = button(entry.get_parse_name(), glyph, self.edit_location if current else
                           lambda entry=entry: self.navigate(entry), model.location_name(entry), "crumb")
            if current:
                classes(crumb, "current")
            self.breadcrumbs.pack_start(crumb, current, current, 0)
        self.breadcrumbs.show_all()

    def update_sidebar(self):
        clear(self.sidebar)

        def place(title, glyph, destination):
            row = self.sidebar_button(title, glyph, lambda: self.navigate(destination),
                                      selected=destination.equal(self.location))
            self.sidebar.pack_start(row, False, False, 0)
            if destination.is_native():
                self.drop_target(row, lambda _x, _y: destination)
            return row

        place("Home", "home", HOME)
        place("Recent", "clock", RECENT)
        place("Starred", "star", STARRED)
        place("Network", "network", NETWORK)
        place("Trash", "trash", TRASH)
        self.sidebar.pack_start(Gtk.Separator(), False, False, 5)
        destinations = {HOME.get_uri()}
        for title, glyph, directory in model.PLACES:
            if directory == GLib.UserDirectory.DIRECTORY_DESKTOP:
                continue
            path = GLib.get_user_special_dir(directory) or HOME.get_child(title).get_path()
            destination = Gio.File.new_for_path(path)
            if destination.get_uri() not in destinations:
                destinations.add(destination.get_uri())
                place(title, glyph, destination)

        saved = dict(self.state.bookmarks)
        try:
            for line in (CONFIG / "gtk-3.0/bookmarks").read_text().splitlines():
                uri, _, title = line.partition(" ")
                if uri:
                    saved.setdefault(uri, title)
        except OSError:
            pass
        for uri, title in saved.items():
            if uri not in destinations:
                destination = Gio.File.new_for_uri(uri)
                place(title or model.location_name(destination), "folder", destination)

        self.sidebar.pack_start(Gtk.Separator(), False, False, 5)
        device = Gio.File.new_for_path("/")
        self.device_row("File System", device)
        if self.volume_monitor is not None:
            for mount in self.volume_monitor.get_mounts():
                root = mount.get_root()
                if not mount.is_shadowed() and not root.equal(device):
                    self.device_row(mount.get_name(), root, mount)
            for volume in self.volume_monitor.get_volumes():
                if volume.get_mount() is None and volume.can_mount():
                    name = volume.get_name()
                    control = self.sidebar_button(name, "drive", lambda volume=volume: self.mount(volume))
                    self.sidebar.pack_start(control, False, False, 0)
        self.sidebar.show_all()

    def sidebar_button(self, title, glyph, callback, *, selected=False, image_only=False):
        _, colors = self.get_application().appearance or (False, {})
        foreground = colors.get("fg", "#F4F6F8")
        accent = colors.get("accent", "#B8F53D")
        color = accent if selected else model.mix_color(foreground, accent, 0.18)
        picture = Gtk.Image.new_from_gicon(model.sidebar_glyph(glyph, color), Gtk.IconSize.BUTTON)
        picture.set_pixel_size(18)
        row = button(title, picture, callback, None if image_only else title, "crumb" if image_only else "place")
        return classes(row, "current") if selected else row

    def device_row(self, title, destination, mount=None):
        row = box(HORIZONTAL, 0)
        glyph = "drive" if mount else "storage"
        control = self.sidebar_button(title, glyph, lambda: self.navigate(destination),
                                      selected=destination.equal(self.location))
        row.pack_start(control, True, True, 0)
        self.drop_target(control, lambda _x, _y: destination)
        if mount and mount.can_unmount():
            eject = self.sidebar_button("Unmount " + title, "eject", lambda: self.unmount(mount), image_only=True)
            row.pack_end(eject, False, False, 0)
        self.sidebar.pack_start(row, False, False, 0)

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
        self.state.mode = mode
        self.save()
        self.render()

    def switch_view(self):
        self.view("list" if self.state.mode == "grid" else "grid")

    def view_options(self):
        menu([("Grid view", lambda: self.view("grid")), ("List view", lambda: self.view("list")),
              (None, None), ("Sort by name", lambda: self.sorting("name")),
              ("Sort by modified date", lambda: self.sorting("date")), ("Sort by size", lambda: self.sorting("size")),
              ("Hide hidden files" if self.state.hidden else "Show hidden files", self.toggle_hidden)], self.view_menu)

    def toggle_details(self):
        self.details_open = not self.details_open
        self.state.details = self.details_open
        button_state(self.info_button, self.details_open)
        self.resize_panels(self, self.get_allocation())
        self.update_selection()
        self.save()

    def toggle_hidden(self):
        self.state.hidden = not self.state.hidden
        self.save()
        if self.search.get_text().strip():
            self.restart_search()
        else:
            self.folder_search = None
            self.render()

    def sorting(self, by):
        self.state.sort = by
        self.save()
        self.render()

    def more(self):
        menu([("New window", lambda: self.get_application().show_location(self.location)),
              ("Show sidebar" if not self.sidebar_open else "Hide sidebar", self.toggle_sidebar),
              ("Add location…", self.add_location), ("Connect to server…", self.connect_server),
              (None, None), ("Open in Thunar", self.classic)], self.more_button)

    def folder_menu(self):
        self.folder_menu_at(self.location_menu)

    def folder_menu_at(self, anchor, event=None):
        actions = [("Edit location · Ctrl+L", self.edit_location)]
        if self.location.get_parent():
            actions.append(("Parent folder · Alt+Up", self.up_folder))
        actions.extend([("Select all · Ctrl+A", self.flow.select_all), ("Refresh · F5", self.reload)])
        if self.is_writable_location():
            actions.extend([(None, None), ("New folder…", lambda: self.create(True)),
                            ("New text file…", lambda: self.create(False)), ("Paste · Ctrl+V", self.paste)])
        menu(actions, anchor, event)

    def toggle_sidebar(self):
        self.sidebar_open = not self.sidebar_open
        self.resize_panels(self, self.get_allocation())

    def render(self, message=None, reset=True, reuse=False):
        if self.location is None or self.rendering:
            return
        self.rendering = True
        selected = {entry.uri for entry in self.selected()}
        focused = self.get_focus()
        focused_uri = focused.entry.uri if isinstance(focused, Gtk.FlowBoxChild) else None
        if reset:
            self.limit = PAGE_SIZE
        terms = self.search.get_text().casefold().split()
        matches = {entry.uri: entry for entry in self.entries
                   if (self.state.hidden or not entry.hidden) and model.matches_terms(entry.search_name, terms)}
        if terms:
            matches.update((uri, entry) for uri, entry in self.search_results.items()
                           if (self.state.hidden or not entry.hidden) and model.matches_terms(entry.search_name, terms))
        visible = list(matches.values())
        order = {"name": lambda _: 0, "size": lambda e: -e.bytes,
                 "date": lambda e: -e.info.get_attribute_uint64("time::modified")}[self.state.sort]
        visible.sort(key=lambda e: (not e.folder, order(e), e.name_key))
        grid = self.state.mode == "grid"
        self.flow.set_max_children_per_line(20 if grid else 1)
        self.flow.get_style_context().remove_class("tiles" if not grid else "rows")
        classes(self.flow, "tiles" if grid else "rows")
        self.flow.set_column_spacing(7 if grid else 0)
        self.flow.set_row_spacing(5 if grid else 1)
        view_name = "List view" if grid else "Grid view"
        self.view_button.glyph.set_from_icon_name("view-list-symbolic" if grid else "dmon-files-grid-symbolic",
                                                Gtk.IconSize.BUTTON)
        self.view_button.set_tooltip_text(view_name)
        self.view_button.get_accessible().set_name(view_name)
        button_state(self.info_button, self.details_open)
        self.set_item_hover(None)
        self.set_drop_item(None)
        page = visible[:self.limit]
        items = {}
        if reuse:
            wanted = set(page)
            for item in self.flow.get_children():
                if item.entry in wanted:
                    items[item.entry] = item
                else:
                    item.destroy()
        else:
            self.cancel_previews()
            clear(self.flow)
        for index, entry in enumerate(page):
            item = items.get(entry)
            if item is None:
                item = self.add_card(entry, grid, index, bool(terms))
                if entry.uri in selected:
                    self.flow.select_child(item)
                if entry.uri == focused_uri:
                    item.grab_focus()
            elif item.get_index() != index:
                self.flow.remove(item)
                self.flow.insert(item, index)
                if entry.uri in selected:
                    self.flow.select_child(item)
                if entry.uri == focused_uri:
                    item.grab_focus()
            if index < 36 and item.preview is not None:
                self.load_preview(item.preview, entry, 56)
                item.preview = None
        total = sum(entry.bytes for entry in visible)
        self.folder_summary = model.count(len(visible))
        if total:
            self.folder_summary += f"  •  {model.size(total)}"
        self.empty.set_text(message or ("Searching…" if self.search_request else
                                       "No matches" if terms else "This folder is empty"))
        self.empty.set_visible(not visible)
        self.more_items.set_visible(len(visible) > self.limit)
        self.rendering = False
        self.update_selection()
        self.resize_panels(self, self.get_allocation())

    def show_more(self):
        self.limit += PAGE_SIZE
        self.render(reset=False)

    def add_card(self, entry, grid, index, searching):
        item = classes(Gtk.FlowBoxChild(), "file-tile")
        item.entry = entry
        parent = entry.file.get_parent()
        relative = self.location.get_relative_path(parent) if searching and parent else None
        item.set_tooltip_text(f"{relative}/{entry.name}" if relative else entry.name)
        card, picture = self.file_card(entry, grid, relative)
        item.add(card)
        item.preview = picture if grid and not entry.folder else None
        self.flow.insert(item, index)
        item.show_all()
        return item

    def file_card(self, entry, grid, location=None):
        pixels = 56 if grid else 26
        content = box(VERTICAL if grid else HORIZONTAL, 2 if grid else 12, "file-item")
        content.set_size_request(GRID_CELL_WIDTH if grid else -1, 83 if grid else 36)
        picture = entry.picture(pixels)
        picture.set_size_request(pixels, pixels)
        name = label(entry.name, "file-name", center=grid)
        if grid:
            # FlowBox uses the widest child's natural width for every column.
            name.set_max_width_chars(12)
            name.set_line_wrap(True)
            name.set_line_wrap_mode(Pango.WrapMode.WORD_CHAR)
            name.set_lines(2)
            name.set_justify(Gtk.Justification.CENTER)
        content.pack_start(picture, False, False, 0)
        title = name
        if location:
            title = box(VERTICAL, 0)
            title.set_valign(CENTER)
            title.pack_start(name, False, False, 0)
            parent = label(location, "muted", center=grid)
            if grid:
                parent.set_max_width_chars(12)
            title.pack_start(parent, False, False, 0)
        content.pack_start(title, not grid, not grid, 0)
        if not grid:
            value = label(entry.caption, "muted")
            value.set_xalign(1)
            value.set_width_chars(9)
            content.pack_start(value, False, False, 0)
            changed = label(model.display_date(entry.info.get_modification_date_time()), "muted")
            changed.set_size_request(143, -1)
            content.pack_end(changed, False, False, 8)
        return content, picture

    def cancel_previews(self):
        for job in self.preview_jobs:
            job.cancel()
        self.preview_jobs.clear()

    def load_preview(self, picture, entry, pixels):
        if not entry.content.startswith(("image/", "video/")) and not entry.info.get_attribute_byte_string("thumbnail::path"):
            return

        def start():
            if self.closed or picture.get_parent() is None:
                return GLib.SOURCE_REMOVE

            def ready(preview, error):
                self.preview_jobs.discard(job)
                if not self.closed and not error and preview is not None and picture.get_parent():
                    picture.set_from_pixbuf(preview)

            job = model.work(lambda: entry.thumbnail(pixels), ready, preview=True)
            self.preview_jobs.add(job)
            return GLib.SOURCE_REMOVE

        GLib.idle_add(start, priority=GLib.PRIORITY_LOW)

    def selected(self):
        return [item.entry for item in self.flow.get_selected_children()]

    def preview(self, entry, toggle=True):
        self.quick_look.show(entry.uri, toggle)

    def preview_next(self, direction):
        """An arrow key in the preview: go there and show that file."""
        chosen = self.flow.get_selected_children()
        if self.closed or len(chosen) != 1:
            return
        items = [item for item in self.flow.get_children() if item.get_child_visible()]
        at, here = items.index(chosen[0]), chosen[0].get_allocation()
        ahead = direction in (Gtk.DirectionType.RIGHT, Gtk.DirectionType.DOWN)
        rest = items[at + 1:] if ahead else items[:at][::-1]
        if direction in (Gtk.DirectionType.UP, Gtk.DirectionType.DOWN):
            # the same column of the next row
            rest = [item for item in rest if item.get_allocation().y != here.y
                    and abs(item.get_allocation().x - here.x) < max(1, here.width // 2)]
        if rest:
            self.flow.unselect_all()
            self.flow.select_child(rest[0])
            rest[0].grab_focus()
            self.preview(rest[0].entry, toggle=False)

    def update_selection(self):
        if self.rendering or not self.details_open:
            return
        selected = self.selected()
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
        glyph = {STARRED.get_uri(): "starred-symbolic", TRASH.get_uri(): "user-trash-symbolic",
                 RECENT.get_uri(): "document-open-recent-symbolic", NETWORK.get_uri(): "network-workgroup-symbolic"}
        symbol = glyph.get(self.location.get_uri())
        preview = icon(symbol, 82) if symbol else model.folder_image(name, 92)
        self.hero(preview, name, self.folder_summary)
        self.detail_row("Location", self.location.get_parse_name())
        self.details.pack_start(Gtk.Separator(), False, False, 0)
        self.details.pack_start(label("Select an item to see its details.", "muted"), False, False, 0)

    def hero(self, preview, name, caption, summary=None):
        top = box(VERTICAL, 7, "preview-hero")
        preview.set_halign(CENTER)
        preview.set_size_request(-1, 112)
        top.pack_start(preview, False, False, 0)
        title = label(name, "details-title")
        title.set_tooltip_text(name)
        top.pack_start(title, False, False, 0)
        top.pack_start(label(caption, "muted"), False, False, 0)
        if summary is not None:
            top.pack_start(summary, False, False, 0)
        self.details.pack_start(top, False, False, 0)

    def inspect(self, entry):
        preview = entry.picture(102)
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
            self.load_preview(preview, entry, 176)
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

    def card_menu(self, child, event=None):
        if not child.is_selected():
            self.flow.unselect_all()
            self.flow.select_child(child)
        entry = child.entry
        actions = [
            ("Open", lambda: self.open_entry(entry)),
            ("Quick look (Space)", lambda: self.preview(entry)),
            ("Open with…", lambda: model.thunar("DisplayApplicationChooserDialog", "(sbbss)",
                                                (entry.uri, True, False, "", ""), self.alert)),
        ]
        if entry.folder:
            actions.append(("Open in new window", lambda: self.get_application().show_location(entry.file)))
            if not self.location.equal(TRASH) and self.is_writable_location(entry.file):
                actions.append(("Paste into folder", lambda: self.paste(entry.file)))
        parent = entry.file.get_parent()
        if self.search.get_text().strip() and parent and not parent.equal(self.location):
            actions.append(("Open containing folder", lambda: self.navigate(parent)))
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

    def is_writable_location(self, location=None):
        return (location or self.location).get_uri_scheme() not in ("trash", "recent", "starred", "computer", "network")

    def drop_target(self, widget, destination):
        # We finish the drop ourselves, since Thunar also handles moves.
        widget.drag_dest_set(Gtk.DestDefaults.MOTION | Gtk.DestDefaults.HIGHLIGHT, [],
                             Gdk.DragAction.COPY | Gdk.DragAction.MOVE)
        widget.drag_dest_add_uri_targets()
        pending = None

        def drop(widget, context, x, y, time):
            nonlocal pending
            offered = widget.drag_dest_find_target(context, None)
            target = destination(x, y)
            if offered is None or not self.is_writable_location(target):
                return False
            pending = (context, target)
            widget.drag_get_data(context, offered, time)
            return True

        def dropped(_widget, context, _x, _y, data, _info, time):
            nonlocal pending
            if pending is None or pending[0] != context:
                return
            _, target = pending
            pending = None
            uris = data.get_uris() if data.get_length() > 0 else []
            # letting go over a file's own folder is a slip of the hand, not a request for a copy
            sources = [file for file in map(Gio.File.new_for_uri, uris or []) if not target.equal(file.get_parent() or file)]
            valid = bool(sources and not any(target.equal(source) or target.has_prefix(source) for source in sources))
            if valid:
                model.transfer([file.get_uri() for file in sources], target,
                               context.get_selected_action() == Gdk.DragAction.MOVE, self.alert)
            Gtk.drag_finish(context, valid, False, time)

        widget.connect("drag-drop", drop)
        widget.connect("drag-data-received", dropped)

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

    def paste(self, destination=None):
        destination = destination or self.location
        if not self.is_writable_location(destination):
            return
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

        def clear_icon_cache(_theme):
            model.file_pixbuf.cache_clear()
            model.folder_pixbuf.cache_clear()
            model.sidebar_glyph.cache_clear()

        icons.connect("changed", clear_icon_cache)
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
            if self.appearance is not None:
                return GLib.SOURCE_CONTINUE
            palette = {}
        if not isinstance(palette, dict):
            return GLib.SOURCE_CONTINUE
        light = palette.get("mode") == "light"
        raw_colors = palette.get("colors", {})
        if not isinstance(raw_colors, dict):
            return GLib.SOURCE_CONTINUE
        colors = {name: color for name, color in raw_colors.items()
                  if isinstance(color, str) and re.fullmatch(r"#[0-9a-fA-F]{6}", color)}
        if self.appearance != (light, colors):
            self.apply_style(light, colors)
        return GLib.SOURCE_CONTINUE

    def apply_style(self, light, colors):
        self.appearance = (light, colors)
        accent = colors.get("accent", "#B8F53D")
        on_accent = colors.get("on_accent", "#0B1003")
        model.set_folder_accent(accent, on_accent)
        Gtk.Settings.get_default().set_property("gtk-application-prefer-dark-theme", not light)
        canvas = colors.get("bg1", "#101419")
        surface = colors.get("surface", "#12121A")
        fg = colors.get("fg", "#F2F4F1")
        sidebar = colors.get("bg0" if light else "surface", "#181D24")
        titlebar_top = (model.mix_color(surface, "#ffffff", 0.45) if light
                        else model.mix_color(surface, fg, 0.04))
        tokens = dict(colors, canvas=model.mix_color(canvas, "#ffffff", 0.76) if light else canvas,
                      sidebar=sidebar, titlebar_top=titlebar_top)
        css = (HERE / "style.css").read_text()
        for name, color in tokens.items():
            css = re.sub(r"(@define-color df_" + re.escape(name) + r") #[0-9a-fA-F]{6};",
                         lambda match: f"{match[1]} {color};", css)
        self.provider.load_from_data(css.encode("utf-8"))
        for window in self.get_windows():
            window.update_sidebar()
            window.render(reset=False)

    def do_activate(self):
        FilesWindow(self, HOME).present()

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
