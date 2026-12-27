"""Makes the two lists of novels the app carries.

    python3 -I make/catalogue.py pg_catalog.csv.gz rdf.tsv

pg_catalog.csv.gz is Project Gutenberg's catalogue as it publishes it for
programs. rdf.tsv is what make/rdf.py reads out of its feed: who holds the
rights in each book, how often it was fetched in thirty days, and the size of
its plain text.

make/chosen.tsv   the novels worth putting in front of somebody, with their
                  kinds, how long they are and their opening words. The first
                  three fields are written by hand. make/openings.py fills in
                  the rest from the files themselves.
make/serials.tsv  where a novel first came out in parts, each checked against
                  an article that says so.

src/chosen.z      the first list, packed.
src/novels.z      every novel in English in the catalogue, packed.

A book the catalogue calls copyrighted is left out of both.
"""
import collections
import csv
import gzip
import os
import re
import sys
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
SOURCE = os.path.join(HERE, '..', 'src')


def table(name):
    with open(os.path.join(HERE, name), encoding='utf-8') as file:
        for line in file:
            if line.strip() and not line.startswith('#'):
                yield line.rstrip('\n').split('\t')


# The names these writers are known by, where the catalogue has a longer one.
KNOWN_AS = {
    'Emmuska Orczy Orczy': 'Baroness Orczy', 'Aleksandr Sergeevich Pushkin': 'Alexander Pushkin',
    'Alain Ren\u00e9 Le Sage': 'Alain-Ren\u00e9 Lesage', 'Ann Ward Radcliffe': 'Ann Radcliffe',
    'Dunsany': 'Lord Dunsany', 'Edward Bulwer Lytton Lytton': 'Edward Bulwer-Lytton',
    'Edwin Abbott Abbott': 'Edwin A. Abbott', 'Elizabeth Cleghorn Gaskell': 'Elizabeth Gaskell',
    'Elizabeth Von Arnim': 'Elizabeth von Arnim', 'Eric R\u00fccker Eddison': 'E. R. Eddison',
    'Ellen Anderson Gholson Glasgow': 'Ellen Glasgow',
    'Evgenii Ivanovich Zamiatin': 'Yevgeny Zamyatin', 'Emile Gaboriau': '\u00c9mile Gaboriau',
    'Frances Ellen Watkins Harper': 'Frances E. W. Harper',
    'Friedrich Heinrich Karl La Motte-Fouqu\u00e9': 'Friedrich de la Motte Fouqu\u00e9',
    'Fyodor Dostoyevsky': 'Fyodor Dostoevsky', 'George Chetwynd Griffith': 'George Griffith',
    'George Du Maurier': 'George du Maurier',
    'Ivan Aleksandrovich Goncharov': 'Ivan Goncharov',
    'Ivan Sergeevich Turgenev': 'Ivan Turgenev', 'Joseph Sheridan Le Fanu': 'J. Sheridan Le Fanu',
    'Kate Douglas Smith Wiggin': 'Kate Douglas Wiggin', 'A. I. Kuprin': 'Alexander Kuprin',
    'M. Artsybashev': 'Mikhail Artsybashev', 'Madame de La Fayette': 'Madame de La Fayette',
    'Maksim Gorky': 'Maxim Gorky', 'Marcus Andrew Hislop Clarke': 'Marcus Clarke',
    'Mary Wollstonecraft Shelley': 'Mary Shelley', 'M. G. Lewis': 'Matthew Lewis',
    'Miguel de Cervantes Saavedra': 'Miguel de Cervantes',
    'Mikhail Iurevich Lermontov': 'Mikhail Lermontov', 'Mrs. Oliphant': 'Margaret Oliphant',
    'Mrs. Henry Wood': 'Ellen Wood', 'Mrs. Humphry Ward': 'Mary Augusta Ward',
    'Nikolai Vasilevich Gogol': 'Nikolai Gogol', 'Sir Max Beerbohm': 'Max Beerbohm',
    'Soseki Natsume': 'Natsume S\u014dseki', 'Stanley John Weyman': 'Stanley J. Weyman',
    'T. Smollett': 'Tobias Smollett', 'W\u0142adys\u0142aw Stanis\u0142aw Reymont': 'W\u0142adys\u0142aw Reymont',
    'Xueqin Cao': 'Cao Xueqin', 'abb\u00e9 Pr\u00e9vost': 'Abb\u00e9 Pr\u00e9vost',
    'Bernard Guilbert Guerney': 'Bernard Guilbert Guerney', 'R. M. Ballantyne': 'R. M. Ballantyne',
    'graf Leo Tolstoy': 'Leo Tolstoy', 'Choderlos de Laclos': 'Pierre Choderlos de Laclos',
}


