#!/usr/bin/env python3
"""Checks in the real browser what unit tests cannot see (#148), with local pages only.

Run under Xvfb with a built binary (`-noreset`: the checks start the browser several times):

    xvfb-run -a -s "-screen 0 1280x800x24 -noreset" dbus-run-session -- \\
        python3 scripts/check_browser.py target/debug/suvo -- --no-sandbox

Each check starts the browser with a fresh, temporary profile and drives it with `xdotool`:

    environment  no child process has GOOGLE_API_KEY in its environment
    session      the session is saved while a page changes its title ten times a second
    recovered    a session with a value this version does not know keeps its tabs and bookmarks,
                 and the notice says that something was left out
    keys         F5, Ctrl+R, Ctrl with + - 0 and Alt+Left/Right reach the page first, then the browser
    note         after a crash the next start says so, and the note about it opens from the command
                 bar; after an ordinary end there is none
    link         with the app menu entry (menu-entry.sh) the system opens a link in the running window
    version      GitHub (here the check's server) is asked for new versions only while the switch in
                 the settings is on
    dropdown     the list of a <select> shows over a page that keeps changing, and goes away again
    images       tabs hidden long enough to lose their image show their page again
    download     a target="_blank" download closes its empty tab, brings the opener back and
                 completes, 20 times more in a row too
    spaces       two downloads at once, in spaces with their own storage, both complete
    navigated    a page kept for its download ends when its opener navigates it
    closed       and when its opener's tab closes
    crash        a killed renderer shows the notice, and a reload brings the page back
    worker       the shield blocks a service worker in a space with its own storage
    collapsed    elements the shield blocked are hidden: images, frames, those a redirect led to a
                 blocked address, those added later; and no listener stays behind for each of them
    site_off     blocking turned off for a site is off on its pages and in their frames, at once,
                 and on again after it is turned on
    leave        "Leave site?" counts for the page that is left, not for the address typed
    origin       an empty popup is listed under the origin of the frame that opened it: a frame
                 without an address of its own, in a frame of another site than the tab's
    written      a tab whose empty page its opener wrote into stays when it starts a download
    popup        a popup opened while the user types in the command bar gets no key before it closes
    popup_menu   and one opened under the menu of a tab gets none meant for the menu
    certificate  the warning page about a certificate does not offer "enhanced protection"
    local_server a page of this computer opens by itself once its server runs
    local_empty  and is asked for only once if its server then has no page for it
    framed       a file chosen for a page in a frame that navigated meanwhile arrives nowhere
    upload       the offered file types, cancel, choose, choose after the page navigated or its tab
                 closed, a field for a folder
    printing     Ctrl+P (in a PDF too) and a click on a page's print button open the system's print
                 dialog with what is to be printed, a frame or a new window too, and no file with it
                 stays behind; a page alone opens no dialog

`certificate` needs `openssl`, `link` needs `xdg-open` (xdg-utils). `framed`, `upload` and `printing` need xdg-desktop-portal with a GTK file dialog
(xdg-desktop-portal-gtk) on the session bus, which `dbus-run-session` provides. Without it these are
skipped with a message, or fail with --need-portal (CI).

Exits 1 when a check fails, after running the others. Arguments after `--` go to the browser
(containers running as root need `--no-sandbox`). Standard library only; never contacts anything
but 127.0.0.1.
"""

import argparse
import ctypes
import http.server
import json
import os
import re
import shlex
import shutil
import signal
import ssl
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from pathlib import Path

from check_filter_update import check, wait, xdotool
from check_network import CheckError, stop

FILE_SIZE = 2_000_000
# `danger` in crates/chrome/themes/default.toml: the dot in the chrome's notices. No page here
# uses it.
NOTICE_COLOR = 0xC8402F

# Of the warning page: the box about "enhanced protection", and the button "Back to safety".
ENHANCED_COLOR, BACK_COLOR = 0xF8F9FA, 0x1A73E8

