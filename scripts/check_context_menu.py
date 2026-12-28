#!/usr/bin/env python3
"""Checks the context menu of a page (#143) in the real browser.

Run under Xvfb with a built binary (needs `xdotool` and `xclip`):

    xvfb-run -a -s "-screen 0 1280x800x24" python3 scripts/check_context_menu.py \\
        target/debug/suvo -- --no-sandbox

A server on 127.0.0.1 has pages that report what happens to them. The script right-clicks like a
user and checks: links and images open in a new tab and give their address, also from a frame; a
selection can be copied; cut, copy, paste and "Select all" work in a text field; Back and "Inspect
element" work; the menu works with the keyboard; the page gets neither the click that closes the
menu nor its keys; a page with a menu of its own keeps it; and a menu that a page holds back until
the user does something else never appears.

Exits 1 when a check fails. Arguments after `--` go to the browser (containers running as root need
`--no-sandbox`). Standard library only; never contacts anything but 127.0.0.1.
"""

import argparse
import http.server
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

from check_filter_update import check, shoot, wait, xdotool
from check_network import CheckError, stop

SVG = b'<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><rect width="80" height="40"/></svg>'
# A page that opens one which closes itself, and tells the keys it gets.
OPENER = """<!doctype html><title>opener</title><body style="height: 90vh"><script>
onkeydown = e => fetch('/say/opener/' + e.key);
onclick = () => window.open('/closer');
</script>"""
CLOSER = """<!doctype html><title>closer</title><script>setTimeout(() => window.close(), 3000)</script>"""
FRAME = """<!doctype html><body style="margin:0"><a href="/from-frame">a link in a frame</a>"""
# The first tab of the sidebar, on the screen.
TAB = ("100", "60")
# Where things are in the page, in its own pixels.
LINK, IMAGE, WORD, FIELD, FRAMED, EMPTY = (30, 30), (40, 100), (30, 170), (60, 230), (30, 330), (500, 500)
OWN, SLOW = (400, 30), (400, 130)
PAGE = """<!doctype html><title>menu</title><style>
body > * { position: absolute; margin: 0; left: 20px } </style>
<a style="top:20px" href="/linked">a link</a>
<img style="top:80px" src="/image.svg">
<p style="top:160px">selectme</p>
<textarea style="top:210px;width:300px;height:60px"></textarea>
<iframe style="top:320px;width:200px;height:40px;border:0" src="/frame"></iframe>
<div style="top:20px;left:390px;width:80px;height:60px;background:#cde" id="own"></div>
<div style="top:120px;left:390px;width:80px;height:60px;background:#edc" id="slow"></div>
<script>
const say = (what, value = '') => fetch('/say/' + what + '/' + encodeURIComponent(value));
onmousemove = e => say('at', e.clientX + ',' + e.clientY);
onclick = () => say('click');
onkeydown = e => say('key', e.key);
onkeyup = e => say('keyup', e.key);
onmousedown = () => say('down');
onmouseup = () => say('up');
const field = document.querySelector('textarea');
field.oninput = () => say('field', field.value);
own.oncontextmenu = e => { e.preventDefault(); say('own') };
slow.onmousedown = e => {
  if (e.button != 2) return;
  const until = performance.now() + 2000;
  while (performance.now() < until);
  say('awake');
};
say('ready');
</script>"""


class Server(http.server.BaseHTTPRequestHandler):
    said: list[tuple[str, str]] = []
    asked: list[str] = []

    def do_GET(self):
        parts = self.path.split("/")
        if parts[1] == "say":
            Server.said.append((parts[2], parts[3]))
            return self.answer(b"")
        Server.asked.append(self.path)
        if self.path == "/image.svg":
            return self.answer(SVG, "image/svg+xml")
        if self.path == "/frame":
            return self.answer(FRAME.encode())
        if self.path == "/opener":
            return self.answer(OPENER.encode())
        if self.path == "/closer":
            return self.answer(CLOSER.encode())
        return self.answer(PAGE.encode())

    def answer(self, body, kind="text/html"):
        self.send_response(200)
        for name, value in {"Content-Type": kind, "Content-Length": str(len(body)),
                            "Cache-Control": "no-store"}.items():
            self.send_header(name, value)
        self.end_headers()
        try:
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def log_message(self, format, *args):
        pass


