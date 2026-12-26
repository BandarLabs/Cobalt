"""Makes the reader drive-sent.kobo starts from: an EPUB that was sent to the app
and not looked at yet.

    python3 -I make/sent.py FILE

FILE is Project Gutenberg's plain text of The Time Machine, number 35. The EPUB
has its first four chapters.
"""
import hashlib
import html
import io
import json
import os
import re
import sys
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
SHELF = os.path.join(HERE, '..', 'fixtures', 'sent', 'cobalt-sim-data', 'instalments')
WHEN = (2026, 12, 1, 0, 0, 0)
PAGE = ('<?xml version="1.0" encoding="utf-8"?>\n<html xmlns="http://www.w3.org/1999/xhtml">'
        '<head><title>{0}</title></head><body><h2>{0}</h2>\n{1}\n</body></html>\n')
CONTAINER = ('<?xml version="1.0"?><container version="1.0" '
             'xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles>'
             '<rootfile full-path="book.opf" media-type="application/oebps-package+xml"/>'
             '</rootfiles></container>')


def paragraph(lines):
    text = html.escape(' '.join(' '.join(lines).split()), quote=False)
    return '<p>' + re.sub(r'_([^_]+)_', r'<em>\1</em>', text) + '</p>'


def main():
    text = open(sys.argv[1], encoding='utf-8').read().replace('\r', '')
    found = list(re.finditer(r'(?m)^ ([IVX]+)\.\n (.+)\n', text))
    chapters = []
    for head, after in list(zip(found, found[1:]))[:4]:
        groups = re.split(r'\n\s*\n', text[head.end():after.start()].strip())
        chapters.append((f'{head.group(1)}. {head.group(2).strip()}',
                         '\n'.join(paragraph(group.split('\n')) for group in groups)))
    items = ''.join(f'<item id="c{at}" href="c{at}.xhtml" media-type="application/xhtml+xml"/>'
                    for at in range(len(chapters)))
    order = ''.join(f'<itemref idref="c{at}"/>' for at in range(len(chapters)))
    package = ('<?xml version="1.0" encoding="utf-8"?><package version="3.0" '
               'xmlns="http://www.idpf.org/2007/opf" unique-identifier="id">'
               '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">'
               '<dc:identifier id="id">time-machine-first-chapters</dc:identifier>'
               '<dc:title>The Time Machine</dc:title><dc:creator>H. G. Wells</dc:creator>'
               '<dc:language>en</dc:language></metadata>'
               f'<manifest>{items}</manifest><spine>{order}</spine></package>')
    files = [('mimetype', 'application/epub+zip'), ('META-INF/container.xml', CONTAINER),
             ('book.opf', package)]
    files += [(f'c{at}.xhtml', PAGE.format(title, body)) for at, (title, body) in enumerate(chapters)]
    book = io.BytesIO()
    with zipfile.ZipFile(book, 'w') as out:
        for name, body in files:
            how = zipfile.ZIP_STORED if name == 'mimetype' else zipfile.ZIP_DEFLATED
            entry = zipfile.ZipInfo(name, WHEN)
            entry.compress_type = how
            out.writestr(entry, body)
    data = book.getvalue()
    digest = hashlib.sha256(data).hexdigest()
    name = f'sent-{digest[:16]}.epub'
    os.makedirs(SHELF, exist_ok=True)
    with open(os.path.join(SHELF, name), 'wb') as file:
        file.write(data)
    listing = {'format': 'app-inbox', 'version': '1', 'files': [
        {'file': name, 'title': 'time-machine', 'kind': 'epub', 'bytes': str(len(data)),
         'sha256': digest}]}
    with open(os.path.join(SHELF, 'inbox.v1'), 'w', encoding='utf-8') as file:
        json.dump(listing, file)
    print(len(chapters), 'chapters,', len(data), 'bytes')


if __name__ == '__main__':
    main()