# Every page reports five times a second whether it is on screen, and gets the check's current
# command back. `act` is what the page does with it.
BEAT = """<script>setInterval(async () => {
  const answer = await fetch('/beat' + location.pathname + '?' + document.visibilityState);
  act(await answer.text());
}, 200)</script>"""
FILL = "style='position:fixed;inset:0;width:100%;height:100%'"
PAGES = {
    "/ads": """<title>ads</title><script>const act = () => {}</script><img src=/tracker.js?page>
        <iframe srcdoc="<img src=/tracker.js?frame>"></iframe>""" + BEAT,
    "/plain": "<title>plain</title><script>const act = () => {}</script>" + BEAT,
    "/ticker": """<title>ticker</title><script>let i = 0; const act = () => {};
        setInterval(() => document.title = 'ticker ' + ++i, 100)</script>""" + BEAT,
    "/color": """<body><script>const act = () => {};
        document.body.style.background = '#' + location.search.slice(1)</script>""" + BEAT,
    # A list with colors of its own. The page changes color ten times a second.
    "/select": """<style>select { position: fixed; left: 200px; top: 200px; width: 300px; height: 40px;
          font-size: 24px }</style>
        <select onchange="fetch('/chosen?' + value)"><option style="background: #a03070">one
        <option style="background: #3070a0">two</select>
        <script>const act = () => {}; let n = 0; setInterval(() =>
          document.body.style.background = ++n % 2 ? '#205060' : '#206050', 100)</script>""" + BEAT,
    # Reports each load, and its zoom. With `use` in the address it takes every key for itself.
    "/keys": """<title>keys</title><script>const act = () => {};
        fetch('/loaded' + location.search);
        addEventListener('keydown', e => {
          if (location.search != '?use') return;
          e.preventDefault(); fetch('/pressed') });
        </script>""" + BEAT.replace("document.visibilityState", "devicePixelRatio.toFixed(2)"),
    "/link": f"""<title>link</title><a href=/file.bin target=_blank {FILL}>download</a>
        <script>const act = command => {{ if (command) document.title = command }}
        </script>""" + BEAT,
    # `w` first shows an empty page of this site, so the script it gets keeps running in it. Its
    # base address is about:blank, so it needs the full one.
    "/opener": f"""<title>opener</title><div {FILL} onclick="
          w = window.open('/file.bin');
          w.eval('setInterval(() => fetch(`' + location.origin + '/beat/kept`), 200)')">open</div>
        <script>let w; const act = command => {{
          if (command) document.title = command;
          if (command == 'navigate') w.location = '/plain';
        }}</script>""" + BEAT,
    "/here": f"""<title>here</title><a href=/file.bin {FILL}>download</a><script>
        const act = () => {{}}; setInterval(() =>
          fetch('/beat/here' + location.search + '&' + document.visibilityState), 200)</script>""",
    "/writer": f"""<title>writer</title><div {FILL} onclick="const w = window.open('about:blank');
        w.document.body.append('written'); w.location = '/file.bin'">write</div>
        <script>const act = () => {{}}</script>""" + BEAT,
    # Opens the popup late enough for the command bar to be open by then.
    "/late": f"""<title>late</title><div {FILL} onclick="fetch('/clicked');
        setTimeout(() => window.open('/opened'), 2000)">open</div>
        <script>const act = () => {{}}</script>""" + BEAT,
    "/opened": """<title>opened</title><script>const act = command => { if (command) close() };
        addEventListener('keydown', e => fetch('/key?' + e.key))</script>""" + BEAT,
    "/frame": f"""<title>frame</title><iframe src="/upload?frame" {FILL}></iframe><script>
        const act = command => {{
          if (command == 'navigate frame') document.querySelector('iframe').src = '/upload?later';
        }}</script>""" + BEAT,
    # Reports the ids of the elements still visible, and how many listeners for errors are left.
    "/collapsed": """<title>collapsed</title><script>
        let listeners = 0;
        const [add, remove] = [addEventListener, removeEventListener];
        window.addEventListener = (type, ...rest) => {
          listeners += type == 'error'; add.call(window, type, ...rest) };
        window.removeEventListener = (type, ...rest) => {
          listeners -= type == 'error'; remove.call(window, type, ...rest) };
        </script><body>
        <img id=missing src=/missing.png alt=missing>
        <img id=good src=/good.svg>
        <img id=sometimes src=/redirect?lazy alt=ad>
        <img id=lazy src=/redirect?lazy loading=lazy alt=lazy
             style="position:absolute;top:30000px">
        <img id=image src=/tracker.js?image alt=ad>
        <iframe id=frame src=/tracker.js?frame></iframe>
        <img id=moved-image src=/redirect?image alt=ad>
        <iframe id=moved-frame src=/redirect?frame></iframe>
        <iframe id=holder srcdoc="<img id=inner src=/tracker.js?inner alt=ad>"></iframe>
        <script>
        const image = (id, address) => Object.assign(new Image(), {id, alt: 'ad', src: address});
        const early = image('early', '/tracker.js?early');
        early.onerror = () => setTimeout(() => document.body.append(early), 300);
        for (let i = 0; i < 30; i++) document.body.append(image('many' + i, '/tracker.js?' + i));
        setTimeout(() => document.body.append(image('again', '/tracker.js?image')), 6000);
        const act = () => {};
        setInterval(() => {
          const inner = document.getElementById('holder').contentDocument;
          const all = [...document.querySelectorAll('img, iframe'), ...inner.images];
          fetch('/shown?' + (document.getElementById('again') ? 'late' : 'soon') + '&' + listeners +
            '&' + all.filter(e => e.checkVisibility()).map(e => e.id).join());
        }, 200)</script>""" + BEAT,
    "/leave": f"""<title>leave</title><div {FILL} onclick="fetch('/asked').then(() => {{
          alert(1); alert(2); fetch('/answered') }})">ask</div><script>addEventListener('beforeunload', e => e.preventDefault());
        const act = () => {{}}</script>""" + BEAT,
    "/origin": f"""<title>origin</title><iframe {FILL}></iframe><script>
        document.querySelector('iframe').src = `http://localhost:${{location.port}}/holder`;
        const act = () => {{}}</script>""" + BEAT,
    "/holder": f"""<iframe {FILL} srcdoc="<div {FILL.replace("'", "&#39;")} onclick=&quot;
        const w = window.open('about:blank');
        w.eval('setInterval(() => fetch(`' + parent.location.origin +
          '/beat/blank?${{document.visibilityState}}`), 200)')&quot;>open</div>"></iframe>""",
    # A click does what the check's command says; `/three` has three pages to print, this one one.
    "/print": f"""<title>print</title><iframe src=/three></iframe><div {FILL}>print</div><script>
        const text = '<title>window</title>one<p style="break-before:page">two';
        let command = '';
        document.querySelector('div').onclick = () => {{
          if (command == 'frame') return frames[0].print();
          if (command != 'window') return window.print();
          const w = window.open();
          w.document.write(text); w.document.close(); w.print(); w.close();
        }};
        const act = now => {{
          command = now;
          if (now == 'print') {{ window.print(); fetch('/asked') }}
        }}</script>""" + BEAT,
    "/three": """<title>three</title>one<p style="break-before:page">two
        <p style="break-before:page">three""",
    "/worker": """<title>worker</title><script>const act = () => {};
        navigator.serviceWorker.register('/worker.js');
        navigator.serviceWorker.ready.then(r =>
          setInterval(() => r.active.postMessage(0), 200))</script>""" + BEAT,
    "/upload": f"""<title>upload</title><input type=file accept=".txt,image/*" {FILL}><script>
        const input = document.querySelector('input');
        input.oncancel = () => fetch('/cancelled');
        input.onchange = async () => fetch('/got' + location.search + '=' +
          input.files[0].name + '=' + await input.files[0].text());
        const act = command => {{
          input.webkitdirectory = command == 'folder';
          if (command == 'navigate' && location.search == '?first') location = '/upload?after';
        }};
        fetch('/ready' + location.search)</script>""" + BEAT,
}
WORKER = """onmessage = () => { for (const path of ['/allowed.js', '/tracker.js'])
    fetch(path + '?worker').catch(() => {}) }"""


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        site, path = self.server, self.path.split("?")[0]
        if path == "/empty":
            site.hits.append(self.path)
            self.send_response(204)
            return self.end_headers()
        if path == "/file.bin":
            return self.answer_file()
        site.hits.append(self.path)
        if path.startswith("/beat"):
            self.answer(site.command, "text/plain")
        elif path == "/redirect":
            self.send_response(302)
            self.send_header("Location", "/tracker.js?redirected")
            self.send_header("Content-Length", "0")
            self.end_headers()
        elif path == "/releases":
            site.asked = dict(self.headers)
            self.answer('[{"tag_name": "v99.0.0"}]', "application/json")
        elif path == "/good.svg":
            self.answer("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'/>",
                        "image/svg+xml")
        elif path == "/file.pdf":
            self.answer("%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n"
                        "2 0 obj<</Type/Pages/Kids[3 0 R 3 0 R]/Count 2>>endobj\n"
                        "3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 300]>>endobj\n"
                        "trailer<</Root 1 0 R>>\n%%EOF", "application/pdf")
        elif path == "/worker.js":
            self.answer(WORKER, "text/javascript")
        else:
            self.answer(PAGES.get(path, ""), "text/html")

    def answer(self, body: str, kind: str):
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body.encode())

    def answer_file(self):
        """Trickles the file until `site.finish` is set, then sends the rest at once."""
        site = self.server
        site.files += 1
        self.send_response(200)
        self.send_header("Content-Disposition", "attachment; filename=file.bin")
        self.send_header("Content-Length", str(FILE_SIZE))
        self.end_headers()
        left = FILE_SIZE
        try:
            while left > 1000 and not site.finish.wait(0.05):
                self.wfile.write(b"x" * 1000)
                left -= 1000
            self.wfile.write(b"x" * left)
        except OSError:
            site.cut += 1

    def log_message(self, format, *args):
        pass


class Site(http.server.ThreadingHTTPServer):
    """The local server of one check, and what it saw."""

    def __init__(self, certificate: Path | None = None, late: bool = False):
        """With `certificate`, a file to write one to that no browser trusts, it speaks HTTPS.
        `late`: it has its port, but refuses connections until `begin`."""
        super().__init__(("127.0.0.1", 0), Handler, bind_and_activate=not late)
        self.hits: list[str] = []
        self.command = ""
        self.files = 0
        self.cut = 0
        self.finish = threading.Event()
        self.asked: dict[str, str] = {}
        self.scheme = "http"
        self.serving = False
        if certificate:
            subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
                            "-subj", "/CN=localhost", "-keyout", certificate, "-out", certificate],
                           check=True, capture_output=True)
            context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            context.load_cert_chain(certificate)
            self.socket = context.wrap_socket(self.socket, server_side=True)
            self.scheme = "https"
        if late:
            self.server_bind()
        else:
            self.begin()

    def begin(self) -> None:
        self.server_activate()
        self.serving = True
        threading.Thread(target=self.serve_forever, daemon=True).start()

    def handle_error(self, request, client_address):
        pass  # the browser dropped a connection: expected when a page ends

    def count(self, start: str) -> int:
        return sum(hit.startswith(start) for hit in list(self.hits))


