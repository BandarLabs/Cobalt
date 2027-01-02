"""Makes the reader drive-reading.kobo starts from: two stories kept, and one
of them open at its last page.

    python3 make/fixture.py FOLDER

FOLDER holds the files that apps/instalments/make/fetch.sh fetched. The texts
are written the way the app writes them.
"""
import hashlib
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, '..', '..', 'instalments', 'make'))
from clean import Cleaner, kept, load  # noqa: E402

KEPT, OPEN = ['araby', 'eveline'], 'eveline'


def main():
    with open(os.path.join(HERE, 'first.txt'), encoding='utf-8') as table:
        rows = {line.split('\t')[0]: line.split('\t') for line in table if line[0] != '#'}
    root = os.path.join(HERE, '..', 'fixtures', 'reading')
    shelf = os.path.join(root, 'cobalt-sim-data', 'shortstories')
    state = os.path.join(root, 'cobalt-sim-state', 'shortstories')
    os.makedirs(shelf, exist_ok=True)
    os.makedirs(state, exist_ok=True)

    def write(folder, name, text):
        with open(os.path.join(folder, name), 'w', encoding='utf-8', newline='') as file:
            file.write(text)

    for key in KEPT:
        cleaner = Cleaner(rows[key][6], rows[key][7])
        assert cleaner.run(load(sys.argv[1], rows[key][1]))
        text = kept(cleaner.out)
        write(shelf, f'{key}.txt', text)
        if key == OPEN:
            # Counted in blocks: the title, a line of facts, the words, a rule
            # and the line at the end.
            last = 2 + text.count('\n') + 1
    write(state, 'stories-v1',
          f'short stories 1\nshelf 0\nopen {OPEN}\n' + ''.join(f'kept {key}\n' for key in KEPT))
    place = hashlib.sha256(f'shortstories:{OPEN}'.encode()).hexdigest()
    memory = f'at {last}\nscale 0\nnext-ann 1\n'
    write(state, 'reading-v1', f'rss-reading-v1\n{place}\t{json.dumps(memory)}\n')


if __name__ == '__main__':
    main()
