// Turns what tactics.mjs found into the second half of the problem file.
//
//   node gather.mjs FOUND.jsonl... > ../assets/tactics.txt
//
// A shape that comes up in two games, or twice in one, is kept once, however
// it is turned. The problems are put in order: fewer moves to find first, and
// among those the ones with fewer stones to look at.

import { readFileSync } from 'node:fs';
import { chain, play } from './capture.mjs';

const SIDE = 19;
const WIDE = 21;
// This many of the shortest "save" kind, where one move is the whole answer.
const SHORT_SAVES = 60;

const letters = (at) => String.fromCharCode(97 + (at % SIDE), 97 + Math.floor(at / SIDE));
const point = (text) => text.charCodeAt(0) - 97 + (text.charCodeAt(1) - 97) * SIDE;
const rimmed = (at) => (Math.floor(at / SIDE) + 1) * WIDE + (at % SIDE) + 1;

// The stones in the picture and the marked one, the same for every way of
// turning and mirroring them.
function shape(found) {
  const { left, top, columns, rows } = found.view;
  const cells = [];
  for (let row = 0; row < rows; row += 1) {
    for (let column = 0; column < columns; column += 1) {
      const at = (top + row) * SIDE + left + column;
      if (found.board[at] !== '0') cells.push([column, row, found.board[at]]);
    }
  }
  const edges = [left === 0, top === 0, left + columns === SIDE, top + rows === SIDE];
  const ways = [];
  for (let way = 0; way < 8; way += 1) {
    const turn = ([x, y, what]) => {
      const across = way & 1 ? -x : x;
      const down = way & 2 ? -y : y;
      return way & 4 ? [down, across, what] : [across, down, what];
    };
    const turned = cells.map(turn);
    const low = [0, 1].map((axis) => Math.min(...turned.map((cell) => cell[axis])));
    const list = turned.map(([x, y, what]) => `${x - low[0]},${y - low[1]},${what}`).sort();
    ways.push(list.join(' '));
  }
  return `${found.kind} ${edges.filter(Boolean).length} ${ways.sort()[0]}`;
}

// Leaves out the moves that lose exactly as playing nowhere does. The app
// takes a move it cannot find for one of those. Moves that capture stay: the
// app refuses a capture it cannot find, as one a ko forbids.
function shorter(node, board) {
  const elsewhere = node.find((text) => text.startsWith('-..'))?.slice(3);
  return node.filter((text) => {
    if (text.slice(1, 3) === '..' || text[0] !== '-' || text.slice(3) !== elsewhere) return true;
    return board !== null && play(board, rimmed(point(text.slice(1, 3))), 1)?.taken > 0;
  });
}

function positions(found) {
  const board = new Uint8Array(WIDE * WIDE).fill(3);
  for (let at = 0; at < SIDE * SIDE; at += 1) board[rimmed(at)] = Number(found.board[at]);
  const at = new Map([[0, { board, ko: 0 }]]);
  found.nodes.forEach((node, index) => {
    const here = at.get(index);
    if (!here) return;
    for (const text of node) {
      if (text[0] !== '+' || text.length < 6) continue;
      const mine = play(here, rimmed(point(text.slice(1, 3))), 1);
      const next = mine && play(mine, rimmed(point(text.slice(3, 5))), 2);
      if (next) at.set(Number(text.slice(5)), next);
    }
  });
  return at;
}

// Whether a problem can be shown and says no more than is true: every move of
// it lies in the picture, and stones that have been saved are not left with a
// single liberty that only a ko keeps White from taking.
function sound(found) {
  const { left, top, columns, rows } = found.view;
  const shown = (text) => {
    if (text === '..') return true;
    const [x, y] = [point(text) % SIDE, Math.floor(point(text) / SIDE)];
    return x >= left && x < left + columns && y >= top && y < top + rows;
  };
  const at = positions(found);
  const marked = rimmed(point(found.marked.slice(0, 2)));
  return found.nodes.every((node, index) =>
    node.every((text) => {
      const places = text[0] === '+' ? text.slice(1, 5) : text.slice(1);
      if (!(places.match(/../g) ?? []).every(shown)) return false;
      if (found.kind !== 'save' || text[0] !== '+' || text.length > 3 || !at.has(index)) return true;
      const saved = play(at.get(index), rimmed(point(text.slice(1, 3))), 1);
      return saved !== null && chain(saved.board, marked).liberties.length > 1;
    }),
  );
}

const all = process.argv
  .slice(2)
  .flatMap((path) => readFileSync(path, 'utf8').trim().split('\n'))
  .map((line) => JSON.parse(line));
const met = new Set();
const kept = { catch: [], save: [] };
for (const found of all) {
  const seen = shape(found);
  if (met.has(seen)) continue;
  met.add(seen);
  if (!sound(found)) continue;
  found.stones = [...found.board].filter((what) => what !== '0').length;
  kept[found.kind].push(found);
}
const hard = (found) => found.depth * 100 + found.length * 10 + found.nodes.length;
for (const kind of ['catch', 'save']) {
  kept[kind].sort((a, b) => hard(a) - hard(b) || a.stones - b.stones);
}
let short = 0;
kept.save = kept.save.filter((found) => hard(found) > 111 || (short += 1) <= SHORT_SAVES);

const out = [
  '# Capturing problems from the old games in games/. Made by tools/tactics.mjs and',
  '# tools/gather.mjs; do not edit. Laid out as problems.txt is, with one line more:',
  '# the stones the problem is about, the game and the move it comes after.',
];
// The letters a problem's id starts with. Problems.txt has the s.
const names = { catch: 'c', save: 'e' };
for (const kind of ['catch', 'save']) {
  kept[kind].forEach((found, index) => {
    const { left, top, columns, rows } = found.view;
    const stones = (colour) =>
      [...found.board].flatMap((what, at) => (what === colour ? [letters(at)] : [])).join('');
    const at = positions(found);
    out.push(
      '',
      `${names[kind]}${index + 1} ${kind}`,
      `${left} ${top} ${columns} ${rows}`,
      `black ${stones('1')}`,
      `white ${stones('2')}`,
      `about ${found.marked} ${found.from} ${found.after}`,
      ...found.nodes.map((node, index) => shorter(node, at.get(index) ?? null).join(' ')),
    );
  });
}
console.log(out.join('\n'));
console.error(`${kept.catch.length} to catch, ${kept.save.length} to save`);
