"""Cleans a plain text file from Project Gutenberg the way the apps do.

The same rules as `clean` and `typeset` in crates/kobo-classics, so the tables
of books can be checked against the real files without the apps. A rule changed
there has to be changed here.
"""
import re

DIVISIONS = {'chapter', 'book', 'part', 'volume', 'canto', 'stave', 'section'}
ALONE = {'prologue', 'epilogue', 'prelude', 'finale', 'conclusion', 'introduction',
         'postscript', 'envoy'}
ORDINALS = {'first', 'second', 'third', 'fourth', 'fifth', 'sixth', 'seventh', 'eighth',
            'ninth', 'tenth', 'last'}
NUMBERS = {'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine', 'ten'}
ELISIONS = {'tis', 'twas', 'twere', 'twill', 'twould', 'twasn', 'tisn', 'em', 'til', 'bout',
            'cause', 'nother', 'un'}
ASIDES = ('[Illustration', '[Picture', '[Footnote')


def letters(text):
    return ''.join(c.lower() for c in text if c.isalnum())


def count(text):
    return sum(any(c.isalnum() for c in word) for word in re.split(r'[\s—]+', text))


def roman(word):
    return bool(word) and len(word) <= 8 and all(c in 'IVXLC' for c in word)


def division(line):
    """Whether a line is the heading of a book, a part or a chapter."""
    words = [word for word in re.split(r'[\W_]+', line) if word]
    if not words:
        return False
    first = words[0].lower()
    if len(words) == 1:
        return roman(words[0]) or first in ALONE or words[0].isdigit() and len(first) <= 2
    second = words[1].lower()
    if first in DIVISIONS:
        return roman(words[1]) or second.isdigit() or second in NUMBERS
    if len(words) > 2:
        return False
    return (first in ORDINALS and second in {'period', 'narrative', 'part', 'book'}
            or first == 'the' and second == 'story')


def shouted(lines):
    found = [c for c in ' '.join(lines) if c.isalpha()]
    return len(found) >= 2 and not any(c.islower() for c in found)


def dashed(text):
    """Hyphens typed in a row as the dash they stood for."""
    def dash(match):
        run = match.group(0).strip(' ')
        if len(run) == 1:
            return match.group(0)
        mark = '—' if len(run) < 4 else '——'
        spaced = match.group(0).startswith(' ') and match.group(0).endswith(' ')
        return mark if spaced else match.group(0).replace(run, mark)
    return re.sub(r' ?-+ ?', dash, text)


def quoted(text):
    """Straight quotation marks turned to face their words."""
    out, before = [], None
    for at, c in enumerate(text):
        if c in '"\'`':
            after = next((d for d in text[at + 1:at + 3] if d != '_'), None)
            opens = (before is None or before.isspace() or before in '([{“‘'
                     or before in '—–' and after is not None and after.isalnum())
            if c == '"':
                c = '“' if opens else '”'
            elif c == '`':
                c = '‘'
            elif opens:
                word = re.match(r'[A-Za-z]*', text[at + 1:]).group(0).lower()
                missing = word in ELISIONS or after is not None and after.isdigit()
                c = '’' if missing else '‘'
            else:
                c = '’'
        out.append(c)
        if c != '_':
            before = c
    return ''.join(out)


def typeset(text):
    text = re.sub(r' ?\[(\d{1,3}|\*|[A-Z])\]', '', text)
    return quoted(dashed(' '.join(text.split())))


def wrapped(lines):
    """Whether lines were cut only because they were full."""
    if len(lines) < 2:
        return False
    widest = max(map(len, lines))
    if widest < (36 if len(lines) > 2 else 44):
        return False
    return all(len(a) + 1 + len(b.split()[0]) > widest for a, b in zip(lines, lines[1:]))


def indent(line):
    return len(line) - len(line.lstrip(' '))


