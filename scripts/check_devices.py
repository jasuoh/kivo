#!/usr/bin/env python3
"""Checks camera and microphone (#150) in the real browser, with Chromium's fake devices.

Run under Xvfb with a built binary (needs `xdotool`):

    xvfb-run -a -s "-screen 0 1280x800x24" python3 scripts/check_devices.py \\
        target/debug/suvo -- --no-sandbox

Two servers on 127.0.0.1 are two sites. The script answers the prompt like a user and checks: Block
and Escape refuse, and the page cannot ask again until it is reloaded; Allow gives picture and sound,
which a call to itself carries; a remembered answer needs no prompt and is in the session file; a
frame of another site, the screen and the location are refused without a prompt; a page gets the names
of the devices only once it may use them (#173); and a page in the background keeps its camera and is
not discarded.

Exits 1 when a check fails. Arguments after `--` go to the browser (containers running as root need
`--no-sandbox`). Standard library only; never contacts anything but 127.0.0.1.
"""

import argparse
import http.server
import json
import os
import shutil
import socketserver
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
from pathlib import Path

from check_browser import NOTICE_COLOR, screen_has
from check_filter_update import check, shoot, wait, xdotool
from check_network import CheckError, stop

# The prompt's ground: `overlay` in crates/chrome/themes/default.toml.
PROMPT_COLOR = 0xFFFFFF

SCRIPT = """
const say = (what, value = '') => fetch('/say/' + what + '/' + encodeURIComponent(value));
const ask = (what, promise) => promise.then(() => say(what, 'yes'), e => say(what, e.name || e.code));
const both = {audio: true, video: true};
const fields = list => JSON.stringify(list.map(d => [d.kind, d.label, d.deviceId, d.groupId]));
const names = async (what, media = navigator.mediaDevices) => say(what, fields(await media.enumerateDevices()));
"""
FRAME = f"<!doctype html><script>{SCRIPT} names('frame-names'); ask('frame', navigator.mediaDevices.getUserMedia(both))</script>"
# Keys tell the page what to do: the script needs no places in it. It is not white like the prompt.
PAGE = f"""<!doctype html><title>devices</title><body bgcolor=#ccddee><script>{SCRIPT}
let stream;
const call = async () => {{
  const settings = {{iceServers: [{{urls: STUN}}]}};
  const [a, b] = [new RTCPeerConnection(settings), new RTCPeerConnection(settings)];
  a.onicecandidate = e => b.addIceCandidate(e.candidate);
  b.onicecandidate = e => a.addIceCandidate(e.candidate);
  const kinds = [];
  b.ontrack = e => kinds.push(e.track.kind);
  for (const track of stream.getTracks()) a.addTrack(track, stream);
  await a.setLocalDescription(); await b.setRemoteDescription(a.localDescription);
  await b.setLocalDescription(); await a.setRemoteDescription(b.localDescription);
  for (let i = 0; i < 50; i++) {{
    let frames = 0;
    (await b.getStats()).forEach(s => {{ if (s.kind == 'video' && s.framesDecoded) frames = s.framesDecoded }});
    if (frames) return say('call', kinds.sort().join());
    await new Promise(r => setTimeout(r, 200));
  }}
  say('call', a.iceConnectionState);
}};
const act = {{
  a: () => ask('both', navigator.mediaDevices.getUserMedia(both).then(s => stream = s)),
  c: call,
  d: () => stream.getTracks().forEach(t => t.stop()),
  f: () => {{
    const frame = document.createElement('iframe');
    frame.allow = 'camera; microphone';
    frame.src = OTHER + '/frame';
    document.body.append(frame);
  }},
  // The names, also the ways around a wrapped method: a new document's own copy of it, and a look at
  // the list before the wrapper has it.
  n: () => names('names'),
  i: () => {{
    const frame = document.createElement('iframe');
    document.body.append(frame);
    names('names', frame.contentWindow.navigator.mediaDevices);
  }},
  t: async () => {{
    let seen = [];
    Object.defineProperty(Array.prototype, 'then', {{configurable: true, get() {{
      if (this[0] instanceof MediaDeviceInfo) seen = [...this];
    }}}});
    const list = await navigator.mediaDevices.enumerateDevices();
    delete Array.prototype.then;
    say('names', fields(seen.length ? seen : list));
  }},
  // A frame without scripts, whose methods this page can call; and one made with an almost full stack.
  o: () => {{
    const frame = document.createElement('iframe');
    frame.sandbox = 'allow-same-origin';
    document.body.append(frame);
    const media = frame.contentWindow.navigator.mediaDevices;
    media.enumerateDevices ? names('names', media) : say('names', 'none');
  }},
  k: () => {{
    const found = [];
    const dig = () => {{
      try {{ dig() }} catch {{}}
      if (found.length > 40) return;
      try {{
        const frame = document.createElement('iframe');
        document.body.append(frame);
        found.push(frame.contentWindow.navigator.mediaDevices);
      }} catch {{}}
    }};
    dig();
    Promise.all(found.map(m => m.enumerateDevices ? m.enumerateDevices() : [])).then(
      lists => say('deep', fields(lists.flat().filter(d => d.label || d.deviceId || d.groupId))));
  }},
  m: () => ask('both', navigator.mediaDevices.getUserMedia({{audio: true}}).then(s => stream = s)),
  g: () => ask('location', new Promise((yes, no) => navigator.geolocation.getCurrentPosition(yes, no))),
  r: () => location.reload(),
  s: () => ask('screen', navigator.mediaDevices.getDisplayMedia()),
}};
onkeydown = e => {{ say('key', e.key); act[e.key]?.() }};
setInterval(() => stream && say('live', stream.getTracks().map(t => t.readyState)), 300);
say('ready');
</script>"""


