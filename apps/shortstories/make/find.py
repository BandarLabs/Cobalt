"""Makes src/stories.z from make/chosen.txt and the real files.

    python3 -I make/find.py FOLDER [--write]

FOLDER holds the files of Project Gutenberg as NUMBER.gz. Every story is found
in its collection by its heading, measured, and cleaned the way the app cleans
it, from the first and last words found here. A story that cannot be found, or
that does not come out whole, is left out and named.

make/first.txt is the table the app was first given out with. Its stories keep
their short names and their first and last words, so a place kept in one of
them is still good.
"""
import gzip
import os
import re
import sys
import unicodedata
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, '..', '..', 'instalments', 'make'))
from clean import ASIDES, Cleaner, count, division, letters, shouted  # noqa: E402

PIECE = 256 * 1024
MOST, LEAST = 16_000, 350
OPENING = 170
COUNTED = 'ONE|TWO|THREE|FOUR|FIVE|SIX|SEVEN|EIGHT|NINE|TEN|ELEVEN|TWELVE'
NUMBER = re.compile(rf'^\s*(?:(?:[IVXLC]+|\d+|(?:CHAPTER|Chapter|No\.|Story)\s*[IVXLC\d]+)'
                    rf'(?:\s*[.:)\u2014-]+\s*|\s+)|(?:{COUNTED})\s*[.:]?\s*(?:--|\u2014)\s*)(?=\S)')
DIGITS = 'zero one two three four five six seven eight nine'.split()


def words(group):
    return ' '.join(' '.join(group).split())


def bare(line):
    """A line of a list of contents, or a heading, without its numbers."""
    line = line.strip(' _*=~"“”|')
    if re.search(r'(\s{2,}|\.{2,}|\s)\d+\s*$', line):
        line = re.sub(r'[\s._]*\d+\s*$', '', line)
    return NUMBER.sub('', line) or line


def name(line):
    return letters(re.sub(r'\[\d+\]', '', bare(line)).replace('_', ''))


def prose(group):
    lines = [line.strip() for line in group]
    return (len(lines) >= 3 and sum(map(len, lines[:-1])) / (len(lines) - 1) > 52
            and not re.search(r'\d\s*$', group[0]))


