#!/usr/bin/env python3
"""Startup time and memory of the browser (#66), with local pages only.

Run under Xvfb, with the packaged binary (scripts/package.sh) or a release build:

    xvfb-run -a -s "-screen 0 1280x800x24 -noreset" python3 scripts/measure.py target/package/kivo/kivo

For each tab count (default 1 and 20) the script starts the browser twice, each time with a
fresh, temporary profile past the first-run screen: "cold" compiles the shield's filter lists
into the profile's `shield.dat`, "warm" gets the `shield.dat` of the cold start (and nothing else), as on every
later start. `DATA_DIR` is dropped from the environment, so the lists are the ones the binary
finds by itself (the package's `kivo/filters/`); the table says whether any were loaded.
Each start opens that many pages, each from its own local HTTP server on 127.0.0.N (a separate
site per tab, as with real browsing; the browser loads only http(s) URLs). Tabs from the command line
load only when shown, so the script then shows every tab once (Ctrl+Tab, needs `xdotool`) and
returns to the first. It reports:

- first paint: seconds from start until the page's colour shows on the X screen (polled);
- RSS and PSS, summed over the browser process and all its children (renderers, GPU, utility),
  after the browser has idled for --settle seconds. RSS counts shared pages once per process,
  PSS splits them; PSS is the honest total.

With --discard-after N, every tab count gets a third, warm start with the browser's discard
threshold set to N seconds (`KIVO_DISCARD_AFTER_SECS`): after the tabs were shown it waits
until every hidden tab has been discarded (N seconds plus one check period) and then measures.

Arguments after `--` go to the browser (containers running as root need `-- --no-sandbox`).
Needs Pillow >= 12.1 (`PIL.ImageGrab`, `Image.get_flattened_data`) for the screen polling.
"""

import argparse
import functools
import http.server
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

from PIL import ImageGrab

# A colour no chrome element uses: when enough of the screen has it, a page has painted.
PAGE_RGB = (255, 0, 255)
PAGE = "<!doctype html><title>{n}</title><body style='margin:0;background:#ff00ff'>tab {n}</body>"
# A profile past the first-run screen, which would cover the pages and take every key.
SESSION = {
    "activeSpaceId": "home",
    "compact": False,
    "spaces": [{"id": "home", "name": "Home", "color": "#4f9d8a", "icon": "home", "pinned": [],
                "tabs": [], "activeTabId": None, "split": None}],
    "shield": {"enabled": True, "blockedOnActiveTab": 0},
}


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, format, *args):
        pass


def descendants(root: int) -> list[int]:
    children: dict[int, list[int]] = {}
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            stat = (entry / "stat").read_text()
        except OSError:
            continue
        # The command name may contain spaces and parentheses: the ppid follows the last ')'.
        ppid = int(stat.rsplit(")", 1)[1].split()[1])
        children.setdefault(ppid, []).append(int(entry.name))
    found, todo = [], [root]
    while todo:
        pid = todo.pop()
        found.append(pid)
        todo.extend(children.get(pid, []))
    return found


def memory_kib(pids: list[int]) -> tuple[int, int]:
    rss = pss = 0
    for pid in pids:
        try:
            for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
                if line.startswith("Rss:"):
                    rss += int(line.split()[1])
                elif line.startswith("Pss:"):
                    pss += int(line.split()[1])
        except OSError:
            pass  # exited in between
    return rss, pss


