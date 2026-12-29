#!/usr/bin/env python3
"""Checks that the browser contacts no host the user did not ask for (#76), with local pages only.

Run under Xvfb with a built binary:

    xvfb-run -a -s "-screen 0 1280x800x24" python3 scripts/check_network.py \\
        target/debug/suvo -- --no-sandbox

The script serves a page with one text field on 127.0.0.1, starts the browser on it with a
fresh, temporary profile and Chromium's network log (`--log-net-log`), clicks into the field and
types (needs `xdotool`; a spellcheck dictionary download only starts once a page asks for
spellchecking, so idle alone is not enough), does the same in a space with its own logins (a
separate Chromium context with its own background services, #10), then leaves the browser alone
for --idle seconds (default 120). It exits 1 and lists every host when the network log names any
host that is not loopback (a UDP socket that sent nothing contacted nobody). It exits 2 when
nothing was proved: the typing did not reach both pages, `xdotool` is missing, the browser exited
early, or its network log is missing, unreadable or lacks the keystroke requests to the local page.

With --extension (an unpacked extension's folder; repeatable) it starts in Developer mode with them.
Hosts that only the extensions' own requests name are listed as theirs and do not fail the check.

It covers the hosts, URLs and socket addresses in Chromium's network log, not traffic Chromium
does not log there (for example WebRTC media over UDP).

Arguments after `--` go to the browser (containers running as root need `--no-sandbox`).
Standard library only; never contacts anything but 127.0.0.1.
"""

import argparse
import http.server
import ipaddress
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from collections.abc import Sequence
from pathlib import Path
from urllib.parse import urlsplit

# The field fills the page, so a click in the middle of the window lands in it. Every keystroke
# reports to the local server, which proves the typing reached the page.
PAGE = b"""<!doctype html><title>network check</title>
<textarea autofocus style="position:fixed;inset:0;width:100%;height:100%"
  oninput="fetch('/typed')"></textarea>"""

# Schemes that never leave the machine.
LOCAL_SCHEMES = {"about", "blob", "chrome", "chrome-extension", "data", "devtools", "file"}
# Network-log parameters that name a host, URL or socket address (a string or a list of them).
HOST_KEYS = (
    "url",
    "original_url",
    "host",
    "host_port",
    "server_address",
    "proxy_server",
    "address",
    "address_list",
    "remote_address",
)


class CheckError(Exception):
    """The check could not run to its end, so it proved nothing (exit 2)."""


class Page(http.server.BaseHTTPRequestHandler):
    typed = 0

    def do_GET(self):
        if self.path == "/typed":
            Page.typed += 1
        body = PAGE if self.path in ("/", "/space") else b""
        self.send_response(200 if body else 204)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, format, *args):
        pass


def host_of(value: str) -> str | None:
    """The host named by a network-log value (a URL, `host:port` or bare host), if any."""
    if "://" in value:
        parts = urlsplit(value)
        return None if parts.scheme in LOCAL_SCHEMES else parts.hostname
    if value.split(":", 1)[0] in LOCAL_SCHEMES:
        return None
    if value.startswith("["):
        return value[1:].split("]", 1)[0]
    return value.rsplit(":", 1)[0] if value.count(":") == 1 else value


def is_local(host: str) -> bool:
    if host.lower() == "localhost":
        return True
    try:
        return ipaddress.ip_address(host).is_loopback
    except ValueError:
        return False


def silent_udp(events: list[dict], types: dict[str, int]) -> set[int]:
    """The log sources of UDP sockets that were connected but sent nothing.

    Connecting a UDP socket sends no packet. Chromium does it to Google's DNS address to see
    whether the system has an IPv6 route. It logs the socket and a wrapper the socket depends on.
    """
    connected = {e["source"]["id"] for e in events if e["type"] == types["UDP_CONNECT"]}
    sent = {e["source"]["id"] for e in events if e["type"] == types["UDP_BYTES_SENT"]}
    wrapper = {
        e["source"]["id"]: e["params"]["source_dependency"]["id"]
        for e in events
        if e["source"]["id"] in connected and "source_dependency" in (e.get("params") or {})
    }
    talking = {wrapper.get(s) for s in sent}
    silent = connected - sent
    return silent | ({wrapper[s] for s in silent if s in wrapper} - talking)


