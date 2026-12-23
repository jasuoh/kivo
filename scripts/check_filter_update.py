#!/usr/bin/env python3
"""Checks "Update filter lists" (#82) in the real browser, against a server on 127.0.0.1.

Run under Xvfb with a built *debug* binary (only those take a local server for the lists):

    xvfb-run -a -s "-screen 0 1280x800x24" python3 scripts/check_filter_update.py \\
        target/debug/kivo -- --no-sandbox

The page it opens and its service worker keep asking for `/ad-probe.js`, which only the served
lists block. The script
starts the browser with a fresh profile, runs the command from the command bar (needs `xdotool`)
and checks: no list is requested before the command; a missing, redirected, cut-off, oversized or
wrong file changes nothing; an update blocks the probe without a restart; it sends and stores no
cookie; a second command while one runs is refused; a failed update keeps the updated lists; after
a restart the updated lists are used and nothing is requested. The network log may name only
loopback hosts.

Exits 1 when a check fails. Arguments after `--` go to the browser (containers running as root
need `--no-sandbox`). Standard library only; never contacts anything but 127.0.0.1.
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

from check_network import CheckError, remote_hosts, stop

PAGE = b"""<!doctype html><title>probe page</title>
<script>setInterval(() => fetch('/ad-probe.js').catch(() => {}), 200);
navigator.serviceWorker.register('/worker.js');
navigator.serviceWorker.ready.then(r => setInterval(() => r.active.postMessage(0), 200));</script>"""
WORKER = b"onmessage = () => fetch('/ad-probe.js?worker').catch(() => {})"
LISTS = ["/easylist.txt", "/easyprivacy.txt", "/filters/filters.txt", "/filters/privacy.txt",
         "/filters/badware.txt"]
GOOD = b"! Title: test list\n/ad-probe.js\n"
# More than the app takes for one file (MAX_FILE_BYTES in app/src/filter_update.rs).
TOO_LARGE = 21 * 1024 * 1024


class Server(http.server.BaseHTTPRequestHandler):
    # How the last list is answered; the four before it are good.
    mode = "good"
    probes = 0
    worker_probes = 0
    listed: list[str] = []
    cookies: list[str] = []
    page_cookies: list[str] = []

    def do_GET(self):
        cookie = self.headers.get("Cookie", "")
        if self.path == "/ad-probe.js":
            Server.probes += 1
            Server.page_cookies.append(cookie)
            self.answer(b"")
        elif self.path == "/ad-probe.js?worker":
            Server.worker_probes += 1
            self.answer(b"")
        elif self.path == "/worker.js":
            self.answer(WORKER, "text/javascript")
        elif self.path in [*LISTS, "/elsewhere.txt"]:
            Server.listed.append(self.path)
            Server.cookies.append(cookie)
            self.answer_list()
        else:
            self.answer(PAGE, "text/html", {"Set-Cookie": "page=1; Path=/"})

    def answer_list(self):
        mode = Server.mode if self.path == LISTS[-1] else "good"
        if mode == "missing":
            self.answer(GOOD, status=404)
        elif mode == "redirect":
            self.answer(b"", status=302, headers={"Location": "/elsewhere.txt"})
        elif mode == "web page":
            self.answer(b"<!doctype html><title>Log in</title>", "text/html")
        elif mode == "cut off":
            self.answer(GOOD, headers={"Content-Length": str(len(GOOD) + 1000)})
            self.close_connection = True
        elif mode == "too large":
            self.answer(GOOD + b"!" * TOO_LARGE)
        else:
            if mode == "slow":
                time.sleep(4)
            self.answer(GOOD, headers={"Set-Cookie": "list=1; Path=/"})

    def answer(self, body, kind="text/plain", headers=None, status=200):
        self.send_response(status)
        all_headers = {"Content-Type": kind, "Content-Length": str(len(body)),
                       "Cache-Control": "no-store"}
        for name, value in (all_headers | (headers or {})).items():
            self.send_header(name, value)
        self.end_headers()
        try:
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError):
            pass  # the browser cancelled: expected for the oversized and the slow file

    def log_message(self, format, *args):
        pass


def wait(what: str, done, timeout: float = 30) -> None:
    deadline = time.monotonic() + timeout
    while not done():
        if time.monotonic() > deadline:
            raise CheckError(f"timed out: {what}")
        time.sleep(0.1)


def check(what: str, ok: bool) -> None:
    if not ok:
        raise CheckError(what)
    print(f"ok    {what}")


def probed(seconds: float = 1.5) -> bool:
    """Whether the page's probe still reaches the server, i.e. is not blocked."""
    time.sleep(0.5)  # a probe already on its way
    before = Server.probes
    time.sleep(seconds)
    return Server.probes > before


def xdotool(*args: str) -> None:
    subprocess.run(["xdotool", *args], check=True)


def command_update(screenshot: Path | None = None) -> None:
    """Runs "Update filter lists": the command bar's second row, below the search."""
    xdotool("key", "ctrl+l")
    time.sleep(0.5)
    xdotool("type", "--delay", "20", "update filter lists")
    time.sleep(0.5)
    xdotool("key", "Down")
    if screenshot:
        shoot(screenshot)
    xdotool("key", "Return")


def shoot(path: Path) -> None:
    time.sleep(0.5)
    subprocess.run(["import", "-window", "root", str(path)], check=True)