def known_as(person):
    name = name_of(person)
    return KNOWN_AS.get(name, name)


def name_of(person):
    """"Dickens, Charles, 1812-1870" as "Charles Dickens"."""
    person = re.sub(r'\s*\[[^]]*\]', '', person).strip()
    person = re.sub(r'\([^)]*\)', '', person)
    parts = [part.strip() for part in person.split(',')]
    parts = [part for part in parts if part and not re.search(r'\d{3}|\d\?|BCE', part)]
    if not parts:
        return ''
    titles = {'Sir', 'Mrs.', 'Mr.', 'Lady', 'Lord', 'Baron', 'Baroness', 'Count', 'Countess',
              'graf', 'Dr.', 'Rev.', 'Jr.', 'Sr.', 'Madame', 'Miss', 'marquis', 'comte',
              'comtesse', 'baron', 'baronne', 'vicomte', 'Earl', 'Viscount'}
    before = [part for part in parts[2:] if part in {'Sir', 'Mrs.', 'Lady', 'Dr.', 'Rev.', 'Miss'}]
    after = [part for part in parts[2:] if part in {'Jr.', 'Sr.'}]
    first = parts[1] if len(parts) > 1 else ''
    if first in titles or re.match(r'(Earl|Baron|Duke|Marquis|Lord|Viscount) of', first):
        before, first = ([first] if first in {'Sir', 'Mrs.', 'Lady', 'Dr.', 'Rev.', 'Miss'} else []), ''
    return ' '.join(before + ([first] if first else []) + [parts[0]] + after)


def people(field):
    """The authors, and those who put the book into English."""
    authors, translators = [], []
    for person in field.split(';'):
        person = person.strip()
        role = re.search(r'\[([^]]*)\]', person)
        if role and role.group(1) == 'Translator':
            translators.append(known_as(person))
        elif not role or role.group(1) == 'Author':
            authors.append(known_as(person))
    authors = [author for author in authors if author]
    by = authors[0] if authors else 'Unknown'
    if len(authors) == 2:
        by = f'{authors[0]} and {authors[1]}'
    elif len(authors) > 2:
        by = f'{authors[0]} and others'
    return by, translators[0] if translators else ''


def tidy(title):
    """A title on one line, without the words a library adds."""
    title = title.replace('\r', '').split('\n')[0]
    title = re.sub(r'\s+', ' ', title).strip()
    title = re.sub(r'\s*\((Complete|Illustrated|Illustrated Edition)\)$', '', title)
    title = re.sub(r'\s+[—-]+\s*Complete$', '', title)
    title = title.replace("'", '\u2019').replace(' : ', ': ').replace('--', '\u2014')
    title = re.sub(r'"([^"]*)"', '\u201c\\1\u201d', title)
    return re.sub(r'; or,? ', '; or, ', title, flags=re.I)


# Issues of magazines and the project's own indexes, which the shelf of novels
# also holds.
NOT_A_NOVEL = re.compile(
    r'^Index of (the|The) Project|\b(No|Nos|Number)\.? ?\d+.*\b1[789]\d\d\b'
    r'|\b(Magazine|Journal|Paper)\b.*\b1[789]\d\d\b')

VOLUME = re.compile(
    r'[\s,:;.(\u2014\u2013-]+(Vol\.?|Volume|Book|Part)\s*\d+\b.*$', re.I)