def extension_hosts(net_log: Path) -> set[str]:
    """The hosts that extensions sent requests to, and nothing else did."""
    asked: dict[bool, set[str]] = {True: set(), False: set()}
    for line in net_log.read_text().splitlines():
        if '"initiator"' not in line:
            continue
        try:
            params = json.loads(line.rstrip().rstrip(",")).get("params") or {}
        except json.JSONDecodeError:
            continue  # cut off, see `remote_hosts`
        if isinstance(params.get("url"), str) and (host := host_of(params["url"])):
            by_extension = str(params.get("initiator")).startswith("chrome-extension://")
            asked[by_extension].add(host)
    return asked[True] - asked[False]


def remote_hosts(net_log: Path, own: str = "/typed") -> dict[str, str]:
    """Every non-loopback host in a Chromium network log, with the first value naming it.

    `own` ends the URL of a request the browser surely made: a log without it proves nothing."""
    try:
        text = net_log.read_text()
    except OSError as error:
        raise CheckError(f"no network log: {error}") from error
    try:
        log = json.loads(text)
    except json.JSONDecodeError:
        # A browser that did not shut down cleanly leaves the log cut off: in the event list (one
        # event each line; one cut in the middle is dropped), or behind it in "polledData", which
        # Chromium's network process may still be writing when `stop` ends it.
        events_only = text.partition('\n"polledData"')[0]
        try:
            log = json.loads(events_only.rstrip().rstrip(",]") + "]}")
        except json.JSONDecodeError:
            try:
                log = json.loads(events_only.rpartition("\n")[0].rstrip().rstrip(",]") + "]}")
            except json.JSONDecodeError as error:
                raise CheckError(f"unreadable network log: {error}") from error
    events = log.get("events", [])
    types = log.get("constants", {}).get("logEventTypes", {})
    needed = {"UDP_CONNECT", "UDP_BYTES_SENT", "UDP_LOCAL_ADDRESS", "SOCKET_CONNECT"}
    if not needed <= types.keys():
        raise CheckError("the network log does not name its socket events")
    # By default the requests of the typing, sent just before idling.
    if not any(str((e.get("params") or {}).get("url")).endswith(own) for e in events):
        raise CheckError("the network log does not hold the page's own requests")
    silent = silent_udp(events, types)
    found: dict[str, str] = {}
    for event in events:
        # The machine's own address, and addresses nothing was sent to.
        if event["type"] == types["UDP_LOCAL_ADDRESS"] or (
            event["type"] in (types["UDP_CONNECT"], types["SOCKET_CONNECT"])
            and event["source"]["id"] in silent
        ):
            continue
        params = event.get("params") or {}
        for key in HOST_KEYS:
            values = params.get(key)
            for value in values if isinstance(values, list) else [values]:
                if not isinstance(value, str) or not value:
                    continue
                host = host_of(value)
                if host and not is_local(host):
                    found.setdefault(host, value)
    return found


