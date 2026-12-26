"""Makes the reader drive-reading.kobo starts from: three parts of a novel read,
and the fourth open at its last page.

    python3 make/fixture.py FOLDER

FOLDER holds the files make/fetch.sh fetched. The text and its map are written
the way the app writes them.
"""
import hashlib
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from clean import Cleaner, kept, load  # noqa: E402
from cut import WORDS_A_MINUTE, encode, joints, readings  # noqa: E402

NUMBER, MINUTES, READ = '2852', 20, 3
# Monday 7 December 2026.
FIRST_DAY = 20794


def main():
    row = next(line.rstrip('\n').split('\t')
               for line in open(os.path.join(HERE, '..', 'src', 'novels.txt'), encoding='utf-8')
               if line.startswith(NUMBER))
    cleaner = Cleaner(row[6], row[7])
    assert cleaner.run(load(sys.argv[1], NUMBER))
    found = joints(cleaner.out)
    parts = [(found[a][0], found[b][0])
             for a, b in readings(found, MINUTES * WORDS_A_MINUTE)]
    root = os.path.join(HERE, '..', 'fixtures', 'reading')
    shelf = os.path.join(root, 'cobalt-sim-data', 'instalments')
    state = os.path.join(root, 'cobalt-sim-state', 'instalments')
    os.makedirs(shelf, exist_ok=True)
    os.makedirs(state, exist_ok=True)

    def write(folder, name, text):
        with open(os.path.join(folder, name), 'w', encoding='utf-8', newline='') as file:
            file.write(text)

    write(shelf, f'pg{NUMBER}.txt', kept(cleaner.out))
    write(shelf, f'pg{NUMBER}.map', encode(found))
    lines = ['instalments 1', f'current {NUMBER}', f'open {parts[READ][0]}',
             f'novel {NUMBER} {MINUTES} 127 {parts[READ][0]} {FIRST_DAY + READ - 1} reading']
    lines += [f'read {a} {b} {FIRST_DAY + at}' for at, (a, b) in enumerate(parts[:READ])]
    write(state, 'courses-v1', '\n'.join(lines) + '\n')

    # The place in the open part, in the record every reading app shares. It
    # is counted in blocks: the heading, one line of facts, the words, a rule
    # and two lines at the end.
    start, end = parts[READ]
    blocks = kept(cleaner.out).encode()[start:end].count(b'\n')
    place = hashlib.sha256(f'instalments:{NUMBER}:{start}'.encode()).hexdigest()
    memory = f'at {2 + blocks + 2}\nscale 0\nnext-ann 1\n'
    write(state, 'reading-v1', f'rss-reading-v1\n{place}\t{json.dumps(memory)}\n')


if __name__ == '__main__':
    main()