class Server(http.server.BaseHTTPRequestHandler):
    said: list[tuple[str, str]] = []
    other = ""
    stun = ""

    def do_GET(self):
        parts = self.path.split("/")
        if parts[1] == "say":
            Server.said.append((parts[2], urllib.parse.unquote(parts[3])))
            return self.answer("")
        if parts[1] == "frame":
            return self.answer(FRAME)
        return self.answer(PAGE.replace("OTHER", json.dumps(Server.other)).replace("STUN", json.dumps(Server.stun)))

    def answer(self, body):
        self.send_response(200)
        for name, value in {"Content-Type": "text/html", "Content-Length": str(len(body.encode())),
                            "Cache-Control": "no-store"}.items():
            self.send_header(name, value)
        self.end_headers()
        try:
            self.wfile.write(body.encode())
        except (BrokenPipeError, ConnectionResetError):
            pass

    def log_message(self, format, *args):
        pass


class Stun(socketserver.BaseRequestHandler):
    """Tells who asks which address it has (RFC 5389). Suvo gives a page no local address, so even a
    call to itself needs this."""

    def handle(self):
        data, socket = self.request
        if data[:2] != b"\x00\x01":
            return
        host, port = self.client_address
        cookie = data[4:8]
        plain = port.to_bytes(2, "big") + bytes(map(int, host.split(".")))
        hidden = bytes(a ^ b for a, b in zip(plain, cookie[:2] + cookie))
        answer = b"\x00\x20\x00\x08\x00\x01" + hidden
        socket.sendto(b"\x01\x01" + len(answer).to_bytes(2, "big") + data[4:20] + answer,
                      self.client_address)


def said(what: str) -> list[str]:
    return [value for w, value in list(Server.said) if w == what]


def key(name: str, pause: float = 0.3) -> None:
    xdotool("key", name)
    time.sleep(pause)


def answered(what: str, name: str) -> str:
    """The page's answer after the key `name`, which no prompt may hold back."""
    before = len(said(what))
    key(name)
    wait(f"no answer about {what}", lambda: len(said(what)) > before)
    return said(what)[-1]



def named(listed: str) -> set[str]:
    """The kinds of device in a page's list that say more than that they exist."""
    devices = json.loads(listed)
    kinds = [kind for kind, *_ in devices]
    if not {"audioinput", "videoinput"} <= set(kinds):
        raise CheckError(f"the list lacks a kind of device: {listed}")
    return {kind for kind, *rest in devices if any(rest) or kinds.count(kind) > 1}