def rights(path):
    out = {}
    with open(path, encoding='utf-8') as file:
        for line in file:
            field = line.rstrip('\n').split('\t')
            if len(field) >= 8:
                size = field[8] if len(field) > 8 else ''
                out[field[0]] = (field[1], int(field[2] or 0), int(size or 0))
    return out


def pack(name, text):
    data = text.encode('utf-8')
    maker = zlib.compressobj(9, zlib.DEFLATED, -15)
    packed = maker.compress(data) + maker.flush()
    with open(os.path.join(SOURCE, name), 'wb') as file:
        file.write(packed)
    print(f'{name}: {len(text.splitlines()):,} lines, {len(data):,} bytes, {len(packed):,} packed')


def main():
    with gzip.open(sys.argv[1], 'rt', encoding='utf-8') as file:
        rows = {row['Text#']: row for row in csv.DictReader(file)}
    known = rights(sys.argv[2])
    owned = {number for number, (right, _, _) in known.items() if right.startswith('Copy')}

    # A bucket is enough to sort by, and packs to a quarter of the figure.
    def liked(number):
        return min(9, max(0, known.get(number, ('', 0, 0))[1]).bit_length() // 2)

    # A volume by itself is no use to anybody when the whole can be had.
    whole = {(row['Authors'], tidy(row['Title'])) for row in rows.values() if row['Type'] == 'Text'}
    others = 0

    by_author, count, left_out, unknown = collections.defaultdict(list), 0, 0, 0
    for number, row in rows.items():
        if (row['Type'] != 'Text' or row['Language'] != 'en'
                or 'Category: Novels' not in row['Bookshelves']):
            continue
        if number in owned:
            left_out += 1
            continue
        unknown += number not in known
        author, translator = people(row['Authors'])
        size = known.get(number, ('', 0, 0))[2]
        title = tidy(row['Title'])
        if not title:
            continue
        alone = VOLUME.sub('', title)
        # The app will not cut fewer than 1,500 words into parts, and a file
        # has a licence of 19 kB in it besides.
        if 0 < size < 28_000 or NOT_A_NOVEL.search(title) or alone != title and (row['Authors'], alone) in whole:
            others += 1
            continue
        line = f'{number}\t{(size + 500) // 1000}\t{liked(number)}\t{title}'
        by_author[author].append(line + (f'\t{translator}' if translator else ''))
        count += 1
    text = ''.join(f'@{author}\n' + ''.join(line + '\n' for line in lines)
                   for author, lines in sorted(by_author.items()))
    pack('novels.z', text)
    print(f'{count:,} novels by {len(by_author):,} authors, {left_out} copyrighted left out, '
          f'{unknown} with rights not known, {others} magazines, indexes, single volumes and very short pieces')

    serials = {row[0]: row[1] for row in table('serials.tsv')}
    lines = []
    for row in table('chosen.tsv'):
        numbers, kinds, title = row[:3]
        words, chapters, opening = (row[3:6] + ['0', '0', ''])[:3] if len(row) > 3 else ('0', '0', '')
        first = numbers.split('+')[0]
        if any(number in owned for number in numbers.split('+')) or first not in rows:
            print('left out', title)
            continue
        author, translator = people(rows[first]['Authors'])
        surname = rows[first]['Authors'].split(',')[0].strip()
        # One name written as two in the catalogue, such as Le Sage.
        last = author.split(' and ')[0].split(' ')[-1]
        if surname.replace(' ', '').lower() == last.lower():
            surname = last
        size = sum(known.get(number, ('', 0, 0))[2] for number in numbers.split('+'))
        liked_by = max(known.get(number, ('', 0, 0))[1] for number in numbers.split('+'))
        lines.append((-liked_by, '\t'.join([
            numbers, kinds, words, str((size + 500) // 1000), title.replace("'", '\u2019'),
            author, surname, translator, serials.get(first, ''), opening])))
    lines.sort(key=lambda line: line[0])
    pack('chosen.z', ''.join(line + '\n' for _, line in lines))


if __name__ == '__main__':
    main()
