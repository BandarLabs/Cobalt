#!/usr/bin/env python3
"""Writes the kept paper the offline route opens.

Every story, name and place in it was made up for this file, so the paper can
be shown and redistributed without anybody's permission. The picture is drawn
here too. Run it from anywhere:

    python3 apps/morningpaper/tools/make-fixture.py
"""

import json
import math
import struct
import zlib
from pathlib import Path

APP = Path(__file__).resolve().parent.parent
ROOT = APP / 'fixtures' / 'kept'
STATE = ROOT / 'cobalt-sim-state' / 'morningpaper'
SHELF = ROOT / 'cobalt-sim-data' / 'morningpaper'
DATE = '2026-12-24'
# Six in the morning in Greenwich on the day of the paper.
STAMP = 1_798_092_000_000

STORIES = [
    ('World', 'Harbour Wire', 'M. Tallis', 'The last lamp at Skerry Point goes out by hand', '''
The keeper of the light at Skerry Point put it out by hand yesterday morning, as he has done every day for thirty-one years, and then took the crank home with him.

From tonight the lamp will be lit by a switch in an office forty miles away. The tower stays, and so does the light. What goes is the climb: a hundred and twelve steps, twice a day, in weather that has taken the door off its hinges three times.

"People ask whether I will miss the sea," the keeper said. "I will still be able to see the sea. It is the stairs I shall have to get used to not having."

The harbour board decided on the change two years ago, after the road to the point was washed out for the second winter in a row. A motor and a spare motor now turn the lens. If both stop, a third lamp, no larger than a jam jar, comes on by itself.

Boats have been told to expect no difference. The light will show white for two seconds and dark for eight, as it has since before anybody now living was born.

The logbooks go to the town library, which has cleared a shelf for them. There are ninety-four. The first entry in the first book gives the wind and the hour and says the oil was poor. The last, made yesterday, gives the wind and the hour and says nothing about oil.

The keeper has been offered one of the cottages at the foot of the tower for as long as he wants it. He has asked for the one with the window that faces inland.
'''),
    ('World', 'Harbour Wire', 'P. Osei', 'Two villages agree to share one bridge', '''
Two villages that have argued over a river for sixty years have agreed to build one bridge across it rather than two.

Under Nether Fold and Over Fold each had plans for a crossing of their own, half a mile apart. Neither had the money. The agreement signed on Tuesday puts a single bridge at the old ford, where cattle have crossed for longer than there have been records.

The hard part, both councils say, was the name. The bridge will not have one until it is finished, when the children at the school the villages share will be asked to choose from a list of three.

Work begins when the water is low in May. It should take one summer. Until then the ferry will go on running every half hour between seven and seven, and the ferryman has been asked to stay on afterwards to look after the bridge.
'''),
    ('Science', 'Field Notes', 'R. Lind', 'Why the frost draws ferns on one window and not the next', '''
Anybody who has slept in a cold room knows the ferns that grow on the glass overnight. They do not grow on every pane, and the reason is mostly dirt.

Water vapour in the room needs somewhere to begin when it freezes. A clean, smooth pane offers very little, so the first crystals start wherever there is a scratch, a speck of dust or a smear left by a cloth. From there the ice grows outwards, and because its tips reach the damp air first they grow faster than the hollows between them. The tips split, the new tips split again, and the result looks like a leaf.

It looks like a leaf for a good reason. A fern also grows at its edges into whatever it feeds on, and the same arithmetic of tips and hollows gives much the same outline.

A window wiped in long strokes will often show it the next cold morning. The ferns lie along the strokes, as though somebody had drawn the stems first.

Double glazing has made all this rarer. The inner pane stays too warm for ice, and the frost that does form is on the outside, where the air is dry and the patterns are small. To see the large kind it helps to have an old window, a kettle, and a room nobody has heated.
'''),
    ('Science', 'Field Notes', 'I. Marsh', 'Counting owls by listening in the dark', '''
For eleven nights this month forty people sat on forty hillsides and wrote down every owl they heard.

The count is done in December because that is when tawny owls settle who owns which wood, and they settle it by shouting. A pair answers itself: one bird gives the sharp call, the other the long wavering one, and together they make the sound that children are taught an owl makes.

Listeners are asked to stay for one hour, to write the time and the compass direction of each call, and not to call back. The last rule is the one most often broken.

The sheets are compared in January. Two people on neighbouring hills who heard the same bird will have written it down from different sides, and where their lines cross is where it was sitting. Last year the count found sixty-three pairs in the valley. The year before it found fifty-eight, but it rained.
'''),
    ('Technology', 'The Workbench', 'D. Okafor', 'A clock that is wound once a year', '''
In the entrance of a school outside the town there is a clock that is wound on the first day of the autumn term and not again until the next.

It was built by four pupils and a retired mechanic, and it runs on the weight of a bucket of sand. The bucket hangs in the stairwell and comes down eleven metres in a year, which is about three centimetres a day. The smallest children can tell the month by which stair it has reached.

A clock this slow has almost no force to spare, so nearly all the work went into taking friction out. The arbors turn on glass beads. The hands are made of balsa wood. A draught from the front door used to stop it, until somebody thought of putting a box round the pendulum.

It loses about a minute a week. Nobody has corrected this, because the caretaker says that a clock ought to give somebody a reason to look at it.
'''),
    ('Arts', 'The Reading Room', 'E. Varga', 'The library that lends its silence', '''
The town library has begun to lend its reading room to people who do not want a book.

They come between two and four on weekday afternoons, when the room used to be empty. Some bring work and some bring knitting. One man brings nothing and looks out of the window. All that is asked is that they leave their telephones in a drawer by the door, which has forty compartments and a key for each.

The librarian got the idea from the lost property box. Over a year she noticed that people kept coming back for umbrellas they had plainly left on purpose.

On most days now a dozen of the forty compartments are full by a quarter past two. Lending of books has gone up as well, though she is careful not to say that the one has anything to do with the other. The room, she says, was always there. It only wanted a rule.
'''),
]

