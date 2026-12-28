#!/usr/bin/env python3
"""Checks unpacked extensions in the real browser (#93, #94), with local pages only.

Run under Xvfb with a built binary (`-noreset`: the checks start the browser several times):

    xvfb-run -a -s "-screen 0 1280x800x24 -noreset" python3 scripts/check_extensions.py \\
        target/debug/suvo -- --no-sandbox

The extension in `scripts/extension` works like React, Vue and Redux DevTools (a content script, a
service worker, a DevTools panel). It tells the local server what it could do:

    everyday     outside Developer mode it does not load, also not with --load-extension
    loaded       its content script runs, in a space with its own storage too
    shield       the shield blocks requests of its service worker and of its DevTools page
    window       a window it opens closes at once and loads nothing
    page         it cannot show its own page in a tab, and sees none of the browser's tabs
    panel        its DevTools panel is there
    removed      after it was removed, the next start is without it
    broken       one that Chromium refuses does not keep the browser from starting

This fails after a CEF update that no longer loads extensions (`--load-extension`, decision 0004).
Exits 1 when a check fails. Arguments after `--` go to the browser (containers running as root need
`--no-sandbox`). Standard library and `xdotool` only; never contacts anything but 127.0.0.1.
"""

import argparse
import json
import shutil
import subprocess
import sys
import tempfile
import time
import uuid
from pathlib import Path

from check_browser import Browser, Site
from check_filter_update import check, xdotool
from check_network import CheckError, stop

EXTENSION = Path(__file__).parent / "extension"


def windows() -> list[str]:
    """The names of the windows on the screen, after the screen itself."""
    found = subprocess.run(["xdotool", "search", "--onlyvisible", "--maxdepth", "1", "--name", ""],
                           capture_output=True, text=True).stdout.split()
    names = [subprocess.run(["xdotool", "getwindowname", window], capture_output=True, text=True)
             .stdout.strip() for window in found[1:]]
    return names


def opened(browser: Browser, site: Site, page: str) -> None:
    browser.wait(f"{page} never opened", lambda: site.count("/beat" + page), 60)


def restart(browser: Browser, args, tmp: Path, change) -> None:
    """Quits, changes the saved session and starts again."""
    stop(browser.process)
    state = json.loads(browser.session_file.read_text())
    change(state)
    browser.session_file.write_text(json.dumps(state))
    browser.site.hits.clear()
    browser.start(args, tmp)


def everyday(args, tmp: Path, extension: Path) -> None:
    site = Site()
    state = {"extensions": [{"folder": str(extension)}]}
    forced = argparse.Namespace(binary=args.binary,
                                extra=[*args.extra, f"--load-extension={extension}"])
    browser = Browser(forced, tmp, site, ["/plain"], None, state)
    try:
        opened(browser, site, "/plain")
        time.sleep(1.5)
        check("everyday: no extension runs outside Developer mode", not site.count("/ext"))
    finally:
        stop(browser.process)


def developer(args, tmp: Path, extension: Path) -> None:
    site = Site()
    state = {"extensions": [{"folder": str(extension)}], "developerMode": True}
    browser = Browser(args, tmp, site, ["/plain", "/ticker"], str(uuid.uuid4()), state)
    try:
        opened(browser, site, "/plain")
        browser.wait("loaded: the content script never ran",
                     lambda: site.count("/ext/content/plain"))
        browser.wait("shield: the service worker's requests never came",
                     lambda: site.count("/allowed.js?extension"))
        check("shield: a request of the extension to a tracker is blocked",
              not site.count("/tracker.js"))
        browser.wait("window: never asked for", lambda: site.count("/ext/windows-asked"))
        time.sleep(1.5)
        check(f"window: only the browser's own is on the screen {windows()}", windows() == ["Suvo"])
        check("window: it loaded nothing and opened no tab",
              not site.count("/window") and len(browser.space()["tabs"]) == 1)
        check("page: the extension sees no tab and no window",
              site.count("/ext/windows-asked/0") == 1)
        check("page: the tab still shows its page",
              browser.space()["tabs"][0]["url"].endswith("/plain"))

        browser.key("ctrl+2")
        opened(browser, site, "/ticker")
        browser.wait("loaded: not in a space with its own storage",
                     lambda: site.count("/ext/content/ticker"))
        check("loaded: the content script runs in both spaces", True)
        xdotool("key", "F12")
        browser.wait("panel: never created", lambda: site.count("/ext/panel"))
        check("panel: DevTools has the extension's panel", True)
        check("shield: a request of its DevTools page to a tracker is blocked",
              not site.count("/tracker.js"))

        restart(browser, args, tmp, lambda state: state.pop("extensions"))
        browser.wait("removed: no page opened", lambda: site.count("/beat"), 60)
        time.sleep(1.5)
        check("removed: the next start is without the extension", not site.count("/ext"))

        # Suvo sees nothing wrong, but Chromium refuses the icon that is missing.
        manifest = extension / "manifest.json"
        broken = json.loads(manifest.read_text()) | {"icons": {"48": "missing.png"}}
        manifest.write_text(json.dumps(broken))
        restart(browser, args, tmp, lambda state: state.update(
            extensions=[{"folder": str(extension)}, {"folder": str(tmp / "gone")}]))
        browser.wait("broken: no page opened", lambda: site.count("/beat"), 60)
        time.sleep(1.5)
        check("broken: Chromium refused it", not site.count("/ext"))
        check(f"broken: the browser starts without a message of Chromium {windows()}",
              windows() == ["Suvo"])
    finally:
        stop(browser.process)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("binary", help="path to suvo")
    parser.add_argument("extra", nargs="*", help="arguments for the browser (after --)")
    args = parser.parse_args()
    if not shutil.which("xdotool"):
        print("FAIL  xdotool is not installed")
        return 1
    failed = False
    for run in (everyday, developer):
        tmp = Path(tempfile.mkdtemp(prefix="check-extensions-"))
        try:
            run(args, tmp, Path(shutil.copytree(EXTENSION, tmp / "extension")))
        except (CheckError, OSError, subprocess.CalledProcessError) as error:
            print(f"FAIL  {error}")
            log = tmp / "stderr.txt"
            if log.exists():
                print(log.read_text(errors="replace")[-3000:])
            failed = True
        finally:
            shutil.rmtree(tmp, ignore_errors=True)
    print("FAILED" if failed else "OK")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