class File:
    """A collection, its groups of lines and the headings in it."""

    def __init__(self, folder, number):
        path = os.path.join(folder, f'{number}.gz')
        self.sent = gzip.open(path, 'rb').read()
        raw = self.sent.decode('utf-8', 'replace').lstrip('\ufeff')
        self.crlf = 2 if '\r\n' in raw[:5000] else 1
        raw = raw.replace('\r\n', '\n')
        self.head = raw[:4000]
        start, end = raw.find('*** START OF'), raw.find('*** END OF')
        end = end if end > 0 else len(raw)
        self.lines = raw[start:end].split('\n')[1:]
        at = len(raw[:start].encode()) + raw[:start].count('\n') * (self.crlf - 1)
        self.groups, group, gap, first = [], [], 0, 0
        for row, line in enumerate(self.lines + ['']):
            at += len(line.encode()) + self.crlf
            if line.strip():
                if not group:
                    first = row
                group.append(line)
            else:
                if group:
                    self.groups.append((gap, group, first, at))
                    group, gap = [], 0
                gap += 1
        self.whole = [words(group) for _, group, _, _ in self.groups]
        self.said = [letters(text) for text in self.whole]
        self.size = [len(text.split()) for text in self.whole]
        self.listed = self.contents()
        self.edges = self.headings()

    def field(self, field):
        found = re.search(rf'^{field}: (.*(?:\n +.*)*)', self.head, re.M)
        return ' '.join(found.group(1).split()) if found else ''

    def translator(self):
        """Who put the collection into English, as the file itself says."""
        said = self.field('Translator')
        if said:
            return re.sub(r'\s*\([^)]*\)', '', said)
        for text in self.whole[:40]:
            found = re.search(r'(?i)translated (?:from [\w\s]+? )?by\s+([A-Z][^,;\[\d]{4,60})', text)
            if found:
                return found.group(1).title().strip(' ._') if found.group(1).isupper() else found.group(1).strip(' ._')
        return ''

    def contents(self):
        listed, seen = set(), False
        for at, (_, group, _, _) in enumerate(self.groups):
            if not seen:
                seen = letters(words(group)[:60]).startswith(('contents', 'tableofcontents', 'contains'))
                if at > 400:
                    break
                continue
            if prose(group) or len(listed) > 400:
                break
            # The first heading said again is where the book begins.
            if len(listed) >= 3 and len(group) == 1 and name(group[0]) in listed:
                break
            for line in group:
                key = name(line)
                if 3 <= len(key) <= 80 and not division(bare(line)):
                    listed.add(key)
        return listed

    def headings(self):
        inside, loud = [], []
        for at, (gap, group, _, _) in enumerate(self.groups):
            if len(group) > 4 or self.size[at] > 22 or not self.said[at]:
                continue
            if division(group[0].strip()) and len(group) == 1:
                continue
            if self.names(at) & self.listed and gap >= 1:
                inside.append(at)
            if gap >= 2 and shouted([bare(group[0])]) and not division(self.whole[at]):
                loud.append(at)

        def stories(edges):
            ends = edges[1:] + [len(self.groups)]
            return sum(sum(self.size[a + 1:b]) >= 500 for a, b in zip(edges, ends))
        self.by_contents = stories(inside) >= 3
        if self.by_contents:
            return inside
        # A list with no word over it: titles near the start that stand alone
        # again further on.
        early = {name(line) for _, group, _, _ in self.groups[:60] for line in group
                 if len(line.split()) <= 12 and len(name(line)) >= 3}
        again = [at for at, (gap, group, _, _) in enumerate(self.groups)
                 if at > 3 and gap >= 2 and len(group) <= 3 and self.size[at] <= 14
                 and self.names(at) & early and not division(group[0].strip())]
        if stories(again) > max(2, stories(loud) // 2) and stories(again) >= 3:
            self.by_contents = True
            return again
        return loud

    def names(self, at):
        group = self.groups[at][1]
        found = {name(group[0]), name(self.whole[at]), name(' '.join(group[:2])), self.said[at]}
        if len(group) >= 2 and division(group[0].strip()):
            found.add(name(' '.join(group[1:])))
        return found

    def every_heading(self):
        """Every line that stands alone the way a title does, for a file whose
        headings follow no rule of their own."""
        return sorted(set(self.edges) | {
            at for at, (gap, group, _, _) in enumerate(self.groups)
            if gap >= 3 and len(group) <= 3 and 0 < self.size[at] <= 12 and self.said[at]
            and not division(self.whole[at]) and self.whole[at][:1].isupper()
            and not re.search(r'[.!?,;”"]$', self.whole[at])})

    def find(self, title):
        found = self.between(title)
        if not found:
            strict, self.edges = self.edges, self.every_heading()
            found = self.between(title)
            self.edges = strict
        return found

    def between(self, title):
        """Where a story starts and ends, as (heading, last group + 1)."""
        want = {letters(title)}
        want.add(re.sub(r'^the', '', letters(title)))
        want.add(re.sub(r'^theadventureof', '', letters(title)))
        met = []
        if not hasattr(self, 'known'):
            self.known = []
            for at in range(len(self.groups)):
                if len(self.groups[at][1]) <= 5 and self.size[at] <= 30 and (
                        at > 60 or not re.search(r'\D\s\d{2,3}[ _]*$', self.whole[at])):
                    names = self.names(at)
                    loose = {re.sub(r'^(theadventureof|the)', '', key) for key in names}
                    self.known.append((at, names, loose))
            self.edge = set(self.edges)
        for at, names, loose in self.known:
            if want & (names | loose):
                score = 2
            elif at in self.edge and len(letters(title)) >= 8 and any(
                    key.startswith(letters(title)) or key.endswith(letters(title))
                    or len(key) >= 10 and letters(title).startswith(key) for key in names):
                score = 1
            else:
                continue
            # A title with another one of the list right under it is a line of
            # the list, whatever its style, unless there is no better one.
            if at + 1 < len(self.groups) and self.names(at + 1) & self.listed - names \
                    and self.size[at + 1] <= 12:
                score -= 1
            # A heading printed twice, or the title said again in the story.
            end = next((edge for edge in self.edges if edge > at
                        and (edge > at + 3 or sum(self.size[at + 1:edge]) > 60)
                        and not self.names(edge) & names),
                       len(self.groups))
            told = sum(self.size[at + 1:end])
            if not LEAST <= told <= MOST:
                continue
            met.append((score, told, at, end))
        if met:
            # The longest text under the title, and of two headings over the
            # same text the later one: the first is on a title page.
            surest = max(row[0] for row in met)
            met = [row for row in met if row[0] == surest]
            longest = max(row[1] for row in met)
            return max(row[2:] for row in met if row[1] >= longest * 0.8)
        # A file with one story in it, whatever headings there are inside.
        want = letters(title)
        if letters(self.field('Title')).startswith(want) and sum(self.size) <= MOST * 1.1:
            at = max((at for at in range(min(len(self.groups), 60)) if want in self.names(at)
                      or self.said[at].startswith(want) and self.size[at] < 20), default=None)
            if at is not None:
                return at, len(self.groups)
        return None


PRINTERS = re.compile(r'(?i)\b(printed|printers?|press|limited|ltd|publish\w*|& co|street|edition|'
                      r'massachusetts|the end of|london|new york)\b')


def beside(group):
    """Whether a group is a heading, a plate, a date or the end of a file."""
    text = words(group)
    said = letters(text)
    return (not said or division(group[0].strip()) and len(group) <= 2
            or text.startswith(ASIDES + ('End of', '[', '{')) or bool(re.fullmatch(r'\d{4,5}m', text))
            or said in {'theend', 'finis', 'end', 'contents'} or said.startswith('theendof')
            or bool(re.fullmatch(r'[(\[]?(?:[A-Z][a-z]+,? )?\d*,? ?1[789]\d\d[.)\]]*', text))
            or bool(re.match(r'(?i)(by|translated|from the|copyright)\b', text)) and len(group) <= 4
            and len(text) < 160 and not text.endswith(('.', '”', '"')) or
            len(group) <= 3 and shouted(group) and len(text) < 90)


ABOUT_IT = re.compile(r'(?i)\b(extract|story|stories|tale|edition|published|author|ballad|apologi|see|translat\w*|'
                      r'swedish of|appeared|written|sketch|romance|dedicated)\b')


def under_a_title(text, title):
    """Whether a line between a title and its story is about the story."""
    size = len(text.split())
    inside = re.fullmatch(r'_*[(\[].*[)\]][_.]*', text, re.S)
    slanted = re.fullmatch(r'[_(\[]+.*[_)\].]+', text, re.S)
    return bool(inside and size <= 45 or slanted and size <= 45 and ABOUT_IT.search(text)
                or slanted and size <= 6 and re.match(r'_*(To|For)\b', text)
                or size <= 12 and re.match(r'(?i)_*(by|the translation by|published|copyright|to my|dedicated)\b', text)
                or size <= 14 and re.match(r'(as first published|(first president|member) (of the )?brazilian)', text, re.I)
                or size <= 9 and re.match(r'(?:[IVX]+|\d+)\. ', text) and not text.endswith('.')
                or letters(text) == letters(title))


def spelling(file):
    raw = '\n'.join(file.lines)
    british = len(re.findall(r'\b(?:colour|honour|favour|neighbour|grey)', raw))
    american = len(re.findall(r'\b(?:color|honor|favor|neighbor|gray)', raw))
    return 'en-US' if american > british else 'en-GB'


def opened_with(text):
    """The first paragraphs, without what is said about the story before it."""
    text = [paragraph.replace('\t', ' ') for paragraph in text[:14]]
    while len(text) > 6 and re.match(r'[\[(—]|\W*Author of', text[0]):
        text = text[1:]
    return text[:8]


def quietly(text):
    """A first line whose first words a printer set in capitals, in the letters
    it would have further on."""
    found = re.match(r"([\u201c\u2018]?)((?:(?:[A-Z\u00c0-\u00de\u2019'.]{2,}|I|A)(?=[ ,\u2014])[ ,]*)+)", text)
    if not found or sum(letter.isupper() for letter in found.group(2)) < 2:
        return text
    first, *others = found.group(2).split(' ')
    is_small = first in {'I', 'A', 'AN', 'THE', 'IT', 'IN', 'AT', 'ON', 'THIS'}
    said = [first.capitalize()] + [
        word if word in {'I', ''} else word.lower() if is_small else word.capitalize() for word in others]
    return found.group(1) + ' '.join(said) + text[found.end():]


def start_of(text, most):
    """The first words of a story, marked where they stop."""
    text = [quietly(text[0])] + text[1:] if text else text
    kept, total = [], 0
    for paragraph in text:
        said = paragraph.split()
        if total + len(said) > most:
            kept.append(' '.join(said[:most - total]).rstrip(' ,.;:—') + '…')
            break
        kept.append(paragraph)
        total += len(said)
    return '\x01'.join(kept)


def measure(file, title, span):
    """The row of a story, or a reason why it cannot be had."""
    first, end = span[0] + 1, span[1]
    while first < end and (beside(file.groups[first][1])
                           or letters(title) in file.names(first) and file.size[first] < 15
                           or under_a_title(file.whole[first], title)
                           or file.size[first] <= 8 and first - span[0] < 6
                           and file.said[first] in file.said[:span[0]]):
        first += 1
    last = end - 1

    def is_after(at):
        """Whether a group at the foot of a story is not part of it."""
        text = file.whole[at]
        said_so = file.whole[at - 1].endswith((':', ',', '--', '—')) and letters(text) != 'theend'
        if said_so and file.size[at] <= 40 and not text.startswith('['):
            return False
        return beside(file.groups[at][1]) or (
            file.size[at] <= 14 and not re.search(r'[.!?”"’\']$', text) and bool(PRINTERS.search(text)))
    for at in range(first, last + 1):
        if re.search(r'(?i)^\W*(?:transcriber|footnotes?:?\W*$|notes:?\W*$|the end\W*$|errata\b|corrections?\W*$|'
                    r'typographical errors|the following (?:typo|changes|correct)|the riverside press|'
                    r'little, brown|by the same author)|crown 8vo|\b1[26]mo\b|x-header|^printed (?:in|by)|\$\d\.\d\d\W*$', file.whole[at]) and (
                at > first + (last - first) // 2 or at > first + 5 and re.search(r'\b1[26]mo\b', file.whole[at])):
            last = at - 1
            break
    while last > first and is_after(last):
        last -= 1
    if last - first < 2:
        return None, 'nothing under its heading'
    start, size = file.whole[first].split(), 7
    while size < len(start) and any(
            said.startswith(letters(' '.join(start[:size]))) for said in file.said[:first]):
        size += 1
    opening = ' '.join(start[:size])
    if any(said.startswith(letters(opening)) for said in file.said[:first]):
        return None, 'its first words are elsewhere too'
    finish, size = file.whole[last].split(), 6
    while size < len(finish) and any(
            said.endswith(letters(' '.join(finish[-size:]))) for said in file.said[first:last]):
        size += 1
    closing = ' '.join(finish[-size:])
    if any(said.endswith(letters(closing)) for said in file.said[first:last]):
        closing = ' '.join(file.whole[last - 1].split()[-5:]) + ' ' + closing
    before = file.groups[max(0, first - 7)][2]
    after = file.groups[last + 1][2] + 1 if last + 1 < len(file.groups) else len(file.lines)
    raw = '\n'.join(file.lines[before:after]) + '\n\n'
    cleaner = Cleaner(opening, closing)
    if not cleaner.run(raw):
        return None, 'the words found for it do not find it'
    total = sum(count(text) for _, text in cleaner.out)
    whole = sum(count(text) for text in file.whole[first:last + 1])
    if abs(total - whole) > max(40, whole // 25):
        return None, f'{total} words kept of {whole}'
    if not LEAST <= total <= MOST:
        return None, f'{total} words'
    told = opened_with([text for mark, text in cleaner.out if mark in 'FPSQ'])
    doubts = []
    if not re.search(r'[.!?”’"\'—)_*\]…]$', file.whole[last]):
        doubts.append('ends "' + file.whole[last][-40:] + '"')
    if file.whole[first][:1].islower():
        doubts.append('starts "' + file.whole[first][:40] + '"')
    if not file.by_contents and end < len(file.groups):
        doubts.append('next "' + file.whole[end][:40] + '"')
    over = re.search(r'(?i)translat(?:ed|ion)\b[\w\s]*? by\s+([A-Z][\w. ]{4,40})',
                     ' '.join(file.whole[span[0]:first]))
    return (opening, closing, total, file.groups[last][3], start_of(told, OPENING), first,
            doubts, over.group(1).strip(' .') if over else ''), None


def short_name(title, author, taken):
    plain = unicodedata.normalize('NFKD', title.replace('æ', 'ae').replace('ø', 'o').replace('œ', 'oe').replace('Æ', 'Ae').replace('ł', 'l'))
    plain = re.sub(r"[’'‘]", '', ''.join(c for c in plain if not unicodedata.combining(c)).lower())
    plain = re.sub(r'\d', lambda digit: ' ' + DIGITS[int(digit.group())] + ' ', plain)
    key = re.sub(r'[^a-z]+', '-', plain).strip('-')
    key = re.sub(r'^(?:the|an?)-', '', key)[:40].strip('-')
    if key in taken:
        plain = unicodedata.normalize('NFKD', author.split()[-1].lower())
        key += '-' + re.sub(r'[^a-z]', '', plain)
    while key in taken:
        key += '-again'
    return key


def chosen():
    author = numbers = kinds = None
    for line in open(os.path.join(HERE, 'chosen.txt'), encoding='utf-8'):
        line = line.strip()
        if line.startswith('@'):
            author, numbers, kinds = [field.strip() for field in line[1:].split('|')]
        elif line and not line.startswith('#'):
            for title in line.split(' / '):
                found = re.fullmatch(r'(.*\S):([A-Z]+)', title.strip())
                own = found.group(2) if found else kinds
                yield (found.group(1) if found else title.strip()), author, numbers.split(), own


def in_order(rows):
    """The order they stand in on every shelf: the ones most people have heard
    of, those the app was first given out with, and then one by each author in
    turn, so that no shelf opens with a page of one person."""
    by_key = {row[0]: row for row in rows}
    first = [line.strip() for line in open(os.path.join(HERE, 'best.txt'), encoding='utf-8')
             if line.strip() and not line.startswith('#')]
    first += [line.split('\t')[0] for line in open(os.path.join(HERE, 'first-kinds.tsv'), encoding='utf-8')]
    turns, count = {}, {}
    for at, key in enumerate(dict.fromkeys(first)):
        turns[key] = (0, at)
    authors = {}
    for title, author, _, _ in chosen():
        authors.setdefault(author, len(authors))
    for row in rows:
        if row[0] not in turns:
            count[row[3]] = count.get(row[3], 0) + 1
            turns[row[0]] = (count[row[3]], authors.get(row[3], len(authors)))
    assert all(key in by_key for key in first), [key for key in first if key not in by_key]
    return sorted(rows, key=lambda row: turns[row[0]])


def main():
    folder = sys.argv[1]
    files, rows, taken, missing, doubtful = {}, [], set(), [], []

    def opened(number):
        if number not in files:
            try:
                files[number] = File(folder, number)
            except OSError:
                files[number] = None
        return files[number]
    kinds_of = dict(line.split('\t') for line in open(os.path.join(HERE, 'first-kinds.tsv'), encoding='utf-8').read().splitlines())
    known = set()
    for line in open(os.path.join(HERE, 'first.txt'), encoding='utf-8'):
        if line.startswith('#'):
            continue
        key, number, title, author, translator, language, opening, closing, total, thousands = line.rstrip('\n').split('\t')
        file = opened(number)
        told, reach = '', int(thousands) * 1000
        if file:
            starts = [at for at, said in enumerate(file.said) if said.startswith(letters(opening))]
            if starts:
                span = (starts[0] - 1, next((at + 1 for at in range(starts[0], len(file.said))
                        if ''.join(file.said[max(0, at - 1):at + 1]).endswith(letters(closing))), len(file.said)))
                cleaner = Cleaner(opening, closing)
                cleaner.run('\n'.join(file.lines[file.groups[max(0, starts[0] - 6)][2]:]))
                told = start_of(opened_with([text for mark, text in cleaner.out if mark in 'FPSQ']), OPENING)
                reach = file.groups[span[1] - 1][3]
                known.add((number, starts[0]))
        taken.add(key)
        rows.append([key, number, title, author, translator, language, opening, closing, total, reach, kinds_of[key], told])
    have = {(row[2].lower(), row[3]) for row in rows}
    for title, author, numbers, kinds in chosen():
        if (title.lower(), author) in have:
            continue
        why = 'no such heading'
        for number in numbers:
            file = opened(number)
            span = file and file.find(title)
            if not span:
                continue
            row, why = measure(file, title, span)
            if row:
                break
        else:
            missing.append(f'{author}: {title}: {why}')
            continue
        opening, closing, total, reach, told, first, doubts, over = row
        if (number, first) in known:
            continue
        known.add((number, first))
        have.add((title.lower(), author))
        key = short_name(title, author, taken)
        taken.add(key)
        if doubts:
            doubtful.append(f'{number} {title} ({total}): ' + '; '.join(doubts))
        translator = ''
        if author in FOREIGN:
            translator = BY.get(number) or BY.get(author) or over or file.translator() or '?'
        rows.append([key, number, title, author, translator, spelling(file), opening, closing, str(total), reach, kinds, told])
    for row in rows:
        pieces = -(-row[9] // PIECE)
        file = files.get(row[1])
        row[9] = str(round(min(len(file.sent) if file else 10**9, pieces * PIECE) / 1000))
    rows = in_order(rows)
    for line in missing:
        print('MISSING', line)
    for line in doubtful:
        print('DOUBT', line)
    seen = {}
    for row in rows:
        if row[3] in FOREIGN:
            seen.setdefault((row[1], row[3], row[4]), 0)
    for (number, author, translator) in sorted(seen, key=lambda k: k[1]):
        print('TRANSLATOR', number, author, '|', translator)
    print(len(rows), 'stories by', len({row[3] for row in rows}), 'authors in', len({row[1] for row in rows}), 'files,',
          sum(int(row[8]) for row in rows), 'words;', len(missing), 'missing')
    if '--write' in sys.argv:
        made = ''.join('\t'.join(row) + '\n' for row in rows).encode()
        packer = zlib.compressobj(9, zlib.DEFLATED, -15)
        packed = packer.compress(made) + packer.flush()
        with open(os.path.join(HERE, '..', 'src', 'stories.z'), 'wb') as table:
            table.write(packed)
        print(len(made), 'bytes,', len(packed), 'packed')


# What the files say in more words than there is room for, or only in a
# preface. A question mark is a book that does not name its translator.
BY = {
    'Guy de Maupassant': 'Albert M. C. McMaster and others',
    'Anton Chekhov': 'Constance Garnett',
    'Gustavo Adolfo Bécquer': 'Cornelia Frances Bates and Katharine Lee Bates',
    'Alexander Kuprin': 'Stephen Graham and Rosa Savary Graham',
    '58406': 'S. Koteliansky and J. M. Murry',
    'Maurice Leblanc': 'Alexander Teixeira de Mattos',
    '55861': 'Dora B. Montefiore, Emily Jakowleff and Vera Volkhovsky',
    '2518': 'C. F. Andrews and others',
    '34757': 'various hands',
    '33525': 'various hands',
}

FOREIGN = set('''Anton Chekhov|Guy de Maupassant|Rabindranath Tagore|Alexander Pushkin|Nikolai Gogol|Nikolai Leskov
Leo Tolstoy|Selma Lagerlöf|Ryūnosuke Akutagawa|Prosper Mérimée|Théophile Gautier|François Coppée|Honoré de Balzac
Maxim Gorky|Leonid Andreyev|Ivan Turgenev|Vladimir Korolenko|Alexander Kuprin|Ivan Bunin|Fyodor Sologub
Henryk Sienkiewicz|Gottfried Keller|Paul Heyse|Ludwig Tieck|E. T. A. Hoffmann|Arthur Schnitzler
Hans Christian Andersen|J. P. Jacobsen|Alexander Kielland|Jonas Lie|Per Hallström|Hjalmar Söderberg
Verner von Heidenstam|Giovanni Verga|Gustavo Adolfo Bécquer|Machado de Assis|Medeiros e Albuquerque|Coelho Netto
Carmen Dolores|Isaac Loeb Peretz|Sholem Aleichem|Maurice Leblanc|Władysław Reymont|Stefan Żeromski
Pedro Antonio de Alarcón|Emilia Pardo Bazán|Edmondo De Amicis'''.replace('\n', '|').split('|'))

if __name__ == '__main__':
    main()