SHORTS = [
    ('Harbour Wire', 'Swing bridge closed on Sunday', 'The swing bridge will be shut to traffic between six and noon while its railings are painted.'),
    ('The Workbench', 'Repair evening moves to Thursday', 'The monthly repair evening moves to Thursday because the hall is taken. Bring the thing and, if you still have it, the piece that fell off.'),
    ('Field Notes', 'Geese early on the marsh', 'About two hundred geese came in to the marsh on Monday, nine days before their usual date.'),
]


def picture(width=900, height=600):
    """A lighthouse at night, in the greys the panel has."""
    rows = []
    horizon = int(height * 0.62)
    lamp = (int(width * 0.66), int(height * 0.24))
    for y in range(height):
        row = bytearray([0])
        for x in range(width):
            if y < horizon:
                grey = 70 + 90 * y / horizon
                angle = math.degrees(math.atan2(y - lamp[1], lamp[0] - x))
                if x < lamp[0] and -3 < angle + 6 < 9:
                    grey += 85 * (1 - (lamp[0] - x) / lamp[0] * 0.7)
            else:
                depth = (y - horizon) / (height - horizon)
                ripple = math.sin(y * 0.9 + math.sin(x * 0.03) * 3) * 14
                grey = 105 - 55 * depth + ripple * (1 - depth)
            shore = height * 0.72 - 60 * math.exp(-((x - width * 0.72) / 190) ** 2)
            shore += max(0, width * 0.55 - x) ** 2 * 0.006
            if y > shore + 10 * math.sin(x * 0.05):
                grey = 24
            half = 24 + (y - lamp[1]) * 0.07
            if lamp[1] + 14 < y < height * 0.66 and abs(x - lamp[0]) < half:
                grey = 225 - 110 * (x - lamp[0] + half) / (2 * half)
                if int((y - lamp[1]) / 52) % 2:
                    grey *= 0.45
            if lamp[1] - 16 <= y <= lamp[1] + 14 and abs(x - lamp[0]) < 19:
                grey = 255 if abs(x - lamp[0]) < 13 else 20
            if lamp[1] - 34 <= y < lamp[1] - 16 and abs(x - lamp[0]) < (y - lamp[1] + 38):
                grey = 20
            # Sixteen greys, scattered so that no step between two shows.
            level = grey / 17 + ((x * 7 + y * 13 + (x * y) % 11) % 16) / 16 - 0.5
            row.append(max(0, min(15, round(level))) * 17)
        rows.append(bytes(row))

    def chunk(kind, body):
        return (struct.pack('>I', len(body)) + kind + body
                + struct.pack('>I', zlib.crc32(kind + body)))

    return (b'\x89PNG\r\n\x1a\n'
            + chunk(b'IHDR', struct.pack('>IIBBBBB', width, height, 8, 0, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress(b''.join(rows), 9))
            + chunk(b'IEND', b''))


def write(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    if not isinstance(value, bytes):
        value = json.dumps(value, ensure_ascii=False, separators=(',', ':')).encode()
    path.write_bytes(value)


def minutes(words):
    return max(1, (words + 115) // 230)


def main():
    photo = f'photo-{DATE}-0'
    stories = []
    for number, (section, source, author, title, words) in enumerate(STORIES):
        paragraphs = [line.replace("'", '\u2019') for line in words.strip().split('\n\n')]
        marked = []
        for paragraph in paragraphs:
            open_quote = True
            out = ''
            for letter in paragraph:
                if letter == '"':
                    letter = '\u201c' if open_quote else '\u201d'
                    open_quote = not open_quote
                out += letter
            marked.append(out)
        story = {
            'section': section, 'source': source, 'title': title, 'author': author,
            'link': f'https://example.org/{number}',
            'words': len(' '.join(marked).split()),
            'opening': '\n'.join(marked)[:1200],
            'html': ''.join(f'<p>{paragraph}</p>' for paragraph in marked),
            'caption': 'The light at Skerry Point, drawn from the harbour wall.' if number == 0 else '',
            'stamp': str(STAMP - number * 3_600_000),
        }
        if number == 0:
            story['photo'] = photo
        stories.append(story)
    shorts = [{'source': source, 'title': title, 'text': text} for source, title, text in SHORTS]
    paper = {
        'version': 1, 'date': DATE, 'stories': stories, 'shorts': shorts,
        'missing': ['Hill Farm Letter'], 'language': 'en',
    }
    write(SHELF / f'paper-{DATE}', paper)
    write(SHELF / photo, picture())
    write(STATE / 'papers', {'version': 1, 'papers': [{
        'date': DATE, 'lead': stories[0]['title'], 'stories': len(stories),
        'minutes': sum(minutes(story['words']) for story in stories)
        + sum(len(short['text'].split()) for short in shorts) // 230,
        'photos': [photo],
    }]})
    write(STATE / 'choices', {
        'version': 1, 'starters': ['globalvoices', 'grist', 'jstor'], 'own': [
            {'name': 'Hill Farm Letter', 'url': 'https://example.org/hill-farm/feed', 'on': True},
        ], 'minutes': 30, 'pictures': True, 'printed': True, 'settled': True,
    })


if __name__ == '__main__':
    main()