class Browser:
    """The browser on a fresh profile whose tabs show `pages`, the first one active."""

    def __init__(self, args, tmp: Path, site: Site, pages: list[str], storage: str | None,
                 state: dict = {}):
        """`state` adds to the session."""
        self.site = site
        self.args = args
        self.home = tmp / "home"
        self.log = tmp / "stderr.txt"
        self.session_file = tmp / "data" / "suvo" / "session.json"
        self.session_file.parent.mkdir(parents=True)
        self.home.mkdir()
        (tmp / "lists" / "filters").mkdir(parents=True)
        (tmp / "lists" / "filters" / "test.txt").write_text("! Title: test\n/tracker.js\n")
        base = f"{site.scheme}://127.0.0.1:{site.server_address[1]}"
        tabs = [{"id": page, "url": base + page, "title": "", "favicon": None, "loading": False}
                for page in pages]
        space = {"id": "space", "name": "space", "color": "#4f9d8a", "icon": "home",
                 "pinned": [], "tabs": tabs, "activeTabId": pages[0], "split": None}
        spaces = [space]
        if storage and len(tabs) == 2:
            # The second tab in a second space, which has the storage.
            space["tabs"] = tabs[:1]
            spaces.append(dict(space, id="second", name="second", storage=storage, tabs=tabs[1:],
                               activeTabId=pages[1]))
        elif storage:
            space["storage"] = storage
        if pages == CHECKS[recovered]:
            # Of a newer version; the bookmark is where older versions kept it.
            space |= {"icon": "rocket", "bookmarks": [
                {"id": "mark", "url": "https://mark.example/", "title": "Mark"}]}
        self.session_file.write_text(json.dumps(
            {"activeSpaceId": "space", "compact": False, "spaces": spaces,
             "shield": {"enabled": True, "blockedOnActiveTab": 0}} | state))
        env = self.env = dict(os.environ, HOME=str(self.home), XDG_DATA_HOME=str(tmp / "data"),
                   XDG_CONFIG_HOME=str(self.home / ".config"), DATA_DIR=str(tmp / "lists"),
                   GOOGLE_API_KEY="check-browser", SUVO_RELEASES_URL=f"{base}/releases")
        self.start(args)

    def start(self, args) -> None:
        """Starts the browser; again on the same profile after `stop`."""
        with self.log.open("ab") as log:
            self.process = subprocess.Popen([args.binary, *args.extra], env=self.env, stdout=log,
                                            stderr=log, start_new_session=True)

    def wait(self, what: str, done, timeout: float = 30) -> None:
        def done_or_dead():
            if self.process.poll() is not None:
                raise CheckError(f"{what}: the browser exited with {self.process.returncode}")
            return done()
        wait(what, done_or_dead, timeout)

    def space(self) -> dict:
        return json.loads(self.session_file.read_text())["spaces"][0]

    def only_tab(self, page: str) -> bool:
        space = self.space()
        return [t["id"] for t in space["tabs"]] == [page] and space["activeTabId"] == page

    def title(self) -> str:
        return next((tab["title"] for tab in self.space()["tabs"]), "")

    def show(self, page: str) -> None:
        """Goes from tab to tab until `page` is on screen."""
        time.sleep(1)  # the session, which has the tabs, is saved
        for _ in self.space()["tabs"]:
            self.key("ctrl+Tab")
            time.sleep(0.5)  # the last requests of the tab before
            self.site.hits.clear()
            time.sleep(1.5)
            if self.site.count(f"/beat{page}?visible"):
                return
        raise CheckError(f"{page} is not on screen")

    def click_until(self, what: str, done) -> None:
        """Clicks the page until it had an effect: the first clicks can come before it paints."""
        deadline = time.monotonic() + 60
        while time.monotonic() < deadline:
            xdotool("mousemove", "760", "400", "click", "1")
            try:
                return self.wait(what, done, 5)
            except CheckError:
                if self.process.poll() is not None:
                    raise
        raise CheckError(f"timed out: {what}")

    def key(self, keys: str) -> None:
        """Presses keys in the browser's window, also while a file dialog has the focus."""
        xdotool("search", "--onlyvisible", "--name", "^Suvo$", "windowfocus")
        time.sleep(0.3)
        xdotool("key", keys)

    def processes(self) -> dict[int, tuple[int, str]]:
        """Every process of the browser: its parent and its command line."""
        found = {}
        for folder in Path("/proc").glob("[0-9]*"):
            try:
                pid = int(folder.name)
                if os.getpgid(pid) == self.process.pid:
                    parent = int((folder / "stat").read_text().rpartition(")")[2].split()[1])
                    line = (folder / "cmdline").read_bytes().replace(b"\0", b" ").decode()
                    found[pid] = (parent, line)
            except OSError:
                pass  # it ended meanwhile
        return found

    def renderers(self) -> list[int]:
        """The page processes. They are forked from a zygote and can keep its command line."""
        all_ = self.processes()
        zygotes = {pid for pid, (_, line) in all_.items() if "--type=zygote" in line}
        parents = {parent for parent, _ in all_.values()}
        return [pid for pid, (parent, line) in all_.items() if "--type=renderer" in line
                or (pid in zygotes and parent in zygotes and pid not in parents)]


def screen_has(color: int, x: int, y: int, width: int, height: int) -> bool:
    """Whether a pixel of this part of the screen has exactly this color."""
    x11 = ctypes.CDLL("libX11.so.6")
    pointer, number = ctypes.c_void_p, ctypes.c_ulong
    x11.XOpenDisplay.restype = x11.XGetImage.restype = pointer
    x11.XDefaultRootWindow.argtypes = x11.XCloseDisplay.argtypes = [pointer]
    x11.XDefaultRootWindow.restype = x11.XGetPixel.restype = number
    x11.XGetImage.argtypes = [pointer, number, *[ctypes.c_int] * 2, *[ctypes.c_uint] * 2,
                              number, ctypes.c_int]
    x11.XGetPixel.argtypes = [pointer, ctypes.c_int, ctypes.c_int]
    x11.XDestroyImage.argtypes = [pointer]
    display = x11.XOpenDisplay(None)
    if not display:
        raise CheckError("no X display")
    try:
        all_planes, z_pixmap = ctypes.c_ulong(-1).value, 2
        image = x11.XGetImage(display, x11.XDefaultRootWindow(display), x, y, width, height,
                              all_planes, z_pixmap)
        if not image:
            raise CheckError("cannot read the screen")
        try:
            return any(x11.XGetPixel(image, i, j) & 0xFFFFFF == color
                       for j in range(height) for i in range(width))
        finally:
            x11.XDestroyImage(image)
    finally:
        x11.XCloseDisplay(display)


def notice_shown() -> bool:
    # The chrome's notices are at the bottom of the page area, right of the 240 px sidebar.
    return screen_has(NOTICE_COLOR, 250, 720, 1020, 70)


