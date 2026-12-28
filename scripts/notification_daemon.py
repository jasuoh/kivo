#!/usr/bin/env python3
"""The desktop's side of notifications, for `check_notifications.py`: prints the title of each and
presses the button "settings" of the one titled "Settings" and clicks those titled "Click". Needs python3-dbus and python3-gi."""

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

NAME = "org.freedesktop.Notifications"


class Desktop(dbus.service.Object):
    shown = 0

    @dbus.service.method(NAME, in_signature="susssasa{sv}i", out_signature="u")
    def Notify(self, app, replaces, icon, title, body, actions, hints, timeout):
        self.shown += 1
        print(title, flush=True)
        if title == "Settings":
            GLib.timeout_add(300, self.press, self.shown, "settings")
        elif title.startswith("Click"):
            GLib.timeout_add(300, self.press, self.shown, "default")
        return self.shown

    def press(self, notification, action):
        self.ActionInvoked(notification, action)
        print("pressed " + action, flush=True)
        return False

    @dbus.service.method(NAME, out_signature="as")
    def GetCapabilities(self):
        return ["actions", "body"]

    @dbus.service.method(NAME, out_signature="ssss")
    def GetServerInformation(self):
        return "check", "Suvo", "1", "1.2"

    @dbus.service.method(NAME, in_signature="u")
    def CloseNotification(self, notification):
        pass

    @dbus.service.signal(NAME, signature="us")
    def ActionInvoked(self, notification, action):
        pass


DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
name = dbus.service.BusName(NAME, bus)
desktop = Desktop(bus, "/org/freedesktop/Notifications")
print("ready", flush=True)
GLib.MainLoop().run()
