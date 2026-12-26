// Writes the library of old games into assets/games, one SGF file each.
//
//   node games.mjs CLASSICS_FOLDER SMITH.txt
//
// CLASSICS_FOLDER holds the twenty-one Edo games of
// https://github.com/Slymaster/masame (MIT), whose SOURCES.md names the book
// or the public copy behind every one and how it was checked. SMITH.txt is
// Arthur Smith, "The Game of Go" (1908), from Project Gutenberg, book 66632.
//
// Only moves, players, dates and results are taken from the first, and nothing
// of what it says about them. The notes in the games from the second are the
// book's own: Smith's, Korschelt's and Iwasaki Kenzo's, all out of copyright.
// Every game is played through by the rules here before it is written.

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { moves } from './record.mjs';

const OUT = fileURLToPath(new URL('../assets/games', import.meta.url));
const SIDE = 19;
const LETTERS = 'ABCDEFGHJKLMNOPQRST';

const point = (text) => (text.charCodeAt(1) - 97) * SIDE + text.charCodeAt(0) - 97;
const letters = (at) =>
  String.fromCharCode(97 + (at % SIDE)) + String.fromCharCode(97 + Math.floor(at / SIDE));
const printed = (text) => {
  const [column, row] = [LETTERS.indexOf(text[0]), Number(text.slice(1).trim())];
  if (column < 0 || !(row >= 1 && row <= SIDE)) throw new Error(`no such point: ${text}`);
  return (SIDE - row) * SIDE + column;
};

const near = (at) => {
  const [x, y] = [at % SIDE, Math.floor(at / SIDE)];
  return [
    x > 0 && at - 1,
    x < SIDE - 1 && at + 1,
    y > 0 && at - SIDE,
    y < SIDE - 1 && at + SIDE,
  ].filter((next) => next !== false);
};

// Plays a whole game and says where it breaks a rule, if it does.
export function broken(setup, played) {
  const board = new Uint8Array(SIDE * SIDE);
  for (const at of setup) board[at] = 1;
  const chain = (start) => {
    const stones = [start];
    const met = new Set(stones);
    let free = 0;
    for (const at of stones) {
      for (const next of near(at)) {
        if (met.has(next)) continue;
        if (board[next] === 0) free += 1;
        else if (board[next] === board[start]) stones.push(next);
        else continue;
        met.add(next);
      }
    }
    return { stones, free };
  };
  const seen = new Set([board.join('')]);
  for (const [index, { colour, at }] of played.entries()) {
    if (at === null) continue;
    if (board[at] !== 0) return `move ${index + 1} is on a stone`;
    board[at] = colour;
    for (const next of near(at)) {
      if (board[next] !== 3 - colour) continue;
      const { stones, free } = chain(next);
      if (free === 0) for (const stone of stones) board[stone] = 0;
    }
    if (chain(at).free === 0) return `move ${index + 1} has no liberty`;
    const now = board.join('');
    if (seen.has(now)) return `move ${index + 1} repeats the board`;
    seen.add(now);
  }
  return null;
}

const escaped = (text) => text.replace(/[\\\]]/g, (sign) => `\\${sign}`);

function write(slug, facts, setup, played) {
  const fault = broken(setup, played);
  if (fault) throw new Error(`${slug}: ${fault}`);
  const head = Object.entries({ GM: 1, FF: 4, CA: 'UTF-8', SZ: 19, KM: 0, ...facts })
    .map(([key, value]) => `${key}[${escaped(String(value))}]`)
    .join('');
  const stones = setup.length ? `HA[${setup.length}]AB${setup.map((at) => `[${letters(at)}]`).join('')}` : '';
  const body = played
    .map(({ colour, at, note }, index) => {
      const move = `;${colour === 1 ? 'B' : 'W'}[${at === null ? '' : letters(at)}]`;
      const line = index % 10 === 0 ? '\n' : '';
      return `${line}${move}${note ? `C[${escaped(note)}]` : ''}`;
    })
    .join('');
  fs.writeFileSync(path.join(OUT, `${slug}.sgf`), `(;${head}${stones}${body})\n`);
  const notes = played.filter(({ note }) => note).length;
  console.log(`${slug}: ${played.length} moves, ${notes} notes`);
}

const value = (text, key) => text.match(new RegExp(`[^A-Z]${key}\\[([^\\]]*)\\]`))?.[1];

function classic(folder, file) {
  const text = fs.readFileSync(path.join(folder, file), 'utf8');
  const setup = (text.match(/AB((?:\[[a-s]{2}\])+)/)?.[1].match(/[a-s]{2}/g) ?? []).map(point);
  const played = moves(text).map((move) => ({
    colour: move[0] === 'B' ? 1 : 2,
    at: move.length === 5 ? point(move.slice(2, 4)) : null,
  }));
  return {
    slug: path.basename(file, '.sgf'),
    facts: {
      PB: value(text, 'PB'),
      PW: value(text, 'PW'),
      DT: value(text, 'DT'),
      RE: value(text, 'RE'),
    },
    setup,
    played,
  };
}

// The book sets a game in two columns, the odd moves on the left with their
// notes hanging under them and the even ones on the right. A note is kept as
// it stands, with its paragraphs, less the italics marks of the plain text.
const RIGHT = 37;