def environment(browser: Browser, site: Site) -> None:
    browser.wait("the page never opened", lambda: site.count("/beat/plain"), 60)
    keyed, read, unreadable = [], 0, []
    for pid, (_, line) in browser.processes().items():
        if pid == browser.process.pid:
            continue  # /proc shows what it was started with, not what it removed
        kind = next((a for a in line.split() if a.startswith("--type=")), line[:60])
        try:
            names = Path(f"/proc/{pid}/environ").read_bytes().split(b"\0")
        except ProcessLookupError:
            continue
        except PermissionError:
            unreadable.append(kind)
            continue
        read += 1
        if any(name.startswith(b"GOOGLE_API_KEY=") for name in names):
            keyed.append(kind)
    check(f"the environment of all child processes is readable {unreadable or ''}",
          read > 0 and not unreadable)
    check(f"none of {read} child processes has GOOGLE_API_KEY {keyed or ''}", not keyed)


def session(browser: Browser, site: Site) -> None:
    browser.wait("the page never opened", lambda: site.count("/beat/ticker"), 60)
    browser.wait("the session is not saved while the title changes",
                 lambda: browser.title().startswith("ticker "))
    first = browser.title()
    browser.wait("the session is saved only once", lambda: browser.title() != first)
    check("the session is saved again and again while the title changes", True)


COLORS = [0x0000C1, 0x0000C2, 0x0000C3, 0x0000C4, 0x0000C5, 0x0000C6]


def images(browser: Browser, site: Site) -> None:
    # More tabs than keep their image: each has lost it when the second round comes back to it.
    browser.wait("the page never opened", lambda: screen_has(COLORS[0], 700, 400, 1, 1), 60)
    for round_ in ("opened", "shown again"):
        for color in COLORS[1:] + COLORS[:1]:
            browser.key("ctrl+Tab")
            browser.wait(f"page {color:06x} {round_}: not on the screen",
                         lambda: screen_has(color, 700, 400, 1, 1), 10)
    check("hidden pages are on the screen again when their tab is shown", True)
    # The page area ends at (241, 791), right of the sidebar and above the card's margin.
    check("the page's bottom corners are round", screen_has(COLORS[0], 700, 790, 1, 1)
          and not screen_has(COLORS[0], 241, 790, 1, 1))


def dropdown(browser: Browser, site: Site) -> None:
    area = (450, 250, 300, 200)  # around the <select> and its list

    def shown(*colors: int) -> bool:
        return all(screen_has(color, *area) for color in colors)

    def opened() -> None:
        xdotool("mousemove", "600", "265", "click", "1")
        browser.wait("the list is not on the screen", lambda: shown(0x3070A0), 10)

    browser.wait("the page is not on the screen", lambda: shown(0x205060), 60)
    opened()
    for color in (0x205060, 0x206050, 0x205060):
        browser.wait("the page stands still under the list", lambda: shown(color), 10)
        if not shown(0x3070A0):
            raise CheckError("the page is painted over the list")
    check("the list stays over a page that changes", True)
    browser.key("Escape")
    browser.wait("the closed list is still on the screen", lambda: not shown(0x3070A0), 10)
    opened()
    browser.key("ctrl+Tab")
    browser.wait("the other tab is not on the screen", lambda: not shown(0x3070A0), 10)
    browser.key("ctrl+Tab")
    browser.wait("the page is not back", lambda: shown(0x205060), 10)
    time.sleep(1)
    check("the list is gone when its tab comes back", not shown(0x3070A0))
    opened()
    xdotool("key", "Down", "Return")
    browser.wait("nothing was chosen", lambda: site.count("/chosen?two"), 10)
    browser.wait("the list stays after a choice", lambda: not shown(0x3070A0), 10)
    check("the list goes away with Escape and with a choice", True)


def keys(browser: Browser, site: Site) -> None:
    def pressed(key: str, page: str, start: str) -> None:
        site.hits.clear()
        browser.key(key)
        browser.wait(f"{key}: no {start}{page}", lambda: site.count(start + page), 10)

    browser.wait("the page never opened", lambda: site.count("/loaded?first"), 60)
    browser.wait("the page is not on the screen", lambda: site.count("/beat/keys?1.00"))
    time.sleep(1)
    xdotool("mousemove", "760", "400", "click", "1")
    for key in ("F5", "ctrl+r", "ctrl+shift+r", "ctrl+F5"):
        pressed(key, "?first", "/loaded")
    check("F5 and Ctrl+R load the page again", True)
    for key, zoom in (("ctrl+plus", "1.10"), ("ctrl+KP_Add", "1.25"), ("ctrl+minus", "1.10"),
                      ("ctrl+0", "1.00")):
        pressed(key, zoom, "/beat/keys?")
    check("Ctrl with plus, minus and 0 zooms the page", True)
    browser.key("ctrl+l")
    xdotool("type", f"127.0.0.1:{site.server_address[1]}/keys?second")
    pressed("Return", "?second", "/loaded")
    time.sleep(1)
    xdotool("mousemove", "760", "400", "click", "1")
    for key, target in (("alt+Left", "/keys?first"), ("alt+Right", "/keys?second")):
        browser.key(key)
        browser.wait(f"{key}: not at {target}",
                     lambda: browser.space()["tabs"][0]["url"].endswith(target), 10)
    check("Alt+Left and Alt+Right go back and forward", True)
    browser.key("ctrl+Tab")
    browser.wait("the second page never opened", lambda: site.count("/loaded?use"))
    time.sleep(1)
    xdotool("mousemove", "760", "400", "click", "1")
    site.hits.clear()
    for key in ("F5", "ctrl+r", "ctrl+plus"):
        browser.key(key)
    browser.wait("the page did not get the keys", lambda: site.count("/pressed") >= 3, 10)
    time.sleep(1)
    check("a page may use these keys itself",
          not site.count("/loaded") and not site.count("/beat/keys?1.1"))


def link(browser: Browser, site: Site) -> None:
    browser.wait("the page is on screen", lambda: site.count("/beat/plain?visible"))
    # A package as `package.sh` lays it out, whose `suvo` also gets the arguments of this check.
    package = browser.log.parent / "package"
    package.mkdir()
    root = Path(__file__).resolve().parent.parent
    shutil.copy(root / "scripts" / "menu-entry.sh", package)
    shutil.copy(root / "app" / "suvo.svg", package)
    command = shlex.join([os.path.abspath(browser.process.args[0]), *browser.process.args[1:]])
    (package / "suvo").write_text(f'#!/bin/sh\nexec {command} "$@"\n')
    (package / "suvo").chmod(0o755)
    # Without a desktop `xdg-open` reads the entry itself, and fails when the browser does.
    env = {name: value for name, value in browser.env.items()
           if name not in ("XDG_CURRENT_DESKTOP", "DESKTOP_SESSION", "BROWSER")}
    entry = browser.home.parent / "data" / "applications" / "suvo.desktop"

    def run_tool(*command) -> None:
        done = subprocess.run(command, env=env, capture_output=True, text=True, timeout=30)
        if done.returncode:
            print(done.stderr[-500:])
        check(f"{Path(command[0]).name} succeeds", done.returncode == 0)

    run_tool(package / "menu-entry.sh")
    run_tool("xdg-mime", "default", entry.name, "x-scheme-handler/http")
    run_tool("xdg-open", f"http://127.0.0.1:{site.server_address[1]}/color?123456&b=1")
    browser.wait("the link opens in the running window", lambda: site.count("/color?123456&b=1"))
    # The menu of the first tab.
    xdotool("mousemove", "100", "60", "click", "3", "sleep", "0.5")
    run_tool("xdg-open", f"http://127.0.0.1:{site.server_address[1]}/opened")
    browser.wait("the second link never opened", lambda: site.count("/beat/opened?visible"))
    time.sleep(1)
    xdotool("key", "c")
    browser.wait("a link opened under the menu of a tab has no focus", lambda: site.count("/key?c"), 5)
    check("a link has the focus, also after the menu of a tab", True)
    run_tool(package / "menu-entry.sh", "--remove")
    check("the entry is gone", not entry.exists())


