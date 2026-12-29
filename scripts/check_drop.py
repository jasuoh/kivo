#!/usr/bin/env python3
"""Checks files dropped into a page (#144) in the real browser.

Run under Xvfb with a built binary (needs `xdotool`, and python3-xlib for `drag_source.py`, which
plays the file manager):

    xvfb-run -a -s "-screen 0 1280x800x24" python3 scripts/check_drop.py \\
        target/debug/suvo -- --no-sandbox

A page on 127.0.0.1 has a drop area on its left half only. The script drags files over it and checks:
the page learns no name before the drop, and then gets exactly those files; a drag that leaves gives
it nothing, nor one whose tab is hidden; a drop right after the start, or after a key press, works
(only the very first drag of a browser may need a moment more); files dropped beside the area do not
leave the page; the page gets no lasting access to them; a folder, or more files than the list holds,
are refused with a notice; files that arrive after the drop are not handed over by a later click or release; and
a button that was down while its tab was hidden neither costs a drop nor its own release.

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
from check_browser import NOTICE_COLOR, screen_has
from check_devices import Server, key, said
from check_filter_update import check, shoot, wait, xdotool
from check_network import CheckError, stop
from check_notifications import python_with

check_devices.PAGE = """<!doctype html><title>drop</title>
<style>body { margin: 0 } div { position: fixed; inset: 0 50% 0 0; background: #cde }</style>
<div>Drop here</div><script>
const say = (what, value = '') => fetch('/say/' + what + '/' + encodeURIComponent(value));
const area = document.querySelector('div');
const seen = d => JSON.stringify([[...d.types], d.files.length, [...d.items].map(i => i.kind)]);
area.ondragenter = e => say('enter', seen(e.dataTransfer));
area.ondragover = e => { e.preventDefault(); e.dataTransfer.dropEffect = 'move' };
area.ondragleave = () => say('leave');
area.ondrop = async e => {
  e.preventDefault();
  const handle = e.dataTransfer.items[0].getAsFileSystemHandle;
  const files = [...e.dataTransfer.files];
  const read = await Promise.all(files.map(async f => [f.name, await f.text()]));
  say('drop', JSON.stringify([read, typeof handle]));
};
onmousemove = e => e.buttons && say('pressed');
oncontextmenu = e => e.preventDefault();
onmouseup = () => say('released');
say('ready');
</script>"""

AREA, BESIDE, SIDEBAR = (400, 400), (1000, 400), (100, 500)


class Drag:
    """Files of a file manager under the pointer."""

    def __init__(self, *uris: str):
        self.source = subprocess.Popen(
            [python_with("Xlib"), str(Path(__file__).with_name("drag_source.py")), *uris],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

    def __call__(self, command: str, *place: int) -> None:
        self.source.stdin.write(" ".join([command, *map(str, place)]) + "\n")
        self.source.stdin.flush()
        if self.source.stdout.readline() != "done\n":
            raise CheckError(f"the drag failed: {command}")

    def onto(self, place: tuple[int, int], end: str = "drop") -> None:
        self("move", *place)
        self("move", place[0] + 5, place[1])
        self(end)
        self.end()

    def end(self) -> None:
        self.source.stdin.close()
        self.source.wait(5)


def notice() -> bool:
    return screen_has(NOTICE_COLOR, 250, 600, 1020, 190)


def run(files: Path, shots: Path | None) -> None:
    wait("the page never opened", lambda: said("ready"), 60)
    time.sleep(2)
    a, b = files / "a b.txt", files / "\u00e4.txt"
    a.write_text("one")
    b.write_text("two")
    both = [a.as_uri(), b.as_uri()]
    # GPUI tells apart whether the last input came from the keyboard or the mouse.
    key("x")

    drag = Drag(*both)
    drag("move", *SIDEBAR)
    check("a drag over the sidebar is not the page's", not said("enter"))
    drag("move", *AREA)
    wait("the page does not see the drag", lambda: said("enter"))
    check("the page learns only that there are files", json.loads(said("enter")[0]) ==
          [["Files"], 0, ["file", "file"]])
    drag("move", *SIDEBAR)
    wait("the page does not see the drag leave", lambda: said("leave"))
    drag("move", *AREA)
    wait("the page does not see the drag again", lambda: len(said("enter")) == 2)
    key("ctrl+Tab")
    wait("the page of a hidden tab does not see the drag end", lambda: len(said("leave")) == 2)
    key("ctrl+shift+Tab")
    time.sleep(1)
    drag("move", *AREA)
    wait("the page of a tab shown again does not see the drag", lambda: len(said("enter")) == 3)
    drag("leave")
    wait("the page does not see the drag end", lambda: len(said("leave")) == 3)
    drag.end()
    check("a drag that leaves drops nothing", not said("drop"))

    key("x")
    Drag(*both).onto(AREA)
    wait("the page got no files", lambda: said("drop"))
    got, handle = json.loads(said("drop")[0])
    check("the page gets exactly the dropped files", got == [["a b.txt", "one"], ["\u00e4.txt", "two"]])
    check("and no lasting access to them", handle == "undefined")
    check("and no mouse button pressed meanwhile", not said("pressed"))

    for count in range(2, 12):
        drag = Drag(both[0])
        drag("flick", *AREA)
        drag.end()
        wait(f"flick {count - 1} got lost", lambda: len(said("drop")) == count)
    check("ten drops right after the start of the drag arrive", True)

    Drag(both[0]).onto(BESIDE)
    time.sleep(2)
    if shots:
        shoot(shots / "drop-beside.png")
    Drag(both[1]).onto(AREA)
    wait("the page is gone after a drop beside the area", lambda: len(said("drop")) == 12)
    check("a drop beside the area does nothing", len(said("ready")) == 1 and not notice())

    for what, uris in [("a folder", [both[0], files.as_uri()]), ("a list that is cut", both[:1] * 200)]:
        Drag(*uris).onto(AREA)
        wait(f"no notice about {what}", notice)
        if shots:
            shoot(shots / f"drop-{what.split()[1]}.png")
        check(f"{what} is refused with a notice", len(said("drop")) == 12)
        wait("the notice stays", lambda: not notice(), 20)

    Drag("https://example.com/").onto(AREA)
    time.sleep(1)
    check("a link is not a file: no notice", len(said("drop")) == 12 and not notice())

    # The pointer moves before the next click, or not.
    for steps in (["mousemove", "390", "400", "click", "1"],
                  ["mousedown", "1", "mousemove", "390", "400", "mouseup", "1"],
                  ["click", "2"], ["mousedown", "3", "mousemove", "390", "400", "mouseup", "3"]):
        drag = Drag(both[0])
        drag("late", *AREA)
        drag.end()
        before = len(said("released"))
        xdotool(*steps)
        wait("the page does not see the click", lambda: len(said("released")) > before)
        time.sleep(1)
        check("files that arrive after the drop are not given to a later click", len(said("drop")) == 12)
        # GPUI 0.3 misses the drag after such a one.
        Drag(both[0]).onto(SIDEBAR)

    # The button goes down outside the page before the list arrives, and comes up over the page.
    drag = Drag(both[0])
    drag("later", *SIDEBAR)
    xdotool("mousemove", "100", "505", "mousedown", "1")
    time.sleep(0.5)
    drag("list")
    drag.end()
    xdotool("mousemove", "390", "400", "mousemove", *map(str, AREA), "mouseup", "1")
    time.sleep(1)
    check("nor to a release over the page of a button pressed outside it", len(said("drop")) == 12)
    Drag(both[0]).onto(SIDEBAR)

    pressed, released = len(said("pressed")), len(said("released"))
    xdotool("mousemove", "500", "400", "mousedown", "1", "mousemove", "450", "400")
    wait("the page does not see a button pressed in it", lambda: len(said("pressed")) > pressed)
    pressed = len(said("pressed"))
    xdotool("mousemove", *map(str, SIDEBAR))
    wait("the page does not see the pointer outside", lambda: len(said("pressed")) > pressed)
    xdotool("mouseup", "1")
    wait("the page does not see the release outside", lambda: len(said("released")) > released)
    check("a press in the page is followed outside until its release", True)

    released = len(said("released"))
    xdotool("mousemove", *map(str, AREA), "mousedown", "1")
    time.sleep(0.5)
    key("ctrl+Tab")
    time.sleep(1)
    key("ctrl+shift+Tab")
    time.sleep(1)
    xdotool("mouseup", "1")
    wait("the page does not see the release after its tab was hidden",
         lambda: len(said("released")) > released)
    check("a button held while its tab was hidden comes up in the page", True)

    # The release goes to the other tab, and the pointer does not move over the browser after it.
    xdotool("mousemove", *map(str, AREA), "mousedown", "1")
    time.sleep(0.5)
    key("ctrl+Tab")
    time.sleep(1)
    xdotool("mouseup", "1")
    key("ctrl+shift+Tab")
    time.sleep(1)
    before = len(said("drop"))
    Drag(both[0]).onto(AREA)
    wait("a drop is lost after a button came up over another tab", lambda: len(said("drop")) > before)
    check("a button that came up over another tab does not cost a drop", True)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("binary", help="path to suvo")
    parser.add_argument("--screenshots", type=Path, help="existing folder (needs ImageMagick)")
    parser.add_argument("extra", nargs="*", help="arguments for the browser (after --)")
    args = parser.parse_args()

    tmp = Path(tempfile.mkdtemp(prefix="suvo-drop-"))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    log = tmp / "stderr.txt"
    browser = None
    try:
        profile = tmp / "data" / "suvo"
        profile.mkdir(parents=True)
        tab = {"id": "page", "url": f"http://127.0.0.1:{server.server_address[1]}/", "title": "",
               "favicon": None, "loading": False}
        space = {"id": "s", "name": "Home", "color": "#4f9d8a", "icon": "home", "pinned": [],
                 "tabs": [tab, dict(tab, id="other", url="about:blank")], "activeTabId": "page", "split": None}
        (profile / "session.json").write_text(json.dumps(
            {"activeSpaceId": "s", "compact": False, "spaces": [space],
             "shield": {"enabled": True, "blockedOnActiveTab": 0}}))
        files = tmp / "files"
        files.mkdir()
        with log.open("wb") as stderr:
            browser = subprocess.Popen(
                [args.binary, *args.extra], env=dict(os.environ, XDG_DATA_HOME=str(tmp / "data")),
                stdout=stderr, stderr=stderr, start_new_session=True)
        run(files, args.screenshots)
        if browser.poll() is not None:
            raise CheckError(f"the browser exited with {browser.returncode}")
    except (CheckError, OSError, subprocess.SubprocessError) as error:
        print(f"FAIL  {error}", file=sys.stderr)
        print(f"said: {Server.said[-30:]}", file=sys.stderr)
        if args.screenshots:
            shoot(args.screenshots / "failed-drop.png")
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
