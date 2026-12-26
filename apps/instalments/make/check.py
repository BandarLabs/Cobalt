"""Checks src/novels.txt against the real files and fills in its figures.

    python3 make/check.py FOLDER            says what differs
    python3 make/check.py FOLDER --write    puts it right

FOLDER holds the files make/fetch.sh fetched.
"""
import os
import re
import statistics
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from clean import Cleaner, kept, letters, load  # noqa: E402
from cut import WORDS_A_MINUTE, joints, readings  # noqa: E402

PIECE = 256 * 1024
TABLE = os.path.join(HERE, '..', 'src', 'novels.txt')


def header(raw, name):
    found = re.search(rf'^{name}: (.*)$', raw[:3000], re.M)
    return found.group(1).strip() if found else ''


def sent(folder, number, blocks_end):
    """How many bytes come over before the app has the last words."""
    size = os.path.getsize(f'{folder}/pg{number}.txt')
    pieces = -(-blocks_end // PIECE)
    return min(size, pieces * PIECE)


def closing_at(raw, opening, closing):
    """Where in the file, in bytes, the paragraph with the last words ends."""
    want, latest, at, reading, end = letters(closing), '', 0, False, 0
    first = letters(opening)
    for group in re.split(r'(\n[ \t]*\n)', raw):
        at += len(group.encode()) + group.count('\n')
        text = letters(group)
        reading = reading or text.startswith(first)
        if reading and text:
            latest = (latest + text)[-len(want):]
            if latest == want:
                end = at
                break
    return end


def main():
    folder, write = sys.argv[1], '--write' in sys.argv
    lines, differs = [], False
    for line in open(TABLE, encoding='utf-8'):
        if line.startswith('#'):
            lines.append(line)
            continue
        fields = line.rstrip('\n').split('\t')
        number, title, author, translator, _, _, opening, closing = fields[:8]
        raw = load(folder, number)
        cleaner = Cleaner(opening, closing)
        if not cleaner.run(raw):
            sys.exit(f'{number}: the first or last words are not in the file')
        found = joints(cleaner.out)
        text = kept(cleaner.out)
        assert found[-1][0] == len(text.encode()), 'the joints and the text differ in length'
        words = found[-1][1]
        parts, spans = [], []
        for minutes in (10, 20, 30):
            cut = readings(found, minutes * WORDS_A_MINUTE)
            parts.append(len(cut))
            lengths = [(found[b][1] - found[a][1]) / WORDS_A_MINUTE for a, b in cut]
            spans.append(f'{min(lengths):.0f} to {max(lengths):.0f}, middle '
                         f'{statistics.median(lengths):.0f}')
        thousands = round(sent(folder, number, closing_at(raw, opening, closing)) / 1000)
        filled = fields[:8] + [str(words), str(thousands), ' '.join(map(str, parts))]
        differs = differs or filled != fields
        lines.append('\t'.join(filled) + '\n')
        print(f'{number} {title} | file says: {header(raw, "Title")} | {header(raw, "Author")}'
              f' | {header(raw, "Translator")}')
        print(f'   {words} words, {len(text.encode())} bytes kept, {thousands} kB sent, '
              f'{len(found)} joints, parts {parts}, minutes {spans}')
    if write:
        open(TABLE, 'w', encoding='utf-8').write(''.join(lines))
    elif differs:
        sys.exit('the figures in the table differ from the files')


if __name__ == '__main__':
    main()