function annotated(text, from, to) {
  const lines = text.split(/\r?\n/).slice(from - 1, to - 1);
  const found = new Map();
  const colours = [1, 2];
  const open = [null, null];
  let table = false;
  for (const line of lines) {
    const heading = line.match(/^ +(WHITE|BLACK) +(WHITE|BLACK)$/);
    if (heading) {
      colours[0] = heading[1] === 'BLACK' ? 1 : 2;
      colours[1] = 3 - colours[0];
      table = true;
      open.fill(null);
      continue;
    }
    if (!table) continue;
    // Running text between two tables starts at the margin.
    if (/^[A-Z\u201c(][a-z]/.test(line)) {
      table = false;
      continue;
    }
    // A note in the left column may run one or two letters into the gap, so
    // the cut is made where the right column starts and never inside a word.
    const halves = [line.slice(0, RIGHT), line.slice(RIGHT)];
    for (const side of [0, 1]) {
      const half = halves[side].trimEnd();
      const move = half.trimStart().match(/^(\d+)\.\s+([A-HJ-T]) (\d+)\.?(.*)$/);
      if (move) {
        const entry = {
          number: Number(move[1]),
          colour: colours[side],
          at: printed(move[2] + move[3]),
          note: [move[4].trim()],
        };
        if (found.has(entry.number)) throw new Error(`move ${entry.number} is printed twice`);
        found.set(entry.number, entry);
        open[side] = entry;
      } else if (open[side]) {
        open[side].note.push(half.trim());
      }
    }
  }
  const played = [];
  for (let number = 1; found.has(number); number += 1) played.push(found.get(number));
  if (played.length !== found.size) throw new Error(`move ${played.length + 1} is missing`);
  return played.map(({ colour, at, note }) => ({
    colour,
    at,
    note: note
      .join('\n')
      .trim()
      .split(/\n{2,}/)
      .map((paragraph) => paragraph.replace(/\s+/g, ' ').replace(/_/g, '').trim())
      .filter(Boolean)
      .join('\n\n'),
  }));
}

const SMITH = [
  {
    slug: 'iwasa-tsutsuki-1906',
    from: 'I',
    facts: { PB: 'Tsutsuki Yoneko', BR: '2d', PW: 'Iwasa Kei', WR: '5d', DT: '1906-10', RE: 'B+3' },
    setup: ['D4', 'Q16'],
    // The book prints Q 3, where a black stone stands, for a move into the
    // upper right corner, and later speaks of the white stone at Q 13.
    misprints: { 91: 'Q13' },
  },
  {
    slug: 'uchigaki-shuho',
    from: 'II',
    facts: { PB: 'Uchigaki Sutekichi', BR: '5d', PW: 'Murase Shuho', WR: '7d', RE: 'B+7' },
    setup: [],
  },
  {
    slug: 'ito-karigane-1907',
    from: 'III',
    facts: { PB: 'Ito Kotaro', BR: '5d', PW: 'Karigane Junichi', WR: '6d', DT: '1907-01', RE: 'W+4' },
    setup: [],
    // Move 305 is printed as a capture and takes nothing where it stands, so
    // an earlier move in that corner must be misprinted too. The notes call
    // the game practically over at 301, and the record stops before it.
    last: 304,
  },
  {
    slug: 'nagano-hirose-1907',
    from: 'IV',
    facts: { PB: 'Nagano Keijiro', BR: '4d', PW: 'Hirose Heijiro', WR: '5d', DT: '1907-03', RE: 'B+' },
    setup: ['D4', 'Q16'],
  },
  {
    slug: 'beginner-1907',
    from: 'V',
    facts: { PB: 'A beginner', PW: 'A Japanese player', DT: '1907-05-07', RE: 'W+' },
    setup: ['D4', 'Q16', 'D16', 'Q4', 'K10'],
  },
  {
    slug: 'shintetsu-inseki-1835',
    from: 'VI',
    facts: { PB: 'Yasui Shintetsu', PW: 'Inoue Gennan Inseki', DT: '1835-12', RE: 'W+7' },
    setup: [],
  },
];

const [folder, book] = process.argv.slice(2);
if (book) {
  fs.mkdirSync(OUT, { recursive: true });
  const classics = fs.readdirSync(folder).filter((file) => file.endsWith('.sgf')).sort();
  const known = new Map(classics.map((file) => [path.basename(file, '.sgf'), classic(folder, file)]));
  const text = fs.readFileSync(book, 'utf8');
  const lines = text.split(/\r?\n/);
  const start = lines.indexOf('ILLUSTRATIVE GAMES');
  const heads = SMITH.map(({ from }) => lines.indexOf(from, start) + 1);
  const end = lines.indexOf('VI', heads.at(-1)) + 1;
  for (const [index, game] of SMITH.entries()) {
    const played = annotated(text, heads[index], heads[index + 1] ?? end);
    for (const [move, at] of Object.entries(game.misprints ?? {})) {
      played[move - 1].at = printed(at);
    }
    played.splice(game.last ?? played.length);
    const other = known.get(game.slug);
    if (other && other.played.some(({ at }, move) => at !== played[move]?.at)) {
      throw new Error(`${game.slug}: the two transcriptions differ`);
    }
    known.delete(game.slug);
    write(game.slug, game.facts, game.setup.map(printed), played);
  }
  for (const { slug, facts, setup, played } of known.values()) {
    if (slug !== 'ear-reddening-1846') write(slug, facts, setup, played);
  }
}
