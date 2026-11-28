#!/usr/bin/env python3
"""Persistent StatusNotifierWatcher (the system-tray registry) for sway.

Normally waybar's tray module owns org.kde.StatusNotifierWatcher, so every
waybar restart (each sway reload) destroys the registry. Electron apps such as
OpenWhispr then drop their tray icon AND its menu and never re-register -
which also kills OpenWhispr's only usable control path on sway.

This daemon owns the registry for the whole session; waybar sees an existing
watcher and only acts as a host, so bar restarts no longer touch tray apps.
Start it before waybar (sway config `exec`).
"""
import sys

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib

NAME = "org.kde.StatusNotifierWatcher"
PATH = "/StatusNotifierWatcher"
XML = """
<node>
  <interface name="org.kde.StatusNotifierWatcher">
    <method name="RegisterStatusNotifierItem"><arg name="service" type="s" direction="in"/></method>
    <method name="RegisterStatusNotifierHost"><arg name="service" type="s" direction="in"/></method>
    <property name="RegisteredStatusNotifierItems" type="as" access="read"/>
    <property name="IsStatusNotifierHostRegistered" type="b" access="read"/>
    <property name="ProtocolVersion" type="i" access="read"/>
    <signal name="StatusNotifierItemRegistered"><arg type="s"/></signal>
    <signal name="StatusNotifierItemUnregistered"><arg type="s"/></signal>
    <signal name="StatusNotifierHostRegistered"/>
    <signal name="StatusNotifierHostUnregistered"/>
  </interface>
</node>
"""

items = []      # "busname/path"
hosts = set()   # bus names
conn = None


def emit(signal, args=None):
    conn.emit_signal(None, PATH, NAME, signal, args)


def changed(prop, value):
    conn.emit_signal(None, PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged",
                     GLib.Variant("(sa{sv}as)", (NAME, {prop: value}, [])))


def on_call(_c, sender, _path, _iface, method, params, invocation):
    service = params.unpack()[0] if params else ""
    if method == "RegisterStatusNotifierItem":
        # a bare object path means "this path on the caller's connection"
        item = f"{sender}{service}" if service.startswith("/") else f"{service}/StatusNotifierItem"
        if item not in items:
            items.append(item)
            emit("StatusNotifierItemRegistered", GLib.Variant("(s)", (item,)))
            changed("RegisteredStatusNotifierItems", GLib.Variant("as", items))
    elif method == "RegisterStatusNotifierHost":
        first = not hosts
        hosts.add(sender)
        if first:
            emit("StatusNotifierHostRegistered")
            changed("IsStatusNotifierHostRegistered", GLib.Variant("b", True))
    invocation.return_value(None)


def on_get(_c, _sender, _path, _iface, prop):
    return {"RegisteredStatusNotifierItems": GLib.Variant("as", items),
            "IsStatusNotifierHostRegistered": GLib.Variant("b", bool(hosts)),
            "ProtocolVersion": GLib.Variant("i", 0)}.get(prop)


def on_owner_changed(_c, _sender, _path, _iface, _sig, params):
    name, _old, new = params.unpack()
    if new:
        return
    for item in [i for i in items if i.split("/", 1)[0] == name]:
        items.remove(item)
        emit("StatusNotifierItemUnregistered", GLib.Variant("(s)", (item,)))
        changed("RegisteredStatusNotifierItems", GLib.Variant("as", items))
    if name in hosts:
        hosts.discard(name)
        if not hosts:
            emit("StatusNotifierHostUnregistered")
            changed("IsStatusNotifierHostRegistered", GLib.Variant("b", False))


def main():
    global conn
    conn = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    node = Gio.DBusNodeInfo.new_for_xml(XML)
    conn.register_object(PATH, node.interfaces[0], on_call, on_get, None)
    conn.signal_subscribe("org.freedesktop.DBus", "org.freedesktop.DBus", "NameOwnerChanged",
                          "/org/freedesktop/DBus", None, Gio.DBusSignalFlags.NONE, on_owner_changed)
    loop = GLib.MainLoop()

    def lost(*_):
        print("sni-watcher: another watcher owns the name - exiting", file=sys.stderr)
        loop.quit()
    Gio.bus_own_name_on_connection(conn, NAME, Gio.BusNameOwnerFlags.DO_NOT_QUEUE,
                                   None, lost)
    loop.run()


if __name__ == "__main__":
    main()
