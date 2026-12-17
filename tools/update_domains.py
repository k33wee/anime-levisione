#!/usr/bin/env python3
"""Refresh `domains.json`, the shared provider domain list the app fetches.

Every known domain is probed in parallel the way the app does: follow the
redirects, then require a landing host that names the provider and a homepage
that bootstraps it (a CSRF token for AnimeWorld, an Inertia page for the
others). Live domains come first in the file; dead ones are kept after them,
because providers rotate daily and yesterday's domain usually starts
redirecting to today's. Extra URLs given on the command line are added to the
list before probing.

Usage: tools/update_domains.py [path/to/domains.json] [https://new.domain ...]
"""

import json
import re
import sys
import time
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

USER_AGENT = (
    "Mozilla/5.0 (compatible; anime-levisione domain list;"
    " +https://github.com/k33wee/anime-levisione)"
)
PROVIDERS = {
    "animeworld": re.compile(r'name="csrf-token"'),
    "animeunity": re.compile(r'data-page="'),
    "streamingcommunity": re.compile(r'data-page="'),
}
MAX_ENTRIES = 30
TIMEOUT = 15


def valid_url(raw, provider):
    return isinstance(raw, str) and raw.startswith("https://") and provider in raw


def probe(provider, url):
    """True when the homepage at `url` (after redirects) bootstraps the provider."""
    request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    try:
        with urllib.request.urlopen(request, timeout=TIMEOUT) as response:
            final = response.geturl()
            html = response.read(2_000_000).decode("utf-8", "replace")
    except (urllib.error.URLError, OSError, ValueError):
        return False
    return provider in urllib.parse.urlsplit(final).netloc and bool(
        PROVIDERS[provider].search(html)
    )


def update(path, additions):
    try:
        current = json.loads(Path(path).read_text())
    except (OSError, ValueError):
        current = {}
    if not isinstance(current, dict):
        current = {}
    next_doc = {"version": 1, "updated": int(time.time())}
    for provider in PROVIDERS:
        known = [
            entry
            for entry in [e for e in additions if valid_url(e, provider)]
            + [e for e in current.get(provider, []) if valid_url(e, provider)]
            + BUILT_INS[provider]
            if provider in entry
        ]
        candidates = list(dict.fromkeys(known))[:MAX_ENTRIES]
        with ThreadPoolExecutor(max_workers=8) as pool:
            alive = dict(
                zip(candidates, pool.map(lambda c: probe(provider, c), candidates))
            )
        # Keep the previous order within the live and the dead group.
        next_doc[provider] = [c for c in candidates if alive[c]] + [
            c for c in candidates if not alive[c]
        ]
        live = sum(alive.values())
        print(f"{provider}: {live}/{len(candidates)} live")
    return next_doc


BUILT_INS = {
    "animeworld": [
        "https://www.animeworld.ac",
        "https://www.animeworld.play",
        "https://www.animeworld.tv",
    ],
    "animeunity": [
        "https://animeunity.cx",
        "https://www.animeunity.to",
        "https://www.animeunity.co",
        "https://www.animeunity.so",
        "https://www.animeunity.tv",
    ],
    "streamingcommunity": [
        "https://streamingcommunityz.ing",
        "https://streamingcommunityz.eat",
        "https://streamingcommunityz.win",
        "https://streamingcommunityz.mov",
        "https://streamingcommunityz.nexus",
        "https://streamingcommunityz.build",
        "https://streamingcommunityz.day",
        "https://streamingcommunityz.live",
        "https://streamingcommunityz.legal",
        "https://streamingcommunity.net",
        "https://streamingcommunityz.cc",
        "https://streamingcommunity.xyz",
    ],
}

if __name__ == "__main__":
    args = sys.argv[1:]
    target = Path(args.pop(0)) if args and not args[0].startswith("https://") else Path("domains.json")
    doc = update(target, args)
    text = json.dumps(doc, indent=2) + "\n"
    if text != (target.read_text() if target.exists() else None):
        target.write_text(text)
        print(f"wrote {target}")
    else:
        print(f"{target} unchanged")
