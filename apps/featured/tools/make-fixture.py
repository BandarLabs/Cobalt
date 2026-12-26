#!/usr/bin/env python3
"""Writes the kept article the offline route opens.

The article is the made-up one in fixtures/page.html, which was written for
this project in the shape Wikipedia's pages have, and the picture was drawn
for it. Nothing here comes from Wikipedia. Run it from anywhere:

    python3 apps/featured/tools/make-fixture.py
"""

import html
import json
import re
from pathlib import Path

APP = Path(__file__).resolve().parent.parent
ROOT = APP / 'fixtures' / 'kept'
STATE = ROOT / 'cobalt-sim-state' / 'featured'
SHELF = ROOT / 'cobalt-sim-data' / 'featured'
DATE = '2026-12-24'


def blocks():
    page = (APP / 'fixtures' / 'page.html').read_text()
    page = page.split('<p class="mw-empty-elt"></p>', 1)[1].split('id="See_also"', 1)[0]
    page = re.sub(r'<sup .*?</sup>|<figure.*?</figure>', '', page, flags=re.S)
    page = re.sub(r'<table.*?</table>', '<p><i>A table is left out here.</i></p>', page, flags=re.S)
    kinds = {'p': 'p', 'h2': 'h2', 'h3': 'h3', 'li': 'i'}
    found = []
    for match in re.finditer(r'(<blockquote>)?<(p|h2|h3|li)\b[^>]*>(.*?)</\2>', page, re.S):
        words = re.sub(r'</?a\b[^>]*>', '', match.group(3)).strip()
        words = re.sub(r'<(/?)b>', r'<\1strong>', words)
        words = re.sub(r'<(/?)i>', r'<\1em>', words)
        found.append({'k': 'q' if match.group(1) else kinds[match.group(2)],
                      'h': words.replace('&#160;', '\u00a0')})
    return found


def write(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    if not isinstance(value, bytes):
        value = json.dumps(value, ensure_ascii=False, separators=(',', ':')).encode()
    path.write_bytes(value)


def main():
    text = blocks()
    plain = [html.unescape(re.sub(r'<[^>]+>', '', block['h'])) for block in text]
    words = sum(len(line.split()) for block, line in zip(text, plain)
                if block['k'][0] != 'h' and 'A table is left out' not in line)
    picture = f'picture-{DATE}-0'
    write(SHELF / f'article-{DATE}', {
        'version': 1, 'date': DATE, 'title': 'Skerry Point Light',
        'description': 'Lighthouse on an invented coast',
        'address': 'example.org/wiki/Skerry_Point_Light', 'revision': '12',
        'words': words, 'tables': 1, 'opening': f'{plain[0]} {plain[1]}', 'blocks': text,
        'figures': [], 'lead': {
            'file': 'Lead.png', 'caption': 'The light from the harbour wall',
            'credit': 'Drawn for this page, CC0.', 'kept': picture},
    })
    write(SHELF / picture, (APP / 'fixtures' / 'lighthouse.png').read_bytes())
    write(STATE / 'kept', {'version': 1, 'articles': [{
        'date': DATE, 'title': 'Skerry Point Light',
        'minutes': max(1, (words + 115) // 230), 'pictures': [picture]}]})


if __name__ == '__main__':
    main()
