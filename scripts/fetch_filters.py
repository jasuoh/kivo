#!/usr/bin/env python3
"""Download the ad/tracker filter lists for crates/shield.

Writes to $DATA_DIR/filters/ (default: data/raw/filters/ in the repository).
Existing files are skipped; --force downloads them again. Standard library only.
`!#include <file>` lines (used by uBlock Origin's lists) are replaced by the included file, which
is fetched from the same directory; `!#if` blocks are left for crates/shield to evaluate.
Sources and licenses: data/README.md.
"""

import argparse
import os
import re
import sys
import urllib.request
from pathlib import Path

EASYLIST = "https://raw.githubusercontent.com/easylist/easylist/gh-pages"
UASSETS = "https://raw.githubusercontent.com/uBlockOrigin/uAssets/master"

# EasyList and EasyPrivacy come from the EasyList project's own GitHub Pages branch, the same
# files easylist.to serves (easylist.to itself is not reachable from our build sandbox).
LISTS = {
    "easylist.txt": f"{EASYLIST}/easylist.txt",
    "easyprivacy.txt": f"{EASYLIST}/easyprivacy.txt",
    "ubo-filters.txt": f"{UASSETS}/filters/filters.txt",
    "ubo-privacy.txt": f"{UASSETS}/filters/privacy.txt",
    "ubo-badware.txt": f"{UASSETS}/filters/badware.txt",
}

ROOT = Path(__file__).resolve().parent.parent
MAX_BYTES = 20 * 1024 * 1024  # per downloaded file; the largest list is about 2.5 MB
INCLUDE_NAME = re.compile(r"[A-Za-z0-9._-]+\.txt")


def target_dir() -> Path:
    data_dir = os.environ.get("DATA_DIR")
    base = Path(data_dir) if data_dir else ROOT / "data" / "raw"
    return base / "filters"


def get(url: str) -> str:
    request = urllib.request.Request(url, headers={"User-Agent": "browser-fetch-filters"})
    with urllib.request.urlopen(request, timeout=60) as response:
        body = response.read(MAX_BYTES + 1)
    if len(body) > MAX_BYTES:
        raise ValueError(f"{url} is larger than {MAX_BYTES} bytes")
    return body.decode("utf-8")


def with_includes(url: str, depth: int = 0) -> str:
    """The list at `url` with each `!#include name` replaced by that file's text."""
    lines = []
    for line in get(url).splitlines():
        name = line[len("!#include ") :].strip() if line.startswith("!#include ") else None
        if name is None:
            lines.append(line)
        elif depth < 3 and INCLUDE_NAME.fullmatch(name):
            lines.append(f"! --- begin include {name} ---")
            lines.append(with_includes(url.rsplit("/", 1)[0] + "/" + name, depth + 1))
            lines.append(f"! --- end include {name} ---")
        else:
            raise ValueError(f"refusing include {name!r} in {url}")
    return "\n".join(lines) + "\n"


def download(url: str, dest: Path) -> int:
    body = with_includes(url).encode("utf-8")
    tmp = dest.with_suffix(dest.suffix + ".part")
    tmp.write_bytes(body)
    tmp.replace(dest)
    return len(body)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--force", action="store_true", help="download files that already exist")
    args = parser.parse_args()

    out = target_dir()
    out.mkdir(parents=True, exist_ok=True)
    failed = 0
    for name, url in LISTS.items():
        dest = out / name
        if dest.exists() and not args.force:
            print(f"skip  {dest} (exists)")
            continue
        try:
            size = download(url, dest)
        except (OSError, ValueError, UnicodeDecodeError) as err:
            print(f"FAIL  {name}: {url}: {err}", file=sys.stderr)
            failed += 1
            continue
        print(f"ok    {dest} ({size} bytes)")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
