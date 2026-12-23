#!/usr/bin/env python3
"""Prints the licences of the Rust crates compiled into the Linux binary, with their texts.

Called by scripts/package.sh: the permissive licences ask for their text in every copy. It reads
the crates cargo downloaded (it fetches missing ones, pinned by Cargo.lock). A crate that ships no
licence file is listed with its SPDX expression and repository. Standard library only.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LICENSE_FILE = re.compile(r"(licen[cs]e|copying|notice|unlicense)", re.IGNORECASE)


def linked(metadata: dict) -> set[str]:
    """The ids of `kivo` and every crate it links (no build or dev dependencies)."""
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    todo = [p["id"] for p in metadata["packages"] if p["name"] == "kivo"]
    seen: set[str] = set()
    while todo:
        package = todo.pop()
        if package in seen:
            continue
        seen.add(package)
        for dep in nodes[package]["deps"]:
            if any(kind["kind"] is None for kind in dep["dep_kinds"]):
                todo.append(dep["pkg"])
    return seen


def main() -> int:
    metadata = json.loads(subprocess.run(
        ["cargo", "metadata", "--format-version=1", "--locked",
         "--filter-platform", "x86_64-unknown-linux-gnu"],
        cwd=ROOT, check=True, stdout=subprocess.PIPE).stdout)
    wanted = linked(metadata)
    # Our own crates (no `source`) are covered by the LICENSE next to this file.
    crates = sorted((p for p in metadata["packages"] if p["id"] in wanted and p["source"]),
                    key=lambda p: (p["name"], p["version"]))
    if not crates:
        print("no third-party crates found", file=sys.stderr)
        return 1
    texts: dict[str, list[str]] = {}
    print("Kivo contains these Rust crates. Their licence texts follow the list.\n")
    for crate in crates:
        name = f"{crate['name']} {crate['version']}"
        licence = crate["license"] or f"see {crate['license_file']}"
        print(f"- {name}: {licence} - {crate['repository'] or 'https://crates.io'}")
        folder = Path(crate["manifest_path"]).parent
        for path in sorted(folder.iterdir()):
            if path.is_file() and LICENSE_FILE.match(path.name):
                text = path.read_text(encoding="utf-8", errors="replace").strip()
                texts.setdefault(text, []).append(name)
    for text, names in texts.items():
        print(f"\n{'=' * 80}\n{', '.join(names)}\n{'-' * 80}\n{text}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