def stop(browser: subprocess.Popen) -> None:
    """Ends the browser and every process of its group, also when the main process is gone."""
    if browser.poll() is None:
        browser.terminate()
        try:
            browser.wait(10)
        except subprocess.TimeoutExpired:
            pass
    try:
        os.killpg(browser.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass  # nothing left
    browser.wait()


def page_painted() -> bool:
    image = ImageGrab.grab(xdisplay=None).convert("RGB").resize((160, 100))
    hits = sum(1 for pixel in image.get_flattened_data() if pixel == PAGE_RGB)
    return hits > 160 * 100 // 10


def measure(
    binary: str,
    tabs: int,
    settle: float,
    timeout: float,
    extra: list[str],
    shield: Path,
    warm: bool,
    discard: int | None = None,
) -> dict:
    """One start. A cold one leaves its compiled lists (`shield.dat` and its stamp, if any lists
    were found) in `shield`, a `warm` one starts with them. `discard`: the discard
    threshold in seconds; the memory is read once every hidden tab is discarded."""
    with tempfile.TemporaryDirectory(prefix="browser-measure-") as tmp:
        for n in range(1, tabs + 1):
            Path(tmp, f"tab-{n}.html").write_text(PAGE.format(n=n))
        handler = functools.partial(QuietHandler, directory=tmp)
        servers, pages = [], []
        for n in range(1, tabs + 1):
            server = http.server.ThreadingHTTPServer((f"127.0.0.{n + 1}", 0), handler)
            threading.Thread(target=server.serve_forever, daemon=True).start()
            servers.append(server)
            pages.append(f"http://127.0.0.{n + 1}:{server.server_address[1]}/tab-{n}.html")
        data = Path(tmp, "data")
        for cached in shield.rglob("*"):
            if cached.is_file():
                target = data / cached.relative_to(shield)
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(cached, target)
        (data / "kivo").mkdir(parents=True, exist_ok=True)
        (data / "kivo" / "session.json").write_text(json.dumps(SESSION))
        env = dict(os.environ, XDG_DATA_HOME=str(data))
        env.pop("DATA_DIR", None)  # lists only from where the binary finds them itself
        # Without --discard-after, the browser's default (600 s) never triggers in a run.
        env.pop("KIVO_DISCARD_AFTER_SECS", None)
        if discard is not None:
            env["KIVO_DISCARD_AFTER_SECS"] = str(discard)
        log = Path(tmp, "stderr.log")
        start = time.monotonic()
        with log.open("w") as stderr:  # the browser keeps its own copy of the descriptor
            browser = subprocess.Popen(
                [binary, *pages, *extra],
                env=env,
                stdout=subprocess.DEVNULL,
                stderr=stderr,
                start_new_session=True,
            )
        try:
            first_paint = None
            while time.monotonic() - start < timeout and browser.poll() is None:
                if page_painted():
                    first_paint = time.monotonic() - start
                    break
                time.sleep(0.02)
            if browser.poll() is not None:
                sys.exit(f"browser exited with {browser.returncode} before the first paint")
            for _ in range(tabs if tabs > 1 else 0):
                subprocess.run(["xdotool", "key", "ctrl+Tab"], check=True)
                time.sleep(0.5)
            time.sleep(settle)
            if discard is not None:
                # The browser checks every threshold (1 to 30 s): one more period discards all.
                time.sleep(discard + min(max(discard, 1), 30))
            pids = descendants(browser.pid)
            rss, pss = memory_kib(pids)
        finally:
            stop(browser)
            for server in servers:
                server.shutdown()
        lists = "no filter lists" not in log.read_text()
        if not warm:
            for cached in data.rglob("shield.dat*"):
                target = shield / cached.relative_to(data)
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(cached, target)
    return {
        "tabs": tabs,
        "start": "warm" if warm else "cold",
        "lists": lists,
        "first_paint": first_paint,
        "processes": len(pids),
        "rss": rss,
        "pss": pss,
    }


def main() -> None:
    args, extra = sys.argv[1:], []
    if "--" in args:
        at = args.index("--")
        args, extra = args[:at], args[at + 1 :]
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("binary", help="kivo executable")
    parser.add_argument("--tabs", type=int, nargs="+", default=[1, 20])
    parser.add_argument("--settle", type=float, default=10.0, help="idle seconds before memory")
    parser.add_argument("--timeout", type=float, default=60.0, help="seconds to wait for a paint")
    parser.add_argument(
        "--discard-after",
        type=int,
        metavar="N",
        help="also measure a warm start with hidden tabs discarded after N seconds",
    )
    opts = parser.parse_args(args)
    if opts.discard_after is not None and opts.discard_after < 1:
        parser.error("--discard-after must be at least 1 (0 turns discarding off)")
    if not os.environ.get("DISPLAY"):
        sys.exit("no DISPLAY: run under xvfb-run (see the docstring)")

    runs = [None, None] if opts.discard_after is None else [None, None, opts.discard_after]
    print(
        "| Tabs | Start | Filter lists | Hidden tabs | First paint | Processes "
        "| RSS sum | PSS sum |"
    )
    print("|---|---|---|---|---|---|---|---|")
    for tabs in opts.tabs:
        with tempfile.TemporaryDirectory(prefix="kivo-shield-") as shield:
            for n, discard in enumerate(runs):  # cold, warm, then warm with discarding
                r = measure(
                    opts.binary,
                    tabs,
                    opts.settle,
                    opts.timeout,
                    extra,
                    Path(shield),
                    n > 0,
                    discard,
                )
                paint = "none" if r["first_paint"] is None else f"{r['first_paint']:.2f} s"
                lists = "loaded" if r["lists"] else "none (blocks nothing)"
                hidden = "loaded" if discard is None else f"discarded after {discard} s"
                print(
                    f"| {tabs} | {r['start']} | {lists} | {hidden} | {paint} "
                    f"| {r['processes']} | {r['rss'] / 1024:.0f} MB | {r['pss'] / 1024:.0f} MB |",
                    flush=True,
                )


if __name__ == "__main__":
    main()
