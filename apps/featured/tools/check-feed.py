#!/usr/bin/env python3
"""Asks Wikipedia the four things the app asks and says whether the answers
still have the parts it reads.

    python3 -I apps/featured/tools/check-feed.py [2026/12/24]

Wikimedia turns away anything that asks quickly, so this waits between
requests. It ends with 1 if a part is missing.
"""

import json
import sys
import time
import urllib.parse
import urllib.request

AGENT = 'CobaltFeaturedArticle/0.1 (https://github.com/BandarLabs/Cobalt)'
API = 'https://en.wikipedia.org/w/api.php?format=json&formatversion=2&'


def ask(url):
    time.sleep(5)
    request = urllib.request.Request(url, headers={'User-Agent': AGENT})
    with urllib.request.urlopen(request, timeout=30) as answer:
        return answer.read()


def main():
    day = sys.argv[1] if len(sys.argv) > 1 else time.strftime('%Y/%m/%d')
    body = ask(f'https://en.wikipedia.org/api/rest_v1/feed/featured/{day}')
    article = json.loads(body)['tfa']
    page = article['titles']['canonical']
    print(f'feed     {len(body) // 1024} KB, {article["titles"]["normalized"]}, '
          f'{article["content_urls"]["desktop"]["page"]}')
    body = ask(API + 'action=parse&prop=text%7Crevid&redirects=1&disableeditsection=1'
               '&disabletoc=1&page=' + urllib.parse.quote(page))
    parsed = json.loads(body)['parse']
    print(f'page     {len(body) // 1024} KB, version {parsed["revid"]}, '
          f'{parsed["text"].count("<figure")} pictures')
    source = article.get('originalimage', article.get('thumbnail', {})).get('source')
    if not source:
        print('picture  none with this article')
        return 0
    path = source.split('?')[0].split('/')
    name = urllib.parse.unquote(path[-2] if 'thumb' in path else path[-1])
    body = ask(API + 'action=query&prop=imageinfo&iiprop=extmetadata%7Curl&iiurlwidth=960'
               '&iiextmetadatalanguage=en&iiextmetadatafilter=LicenseShortName%7CArtist%7CNonFree'
               '&titles=File:' + urllib.parse.quote(name))
    info = json.loads(body)['query']['pages'][0]['imageinfo'][0]
    print(f'terms    {name}: {info["extmetadata"]["LicenseShortName"]["value"]}')
    body = ask(info['thumburl'])
    good = body[:2] == b'\xff\xd8' or body[:4] == b'\x89PNG'
    print(f'picture  {len(body) // 1024} KB, {"JPEG or PNG" if good else "NOT a kind that can be drawn"}')
    return 0 if good else 1


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (OSError, KeyError, IndexError, ValueError) as error:
        print(f'FAILED   {type(error).__name__}: {error}')
        sys.exit(1)