# What the question for new versions sends (docs/privacy.md).
VERSION_HEADERS = {"Host", "Connection", "Accept-Language", "User-Agent", "Sec-Fetch-Site",
                   "Sec-Fetch-Mode", "Sec-Fetch-Dest", "Accept-Encoding"}


def version(browser: Browser, site: Site) -> None:
    def switch() -> None:
        # The first control has the focus; "New versions" is the fourth.
        browser.key("ctrl+comma")
        time.sleep(0.5)
        for key in ["Tab", "Tab", "Tab", "space"]:
            xdotool("key", key)
            time.sleep(0.1)
        xdotool("key", "Escape")

    def is_on() -> bool:
        return json.loads(browser.session_file.read_text()).get("newVersions", False)

    browser.wait("the page is on screen", lambda: site.count("/beat/plain?visible"))
    time.sleep(3)
    check("no question while the switch is off", not site.count("/releases"))
    switch()
    browser.wait("the switch is on", is_on)
    browser.wait("the question for new versions", lambda: site.count("/releases"))
    check("one question, without cookies or the version of Suvo",
          site.count("/releases") == 1
          and site.asked.keys() <= VERSION_HEADERS and "uvo" not in str(site.asked))
    stop(browser.process)
    site.hits.clear()
    browser.start(browser.args)
    browser.wait("a question at the start", lambda: site.count("/releases"))
    browser.wait("the page is on screen", lambda: site.count("/beat/plain?visible"))
    switch()
    browser.wait("the switch is off again", lambda: not is_on())
    check("one question there too", site.count("/releases") == 1)


def complete_files(browser: Browser) -> int:
    return sum(f.stat().st_size == FILE_SIZE for f in browser.home.glob("Downloads/*.bin"))


def download(browser: Browser, site: Site) -> None:
    browser.wait("the page never opened", lambda: site.count("/beat/link?visible"), 60)
    browser.click_until("the click never started the download", lambda: site.files)
    # The new tab opened before the request, so a session with this title knows about it.
    site.command = "started"
    browser.wait("the empty tab did not close, or its opener is not the active tab",
                 lambda: browser.title() == "started" and browser.only_tab("/link"))
    site.hits.clear()
    browser.wait("the opener is not on screen", lambda: site.count("/beat/link?visible"))
    check("the empty tab closes and the opener comes back", site.cut == 0)
    site.finish.set()
    browser.wait("the download did not complete", lambda: complete_files(browser) == site.files)
    check("the download completes", site.cut == 0)
    # A third of these downloads got lost once (#157), so one try proves little.
    for _ in range(20):
        before = site.files
        site.hits.clear()
        browser.wait("the opener is not on screen", lambda: site.count("/beat/link?visible"))
        browser.click_until("a click started no download", lambda: site.files > before)
        browser.wait(f"download {site.files} got lost",
                     lambda: complete_files(browser) == site.files)
    check("20 more downloads complete", site.cut == 0)


def spaces(browser: Browser, site: Site) -> None:
    browser.wait("the page never opened", lambda: site.count("/beat/here?first&visible"), 60)
    browser.click_until("the click never started the download", lambda: site.files == 1)
    xdotool("mousemove", "54", "774", "click", "1")  # the second space
    browser.wait("the other space never opened", lambda: site.count("/beat/here?second&visible"))
    browser.click_until("the click never started the other download", lambda: site.files == 2)
    time.sleep(1)  # both report their progress
    site.finish.set()
    browser.wait("a download got lost", lambda: complete_files(browser) == 2)
    check("two downloads at once in two spaces complete", site.cut == 0)


def start_kept_download(browser: Browser, site: Site) -> None:
    browser.wait("the page never opened", lambda: site.count("/beat/opener?visible"), 60)
    browser.click_until("the click never started the download", lambda: site.files)
    site.command = "started"
    browser.wait("the empty tab did not close",
                 lambda: browser.title() == "started" and len(browser.space()["tabs"]) == 2)
    site.hits.clear()
    browser.wait("the page is not kept for its download", lambda: site.count("/beat/kept") > 1)
    check("the page is kept while its download runs", site.cut == 0)


def kept_page_ended(browser: Browser, site: Site, beat: str) -> None:
    browser.wait("the download goes on", lambda: site.cut == site.files)
    time.sleep(1)  # a request already on its way
    site.hits.clear()
    time.sleep(3)  # hidden pages may run a timer only once a second
    check("the kept page and its download end", site.count(beat) == 0)


def navigated(browser: Browser, site: Site) -> None:
    start_kept_download(browser, site)
    site.command = "navigate"
    browser.wait("the opener did not navigate the page", lambda: site.count("/plain"))
    site.command = ""  # navigating again and again would keep the new page from starting
    kept_page_ended(browser, site, "/beat/plain")


def closed(browser: Browser, site: Site) -> None:
    start_kept_download(browser, site)
    browser.key("ctrl+w")
    browser.wait("the opener's tab did not close", lambda: browser.only_tab("/plain"))
    kept_page_ended(browser, site, "/beat/kept")


def collapsed(browser: Browser, site: Site) -> None:
    def report(start: str) -> list[str]:
        """The latest report: the listeners, and the visible elements."""
        return next((h.split("&")[1:] for h in reversed(list(site.hits)) if h.startswith(start)), [])

    browser.wait("the page never opened", lambda: report("/shown?soon"), 60)
    # `lazy` did not load yet: its address led to a blocked one only for another image so far.
    clean = {"missing", "good", "holder", "lazy"}

    def only_clean() -> bool:
        return set(report("/shown?")[1].split(",")) == clean

    try:
        browser.wait("blocked elements stay", only_clean)
    except CheckError as error:
        raise CheckError(f"{error}: {report('/shown?')[1]}") from None
    check("only elements that are not blocked are visible", True)
    browser.wait("the later image was never added", lambda: report("/shown?late"))
    browser.wait("a blocked address is not hidden again later", only_clean)
    check("a blocked address is hidden again later", True)
    check("scripts listened", any(h.startswith("/shown?") and h.split("&")[1] != "0"
                                  for h in list(site.hits)))
    browser.wait("listeners stay", lambda: report("/shown?")[0] == "0")
    check("no listener stays", True)
    check("the shield blocked them", not site.count("/tracker.js"))


