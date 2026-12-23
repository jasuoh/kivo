#!/usr/bin/env python3
"""Checks the sign-in prompt for HTTP authentication (#142) in the real browser.

Run under Xvfb with a built binary (needs `xdotool`):

    xvfb-run -a -s "-screen 0 1280x800x24" python3 scripts/check_sign_in.py \\
        target/debug/kivo -- --no-sandbox

Two servers on 127.0.0.1 answer 401 until the right user name and password arrive. The script types
into the prompt like a user and checks at the servers: a wrong password asks again, the right one
loads the page (Basic, Digest, and a request the page itself makes); Escape shows the server's own
401 page; a frame, an image and a request of another origin get no prompt; leaving the page cancels
the prompt, but the page left behind cannot; keys meant for the prompt never reach a page, a popup or
another page's prompt, also when a page ends the prompt while the user types; a space with its own
logins asks again; and nothing the user typed is in the profile or in what the browser printed.

Exits 1 when a check fails. Arguments after `--` go to the browser (containers running as root
need `--no-sandbox`). Standard library only; never contacts anything but 127.0.0.1.
"""

import argparse
import base64
import hashlib
import http.server
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

from check_filter_update import check, shoot, wait, xdotool
from check_network import CheckError, session, stop

USER, PASSWORD, WRONG = "kivo-user", "kivo-secret", "kivo-wrong"
BASIC = {f"Basic {base64.b64encode(f'{USER}:{p}'.encode()).decode()}": p for p in [PASSWORD, WRONG]}


def md5(text: str) -> str:
    return hashlib.md5(text.encode()).hexdigest()


def page(name: str, more: str = "") -> bytes:
    """A page that tells the server when it is on screen."""
    return (f"<!doctype html><title>{name}</title><h1>{name}</h1>"
            f"<script>fetch('/seen/{name}')</script>{more}").encode()


class Server(http.server.BaseHTTPRequestHandler):
    """`/<area>/...` needs a sign-in, one realm per area; `/open/...` does not."""
    # (path, password sent, or "" without one), in order, for both servers.
    asked: list[tuple[str, str]] = []
    seen: set[str] = set()
    other = ""

    def do_GET(self):
        area = self.path.split("/")[1]
        if area == "seen":
            Server.seen.add(self.path.split("/")[2])
            return self.answer(200, b"")
        if self.path == "/open/embeds":
            # As the page of one site with parts of another.
            return self.answer(200, page("embeds", f"""<iframe src="{Server.other}/frame/x"></iframe>
<img src="{Server.other}/image/x" onerror="fetch('/seen/image-failed')">
<script>fetch('{Server.other}/request/x', {{credentials: 'include'}})
  .catch(() => fetch('/seen/request-failed'))</script>"""))
        if self.path == "/open/fetch":
            return self.answer(200, page("fetch", """<script>fetch('/api/x')
  .then(r => fetch('/seen/api-' + r.status))</script>"""))
        if self.path == "/open/rewrites":
            # Runs on behind the prompt of the page that is loading.
            return self.answer(200, page("rewrites", """<script>let n = 0;
onkeydown = () => fetch('/seen/keys-behind');
setInterval(() => history.replaceState(null, '', '/open/rewrites?' + ++n), 300)</script>"""))
        if self.path.startswith("/open/leaves"):
            # Goes to the page that asks and, while the user types there, somewhere else.
            name = self.path.removeprefix("/open/")
            return self.answer(200, page(name, f"""<script>
onkeydown = () => fetch('/seen/keys-behind');
setTimeout(() => location = '{Server.other}/taken/{name}', 1000);
setTimeout(() => location = '/hang/{name}', 6000)</script>"""))
        if self.path.startswith("/open/opens"):
            # Closes its popup while the user types there, with a sign-in of its own waiting.
            name = self.path.removeprefix("/open/")
            leave = f"w.location = '{Server.other}/hang/x'" if name == "opens-left" else ""
            return self.answer(200, page(name, f"""<script>
onkeydown = () => fetch('/seen/keys-behind');
onclick = () => {{
  let w = open('{Server.other}/popup/{name}');
  setTimeout(() => fetch('/own/{name}'), 1500);
  setTimeout(() => {{ {leave} }}, 4000);
  setTimeout(() => w.close(), 5000);
  setInterval(() => w.closed && fetch('/seen/closed-{name}'), 200);
}}</script>"""))
        if self.path == "/open/covers":
            return self.answer(200, page("covers", """<script>
onclick = () => {
  fetch('/covered/x')
  setTimeout(() => { fetch('/seen/covering'); open('/open/popped') }, 3000)
}</script>"""))
        if self.path == "/open/popped":
            return self.answer(200, page(
                "popped", "<script>onkeydown = () => fetch('/seen/keys-behind')</script>"))
        if area == "hang":
            Server.seen.add(self.path)
            time.sleep(30)
            return None
        if area in ["open", "favicon.ico"]:
            return self.answer(200, page(self.path.split("/")[-1]))
        password = self.password(area)
        Server.asked.append((self.path, password))
        if password == PASSWORD:
            return self.answer(200, page(f"in-{area}"))
        scheme = (f'Digest realm="{area}", nonce="abc", qop="auth"' if area == "digest"
                  else f'Basic realm="{area}"')
        return self.answer(401, page(f"refused-{area}"), {"WWW-Authenticate": scheme})

    def password(self, area: str) -> str:
        sent = self.headers.get("Authorization", "")
        if not sent.startswith("Digest "):
            return BASIC.get(sent, sent)
        d = {k: a or b for k, a, b in re.findall(r'(\w+)=(?:"([^"]*)"|([^,\s]+))', sent)}
        for password in [PASSWORD, WRONG]:
            who, what = md5(f"{USER}:{area}:{password}"), md5(f"GET:{self.path}")
            if d["response"] == md5(f"{who}:{d['nonce']}:{d['nc']}:{d['cnonce']}:{d['qop']}:{what}"):
                return password
        return sent

    def answer(self, status, body, headers=None):
        self.send_response(status)
        for name, value in ({"Content-Type": "text/html", "Content-Length": str(len(body)),
                             "Cache-Control": "no-store"} | (headers or {})).items():
            self.send_header(name, value)
        self.end_headers()
        try:
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def log_message(self, format, *args):
        pass