def prompt_bottom() -> int:
    """Where the prompt ends on the screen, 0 without one. Its left edge has no text."""
    top = y = 80
    while screen_has(PROMPT_COLOR, 556, y, 2, 1):
        y += 1
    return y if y > top else 0


def prompt(shown: bool) -> int:
    wait(f"the prompt is {'not ' if shown else ''}there", lambda: bool(prompt_bottom()) == shown)
    # Its buttons wait for 750 ms.
    time.sleep(1 if shown else 0.2)
    return prompt_bottom()


def click(x: int, y: int) -> None:
    xdotool("mousemove", str(x), str(y))
    time.sleep(0.2)
    xdotool("click", "1")
    time.sleep(0.3)


def answer(button: str, remember: bool = False, ask: str = "a") -> str:
    """Asks with the key `ask` (camera and microphone) and answers the prompt; what the page gets."""
    before = len(said("both"))
    key(ask)
    bottom = prompt(True)
    if remember:
        click(572, bottom - 73)
    if button == "Escape":
        # It needs the focus in the prompt.
        click(572, bottom - 73)
        key("Escape")
    else:
        click({"Block": 841, "Allow": 917}[button], bottom - 33)
    wait(f"the page got no answer after {button}", lambda: len(said("both")) > before)
    prompt(False)
    return said("both")[-1]


def reload() -> None:
    ready = len(said("ready"))
    key("r")
    wait("the page did not load again", lambda: len(said("ready")) > ready)
    time.sleep(1)


def in_use(compact: bool = False) -> bool:
    """Whether the chrome shows a red dot: in the sidebar, or over the page in compact mode."""
    area = (1000, 700, 270, 85) if compact else (5, 600, 225, 150)
    return screen_has(NOTICE_COLOR, *area)