def site_off(browser: Browser, site: Site) -> None:
    def enter(text: str, *keys: str) -> None:
        browser.key("ctrl+l")
        time.sleep(1)
        xdotool("type", text)
        time.sleep(1)
        xdotool("key", *keys)
        browser.wait("the page was not loaded", lambda: site.count("/ads") > loads, 20)
        time.sleep(3)

    def turn(way: str) -> None:
        enter(f"turn {way} blocking on", "Down", "Return")  # the first row searches the web

    def go(host: str) -> None:
        enter(f"http://{host}:{site.server_address[1]}/ads", "Return")

    browser.wait("the page never opened", lambda: site.count("/beat/ads"), 60)
    time.sleep(3)
    loads = site.count("/ads")
    check("the page is blocked at first", not site.count("/tracker.js"))
    turn("off")
    check("nothing is blocked on the site, nor in a frame",
          site.count("/tracker.js?page") and site.count("/tracker.js?frame"))
    loads, asked = site.count("/ads"), site.count("/tracker.js")
    go("localhost")
    check("another site opened from there is blocked", site.count("/tracker.js") == asked)
    loads = site.count("/ads")
    go("127.0.0.1")
    check("and back on the first one nothing is", site.count("/tracker.js") >= asked + 2)
    loads, asked = site.count("/ads"), site.count("/tracker.js")
    turn("on")
    check("and all of it again after it is turned on", site.count("/tracker.js") == asked)


def leave(browser: Browser, site: Site) -> None:
    browser.wait("the page never opened", lambda: site.count("/beat/leave?visible"), 60)
    browser.click_until("the click never arrived", lambda: site.count("/asked"))
    time.sleep(1)
    browser.key("Return")
    time.sleep(1)
    # The second dialog offers to allow no more of them: ticks the box, then OK.
    for key in ["shift+Tab", "space", "Tab", "Return"]:
        browser.key(key)
        time.sleep(0.3)
    browser.wait("the dialogs stay open", lambda: site.count("/answered"))
    browser.key("ctrl+l")
    # Another site than 127.0.0.1, which the tab shows as its address before the page is left.
    xdotool("type", f"http://localhost:{site.server_address[1]}/plain")
    browser.key("Return")
    browser.wait("the page still asks", lambda: site.count("/beat/plain"))
    check("a page that may ask no more is left without asking", True)


def origin(browser: Browser, site: Site) -> None:
    browser.wait("the page never opened", lambda: site.count("/beat/origin?visible"), 60)
    browser.click_until("the popup never opened", lambda: site.count("/beat/blank?visible"))
    # The popup's page runs before its tab is there: Ctrl+Tab would find the opener alone.
    browser.wait("the popup's tab is not on screen", lambda: site.count("/beat/origin?hidden"))
    # A slow start can take two clicks, and so open two popups.
    browser.show("/origin")
    time.sleep(1)  # the popup's last requests
    site.hits.clear()
    # Only the popup can match: the tab's own address is 127.0.0.1. The first row is the address.
    browser.key("ctrl+l")
    xdotool("type", "localhost")
    time.sleep(0.5)
    browser.key("Down")
    browser.key("Return")
    browser.wait("the popup is not listed under its opener's origin",
                 lambda: site.count("/beat/blank?visible"))
    check("a popup is listed under the origin of the frame that opened it", True)


def written(browser: Browser, site: Site) -> None:
    browser.wait("the page never opened", lambda: site.count("/beat/writer?visible"), 60)
    browser.click_until("the click never started the download", lambda: site.files)
    site.finish.set()
    browser.wait("the download did not complete", lambda: complete_files(browser) == site.files)
    time.sleep(2)  # the session is saved
    check("the tab its opener wrote into stays", len(browser.space()["tabs"]) == 1 + site.files)


def popup(browser: Browser, site: Site) -> None:
    def open_behind(open_overlay) -> None:
        browser.click_until("the click never arrived", lambda: site.count("/clicked"))
        open_overlay()
        browser.wait("the popup never opened", lambda: site.count("/beat/opened?visible"))
        time.sleep(1)

    browser.wait("the page never opened", lambda: site.count("/beat/late?visible"), 60)
    open_behind(lambda: browser.key("ctrl+l"))
    xdotool("type", "ab")
    time.sleep(1)
    check("a popup takes no key from the command bar", not site.count("/key"))
    browser.key("Escape")
    xdotool("key", "c")
    browser.wait("the popup has no focus after the command bar", lambda: site.count("/key?c"), 5)
    check("the popup gets the focus when the command bar closes", site.count("/key") == 1)
    # The same again, but the popup closes itself behind the command bar.
    site.command = "close"
    browser.wait("the popup did not close", lambda: browser.only_tab("/late"))
    site.command = ""
    site.hits.clear()
    open_behind(lambda: browser.key("ctrl+l"))
    site.command = "close"
    browser.wait("the popup did not close", lambda: browser.only_tab("/late"))
    site.command = ""
    site.hits.clear()
    browser.key("Escape")
    browser.key("F5")
    browser.wait("no shortcut works after the popup closed", lambda: site.count("/late"), 5)
    check("the shortcuts work after a popup closed behind the command bar", True)
    # And once more, but the user goes on typing.
    open_behind(lambda: browser.key("ctrl+l"))
    site.command = "close"
    browser.wait("the popup did not close", lambda: browser.only_tab("/late"))
    xdotool("type", f"127.0.0.1:{site.server_address[1]}/typed")
    browser.key("Return")
    browser.wait("the command bar lost the keys to the closed popup", lambda: site.count("/typed"), 5)
    check("the command bar keeps the keys when the popup closes", True)


def popup_menu(browser: Browser, site: Site) -> None:
    browser.wait("the page never opened", lambda: site.count("/beat/late?visible"), 60)
    browser.click_until("the click never arrived", lambda: site.count("/clicked"))
    # The menu of the only tab, first in the sidebar.
    xdotool("mousemove", "100", "60", "click", "3")
    browser.wait("the popup never opened", lambda: site.count("/beat/opened?visible"))
    time.sleep(1)
    xdotool("key", "a", "Down", "b")
    time.sleep(1)
    check("a popup takes no key from the menu of a tab", not site.count("/key"))
    browser.click_until("a click does not give the popup the keys",
                        lambda: xdotool("key", "c") or site.count("/key?c"))
    check("a click gives the popup the keys", True)


def certificate(browser: Browser, site: Site) -> None:
    area = (250, 10, 1020, 780)
    browser.wait("no warning about the certificate", lambda: screen_has(BACK_COLOR, *area), 60)
    time.sleep(1)
    check("the warning page does not offer enhanced protection",
          screen_has(BACK_COLOR, *area) and not screen_has(ENHANCED_COLOR, *area))
    check("the page behind it did not load", not site.hits)


def late_server(browser: Browser, site: Site) -> None:
    """Starts the server when the browser has shown its error page for a while."""
    # The button "Reload" has the color of "Back to safety", and so has a link on the left, which
    # goes with Chromium's words.
    browser.wait("no error page", lambda: screen_has(BACK_COLOR, 250, 10, 1020, 780), 60)
    time.sleep(1)
    check("the error page is about the server", not screen_has(BACK_COLOR, 250, 10, 600, 780))
    # Chromium tries again after one second and five more, then not for half a minute.
    time.sleep(8)
    site.begin()


def local_server(browser: Browser, site: Site) -> None:
    late_server(browser, site)
    browser.wait("the page did not open", lambda: site.count("/beat/plain"), 10)
    time.sleep(3)
    check("the page opens by itself once its server runs, and only once", site.count("/plain") == 1)