def asked(path: str) -> list[str]:
    return [password for p, password in Server.asked if p == path]


def go(url: str) -> None:
    xdotool("key", "ctrl+l")
    time.sleep(0.5)
    xdotool("type", "--delay", "20", url)
    time.sleep(0.5)
    xdotool("key", "Return")


def sign_in(path: str, times: int, password: str) -> None:
    """Waits until the server refused `path` for the `times`-th time, then fills in the prompt."""
    wait(f"{path} was not requested", lambda: len(asked(path)) >= times)
    time.sleep(2)  # the prompt appears
    xdotool("type", "--delay", "20", USER)
    xdotool("key", "Return")  # goes on to the password
    xdotool("type", "--delay", "20", password)
    xdotool("key", "Return")
    wait(f"no answer for {path}", lambda: len(asked(path)) > times)


def type_for(seconds: float, *more: str) -> None:
    """Types into a prompt that has just been asked for, and goes on whatever happens to it."""
    # Until it is on screen the page rightly has the keys.
    time.sleep(1.5)
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        xdotool("key", "q", *more)
        time.sleep(0.1)


def run(url: str, shots: Path | None) -> None:
    wait("the first page never opened", lambda: "start" in Server.seen, 60)
    time.sleep(2)

    go(f"{url}/basic/x")
    sign_in("/basic/x", 1, WRONG)
    if shots:
        time.sleep(1.5)
        shoot(shots / "sign-in.png")
    sign_in("/basic/x", 2, PASSWORD)
    wait("the page did not load", lambda: "in-basic" in Server.seen)
    check("Basic: a wrong password asks again, the right one loads the page",
          asked("/basic/x") == ["", WRONG, PASSWORD])

    go(f"{url}/digest/x")
    sign_in("/digest/x", 1, PASSWORD)
    wait("the page did not load", lambda: "in-digest" in Server.seen)
    check("Digest: the right password loads the page", asked("/digest/x") == ["", PASSWORD])

    go(f"{url}/open/fetch")
    sign_in("/api/x", 1, PASSWORD)
    wait("the request did not succeed", lambda: "api-200" in Server.seen)
    check("a request of the page to its own server can sign in", True)

    go(f"{url}/cancel/x")
    wait("/cancel/x was not requested", lambda: asked("/cancel/x"))
    time.sleep(2)
    check("the server's 401 page waits for the answer", "refused-cancel" not in Server.seen)
    xdotool("key", "Escape")
    wait("the 401 page did not show", lambda: "refused-cancel" in Server.seen)
    check("Escape shows the server's 401 page", asked("/cancel/x") == [""])

    go(f"{url}/open/embeds")
    wait("another origin's parts were not refused",
         lambda: {"refused-frame", "image-failed", "request-failed"} <= Server.seen)
    check("a frame, an image and a request of another origin get no prompt", True)

    go(f"{url}/leave/x")
    wait("/leave/x was not requested", lambda: asked("/leave/x"))
    time.sleep(2)
    go(f"{url}/open/after")
    wait("the prompt kept the tab", lambda: "after" in Server.seen)
    time.sleep(1)
    xdotool("type", "--delay", "20", USER)
    xdotool("key", "Return")
    time.sleep(1)
    check("leaving the page cancels the prompt", asked("/leave/x") == [""])

    # A page of another origin than the one that asks.
    go(f"{Server.other}/open/rewrites")
    wait("the rewriting page never opened", lambda: "rewrites" in Server.seen)
    go(f"{url}/behind/x")
    wait("/behind/x was not requested", lambda: asked("/behind/x"))
    time.sleep(2)
    Server.seen.discard("keys-behind")
    # Out of the prompt backwards, and forwards from the sidebar: once around everything.
    xdotool("key", "shift+Tab")
    xdotool("type", "q")
    xdotool("mousemove", "100", "500", "click", "1")
    for _ in range(25):
        xdotool("key", "Tab")
        time.sleep(0.15)
        xdotool("type", "q")
    # Escape proves that Tab came as far as the page's place, where the prompt has the focus.
    xdotool("key", "Escape")
    wait("Tab never came back to the prompt", lambda: "refused-behind" in Server.seen)
    check("Tab never leads to the page behind the prompt",
          "keys-behind" not in Server.seen and asked("/behind/x") == [""])

    # Tab goes on to the password. In compact mode the page is the only other place for it.
    for name, tab in [("leaves", "shift+Tab"), ("leaves-compact", "Tab")]:
        if name == "leaves-compact":
            xdotool("key", "ctrl+s")
        go(f"{url}/open/{name}")
        wait(f"/taken/{name} was not requested", lambda: asked(f"/taken/{name}"))
        type_for(6, tab)
        check(f"a page that takes the prompt away does not get the keys ({name})",
              f"/hang/{name}" in Server.seen and "keys-behind" not in Server.seen)
    xdotool("key", "ctrl+s")

    # The second one takes the popup's prompt away before it closes the popup.
    for name in ["opens", "opens-left"]:
        go(f"{url}/open/{name}")
        wait("the opening page never opened", lambda: name in Server.seen)
        time.sleep(1)
        xdotool("mousemove", "640", "400", "click", "1")
        wait(f"/popup/{name} was not requested", lambda: asked(f"/popup/{name}"))
        type_for(6)
        # Would send the opener's own sign-in, if that had the focus.
        xdotool("key", "Return", "Return")
        time.sleep(1)
        check(f"nor does one that closes its popup, nor its own prompt ({name})",
              f"closed-{name}" in Server.seen and "keys-behind" not in Server.seen
              and asked(f"/own/{name}") == [""])

    go(f"{url}/open/covers")
    wait("the covering page never opened", lambda: "covers" in Server.seen)
    time.sleep(1)
    xdotool("mousemove", "640", "400", "click", "1")
    wait("/covered/x was not requested", lambda: asked("/covered/x"))
    type_for(5)
    check("nor does a popup that would cover the prompt",
          "covering" in Server.seen and "keys-behind" not in Server.seen)

    go(f"{url}/switch/x")
    sign_in("/switch/x", 1, WRONG)
    check("the page left behind cannot take the prompt away", asked("/switch/x") == ["", WRONG])

    # The prompt, asked again, has the focus when its tab is hidden.
    time.sleep(2)
    before = len(asked("/basic/x"))
    xdotool("key", "ctrl+2")
    wait("the other space did not load", lambda: len(asked("/basic/x")) > before)
    check("a space with its own logins has to sign in itself", asked("/basic/x")[before] == "")
    sign_in("/basic/x", before + 1, PASSWORD)
    check("and can", asked("/basic/x")[-1] == PASSWORD)


