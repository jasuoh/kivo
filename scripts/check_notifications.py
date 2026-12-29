#!/usr/bin/env python3
"""Checks notifications of pages (#150) in the real browser.

Run under Xvfb on a session bus of its own, with a built binary (needs `xdotool`, xdg-desktop-portal
with its GTK backend, and python3-dbus and python3-gi for `notification_daemon.py`, the desktop here):

    xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session -- python3 \\
        scripts/check_notifications.py target/debug/suvo -- --no-sandbox

The script answers the prompt like a user and checks: a site an older version refused can ask again;
Escape refuses until the page is reloaded, however often; Block counts for good, until the site is removed in the
settings; Allow hands the page's notifications to the desktop, also from a tab in the background,
which is not discarded; a click on one shows its tab, unless the page prevents that or made the click up; "Settings" in a notification leaves no window of Chromium open; and a page has
no push messages, which would come through Google.

Exits 1 when a check fails. Arguments after `--` go to the browser (containers running as root need
`--no-sandbox`). Never contacts anything but 127.0.0.1.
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

import check_devices
from check_devices import Server, answered, click, key, prompt, prompt_bottom, reload, said
from check_filter_update import check, shoot, wait, xdotool
from check_network import CheckError, stop

check_devices.PAGE = """<!doctype html><title>notifications</title><body bgcolor=#ccddee><script>
const say = (what, value = '') => fetch('/say/' + what + '/' + encodeURIComponent(value));
document.onvisibilitychange = () => say('visibility', document.visibilityState);
// In two seconds, when the tab is in the background.
const later = (title, listen) => setTimeout(() => {
  const shown = new Notification(title);
  listen(shown);
  shown.addEventListener('click', e => say('clicked', title + ' ' + e.isTrusted));
}, 2000);
const act = {
  c: () => later('Click', () => {}),
  d: () => later('Click prevented', shown => shown.onclick = e => e.preventDefault()),
  o: () => later('Click opens', shown => shown.onclick = () => window.open('/opened')),
  f: () => later('Fake', shown => setTimeout(() => {
    shown.dispatchEvent(new Event('click'));
    shown.onclick?.(new Event('click'));
  }, 500)),
  h: () => say('push', 'PushManager' in window || 'pushManager' in ServiceWorkerRegistration.prototype),
  n: () => { say('asking'); Notification.requestPermission().then(p => say('asked', p)) },
  p: () => say('permission', Notification.permission),
  r: () => location.reload(),
  s: () => new Notification('Settings'),
  t: () => setInterval(() => new Notification('Tick ' + document.hidden, {body: 'from the page'}), 1000),
};
onkeydown = e => act[e.key]?.();
say('ready');
</script>"""


def answer(button: str, shot=None) -> str:
    """Asks for notifications and answers the prompt; what the page gets."""
    before = len(said("asked"))
    key("n")
    bottom = prompt(True)
    if shot:
        shot("prompt")
    if button == "Escape":
        # It needs the focus in the prompt.
        xdotool("mousemove", "841", str(bottom - 33), "mousedown", "1", "mousemove", "841",
                str(bottom - 80), "mouseup", "1")
        key("Escape")
    else:
        click({"Block": 841, "Allow": 917}[button], bottom - 33)
    wait(f"the page got no answer after {button}", lambda: len(said("asked")) > before)
    prompt(False)
    return said("asked")[-1]


def windows() -> list[str]:
    found = subprocess.run(["xdotool", "search", "--name", "Chromium$"], capture_output=True, text=True)
    return found.stdout.split()


def python_with(module: str) -> str:
    """A Python that has the module: the packages belong to the system's own."""
    for python in [sys.executable, "/usr/bin/python3", "/usr/bin/python3.12"]:
        if shutil.which(python) and not subprocess.run(
                [python, "-c", f"import {module}"], capture_output=True).returncode:
            return python
    raise CheckError(f"no Python has {module}")