def said(what: str) -> list[str]:
    return [value for w, value in list(Server.said) if w == what]


class Pointer:
    """Clicks at places of the page; `origin` is where the page is on the screen."""
    origin = (0, 0)

    def find_page(self, at: int = 700) -> None:
        before = len(said("at"))

        def seen():
            xdotool("mousemove", str(at), "601", "mousemove", str(at), "600")
            time.sleep(0.5)
            return len(said("at")) > before
        wait("the page never saw the pointer", seen, 60)
        x, y = said("at")[-1].split("%2C")
        self.origin = (at - int(x), 600 - int(y))

    def click(self, at, button: int = 1, repeat: int = 1) -> None:
        x, y = (o + a for o, a in zip(self.origin, at))
        xdotool("mousemove", str(x), str(y))
        time.sleep(0.2)
        xdotool("click", "--repeat", str(repeat), "--delay", "60", str(button))
        time.sleep(0.6)


POINTER = Pointer()


def choose(at, entry: int) -> None:
    """Opens the menu at `at` and takes its `entry`-th entry with the keyboard."""
    POINTER.click(at, 3)
    xdotool("key", *["Down"] * entry, "Return")
    time.sleep(0.6)


def set_clipboard(text: str) -> None:
    subprocess.run(["xclip", "-selection", "clipboard"], input=text.encode(), check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def clipboard() -> str:
    got = subprocess.run(["xclip", "-selection", "clipboard", "-o"], capture_output=True, timeout=10)
    return got.stdout.decode()


def run(url: str, shots: Path | None) -> None:
    wait("the page never opened", lambda: said("ready"), 60)
    time.sleep(2)
    POINTER.find_page()

    set_clipboard("before")
    choose(LINK, 2)
    check("the address of a link is copied", clipboard() == f"{url}/linked")
    choose(LINK, 1)
    wait("the link did not open", lambda: "/linked" in Server.asked)
    check("a link opens in a new tab", True)

    # The new tab is behind this one.
    images = Server.asked.count("/image.svg")
    choose(IMAGE, 1)
    wait("the image did not open", lambda: Server.asked.count("/image.svg") > images)
    choose(IMAGE, 2)
    check("an image opens in a new tab and gives its address", clipboard() == f"{url}/image.svg")

    choose(FRAMED, 1)
    wait("the link of the frame did not open", lambda: "/from-frame" in Server.asked)
    check("a link in a frame opens in a new tab", True)

    POINTER.click(WORD, repeat=2)
    if shots:
        POINTER.click(WORD, 3)
        shoot(shots / "context-menu-selection.png")
        xdotool("key", "Escape")
    choose(WORD, 1)
    check("a selection is copied", clipboard().strip() == "selectme")

    set_clipboard("from outside")
    POINTER.click(FIELD)
    # Paste, Select all, Reload.
    choose(FIELD, 1)
    check("paste works in a text field", said("field")[-1:] == ["from%20outside"])
    choose(FIELD, 2)
    set_clipboard("other")
    # Now Cut, Copy, Paste, Select all.
    if shots:
        POINTER.click(FIELD, 3)
        shoot(shots / "context-menu-field.png")
        xdotool("key", "Escape")
    choose(FIELD, 2)
    check("so do Select all and Copy", clipboard() == "from outside")
    set_clipboard("other")
    choose(FIELD, 1)
    check("and Cut", clipboard() == "from outside" and said("field")[-1] == "")

    keys, ups = len(said("key")), len(said("keyup"))
    POINTER.click(EMPTY, 3)
    xdotool("key", "a", "Down", "Escape")
    time.sleep(0.5)
    check("the page gets no key of the menu, down or up",
          len(said("key")) == keys and len(said("keyup")) == ups)
    clicks, downs, ups = (len(said(what)) for what in ["click", "down", "up"])
    POINTER.click(EMPTY, 3)
    POINTER.click(FIELD)
    # The right click itself is the page's.
    check("nor the click that closes it", [len(said(what)) for what in ["click", "down", "up"]]
          == [clicks, downs + 1, ups + 1])
    POINTER.click(EMPTY)
    xdotool("key", "b")
    time.sleep(0.5)
    check("afterwards it gets both again",
          len(said("click")) > clicks and said("key")[-1:] == said("keyup")[-1:] == ["b"])

    ups = len(said("up"))
    x, y = (str(o + a) for o, a in zip(POINTER.origin, EMPTY))
    xdotool("mousemove", x, y, "mousedown", "1", "mousemove", "5", y, "sleep", "0.2", "mouseup", "1")
    time.sleep(0.5)
    check("and the release of a drag that left it", len(said("up")) == ups + 1)

    POINTER.click(EMPTY, 3)
    xdotool("click", "5")
    time.sleep(0.5)
    xdotool("key", "c")
    time.sleep(0.5)
    check("scrolling closes the menu", said("key")[-1:] == ["c"])

    POINTER.click(OWN, 3)
    xdotool("key", "d")
    time.sleep(0.5)
    check("a page with a menu of its own keeps it", said("own") and said("key")[-1:] == ["d"])

    # The page's own tab, first in the sidebar: pin, copy address, move to a space, close.
    keys = len(said("key"))
    xdotool("mousemove", *TAB, "sleep", "0.2", "click", "3", "sleep", "0.6")
    if shots:
        shoot(shots / "tab-menu.png")
    xdotool("key", "g", "Down", "Down", "Return")
    time.sleep(0.6)
    check("the menu of a tab copies its address", clipboard().startswith(url))
    check("and the page gets none of its keys", len(said("key")) == keys)
    xdotool("key", "h")
    time.sleep(0.5)
    check("but the ones after it", said("key")[-1:] == ["h"])

    x, y = (o + a for o, a in zip(POINTER.origin, SLOW))
    xdotool("mousemove", str(x), str(y), "click", "3", "sleep", "0.3", "click", "1")
    wait("the slow page never woke up", lambda: said("awake"))
    time.sleep(1)
    xdotool("key", "e")
    time.sleep(0.5)
    check("a menu held back until the next click never appears", said("key")[-1:] == ["e"])

    POINTER.click(FIELD)
    xdotool("key", "shift+F10")
    time.sleep(0.6)
    fields = len(said("field"))
    set_clipboard("by key")
    xdotool("key", "Down", "Return")
    time.sleep(0.6)
    check("Shift+F10 opens the menu", said("field")[fields:] == ["by%20key"])
    xdotool("key", "Menu")
    time.sleep(0.6)
    fields = len(said("field"))
    xdotool("key", "Down", "Return")
    time.sleep(0.6)
    check("so does the menu key", len(said("field")) == fields + 1)

    ready = len(said("ready"))
    POINTER.click(LINK)
    wait("the link did not load", lambda: len(said("ready")) > ready)
    time.sleep(1)
    before = Server.asked.count("/start")
    choose(EMPTY, 1)
    wait("Back did not go back", lambda: Server.asked.count("/start") > before
         or len(said("ready")) > ready + 1)
    check("Back goes back", True)

    # The second space shows two tabs side by side, the left one active.
    xdotool("key", "ctrl+2")
    wait("the split did not open", lambda: {"/left", "/right"} <= set(Server.asked))
    time.sleep(2)
    right = Pointer()
    right.find_page(1100)
    lefts, rights = Server.asked.count("/left"), Server.asked.count("/right")
    right.click((100, 500), 3)
    xdotool("key", "Down", "Return")
    wait("the right half did not reload", lambda: Server.asked.count("/right") > rights)
    check("the menu works on its own half of a split", Server.asked.count("/left") == lefts)
    xdotool("key", "ctrl+1")
    time.sleep(1)

    # The page on screen closes itself under the menu of a tab: its opener gets no key meant for that.
    xdotool("key", "ctrl+t")
    xdotool("type", f"{url}/opener")
    xdotool("key", "Return")
    wait("the opener did not load", lambda: "/opener" in Server.asked)
    time.sleep(1)
    POINTER.click(EMPTY)
    wait("the popup did not open", lambda: "/closer" in Server.asked)
    time.sleep(0.5)
    xdotool("mousemove", *TAB, "click", "3")
    for _ in range(12):
        xdotool("key", "z")
        time.sleep(0.4)
    check("no page gets the keys of a menu that a page closed", not said("opener"))
    POINTER.click(EMPTY, 3)
    xdotool("key", "Escape", "y")
    time.sleep(0.5)
    check("until it is clicked", said("opener")[-1:] == ["y"])
    xdotool("key", "ctrl+w")
    time.sleep(1)

    # The last entry.
    POINTER.click(LINK, 3)
    xdotool("key", "Up", "Return")
    wait("DevTools did not open", lambda: subprocess.run(
        ["xdotool", "search", "--name", "DevTools"], stdout=subprocess.DEVNULL).returncode == 0)
    if shots:
        time.sleep(3)
        shoot(shots / "context-menu-inspect.png")
    check("Inspect element opens DevTools", True)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("binary", help="path to suvo")
    parser.add_argument("--screenshots", type=Path, help="existing folder (needs ImageMagick)")
    parser.add_argument("extra", nargs="*", help="arguments for the browser (after --)")
    args = parser.parse_args()

    tmp = Path(tempfile.mkdtemp(prefix="suvo-context-menu-"))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_address[1]}"
    log = tmp / "stderr.txt"
    browser = None
    try:
        profile = tmp / "data" / "suvo"
        profile.mkdir(parents=True)

        def space(name: str, paths: list[str], split: dict | None) -> dict:
            tabs = [{"id": p, "url": f"{url}/{p}", "title": "", "favicon": None, "loading": False}
                    for p in paths]
            return {"id": name, "name": name, "color": "#4f9d8a", "icon": "home", "pinned": [],
                    "tabs": tabs, "activeTabId": paths[0], "split": split}

        spaces = [space("Home", ["start"], None),
                  space("Split", ["left", "right"], {"left": "left", "right": "right", "ratio": 0.5})]
        (profile / "session.json").write_text(json.dumps(
            {"activeSpaceId": "Home", "compact": False, "spaces": spaces, "developerMode": True,
             "shield": {"enabled": True, "blockedOnActiveTab": 0}}))
        with log.open("wb") as stderr:
            browser = subprocess.Popen(
                [args.binary, *args.extra], env=dict(os.environ, XDG_DATA_HOME=str(tmp / "data")),
                stdout=stderr, stderr=stderr, start_new_session=True)
        run(url, args.screenshots)
        if browser.poll() is not None:
            raise CheckError(f"the browser exited with {browser.returncode}")
    except (CheckError, OSError, subprocess.SubprocessError) as error:
        print(f"FAIL  {error}", file=sys.stderr)
        print(f"said: {Server.said[-30:]}\nasked: {Server.asked}", file=sys.stderr)
        if args.screenshots:
            shoot(args.screenshots / "failed-context-menu.png")
        print(log.read_text(errors="replace")[-3000:], file=sys.stderr)
        return 1
    finally:
        if browser:
            stop(browser)
        server.shutdown()
        shutil.rmtree(tmp, ignore_errors=True)
    print("OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
