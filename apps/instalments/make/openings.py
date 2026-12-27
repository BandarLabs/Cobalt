"""Puts what was measured in the real files into make/chosen.tsv.

    python3 -I make/openings.py measured.tsv

measured.tsv is what the app's own rules made of the files: the number, the
words, the chapters and the first lines of each novel. make/sample.sh writes it.
A novel the rules refused has no words, and is taken out and named.
"""
import os
import re
import sys

# Where the first lines of the story start, when the file has the name of the
# chapter, a summary of it, a motto or a dedication in one piece with them.
STARTS = {
    '82': 'In that pleasant district', '146': 'Once on a dark',
    '155': 'In the first part', '169': 'Long ago there', '471': 'Few have been',
    '2500': 'In the shade', '2667': 'I was ever', '3154': 'Some years before',
    '3285': 'On the human', '3610': '\u201cMiss Winter', '3629': 'When Frank',
    '4084': 'In a certain county', '6593': 'An author ought',
    '8387': 'It was during', '9911': 'At two', '11214': 'It was at the close',
    '11521': 'I, Martin', '13159': 'At the time', '15779': 'Three marshes',
    '20532': 'Mr. Jeremy', '36494': 'My life', '39162': 'Until he',
    '43936': 'Dorothy lived', '78542': 'IT was',
}
# Files where the first lines are a summary of the chapter too long to see
# past, a preface by the author or a dedication. These are shown without first
# lines.
WITHOUT = {'308', '1569', '2183', '33797'}

# Names among the words a printer set in capitals at the head of a book.
NAMES = set("""alexievna barbara bassington blanc bruss conte diomed england
    francesca gantry louis mag petronius sieur smith spade\u2019s""".split())

TABLE = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'chosen.tsv')


def quietly(text):
    """First words that a printer set in capitals, in the letters they would
    have further on."""
    found = re.match(r"([\u201c\u2018]?)((?:(?:[A-Z\u2019'.]{2,}|[IA])(?=[ ,!?\u2014])[ ,]*)+)", text)
    if not found or not re.search('[A-Z]{2}', found.group(2)):
        return text
    first, *others = found.group(2).split(' ')
    said = [first if first == 'I,' else first.capitalize()]
    for word in others:
        bare = word.lower().strip(',')
        said.append(word if word == 'I' else word.capitalize() if bare in NAMES else word.lower())
    return found.group(1) + ' '.join(said) + text[found.end():]


def opening_of(numbers, text):
    first = numbers.split('+')[0]
    if first in WITHOUT:
        return ''
    start = STARTS.get(first)
    if start is None:
        return quietly(text)
    at = text.find(start)
    if at < 0:
        print('not found in the opening of', numbers + ':', start)
        return ''
    return quietly(text[at:])


def main():
    measured = {}
    with open(sys.argv[1], encoding='utf-8') as file:
        for line in file:
            number, words, chapters, opening = line.rstrip('\n').split('\t')
            measured[number] = (words, chapters, opening)
    out, without, refused = [], [], []
    with open(TABLE, encoding='utf-8') as file:
        for line in file:
            field = line.rstrip('\n').split('\t')
            if line.startswith('#') or not line.strip():
                out.append(line)
                continue
            found = measured.get(field[0])
            if found and found[0] == '0':
                refused.append(f'{field[2]}: {found[2]}')
                continue
            if found:
                found = (found[0], found[1], opening_of(field[0], found[2]))
                field = field[:3] + list(found)
            elif len(field) < 6:
                without.append(field[2])
            out.append('\t'.join(field) + '\n')
    with open(TABLE, 'w', encoding='utf-8') as file:
        file.writelines(out)
    print(len(out), 'kept')
    print('refused:', '; '.join(refused) or 'none')
    print('not measured:', '; '.join(without) or 'none')


if __name__ == '__main__':
    main()
