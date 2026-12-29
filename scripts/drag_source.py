#!/usr/bin/env python3
"""Drags files over a window as a file manager does on X11 (XDND 5), for `check_drop.py`: the
arguments are URIs, each line on standard input is `move X Y`, `drop`, `leave`, `flick X Y` (a
move and a drop at once), `late X Y` (the same, but the list of files comes after the drop) or
`later X Y` (the same, but the list waits for the next line, `list`), and each is answered with a line. Needs python3-xlib."""

import select
import sys

from Xlib import X, display
from Xlib.protocol import event

screen = display.Display()
root = screen.screen().root
source = root.create_window(0, 0, 1, 1, 0, X.CopyFromParent)
atom = screen.intern_atom
URIS = "".join(uri + "\r\n" for uri in sys.argv[1:]).encode()
source.set_selection_owner(atom("XdndSelection"), X.CurrentTime)


def target(x: int, y: int):
    """The window at this place that takes drops."""
    window = root
    while window:
        if window.get_full_property(atom("XdndAware"), X.AnyPropertyType):
            return window
        window = window.query_pointer().child
    raise SystemExit(f"nothing takes drops at {x}, {y}")


def send(window, name: str, *data: int) -> None:
    values = [source.id, *data, 0, 0, 0, 0][:5]
    message = event.ClientMessage(window=window, client_type=atom(name), data=(32, values))
    window.send_event(message)
    screen.flush()


def serve(seconds: float, once: bool = False) -> bool:
    """Hands out the list of files to whoever asks; returns whether `once` was enough."""
    while screen.pending_events() or select.select([screen], [], [], seconds)[0]:
        while screen.pending_events():
            asked = screen.next_event()
            if asked.type != X.SelectionRequest:
                continue
            asked.requestor.change_property(asked.property, atom("text/uri-list"), 8, URIS)
            asked.requestor.send_event(event.SelectionNotify(
                time=asked.time, requestor=asked.requestor, selection=asked.selection,
                target=asked.target, property=asked.property))
            screen.flush()
            if once:
                return True
    return False


# Like every program files are dragged from: the browser sees no movement of the pointer itself.
if root.grab_pointer(False, X.PointerMotionMask, X.GrabModeAsync, X.GrabModeAsync, X.NONE, X.NONE,
                     X.CurrentTime) != X.GrabSuccess:
    raise SystemExit("the pointer cannot be grabbed")
window = None
for line in sys.stdin:
    command, *place = line.split()
    if command in ("move", "flick", "late", "later"):
        x, y = map(int, place)
        root.warp_pointer(x, y)
        screen.sync()
        if window is None:
            window = target(x, y)
            send(window, "XdndEnter", 5 << 24, atom("text/uri-list"))
        send(window, "XdndPosition", 0, x << 16 | y, X.CurrentTime, atom("XdndActionCopy"))
        if command == "flick":
            serve(5, once=True)
    if command in ("drop", "flick", "late", "later"):
        send(window, "XdndDrop", 0, X.CurrentTime)
    elif command == "leave":
        send(window, "XdndLeave")
        window = None
    if command == "later":
        # The drag is over for the user: the next click is the browser's.
        screen.ungrab_pointer(X.CurrentTime)
        screen.sync()
    elif command == "list" and not serve(5, once=True):
        raise SystemExit("nobody asked for the list")
    else:
        serve(0.3)
    print("done", flush=True)