def leaks(folder: Path) -> list[str]:
    """The files that hold something typed into a prompt, as UTF-8, UTF-16 or Base64."""
    words = [w.encode(code) for w in [USER, PASSWORD, WRONG] for code in ["utf-8", "utf-16-le"]]
    words += [header.split()[1].encode() for header in BASIC]
    return [str(f.relative_to(folder)) for f in folder.rglob("*")
            if f.is_file() and any(w in f.read_bytes() for w in words)]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("binary", help="path to kivo")
    parser.add_argument("--screenshots", type=Path, help="existing folder (needs ImageMagick)")
    parser.add_argument("extra", nargs="*", help="arguments for the browser (after --)")
    args = parser.parse_args()

    tmp = Path(tempfile.mkdtemp(prefix="kivo-sign-in-"))
    servers = [http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server) for _ in range(2)]
    for server in servers:
        threading.Thread(target=server.serve_forever, daemon=True).start()
    url, Server.other = (f"http://127.0.0.1:{s.server_address[1]}" for s in servers)
    profile = tmp / "data" / "kivo"
    profile.mkdir(parents=True)
    (profile / "session.json").write_text(json.dumps(session(f"{url}/basic/x")))
    log = tmp / "stderr.txt"
    browser = None
    try:
        with log.open("wb") as stderr:
            browser = subprocess.Popen(
                [args.binary, f"{url}/open/start", *args.extra],
                env=dict(os.environ, XDG_DATA_HOME=str(tmp / "data")),
                stdout=stderr, stderr=stderr, start_new_session=True)
        run(url, args.screenshots)
        if browser.poll() is not None:
            raise CheckError(f"the browser exited with {browser.returncode}")
        stop(browser)
        found = leaks(tmp)
        check(f"nothing typed is in the profile or the output {found or ''}", not found)
    except (CheckError, OSError, subprocess.CalledProcessError) as error:
        print(f"FAIL  {error}", file=sys.stderr)
        print(f"requests: {Server.asked}\nseen: {sorted(Server.seen)}", file=sys.stderr)
        if args.screenshots:
            shoot(args.screenshots / "failed-sign-in.png")
        print(log.read_text(errors="replace")[-3000:], file=sys.stderr)
        return 1
    finally:
        if browser:
            stop(browser)
        for server in servers:
            server.shutdown()
        shutil.rmtree(tmp, ignore_errors=True)
    print("OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
