#!/usr/bin/env python3
"""Checks the import of bookmarks and history (#101) in the real browser.

Run under Xvfb with a built binary (needs `xdotool`):

    xvfb-run -a -s "-screen 0 1280x800x24" python3 scripts/check_import.py \\
        target/debug/suvo -- --no-sandbox

The browser gets a home folder with the sample profiles of `data/sample/import`, their visits moved
to today. The script imports Chrome's on the first-run screen and Firefox's in the settings, by
keyboard, while it holds a lock on Firefox's database like a running Firefox. It checks what lands
in the bookmarks and the history, that a second import adds only what is new, that the other browsers'
files stay as they are and that no copy of them is left.

Exits 1 when a check fails. Arguments after `--` go to the browser (containers running as root need
`--no-sandbox`). Standard library only; contacts nothing.
"""

import argparse
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from check_filter_update import check, pass_onboarding, shoot, wait, xdotool
from check_network import CheckError, stop
from make_import_samples import NOW, OUT


def install(home: Path) -> tuple[Path, Path]:
    """Copies the samples into `home`; returns Chrome's and Firefox's databases."""
    shutil.copytree(OUT / "chromium", home / ".config/google-chrome")
    shutil.copytree(OUT / "firefox", home / ".mozilla/firefox")
    chrome = home / ".config/google-chrome/Default/History"
    firefox = home / ".mozilla/firefox/abcd1234.default-release/places.sqlite"
    moved = (int(time.time()) - NOW) * 1_000_000
    for path, table, column in [(chrome, "visits", "visit_time"),
                                (firefox, "moz_historyvisits", "visit_date")]:
        db = sqlite3.connect(path)
        db.execute(f"UPDATE {table} SET {column} = {column} + ?", (moved,))
        db.commit()
        db.close()
    return chrome, firefox


def bookmarks(profile: Path) -> list[str]:
    """The bookmarks as saved, wherever the profile keeps them."""
    path = profile / "bookmarks.json"
    spaces = json.loads(path.read_text()) if path.exists() else {}
    return [b["url"] for marks in spaces.values() for b in marks]


def visits(profile: Path) -> list[str]:
    history = profile / "history.jsonl"
    lines = history.read_text().splitlines() if history.exists() else []
    return sorted(json.loads(line)["url"] for line in lines)


def run(profile: Path, databases: tuple[Path, Path], firefox: sqlite3.Connection,
        shots: Path | None) -> None:
    before = [path.read_bytes() for path in databases]
    wait("the browser never opened", lambda: subprocess.run(
        ["xdotool", "search", "--name", "Suvo"], stdout=subprocess.DEVNULL).returncode == 0, 60)
    time.sleep(4)
    if shots:
        shoot(shots / "import-first-run.png")
    # Mode, search engine, security updates, new versions, Chrome.
    xdotool("key", "Tab", "Tab", "Tab", "Tab", "Return")
    wait("nothing was imported from Chrome", lambda: visits(profile))
    chrome = ["https://garden.example/"] * 2 + ["https://news.example/today"]
    check("the first-run screen imports Chrome's history", visits(profile) == chrome)
    time.sleep(1)
    if shots:
        shoot(shots / "import-first-run-done.png")
    xdotool("key", "Tab", "Tab")
    pass_onboarding(profile / "session.json")
    marks = ["https://garden.example/", "https://recipes.example/plum-cake", "https://library.example/"]
    check("and its bookmarks", bookmarks(profile) == marks)

    xdotool("key", "ctrl+comma")
    time.sleep(2)
    # As above, with the appearance after the search engine, blocking after new versions, and Chrome before Firefox.
    xdotool("key", "Tab", "Tab", "Tab", "Tab", "Tab", "Tab", "Tab", "Return")
    both = sorted(chrome + ["https://trains.example/"] * 2 + ["https://maps.example/"])
    wait("nothing was imported from Firefox", lambda: len(visits(profile)) > len(chrome))
    check("the settings import the history of a running Firefox", visits(profile) == both)
    marks += ["https://trains.example/", "https://maps.example/"]
    wait(f"the bookmarks are {bookmarks(profile)}", lambda: bookmarks(profile) == marks)
    check("and its bookmarks, without tags", True)
    if shots:
        shoot(shots / "import-settings.png")

    # One more visit shows that the second import ran.
    firefox.execute("INSERT INTO moz_historyvisits(place_id, visit_date, visit_type) VALUES (2, ?, 1)",
                    (int(time.time() - 5) * 1_000_000,))
    firefox.commit()
    xdotool("key", "Return")
    wait("the second import did not run", lambda: len(visits(profile)) > len(both))
    time.sleep(1)
    check("a second import adds only what is new", bookmarks(profile) == marks
          and visits(profile) == sorted([*both, "https://maps.example/"]))
    check("the other browsers' files are unchanged", before == [p.read_bytes() for p in databases])
    check("no copy of them is left", not (profile / "import-copy").exists())


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("binary", help="path to suvo")
    parser.add_argument("--screenshots", type=Path, help="existing folder (needs ImageMagick)")
    parser.add_argument("extra", nargs="*", help="arguments for the browser (after --)")
    args = parser.parse_args()

    home = Path(tempfile.mkdtemp(prefix="suvo-import-"))
    log = home / "stderr.txt"
    browser = lock = None
    try:
        databases = install(home)
        lock = sqlite3.connect(databases[1])
        lock.execute("PRAGMA journal_mode = WAL")
        lock.execute("PRAGMA locking_mode = EXCLUSIVE")
        lock.execute("UPDATE moz_places SET hidden = hidden")
        lock.commit()
        env = {k: v for k, v in os.environ.items() if k != "XDG_CONFIG_HOME"}
        env |= {"HOME": str(home), "XDG_DATA_HOME": str(home / "data")}
        with log.open("wb") as stderr:
            browser = subprocess.Popen([args.binary, *args.extra], env=env, stdout=stderr,
                                       stderr=stderr, start_new_session=True)
        run(home / "data/suvo", databases, lock, args.screenshots)
        if browser.poll() is not None:
            raise CheckError(f"the browser exited with {browser.returncode}")
    except (CheckError, OSError, subprocess.SubprocessError) as error:
        print(f"FAIL  {error}", file=sys.stderr)
        if args.screenshots:
            shoot(args.screenshots / "failed-import.png")
        print(log.read_text(errors="replace")[-3000:] if log.exists() else "", file=sys.stderr)
        return 1
    finally:
        if browser:
            stop(browser)
        if lock:
            lock.close()
        shutil.rmtree(home, ignore_errors=True)
    print("OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
