#!/usr/bin/env python3
"""Asks every feed on the starter list and says whether it is still worth it.

A starter feed has to answer over HTTPS in under four megabytes and carry its
stories whole. Publishers change this without saying so, so run it before a
release:

    python3 -I apps/morningpaper/tools/check-feeds.py

Prints one line a feed and ends with 1 if any of them no longer qualifies.
"""

import html
import re
import statistics
import sys
import urllib.request
from pathlib import Path

SOURCES = Path(__file__).resolve().parent.parent / 'src' / 'sources.rs'
LIMIT = 4 * 1024 * 1024
# The same line the app draws between a story and an announcement of one.
WHOLE = 160


def addresses():
    listed = SOURCES.read_text().split('pub const STARTERS', 1)[1].split('\n];', 1)[0]
    return re.findall(r'"(https://[^"]+)"', listed)


def words(item):
    longest = 0
    for body in re.findall(
            r'<(?:content:encoded|description|content|summary)\b[^>]*>(.*?)'
            r'</(?:content:encoded|description|content|summary)>', item, re.S):
        body = body.replace('<![CDATA[', '').replace(']]>', '')
        text = re.sub(r'<[^>]+>', ' ', html.unescape(body))
        longest = max(longest, len(text.split()))
    return longest


def main():
    failed = 0
    for url in addresses():
        try:
            request = urllib.request.Request(url, headers={'User-Agent': 'kobo-runtime'})
            with urllib.request.urlopen(request, timeout=30) as answer:
                body = answer.read(LIMIT + 1)
        except OSError as error:
            print(f'FAILED  {url}: {error}')
            failed += 1
            continue
        text = body.decode('utf-8', 'replace')
        items = re.findall(r'<(?:item|entry)\b.*?</(?:item|entry)>', text, re.S)
        sizes = [words(item) for item in items]
        middle = int(statistics.median(sizes)) if sizes else 0
        good = len(body) <= LIMIT and middle >= WHOLE
        failed += not good
        print(f'{"ok    " if good else "FAILED"}  {url}: {len(items)} items, '
              f'{middle} words in the middle one, {len(body) // 1024} KB')
    return 1 if failed else 0


if __name__ == '__main__':
    sys.exit(main())
