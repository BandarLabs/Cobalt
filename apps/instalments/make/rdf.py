"""Reads Project Gutenberg's feed about its books into a table.

    python3 -I make/rdf.py rdf.tsv < rdf-files.tar.bz2

rdf-files.tar.bz2 is at cache/epub/feeds on the copy that is kept for programs,
127 MB. A line is written for each book: its number, who holds the rights, how
often it was fetched in thirty days, its languages, its writers, its
translators, its shelves, its title, the bytes of its plain text, and where and
when the book it was made from came out.
"""
import html
import re
import sys
import tarfile

PERSON = r'<pgterms:name>(.*?)</', r'<pgterms:birthdate[^>]*>(.*?)</', r'<pgterms:deathdate[^>]*>(.*?)</'
SIZES = (r'rdf:about="[^"]*/pg{}\.txt".*?<dcterms:extent[^>]*>(\d+)<',
         r'rdf:about="[^"]*\.txt(?:\.utf-8)?".*?<dcterms:extent[^>]*>(\d+)<')


def one(pattern, text):
    found = re.search(pattern, text, re.S)
    return html.unescape(found.group(1)).strip() if found else ''


def people(tag, text):
    return ';'.join('|'.join(one(pattern, person) for pattern in PERSON)
                    for person in re.findall(rf'<{tag}>(.*?)</{tag}>', text, re.S))


def row(text):
    number = one(r'rdf:about="ebooks/(\d+)"', text)
    size = next(filter(None, (one(pattern.format(number), text) for pattern in SIZES)), '')
    return [number, one(r'<dcterms:rights>(.*?)</', text),
            one(r'<pgterms:downloads[^>]*>(\d+)<', text),
            ','.join(re.findall(r'<dcterms:language>.*?<rdf:value[^>]*>(.*?)</', text, re.S)),
            people('dcterms:creator', text), people('marcrel:trl', text),
            html.unescape(';'.join(
                re.findall(r'<pgterms:bookshelf>.*?<rdf:value>(.*?)</', text, re.S))),
            one(r'<dcterms:title>(.*?)</', text), size,
            one(r'<pgterms:marc260>(.*?)</', text)]


def main():
    count = 0
    with open(sys.argv[1], 'w', encoding='utf-8') as out, \
            tarfile.open(fileobj=sys.stdin.buffer, mode='r|bz2') as feed:
        for member in feed:
            if member.name.endswith('.rdf'):
                text = feed.extractfile(member).read().decode('utf-8', 'replace')
                out.write('\t'.join(re.sub(r'\s+', ' ', field) for field in row(text)) + '\n')
                count += 1
    print(count, 'books')


if __name__ == '__main__':
    main()
