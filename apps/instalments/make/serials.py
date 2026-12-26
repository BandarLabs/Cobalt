"""Finds which of the chosen novels first came out in a magazine, and when.

    python3 -I make/serials.py FOLDER

FOLDER holds pages of At the Circulating Library, a database of Victorian
fiction (https://www.victorianresearch.org/atcl/), one for each magazine, as
j6.html for show_periodical.php?jid=6. The site asks for half a minute between
pages. Each names what a magazine printed in parts, with the months. The
site is by Troy J. Bassett and may be used under CC BY 4.0, so it is credited in
the app and in the README. Titles, magazines and years are taken, and no text.

A novel counts when its title and its author's last name are both the same. Of
two magazines the one that began first is named.
"""
import glob
import html
import os
import re
import sys
import unicodedata
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
TABLE = os.path.join(HERE, 'serials.tsv')
SOURCE = 'At the Circulating Library'
MONTHS = ('January February March April May June July August September October '
          'November December').split()
LINE = re.compile(r'<li>([^<]+?)\. <a href="show_title[^>]*><em>(.*?)</em></a>(.*?)</li>', re.S)
NAMED = {
    "Blackwood's Edinburgh Magazine": 'Blackwood\u2019s Magazine',
    'Saint Pauls Magazine': 'Saint Pauls Magazine',
    'All the Year Round': 'All the Year Round',
    'Household Words': 'Household Words',
    'Good Words': 'Good Words',
    'Good Words for the Young': 'Good Words for the Young',
    'Young Folks': 'Young Folks',
    'Belgravia': 'Belgravia',
    'London Society': 'London Society',
    'Temple Bar': 'Temple Bar',
    'Once a Week': 'Once a Week',
}
# Begun in another magazine than the one the pages in hand name, so nothing is
# said about where they came out first.
NOT_FIRST = {'8954', '2186', '2225'}


def folded(text):
    text = unicodedata.normalize('NFKD', html.unescape(text).lower())
    text = re.sub(r"['\u2019]", '', text).split(';')[0]
    text = ' '.join(re.sub(r'[^a-z0-9 ]+', ' ', text).split())
    return re.sub(r'^(the|a|an) ', '', text)


def called(name):
    """A magazine the way it is spoken of in a sentence."""
    if name in NAMED:
        return NAMED[name]
    name = name.replace("'", '\u2019')
    return name if '\u2019' in name or name.startswith('The ') else 'The ' + name


def when(text):
    """The first and the last month, as numbers that can be compared."""
    found = re.findall(rf"({'|'.join(MONTHS)}) (\d{{4}})", text)
    if not found:
        return None
    months = [int(year) * 12 + MONTHS.index(month) for month, year in found]
    return min(months), max(months)


def main():
    known = {}
    for path in sorted(glob.glob(os.path.join(sys.argv[1], 'j*.html'))):
        with open(path, encoding='utf-8', errors='replace') as file:
            page = file.read()
        magazine = html.unescape(re.search(r'Periodical: <em>(.*?)</em>', page).group(1))
        magazine = re.sub(r' \[.*\]$', '', magazine)
        for author, title, rest in LINE.findall(page):
            span = when(rest)
            if span is None or span[0] == span[1]:
                continue
            key = (folded(title), folded(author).split(' ')[-1])
            if key not in known or span[0] < known[key][0][0]:
                known[key] = (span, magazine)

    with open(TABLE, encoding='utf-8') as file:
        kept = [line for line in file if not line.rstrip('\n').endswith('\t' + SOURCE)]
    have = {line.split('\t')[0] for line in kept}
    # The lines of the packed list carry the author, which the table the list
    # is made from does not.

    with open(os.path.join(HERE, '..', 'src', 'chosen.z'), 'rb') as file:
        novels = zlib.decompress(file.read(), -15).decode('utf-8').splitlines()
    added = []
    for novel in novels:
        field = novel.split('\t')
        number = field[0].split('+')[0]
        found = known.get((folded(field[4]), folded(field[6]).split(' ')[-1]))
        if found is None or number in have or number in NOT_FIRST:
            continue
        first, last = (month // 12 for month in found[0])
        years = str(first) if first == last else f'{first} to {last}'
        added.append(f'{number}\t{called(found[1])}, {years}\t{SOURCE}\n')
        print(field[4], '|', added[-1].split('\t')[1])
    with open(TABLE, 'w', encoding='utf-8') as file:
        file.writelines(kept + sorted(added, key=lambda line: int(line.split('\t')[0])))
    print(len(added), 'found,', sum(not line.startswith('#') for line in kept), 'by hand')


if __name__ == '__main__':
    main()