def stop(browser: subprocess.Popen) -> None:
    """Ends the browser and every process of its group, also when the main process is gone."""
    if browser.poll() is None:
        browser.terminate()
        try:
            browser.wait(timeout=15)
        except subprocess.TimeoutExpired:
            pass
    try:
        os.killpg(browser.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass  # nothing left
    browser.wait()


def session(url: str, extensions: Sequence[Path] = ()) -> dict:
    """Two spaces: a shared one without tabs, and one with its own storage and `url` open."""
    tab = {"id": "tab", "url": url, "title": "", "favicon": None, "loading": False}

    def space(name: str, tabs: list[dict]) -> dict:
        active = tabs[0]["id"] if tabs else None
        return {"id": name, "name": name, "color": "#4f9d8a", "icon": "home", "pinned": [],
                "tabs": tabs, "activeTabId": active, "split": None}

    own = space("own", [tab]) | {"storage": str(uuid.uuid4())}
    return {"activeSpaceId": "shared", "compact": False, "spaces": [space("shared", []), own],
            "shield": {"enabled": True, "blockedOnActiveTab": 0},
            "developerMode": bool(extensions),
            "extensions": [{"folder": str(folder.resolve())} for folder in extensions]}


def type_into_page(browser: subprocess.Popen, name: str) -> None:
    """Clicks into the page on screen and types until the page has seen a key."""
    Page.typed = 0
    deadline = time.monotonic() + 60
    while Page.typed == 0 and time.monotonic() < deadline and browser.poll() is None:
        time.sleep(3)  # first: let the window and the page paint
        subprocess.run(["xdotool", "mousemove", "640", "400", "click", "1"], check=True)
        subprocess.run(["xdotool", "type", "--delay", "50", "thsi is mispeled "], check=True)
        time.sleep(1)
    if browser.poll() is not None:
        raise CheckError(f"browser exited with {browser.returncode}")
    if Page.typed == 0:
        raise CheckError(f"typing never reached the page in the {name} space")
    print(f"typed into the page in the {name} space ({Page.typed} keystrokes seen)")


def record(args: argparse.Namespace, tmp: Path) -> Path:
    """Runs the browser with its profile in `tmp`, types and idles; returns its network log."""
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_address[1]}/"

    net_log = tmp / "net-log.json"
    profile = tmp / "data" / "suvo"
    profile.mkdir(parents=True)
    (profile / "session.json").write_text(json.dumps(session(url + "space", args.extension)))
    env = dict(os.environ, XDG_DATA_HOME=str(tmp / "data"))
    browser = subprocess.Popen(
        [args.binary, url, f"--log-net-log={net_log}", *args.extra],
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    try:
        type_into_page(browser, "shared")
        subprocess.run(["xdotool", "key", "ctrl+2"], check=True)
        type_into_page(browser, "separate")
        if not any(profile.glob("space-*")):
            raise CheckError("the separate space has no storage of its own")
        print(f"idling {args.idle:.0f} s")
        time.sleep(args.idle)
        if browser.poll() is not None:
            raise CheckError(f"browser exited with {browser.returncode}")
    finally:
        stop(browser)
        server.shutdown()
    return net_log


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("binary", help="path to suvo")
    parser.add_argument("--idle", type=float, default=120, help="seconds to idle after typing")
    parser.add_argument("--keep", action="store_true", help="keep the profile and network log")
    parser.add_argument("--extension", type=Path, action="append", default=[],
                        help="folder of an unpacked extension to start with")
    parser.add_argument("extra", nargs="*", help="arguments for the browser (after --)")
    args = parser.parse_args()

    tmp = Path(tempfile.mkdtemp(prefix="browser-network-check-"))
    try:
        if not shutil.which("xdotool"):
            raise CheckError("xdotool is not installed")
        net_log = record(args, tmp)
        hosts = remote_hosts(net_log)
        for host in sorted(extension_hosts(net_log) & hosts.keys()) if args.extension else []:
            print(f"by an extension: {host}  ({hosts.pop(host)})")
    except (CheckError, OSError, subprocess.CalledProcessError) as error:
        print(f"nothing was checked: {error}", file=sys.stderr)
        return 2
    finally:
        if args.keep:
            print(f"profile and network log kept in {tmp}")
        else:
            shutil.rmtree(tmp, ignore_errors=True)
    if hosts:
        print("FAIL: the browser contacted hosts nobody asked for:")
        for host, value in sorted(hosts.items()):
            print(f"  {host}  ({value})")
        return 1
    print("OK: the browser itself named only loopback hosts in the network log")
    return 0


if __name__ == "__main__":
    sys.exit(main())
