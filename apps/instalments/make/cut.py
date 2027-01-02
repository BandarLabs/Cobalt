"""Lists the places a reading may stop and plans readings over them.

The same rules as `cut` in crates/kobo-classics.
"""
from clean import count

COST = {'c': 0.0, 's': 0.04, 'u': 0.25, 'p': 0.6}
SPACING = 200
LONGEST_NAME = 90
WORDS_A_MINUTE = 240


def spoken(text):
    return '\u201c' in text[:3] or text.startswith('\u2018') or text.rstrip('_').endswith('\u201d')


def plain(text):
    return text.replace('_', '')


def named(joint, mark, text):
    name = joint[3]
    if mark == '1' or not name:
        name = plain(text)
    else:
        name += ('' if name.endswith(('.', ':')) else '.') + ' ' + plain(text)
    if len(name) > LONGEST_NAME:
        name = name[:LONGEST_NAME]
        name = (name.rsplit(' ', 1)[0] if ' ' in name else name) + '\u2026'
    joint[3] = name


def joints(blocks):
    """Every joint as [bytes before, words before, kind, chapter name]."""
    out, at, words, last, after_rule = [], 0, 0, None, False
    for mark, text in blocks:
        if mark == 'R':
            after_rule = True
        else:
            kind = None
            if last is None:
                kind = 'c'
            elif last[0] in '12':
                pass
            elif mark in '12':
                kind = 'c'
            elif after_rule or mark == 'S':
                kind = 's'
            elif mark == 'P' and last[0] in 'FPS':
                if not last[1].endswith((':', '\u2014')) and not text.startswith('\u2014'):
                    kind = 'p' if spoken(last[1]) or spoken(text) else 'u'
            if kind in ('u', 'p') and out and words - out[-1][1] < SPACING:
                kind = None
            elif kind in ('c', 's'):
                while len(out) > 1 and out[-1][2] in 'up' and words - out[-1][1] < SPACING:
                    out.pop()
            if kind:
                out.append([at, words, kind, ''])
                if mark in '12':
                    named(out[-1], mark, text)
            elif mark in '12':
                named(out[-1], mark, text)
            after_rule = False
            last = (mark, text)
        words += count(text)
        at += len(text.encode()) + 2
    out.append([at, words, 'c', ''])
    return out


def encode(found):
    return 'cobalt-readings 1\n' + ''.join(f'{a} {w} {k} {n}\n' for a, w, k, n in found)


def plan(found, target):
    """Where the reading that starts at each joint ends."""
    size = len(found)
    best, following = [0.0] * size, [size - 1] * size
    for start in range(size - 2, -1, -1):
        lowest = float('inf')
        for end in range(start + 1, size):
            length = found[end][1] - found[start][1]
            if length > target * 2 and lowest < float('inf'):
                break
            off = (length - target) / target
            cost = (2 * off * off if off > 0 else off * off) + COST[found[end][2]] + best[end]
            if cost < lowest:
                lowest, following[start] = cost, end
        best[start] = lowest
    return following


def readings(found, target):
    following, at, out = plan(found, target), 0, []
    while at < len(found) - 1:
        out.append((at, following[at]))
        at = following[at]
    return out
