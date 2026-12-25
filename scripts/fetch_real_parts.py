#!/usr/bin/env python3
"""Fetches the real turned parts of `tests/reference/parts/parts.json` (issue #184, P5).

    python3 scripts/fetch_real_parts.py [--dir target/real-parts]
    cargo run --release -p intuicam-bench -- real

Every file comes from a fixed commit of the public repository the manifest names and must
have the SHA-256 recorded there. The files are not kept in this repository; where they come
from and under what licence is in `tests/reference/parts/SOURCE.md`. Standard library only.
"""
import argparse
import hashlib
import json
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = ROOT / "tests/reference/parts/parts.json"
# Waits 1, 2, 4 ... 32 s between tries, about a minute in all: GitHub's file server answers
# 503 for longer than a few seconds when it is busy.
TRIES = 7


def url(source: dict, path: str) -> str:
    repository = source["repository"].removeprefix("https://github.com/")
    return (
        f"https://raw.githubusercontent.com/{repository}/{source['commit']}/"
        + urllib.parse.quote(path)
    )


def download(address: str) -> bytes:
    for attempt in range(TRIES):
        try:
            with urllib.request.urlopen(address, timeout=60) as reply:
                return reply.read()
        except (urllib.error.URLError, TimeoutError):
            if attempt == TRIES - 1:
                raise
            time.sleep(2**attempt)
    raise AssertionError("unreachable")


def fetch(part: dict, source: dict, folder: Path) -> str:
    """Puts one part into `folder`; returns what went wrong, or an empty string."""
    target = folder / f"{part['id']}.step"
    if target.exists() and hashlib.sha256(target.read_bytes()).hexdigest() == part["sha256"]:
        return ""
    address = url(source, part["path"])
    try:
        data = download(address)
    except (urllib.error.URLError, TimeoutError) as error:
        return f"{part['id']}: {error} ({address})"
    found = hashlib.sha256(data).hexdigest()
    if found != part["sha256"]:
        return f"{part['id']}: SHA-256 {found} instead of {part['sha256']} ({address})"
    target.write_bytes(data)
    return ""


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--dir", type=Path, default=ROOT / "target/real-parts")
    folder = parser.parse_args().dir
    folder.mkdir(parents=True, exist_ok=True)
    manifest = json.loads(MANIFEST.read_text(encoding="utf-8"))
    parts, sources = manifest["parts"], manifest["sources"]
    with ThreadPoolExecutor(8) as pool:
        problems = [p for p in pool.map(lambda p: fetch(p, sources[p["source"]], folder), parts) if p]
    for problem in problems:
        print(problem, file=sys.stderr)
    print(f"{len(parts) - len(problems)} of {len(parts)} parts in {folder}")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