def local_empty(browser: Browser, site: Site) -> None:
    late_server(browser, site)
    browser.wait("the page was not asked for", lambda: site.count("/empty"), 10)
    time.sleep(4)
    check("a page that turns out empty is asked for only once", site.count("/empty") == 1)


def recovered(browser: Browser, site: Site) -> None:
    browser.wait("no notice about the session", notice_shown, 60)
    check("a notice says that something was left out", True)
    browser.wait("the tab did not come back", lambda: site.count("/beat/plain"), 60)
    check("the tab is back, and its page opens", browser.only_tab("/plain?kept"))
    profile = browser.session_file.parent
    marks = json.loads((profile / "bookmarks.json").read_text())
    check("the bookmark is in its own file", [m["id"] for m in marks["space"]] == ["mark"])
    check("the old file is kept", "rocket" in (profile / "session.json.bak").read_text())


def note(browser: Browser, site: Site) -> None:
    profile = browser.session_file.parent
    path, opened = profile / "crash-note.txt", profile.parent / "opened"
    tools = profile.parent / "tools"
    tools.mkdir()
    (tools / "xdg-open").write_text(f'#!/bin/sh\nprintf %s "$1" > {shlex.quote(str(opened))}\n')
    (tools / "xdg-open").chmod(0o755)
    browser.env["PATH"] = f"{tools}:{browser.env['PATH']}"

    def end(signal_: int) -> None:
        browser.process.send_signal(signal_)
        browser.process.wait(30)
        site.hits.clear()
        browser.start(browser.args)

    browser.wait("the page never opened", lambda: site.count("/beat/plain"), 60)
    end(signal.SIGTERM)
    browser.wait("the page did not come back", lambda: site.count("/beat/plain"), 60)
    check("there is no note after an ordinary end", not path.exists())
    end(signal.SIGSEGV)
    browser.wait("no notice after the crash", notice_shown, 60)
    text = path.read_text()
    check("the note says how and where", "signal 11 (SIGSEGV)" in text and "+0x" in text)
    check("and nothing about pages or folders", "127.0.0.1" not in text
          and str(profile.parent) not in text and str(Path(browser.args.binary).resolve().parent) not in text)
    browser.wait("the page did not come back", lambda: site.count("/beat/plain"), 60)
    browser.key("ctrl+l")
    xdotool("type", "crash note")
    time.sleep(0.5)
    # The first row is a search for it.
    xdotool("key", "Down", "Return")
    browser.wait("the note did not open", opened.exists, 10)
    check("the note opens from the command bar", opened.read_text() == str(path))


def crash(browser: Browser, site: Site) -> None:
    browser.wait("the page never opened", lambda: site.count("/beat/plain"), 60)
    check("no notice before the crash", not notice_shown())
    renderers = browser.renderers()
    check(f"found page processes, spare ones included: {len(renderers)}", bool(renderers))
    for pid in renderers:
        os.kill(pid, signal.SIGKILL)
    browser.wait("no notice after the crash", notice_shown, 10)
    check("a killed renderer shows the notice", True)
    site.hits.clear()
    time.sleep(1)
    check("the page is not reloaded on its own", not site.hits)
    xdotool("mousemove", "323", "30", "click", "1")  # the reload button
    browser.wait("a reload did not bring the page back", lambda: site.count("/beat/plain"))
    check("a reload brings the page back", True)
    time.sleep(1)
    xdotool("mousemove", "760", "400", "click", "1")
    for pid in browser.renderers():
        os.kill(pid, signal.SIGKILL)
    time.sleep(1)
    site.hits.clear()
    browser.key("F5")
    browser.wait("F5 did not bring the page back", lambda: site.count("/beat/plain"), 10)
    check("F5 in the crashed page brings it back too", True)


def worker(browser: Browser, site: Site) -> None:
    browser.wait("the service worker never started",
                 lambda: site.count("/allowed.js?worker") > 5, 60)
    check("the space has its own storage",
          any(browser.session_file.parent.glob("space-*")))
    check("the shield blocks a service worker there", not site.count("/tracker.js"))


def dialogs() -> list[str]:
    # Exits 1 when nothing is found.
    return subprocess.run(
        ["xdotool", "search", "--onlyvisible", "--class", "xdg-desktop-portal-gtk"],
        capture_output=True, text=True).stdout.split()


def open_dialog(browser: Browser) -> None:
    browser.click_until("no file dialog opened", dialogs)


def answer_dialog(browser: Browser, file: Path | None) -> None:
    """Chooses `file` in the open dialog, or cancels it."""
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        time.sleep(1)  # the dialog is on screen, but not yet ready for keys
        if not (windows := dialogs()):
            return
        xdotool("windowfocus", windows[-1])
        time.sleep(0.3)
        if file:
            # A first "/" opens the field for a path. While the dialog still loads its folder it
            # can ignore Return: then all of the path is typed again.
            xdotool("key", "ctrl+a", "type", "--delay", "30", str(file))
            time.sleep(0.5)
            xdotool("key", "Return")
        else:
            xdotool("key", "Escape")
        try:
            return browser.wait("the file dialog did not close", lambda: not dialogs(), 5)
        except CheckError:
            if browser.process.poll() is not None:
                raise
    raise CheckError("timed out: the file dialog did not close")


def upload(browser: Browser, site: Site) -> None:
    file = browser.home / "hello.txt"
    file.write_text("HELLO")
    # Chosen for a page that is gone. Not `file`: choosing the same file twice is no change, so
    # the page would not report the second one.
    stale = browser.home / "stale.txt"
    stale.write_text("STALE")

    def got(page: str) -> int:
        return site.hits.count(f"/got?{page}=hello.txt=HELLO")

    browser.wait("the page never opened", lambda: site.count("/ready?first"), 60)
    bus = browser.home / "bus.txt"
    with bus.open("wb") as out:
        monitor = subprocess.Popen(["dbus-monitor", "--session", "member=OpenFile"], stdout=out)
    try:
        browser.wait("dbus-monitor does not listen", lambda: bus.stat().st_size)
        open_dialog(browser)
        answer_dialog(browser, None)
    finally:
        monitor.terminate()
        monitor.wait()
    asked = bus.read_text()
    check("the dialog offers the types of the field, and all files", all(
        f'string "{word}"' in asked for word in ["image/*", "*.[tT][xX][tT]", "All files", "*"]))
    browser.wait("the page was not told", lambda: site.count("/cancelled"))
    check("cancel: the page gets no file", not site.count("/got"))
    open_dialog(browser)
    answer_dialog(browser, file)
    browser.wait("the file did not arrive", lambda: got("first"))
    check("choose: the page gets the file", got("first") == 1)

    open_dialog(browser)
    site.command = "navigate"
    browser.wait("the page did not navigate", lambda: site.count("/ready?after"))
    site.command = ""
    answer_dialog(browser, stale)
    # The next choice arrives after anything the answer to the old page did.
    open_dialog(browser)
    answer_dialog(browser, file)
    browser.wait("the new page cannot get a file", lambda: got("after"))
    check("choose after the page navigated: nothing arrives",
          site.count("/got") == 2 and got("after") == 1)

    site.command = "folder"
    time.sleep(1)
    browser.click_until("no notice about the folder", notice_shown)
    site.command = ""
    check("a field for a folder: a notice, and no dialog", not dialogs() and site.count("/got") == 2)
    browser.wait("the notice stays", lambda: not notice_shown())

    open_dialog(browser)
    browser.key("ctrl+w")
    browser.wait("the tab did not close", lambda: browser.only_tab("/upload?second"))
    answer_dialog(browser, stale)
    browser.wait("the other tab never opened", lambda: site.count("/ready?second"))
    open_dialog(browser)
    answer_dialog(browser, file)
    browser.wait("the other tab cannot get a file", lambda: got("second"))
    check("tab closed while the dialog is open: nothing arrives",
          site.count("/got") == 3 and got("second") == 1)