class Cleaner:
    """Finds one work in a file by its first and last words and cleans it.

    `out` holds its blocks as pairs of a mark and the words.
    """

    def __init__(self, opening, closing):
        self.opening, self.closing = letters(opening), letters(closing)
        self.held, self.out, self.latest = [], [], ''
        self.reading = self.done = False
        self.after_heading, self.in_aside, self.after_aside = True, False, False
        self.base = 0

    def run(self, raw):
        """Whether the whole of the work was in the file."""
        group, gap, above = [], 0, 0
        for line in raw.lstrip('\ufeff').split('\n'):
            line = line.rstrip()
            if line.startswith('*** START OF'):
                self.held, group, gap = [], [], 0
            elif line.startswith('*** END OF'):
                break
            elif not line:
                if group:
                    self.close(above, group)
                    group, gap = [], 0
                gap += 1
                if self.done:
                    break
            else:
                if not group:
                    above = gap
                group.append(line)
        if group and not self.done:
            self.close(above, group)
        return self.done

    def close(self, gap, lines):
        if not self.reading:
            if not letters(' '.join(lines)).startswith(self.opening):
                self.held = (self.held + [(gap, lines)])[-6:]
                return
            self.reading = True
            self.base = min(indent(line) for line in (lines[1:] or lines))
            for heading in self.headings_above():
                self.keep(*heading)
            self.after_heading = True
        self.latest = (self.latest + letters(' '.join(lines)))[-len(self.closing):]
        self.keep(gap, lines)
        self.done = self.latest == self.closing

    def headings_above(self):
        start = len(self.held)
        while start > 0:
            gap, lines = self.held[start - 1]
            if gap < 2:
                break
            above = start >= 2 and division(self.held[start - 2][1][0].strip())
            if not (len(lines) <= 4 and division(lines[0].strip())
                    or len(lines) <= 3 and above and shouted(lines)):
                break
            start -= 1
        return self.held[start:]

    def keep(self, gap, lines):
        if self.after_aside:
            gap, self.after_aside = min(gap, 1), False
        pairs = [(max(0, indent(line) - self.base), line.strip().strip('|').strip())
                 for line in lines]
        whole = ' '.join(text for _, text in pairs)
        if self.in_aside or re.fullmatch(r'\d{4,5}m', whole) or whole.startswith(ASIDES):
            self.in_aside = whole.count('[') + self.in_aside > whole.count(']')
            self.after_aside = True
            return
        if not any(c.isalnum() for c in whole):
            if self.out and self.out[-1][0] != 'R' and not self.after_heading:
                self.out.append(('R', ''))
            return
        pairs = [(step, text) for step, text in pairs
                 if any(c.isalnum() for c in text) and text not in ('/c', 'c/', '/c/')]
        if not pairs:
            return
        texts = [text for _, text in pairs]
        whole = ' '.join(texts)
        if len(texts) <= 4 and len(whole.encode()) <= 240 and division(texts[0]):
            self.out.append(('1', typeset(texts[0])))
            if texts[1:]:
                self.out.append(('2', typeset(' '.join(texts[1:]))))
            self.after_heading = True
            return
        letter = whole.startswith(('"', '“')) or whole.endswith((':', '—', '-'))
        if self.after_heading and len(texts) <= 3 and shouted(texts) and not letter:
            self.out.append(('2', typeset(whole)))
            return
        kind = self.prose_kind(pairs, texts, whole, gap)
        if kind in 'FPS':
            self.after_heading = False
        if kind == 'V':
            least = min(step for step, _ in pairs)
            self.out.append((kind, '\t'.join(
                '\u2003' * min(6, (step - least) // 2) + typeset(text) for step, text in pairs)))
        else:
            self.out.append((kind, typeset(whole)))

    def prose_kind(self, pairs, texts, whole, gap):
        if all(step >= 2 for step, _ in pairs):
            return 'Q' if wrapped(texts) else 'V'
        if len(texts) >= 2 and all(len(t) <= 52 for t in texts[:-1]) and not wrapped(texts):
            return 'V'
        if self.after_heading:
            return 'F'
        scene = (gap >= 2 and self.out and self.out[-1][0] in 'PFS' and len(whole) >= 24
                 and not whole[0].islower() and whole[0] not in '—-' and not shouted(texts))
        return 'S' if scene else 'P'


def load(folder, number):
    """A downloaded file with its line ends made plain."""
    with open(f'{folder}/pg{number}.txt', encoding='utf-8') as file:
        return file.read().replace('\r\n', '\n')


def kept(blocks):
    """The text as an app keeps it: a mark, the words and a line break."""
    return ''.join(f'{mark}{text}\n' for mark, text in blocks)
