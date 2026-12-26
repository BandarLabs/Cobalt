// Turns the two old problem books into the file the app reads.
//
//   node oldbooks.mjs XUANXUAN.sgf GOKYO.sgf > ../assets/oldbooks.txt
//
// A line is a problem: its id, who plays first, the part of a 19-line board
// to show as left, top, columns and rows, and the black and the white stones.
// The books are from 1347 and 1822. The files have no answers in them, so
// neither has this one.

import { readFileSync } from 'node:fs';

const SIDE = 19;

function problems(path) {
  const text = readFileSync(path, 'utf8');
  return [...text.matchAll(/C\[problem ([\d-]+)(?:, (black|white) to play)?\]([^()]*)/g)].map(
    ([, number, first, rest]) => {
      const list = (name) => {
        const run = rest.match(new RegExp(`${name}((?:\\[[a-s]{2}\\]\\s*)+)`));
        return run ? [...run[1].matchAll(/[a-s]{2}/g)].map(([at]) => at) : [];
      };
      const turn = rest.match(/PL\[([BW])\]/)?.[1];
      return { number, first: (first ?? '')[0] ?? turn?.toLowerCase(), black: list('AB'), white: list('AW') };
    },
  );
}

// The part of the board the stones are on, with a little room round them, and
// out to the edge where that is near.
function view(stones) {
  const span = (axis) => {
    const along = stones.map((at) => at.charCodeAt(axis) - 97);
    let low = Math.max(0, Math.min(...along) - 2);
    let high = Math.min(SIDE - 1, Math.max(...along) + 2);
    if (low <= 2) low = 0;
    if (high >= SIDE - 3) high = SIDE - 1;
    return [low, high - low + 1];
  };
  const [left, columns] = span(0);
  const [top, rows] = span(1);
  return [left, top, columns, rows];
}

const out = [
  '# Problems from two old books, without answers. Made by tools/oldbooks.mjs; do not edit.',
];
for (const [name, path] of [['x', process.argv[2]], ['g', process.argv[3]]]) {
  const all = problems(path);
  for (const { number, first, black, white } of all) {
    const both = [...black, ...white];
    if (new Set(both).size !== both.length || !first) throw new Error(`problem ${name}${number}`);
    out.push([`${name}${number}`, first, ...view(both), black.join(''), white.join('')].join(' '));
  }
  console.error(`${name}: ${all.length}`);
}
console.log(out.join('\n'));