def run(session: Path, bus: Path, log: Path, shots: Path | None) -> None:
    def shot(name: str) -> None:
        if shots:
            shoot(shots / f"notifications-{name}.png")

    def saved() -> list:
        return json.loads(session.read_text()).get("siteDevices", [])

    wait("the page never opened", lambda: said("ready"), 60)
    time.sleep(2)
    click(700, 600)
    check("a page has no push messages", answered("push", "h") == "false")
    check("a site refused by an older version can ask", answered("permission", "p") == "default")

    check("Escape refuses", answer("Escape", shot) == "default")
    click(700, 600)
    check("the page cannot ask again", answered("asked", "n") == "default" and not prompt_bottom())
    # Chromium blocks a site for days after the third refusal without an answer.
    for _ in range(3):
        answered("asked", "n")
    reload()
    for _ in range(3):
        answer("Escape")
        click(700, 600)
        reload()
    for _ in range(5):
        key("n")
        prompt(True)
        reload()
        prompt(False)
    check("but after a reload, however often it was refused", True)
    check("Block refuses", answer("Block") == "denied")
    reload()
    check("also after a reload, without a prompt",
          answered("asked", "n") == "denied" and not prompt_bottom())
    wait("the session file does not have it", lambda: [s["notifications"] for s in saved()] == [False])

    key("ctrl+comma", 1)
    shot("settings")
    # Mode, search engine, appearance, security updates, new versions, blocking, "Remove"; then back
    # to the page.
    xdotool("key", "Tab", "Tab", "Tab", "Tab", "Tab", "Tab", "Return")
    time.sleep(1)
    key("Escape", 1)
    wait("the session file keeps the site", lambda: not saved())
    check("removed in the settings, it can ask again", answered("permission", "p") == "default")
    check("Allow allows", answer("Allow") == "granted")
    wait("the session file does not have it", lambda: [s["notifications"] for s in saved()] == [True])

    ready = len(said("ready"))
    key("t")
    wait("the desktop got no notification", lambda: "Tick false" in bus.read_text())
    check("the desktop gets the page's notifications", True)
    key("ctrl+Tab", 4)
    bus_size = bus.stat().st_size
    wait("a page in the background shows none",
         lambda: "Tick true" in bus.read_text()[bus_size:])
    key("ctrl+Tab", 1)
    check("also from a tab in the background, which is not discarded", len(said("ready")) == ready)

    for name, title in [("d", "Click prevented true"), ("f", "Fake false")]:
        key(name)
        key("ctrl+Tab")
        wait("the notification was not clicked", lambda: title in said("clicked"))
        time.sleep(1.5)
        check(f"the tab stays in the background: {title}", said("visibility")[-1] == "hidden")
        key("ctrl+Tab", 1)
    key("c")
    key("ctrl+Tab")
    wait("the page was not told of the click", lambda: "Click true" in said("clicked"))
    wait("a click on a notification does not show its tab",
         lambda: said("visibility")[-1] == "visible")
    check("a click on a notification shows its tab", True)
    key("p", 1)
    check("and the page has the keyboard", said("permission")[-1] == "granted")
    key("o")
    key("ctrl+Tab")
    wait("the page opened no tab", lambda: len(said("ready")) > ready)
    time.sleep(2)
    active = json.loads(session.read_text())["spaces"][0]["activeTabId"]
    check("a tab that the page opens for the click stays in front", active not in ("page", "empty"))
    key("ctrl+w", 1.5)
    if json.loads(session.read_text())["spaces"][0]["activeTabId"] != "page":
        key("ctrl+Tab", 1)
    for keys, name in [("ctrl+comma", "the settings"), ("ctrl+l", "the command bar")]:
        clicks, answers = len(said("clicked")), len(said("permission"))
        key("c")
        key(keys)
        wait("the notification was not clicked", lambda: len(said("clicked")) > clicks)
        time.sleep(1)
        key("p", 1)
        check(f"a click on a notification closes {name}", len(said("permission")) > answers)

    key("s")
    wait("the button was not pressed", lambda: "pressed settings" in bus.read_text())
    wait("Chromium did not open its window: is it closed another way now?",
         lambda: "a window of Chromium closed" in log.read_text(errors="replace"))
    time.sleep(1)
    check('"Settings" in a notification leaves no window open', not windows())


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("binary", help="path to suvo")
    parser.add_argument("--screenshots", type=Path, help="existing folder (needs ImageMagick)")
    parser.add_argument("extra", nargs="*", help="arguments for the browser (after --)")
    args = parser.parse_args()

    tmp = Path(tempfile.mkdtemp(prefix="suvo-notifications-"))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_address[1]}"
    log, bus = tmp / "stderr.txt", tmp / "bus.txt"
    browser = monitor = None
    try:
        profile = tmp / "data" / "suvo"
        (profile / "Default").mkdir(parents=True)
        # 2 is "block".
        (profile / "Default" / "Preferences").write_text(json.dumps({"profile": {"content_settings": {
            "exceptions": {"notifications": {f"{url},*": {"setting": 2}}}}}}))
        tabs = [{"id": i, "url": u, "title": "", "favicon": None, "loading": False}
                for i, u in [("page", f"{url}/"), ("empty", "about:blank")]]
        space = {"id": "s", "name": "Home", "color": "#4f9d8a", "icon": "home", "pinned": [],
                 "tabs": tabs, "activeTabId": "page", "split": None}
        session = profile / "session.json"
        session.write_text(json.dumps(
            {"activeSpaceId": "s", "compact": False, "spaces": [space],
             "shield": {"enabled": True, "blockedOnActiveTab": 0}}))
        with bus.open("wb") as out:
            monitor = subprocess.Popen(
                [python_with("dbus, gi._gi"), str(Path(__file__).with_name("notification_daemon.py"))],
                stdout=out)
        wait("the desktop does not start", lambda: "ready" in bus.read_text())
        env = dict(os.environ, XDG_DATA_HOME=str(tmp / "data"), SUVO_DISCARD_AFTER_SECS="1")
        with log.open("wb") as stderr:
            browser = subprocess.Popen([args.binary, *args.extra], env=env, stdout=stderr,
                                       stderr=stderr, start_new_session=True)
        run(session, bus, log, args.screenshots)
        if browser.poll() is not None:
            raise CheckError(f"the browser exited with {browser.returncode}")
    except (CheckError, OSError, subprocess.SubprocessError) as error:
        print(f"FAIL  {error}", file=sys.stderr)
        print(f"said: {Server.said[-30:]}", file=sys.stderr)
        if args.screenshots:
            shoot(args.screenshots / "failed-notifications.png")
        print(log.read_text(errors="replace")[-3000:], file=sys.stderr)
        return 1
    finally:
        if browser:
            stop(browser)
        if monitor:
            monitor.terminate()
        server.shutdown()
        shutil.rmtree(tmp, ignore_errors=True)
    print("OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