class Browser:
    def __init__(self, args, tmp: Path, url: str, name: str):
        self.net_log = tmp / f"net-log-{name}.json"
        self.log = tmp / f"stderr-{name}.txt"
        base = url.rstrip("/")
        env = dict(os.environ, XDG_DATA_HOME=str(tmp / "data"), KIVO_FILTERS_URL=base,
                   DATA_DIR=str(tmp / "no-lists"))
        with self.log.open("wb") as log:
            self.process = subprocess.Popen(
                [args.binary, *([url] if name == "first" else []),
                 f"--log-net-log={self.net_log}", *args.extra],
                env=env, stdout=subprocess.DEVNULL, stderr=log, start_new_session=True)

    def failures(self) -> int:
        return self.log.read_text(errors="replace").count("filter lists not updated")


def pass_onboarding(session: Path) -> None:
    """Accepts the first-run screen, which takes every key until then (#11)."""
    xdotool("key", "Return")
    wait("the first-run screen stayed",
         lambda: session.exists() and "onboarding" not in json.loads(session.read_text()))


def first_run(args, browser: Browser, updated: Path) -> None:
    wait("the page never opened", lambda: Server.probes > 3, 60)
    wait("the service worker never started", lambda: Server.worker_probes > 3, 60)
    pass_onboarding(updated.with_name("session.json"))
    check("no list is requested without the command", not Server.listed)

    for mode in ["missing", "redirect", "web page", "cut off", "too large"]:
        Server.mode, failed = mode, browser.failures()
        command_update()
        wait(f"no failure for {mode}", lambda: browser.failures() > failed)
        check(f"last file {mode}: nothing installed, nothing blocked",
              not updated.exists() and probed(1))
    check("a redirect is not followed", "/elsewhere.txt" not in Server.listed)

    Server.mode = "good"
    shots = args.screenshots
    command_update()
    wait("the update never finished", lambda: (updated / "DATE").exists())
    if shots:
        shoot(shots / "updated.png")
    check("an update blocks without a restart", not probed())
    before = Server.worker_probes
    time.sleep(1.5)
    check("and blocks the requests of a service worker", Server.worker_probes == before)
    names = sorted(p.name for p in updated.iterdir())
    check(f"installed: {' '.join(names)}",
          names == ["COPYING", "CREDITS", "DATE", "easylist.txt", "easyprivacy.txt",
                    "ubo-badware.txt", "ubo-filters.txt", "ubo-privacy.txt"])
    check("the page has a cookie, the list requests sent none",
          "page=1" in Server.page_cookies and not any(Server.cookies))
    check("a cookie set by a list server is not stored",
          not any("list=1" in c for c in Server.page_cookies))

    before = {p.name: (p.stat().st_mtime_ns, p.read_bytes()) for p in updated.iterdir()}
    Server.mode, failed = "missing", browser.failures()
    command_update(shots and shots / "command-bar.png")
    wait("no failure after a good update", lambda: browser.failures() > failed)
    if shots:
        shoot(shots / "failed.png")
    after = {p.name: (p.stat().st_mtime_ns, p.read_bytes()) for p in updated.iterdir()}
    check("a failed update keeps the updated lists", before == after and not probed())

    Server.mode = "slow"
    Server.listed.clear()
    command_update()
    wait("the slow update never started", lambda: LISTS[-1] in Server.listed)
    command_update()
    time.sleep(1)
    check("a second update while one runs is refused", Server.listed == LISTS)


def second_run(browser: Browser, idle: float) -> None:
    Server.listed.clear()
    before = Server.probes + Server.worker_probes
    time.sleep(idle)
    if browser.process.poll() is not None:
        raise CheckError("the browser exited after the restart")
    log = browser.log.read_text(errors="replace")
    check("after a restart the updated lists are used", "updated-filters" in log)
    check("and block from the first request", Server.probes + Server.worker_probes == before)
    check(f"and {idle:.0f} s idle request no list", not Server.listed)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("binary", help="path to a debug build of kivo")
    parser.add_argument("--idle", type=float, default=15, help="seconds to idle after the restart")
    parser.add_argument("--screenshots", type=Path, help="existing folder (needs ImageMagick)")
    parser.add_argument("extra", nargs="*", help="arguments for the browser (after --)")
    args = parser.parse_args()

    tmp = Path(tempfile.mkdtemp(prefix="kivo-filter-update-"))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_address[1]}/"
    browsers = []
    try:
        for name in ["first", "second"]:
            browser = Browser(args, tmp, url, name)
            browsers.append(browser)
            if name == "first":
                first_run(args, browser, tmp / "data" / "kivo" / "updated-filters")
            else:
                second_run(browser, args.idle)
            stop(browser.process)
            hosts = remote_hosts(browser.net_log, own=url)
            check(f"{name} run: only loopback hosts in the network log {hosts or ''}", not hosts)
    except (CheckError, OSError, subprocess.CalledProcessError) as error:
        print(f"FAIL  {error}", file=sys.stderr)
        for browser in browsers:
            print(browser.log.read_text(errors="replace")[-3000:], file=sys.stderr)
        return 1
    finally:
        for browser in browsers:
            stop(browser.process)
        server.shutdown()
        shutil.rmtree(tmp, ignore_errors=True)
    print("OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