def run(url: str, session: Path, log: Path, shots: Path | None) -> None:
    def shot(name: str) -> None:
        if shots:
            shoot(shots / f"devices-{name}.png")

    wait("the page never opened", lambda: said("ready"), 60)
    time.sleep(2)
    click(700, 600)

    for what, name, no in [("screen", "s", "NotAllowedError"), ("location", "g", "1")]:
        check(f"{what}: refused", answered(what, name) == no and not prompt_bottom())
    key("f")
    wait("no answer to the frame", lambda: said("frame"))
    check("a frame of another site is refused", said("frame") == ["NotAllowedError"]
          and not prompt_bottom())

    wait("no names from the frame", lambda: said("frame-names"))
    check("nor does it get names of devices", not named(said("frame-names")[0]))
    for how, name in [("", "n"), (" through a new document", "i"), (" through a changed array", "t")]:
        check(f"no names of devices{how}", not named(answered("names", name)))
    check("no list in a frame without scripts", answered("names", "o") == "none")

    check("Block refuses", answer("Block") == "NotAllowedError")
    check("the page cannot ask again", answered("both", "a") == "NotAllowedError"
          and not prompt_bottom())
    check("and still gets no names", not named(answered("names", "n")))
    reload()
    check("Escape refuses", answer("Escape") == "NotAllowedError")
    reload()
    key("a")
    click(572, prompt(True) - 73)
    key("ctrl+Tab", 1)
    key("ctrl+Tab", 1)
    check("another tab takes the focus from the prompt, and the page has it again",
          answered("key", "x") == "x")
    reload()
    prompt(False)
    check("nothing is in use", not in_use())
    if shots:
        key("a")
        prompt(True)
        shot("prompt")
        reload()
        prompt(False)
    check("Allow allows", answer("Allow") == "yes")
    wait("the chrome does not show that the devices are in use", in_use)
    shot("in-use")
    check("and does not ask again", answered("both", "a") == "yes" and not prompt_bottom())
    check("the page gets the names now",
          {"audioinput", "videoinput"} <= named(answered("names", "n")))
    check("a call carries picture and sound", answered("call", "c") == "audio,video")

    ready = len(said("ready"))
    key("ctrl+Tab", 4)
    live = len(said("live"))
    time.sleep(3)
    check("a page in the background keeps them, and the chrome shows it",
          len(said("live")) > live and said("live")[-1] == "live,live" and in_use())
    key("ctrl+Tab", 1)
    check("it was not discarded", len(said("ready")) == ready)
    key("ctrl+s", 1)
    wait("compact mode does not show it", lambda: in_use(compact=True))
    shot("compact")
    key("ctrl+s", 1)
    reload()
    wait("the notice stays after a reload", lambda: not in_use())
    check("the notice goes with the page", True)

    check("the names go with the page too", not named(answered("names", "n")))
    check("the microphone alone", answer("Allow", ask="m") == "yes")
    check("gives no names of cameras", "audioinput" in (got := named(answered("names", "n")))
          and "videoinput" not in got)
    reload()

    check("a remembered answer counts", answer("Allow", remember=True) == "yes")
    reload()
    check("also after a reload, without a prompt",
          answered("both", "a") == "yes" and not prompt_bottom())
    key("d")
    wait("the notice stays after the page stopped", lambda: not in_use())
    wait("the session file does not have it", lambda: json.loads(session.read_text()).get(
        "siteDevices") == [{"origin": url, "allowed": {"camera": True, "microphone": True},
                            "blocked": {}}])
    key("k")
    # The page answers, or it was ended before it could.
    wait("a full stack: no answer, and the page was not ended", lambda: said("deep")
         or "cannot hide the names of devices" in log.read_text(errors="replace"))
    check("no names of devices with a full stack", said("deep") in ([], ["[]"]))
    if shots:
        key("ctrl+comma", 1)
        shot("settings")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("binary", help="path to suvo")
    parser.add_argument("--screenshots", type=Path, help="existing folder (needs ImageMagick)")
    parser.add_argument("extra", nargs="*", help="arguments for the browser (after --)")
    args = parser.parse_args()

    tmp = Path(tempfile.mkdtemp(prefix="suvo-devices-"))
    servers = [http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server) for _ in range(2)]
    stun = socketserver.ThreadingUDPServer(("127.0.0.1", 0), Stun)
    Server.stun = f"stun:127.0.0.1:{stun.server_address[1]}"
    for server in [*servers, stun]:
        threading.Thread(target=server.serve_forever, daemon=True).start()
    url, Server.other = (f"http://127.0.0.1:{s.server_address[1]}" for s in servers)
    log = tmp / "stderr.txt"
    browser = None
    try:
        profile = tmp / "data" / "suvo"
        profile.mkdir(parents=True)
        tabs = [{"id": i, "url": u, "title": "", "favicon": None, "loading": False}
                for i, u in [("page", f"{url}/"), ("empty", "about:blank")]]
        space = {"id": "s", "name": "Home", "color": "#4f9d8a", "icon": "home", "pinned": [],
                 "tabs": tabs, "activeTabId": "page", "split": None}
        session = profile / "session.json"
        session.write_text(json.dumps(
            {"activeSpaceId": "s", "compact": False, "spaces": [space],
             "shield": {"enabled": True, "blockedOnActiveTab": 0}}))
        env = dict(os.environ, XDG_DATA_HOME=str(tmp / "data"), SUVO_DISCARD_AFTER_SECS="1")
        with log.open("wb") as stderr:
            browser = subprocess.Popen(
                [args.binary, "--use-fake-device-for-media-stream", *args.extra], env=env,
                stdout=stderr, stderr=stderr, start_new_session=True)
        run(url, session, log, args.screenshots)
        if browser.poll() is not None:
            raise CheckError(f"the browser exited with {browser.returncode}")
    except (CheckError, OSError, subprocess.SubprocessError) as error:
        print(f"FAIL  {error}", file=sys.stderr)
        print(f"said: {Server.said[-30:]}", file=sys.stderr)
        if args.screenshots:
            shoot(args.screenshots / "failed-devices.png")
        print(log.read_text(errors="replace")[-3000:], file=sys.stderr)
        return 1
    finally:
        if browser:
            stop(browser)
        for server in [*servers, stun]:
            server.shutdown()
        shutil.rmtree(tmp, ignore_errors=True)
    print("OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