def framed(browser: Browser, site: Site) -> None:
    stale, file = browser.home / "stale.txt", browser.home / "hello.txt"
    stale.write_text("STALE")
    file.write_text("HELLO")
    browser.wait("the frame never opened", lambda: site.count("/ready?frame"), 60)
    open_dialog(browser)
    site.command = "navigate frame"
    browser.wait("the frame did not navigate", lambda: site.count("/ready?later"))
    site.command = ""
    answer_dialog(browser, stale)
    # The next choice arrives after anything the answer to the old page did.
    open_dialog(browser)
    answer_dialog(browser, file)
    browser.wait("the new page cannot get a file", lambda: site.count("/got?later=hello.txt"))
    check("choose after a frame navigated: nothing arrives", site.count("/got") == 1)


def printed_pages(browser: Browser) -> int:
    """How many pages the PDF has that the print dialog got. No name leads to it any more."""
    for file in Path(f"/proc/{browser.process.pid}/fd").iterdir():
        try:
            if not str(file.readlink()).endswith(" (deleted)") or not file.is_file():
                continue
            with file.open("rb") as pdf:
                data = pdf.read()
        except OSError:
            continue  # closed meanwhile
        if data.startswith(b"%PDF"):
            return len(re.findall(rb"/Type\s*/Page\b", data))
    raise CheckError("the browser holds no deleted PDF")


def printing(browser: Browser, site: Site) -> None:
    def close() -> None:
        answer_dialog(browser, None)
        site.hits.clear()
        browser.wait("the page did not go on", lambda: site.count("/beat/print"))

    browser.wait("the page never opened", lambda: site.count("/beat/print?visible"), 60)
    site.command = "print"
    browser.wait("the page never tried", lambda: site.count("/asked"))
    site.command = ""
    time.sleep(3)
    check("a page does not open the print dialog on its own", not dialogs())
    browser.click_until("a click on the page's button opened no print dialog", dialogs)
    close()
    check("a page prints after a click", True)
    for site.command, pages in [("frame", 3), ("window", 2)]:
        time.sleep(1)
        browser.click_until(f"no print dialog for a {site.command}", dialogs)
        check(f"a page prints a {site.command} of its own", printed_pages(browser) == pages)
        close()
    browser.key("ctrl+p")
    browser.wait("Ctrl+P opened no print dialog", dialogs, 10)
    check("Ctrl+P prints the page", printed_pages(browser) == 1)
    browser.key("ctrl+p")
    time.sleep(2)
    check("a second Ctrl+P opens no second dialog", len(dialogs()) == 1)
    close()
    browser.key("ctrl+l")
    xdotool("type", f"127.0.0.1:{site.server_address[1]}/file.pdf")
    browser.key("Return")
    browser.wait("the PDF never loaded", lambda: site.count("/file.pdf"))
    time.sleep(3)
    browser.key("ctrl+p")
    browser.wait("no print dialog for a PDF", dialogs, 10)
    check("Ctrl+P prints a PDF, not the viewer around it", printed_pages(browser) == 2)
    answer_dialog(browser, None)


def portal_missing() -> str | None:
    """Why there is no file dialog, if so. Asking starts the portal."""
    if not shutil.which("dbus-send"):
        return "dbus-send is not installed"
    asked = subprocess.run(
        ["dbus-send", "--session", "--print-reply", "--dest=org.freedesktop.portal.Desktop",
         "/org/freedesktop/portal/desktop", "org.freedesktop.DBus.Properties.Get",
         "string:org.freedesktop.portal.FileChooser", "string:version"],
        capture_output=True, text=True)
    return asked.stderr.strip() if asked.returncode else None


# The pages each check opens as tabs.
CHECKS = {
    environment: ["/plain"],
    session: ["/ticker"],
    recovered: ["/plain?kept"],
    note: ["/plain"],
    link: ["/plain"],
    version: ["/plain"],
    dropdown: ["/select", "/plain"],
    images: [f"/color?{color:06x}" for color in COLORS],
    keys: ["/keys?first", "/keys?use"],
    download: ["/link"],
    spaces: ["/here?first", "/here?second"],
    navigated: ["/opener", "/plain"],
    closed: ["/opener", "/plain"],
    collapsed: ["/collapsed"],
    site_off: ["/ads"],
    leave: ["/leave"],
    origin: ["/origin"],
    written: ["/writer"],
    popup: ["/late"],
    popup_menu: ["/late"],
    certificate: ["/plain"],
    local_server: ["/plain"],
    local_empty: ["/empty"],
    crash: ["/plain"],
    worker: ["/worker"],
    framed: ["/frame"],
    upload: ["/upload?first", "/upload?second"],
    printing: ["/print"],
}


def run(run_check, args) -> bool:
    """Runs one check with its own server, profile and browser; returns whether it passed."""
    tmp = Path(tempfile.mkdtemp(prefix="suvo-check-browser-"))
    site = Site(tmp / "certificate.pem" if run_check is certificate else None,
                late=run_check in (local_server, local_empty))
    browser = None
    try:
        storage = str(uuid.uuid4()) if run_check in (spaces, worker) else None
        browser = Browser(args, tmp, site, CHECKS[run_check], storage)
        run_check(browser, site)
        return True
    except (CheckError, OSError, LookupError, ValueError, subprocess.CalledProcessError) as error:
        print(f"FAIL  {error!r}" if isinstance(error, (LookupError, ValueError))
              else f"FAIL  {error}")
        if browser:
            print(browser.log.read_text(errors="replace")[-3000:])
        return False
    finally:
        if browser:
            stop(browser.process)
        if site.serving:  # it waits for the end of `serve_forever`
            site.shutdown()
        shutil.rmtree(tmp, ignore_errors=True)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    names = {c.__name__: c for c in CHECKS}
    parser.add_argument("binary", help="path to suvo")
    parser.add_argument("--only", choices=names, action="append", help="run only this check")
    parser.add_argument("--need-portal", action="store_true",
                        help="fail instead of skipping the checks of dialogs without a portal")
    parser.add_argument("extra", nargs="*", help="arguments for the browser (after --)")
    args = parser.parse_args()
    chosen = args.only or names
    needs = {"certificate": "openssl", "link": "xdg-open"}
    for tool in ["xdotool", *(needs[name] for name in chosen if name in needs)]:
        if not shutil.which(tool):
            print(f"FAIL  {tool} is not installed")
            return 1

    failed, skipped = [], []
    for name in chosen:
        print(f"== {name}", flush=True)
        if name in ("framed", "upload", "printing") and (missing := portal_missing()):
            print(f"{'FAIL' if args.need_portal else 'SKIP'}  no file dialog: {missing}")
            (failed if args.need_portal else skipped).append(name)
        elif not run(names[name], args):
            failed.append(name)
    note = f" (skipped: {', '.join(skipped)})" if skipped else ""
    print((f"FAILED: {', '.join(failed)}" if failed else "OK") + note)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
