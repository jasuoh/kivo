#!/usr/bin/env python3
"""Writes data/sample/import: small Chromium and Firefox profiles for the import tests (#101).

All sites and people in them are fictional. The tables hold the columns the import reads, with the
names and types of the real files. Times are relative to NOW, the tests' clock. Standard library only.
"""

import json
import shutil
import sqlite3
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "data/sample/import"
NOW = 1_800_000_000
DAY = 86_400
# Chromium counts microseconds from 1601, Firefox from 1970.
CHROMIUM_EPOCH = 11_644_473_600
CHAIN_START, CHAIN_END = 0x10000000, 0x20000000
LINK, TYPED, AUTO_SUBFRAME = 0, 1, 3


def bookmarks(path: Path, bar: list, other: list) -> None:
    def folder(name: str, children: list) -> dict:
        return {"type": "folder", "name": name, "children": children}

    roots = {
        "bookmark_bar": folder("Bookmarks bar", bar),
        "other": folder("Other bookmarks", other),
        "synced": folder("Mobile bookmarks", []),
    }
    path.write_text(json.dumps({"checksum": "0", "roots": roots, "version": 1}, indent=1) + "\n")


def mark(name: str, url: str) -> dict:
    return {"type": "url", "name": name, "url": url}


def chromium(root: Path) -> None:
    profile = root / "Default"
    profile.mkdir(parents=True)
    (root / "Local State").write_text(json.dumps(
        {"profile": {"info_cache": {"Default": {"name": "Robin"}}}}) + "\n")
    bookmarks(
        profile / "Bookmarks",
        [mark("Garden club", "https://garden.example/"),
         {"type": "folder", "name": "Recipes", "children": [
             mark("Plum cake", "https://recipes.example/plum-cake"),
             mark("Bookmarklet", "javascript:void(0)")]}],
        [mark("Garden club again", "https://garden.example/")])
    # Bookmarks of the Google account, in a file of their own since 2025.
    bookmarks(profile / "AccountBookmarks", [mark("Library", "https://library.example/")], [])
    db = sqlite3.connect(profile / "History")
    db.executescript("""
        CREATE TABLE urls(id INTEGER PRIMARY KEY AUTOINCREMENT, url LONGVARCHAR,
            title LONGVARCHAR, hidden INTEGER DEFAULT 0 NOT NULL);
        CREATE TABLE visits(id INTEGER PRIMARY KEY AUTOINCREMENT, url INTEGER NOT NULL,
            visit_time INTEGER NOT NULL, transition INTEGER DEFAULT 0 NOT NULL);
    """)
    whole = CHAIN_START | CHAIN_END
    for number, (url, title, age, transition) in enumerate([
        ("https://garden.example/", "Garden club", 60, TYPED | whole),
        ("https://garden.example/", "Garden club", 2 * DAY, LINK | whole),
        ("https://short.example/x", "", 3600, LINK | CHAIN_START),  # redirects to the next one
        ("https://news.example/today", "News of today", 3600, LINK | CHAIN_END),
        ("https://frame.example/ad", "A frame", 3600, AUTO_SUBFRAME | whole),
        ("https://old.example/", "A year ago", 365 * DAY, LINK | whole),
    ], start=1):
        db.execute("INSERT INTO urls(id, url, title) VALUES (?, ?, ?)", (number, url, title))
        db.execute("INSERT INTO visits(url, visit_time, transition) VALUES (?, ?, ?)",
                   (number, (NOW - age + CHROMIUM_EPOCH) * 1_000_000, transition))
    db.commit()
    db.close()


def firefox(root: Path) -> None:
    profile = root / "abcd1234.default-release"
    profile.mkdir(parents=True)
    db = sqlite3.connect(profile / "places.sqlite")
    db.executescript("""
        CREATE TABLE moz_places(id INTEGER PRIMARY KEY, url LONGVARCHAR, title LONGVARCHAR,
            hidden INTEGER DEFAULT 0 NOT NULL);
        CREATE TABLE moz_historyvisits(id INTEGER PRIMARY KEY, place_id INTEGER,
            visit_date INTEGER, visit_type INTEGER);
        CREATE TABLE moz_bookmarks(id INTEGER PRIMARY KEY, type INTEGER, fk INTEGER DEFAULT NULL,
            parent INTEGER, position INTEGER, title LONGVARCHAR, guid TEXT);
    """)
    db.executemany("INSERT INTO moz_places VALUES (?, ?, ?, ?)", [
        (1, "https://trains.example/", "Trains", 0),
        (2, "https://maps.example/", None, 0),
        (3, "https://frame.example/ad", "A frame", 1),
        (4, "https://files.example/list.pdf", "A download", 0),
        (5, "place:sort=8&maxResults=10", None, 0),
        (6, "https://old.example/", "A year ago", 0),
    ])
    link, typed, embed, redirected, download = 1, 2, 4, 6, 7
    db.executemany("INSERT INTO moz_historyvisits(place_id, visit_date, visit_type) VALUES (?, ?, ?)", [
        (place, (NOW - age) * 1_000_000, kind) for place, age, kind in [
            (1, 60, typed), (1, DAY, link), (2, 3600, redirected), (3, 3600, embed),
            (4, 3600, download), (6, 365 * DAY, link)]])
    page, folder = 1, 2
    db.executemany("INSERT INTO moz_bookmarks VALUES (?, ?, ?, ?, ?, ?, ?)", [
        (1, folder, None, 0, 0, "", "root________"),
        (2, folder, None, 1, 0, "menu", "menu________"),
        (3, folder, None, 1, 1, "toolbar", "toolbar_____"),
        (4, folder, None, 1, 2, "tags", "tags________"),
        (5, folder, None, 4, 0, "travel", "aaaaaaaaaaaa"),
        (6, page, 2, 3, 1, None, "bbbbbbbbbbbb"),  # without a title of its own
        (7, page, 1, 3, 0, "Train times", "cccccccccccc"),
        (8, page, 1, 5, 0, None, "dddddddddddd"),  # the tag "travel", not a bookmark
        (9, page, 5, 2, 0, "Most visited", "eeeeeeeeeeee"),
    ])
    db.commit()
    db.close()


if __name__ == "__main__":
    shutil.rmtree(OUT, ignore_errors=True)
    chromium(OUT / "chromium")
    firefox(OUT / "firefox")
