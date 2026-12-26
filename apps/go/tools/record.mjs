// Writes assets/ear-reddening-1846.sgf from several transcriptions of the
// game, and only when they agree on every move.
//
//   node record.mjs ONE.sgf TWO.sgf THREE.sgf...
//
// Nothing but the moves is taken from them. A transcription may carry on past
// the end of the shortest with the neutral points that were filled after the
// count was settled.

import fs from 'node:fs';
import { fileURLToPath } from 'node:url';

const FILE = fileURLToPath(new URL('../assets/ear-reddening-1846.sgf', import.meta.url));
const LENGTH = 325;
const NOTE = 127;

// The main line: the first way on at every branch.
export function moves(text) {
  const found = [];
  let key = '';
  for (let at = 0; at < text.length; at += 1) {
    if (text[at] === ')') break;
    if (text[at] !== '[') {
      key = /[A-Z]/.test(text[at]) ? key + text[at] : text[at] === ';' ? '' : key;
      continue;
    }
    let value = '';
    for (at += 1; at < text.length && text[at] !== ']'; at += 1) {
      if (text[at] === '\\') at += 1;
      value += text[at];
    }
    if (key === 'B' || key === 'W') found.push(`${key}[${value}]`);
    if (text[at + 1] !== '[') key = '';
  }
  return found;
}

function main(paths) {
  if (paths.length < 3) throw new Error('give at least three transcriptions');
  const all = paths.map((path) => moves(fs.readFileSync(path, 'utf8')));
  for (const [index, one] of all.entries()) {
    for (let move = 0; move < LENGTH; move += 1) {
      if (one[move] !== all[0][move]) {
        throw new Error(`${paths[index]} differs at move ${move + 1}`);
      }
    }
  }
  const lines = [];
  for (let start = 0; start < LENGTH; start += 10) {
    lines.push(
      all[0]
        .slice(start, Math.min(LENGTH, start + 10))
        .map((move, offset) =>
          start + offset + 1 === NOTE
            ? `;${move}C[This is the move the game is named after. A doctor who was watching is said to have seen Gennan\u2019s ears turn red, and to have known from it that Black would win.]`
            : `;${move}`,
        )
        .join(''),
    );
  }
  fs.writeFileSync(
    FILE,
    `(;GM[1]FF[4]CA[UTF-8]SZ[19]KM[0]PB[Shusaku]PW[Gennan Inseki]DT[1846]EV[The ear-reddening game]RE[B+2]\n${lines.join('\n')})\n`,
  );
  console.log(`${LENGTH} moves, the same in ${paths.length} transcriptions; move ${NOTE} is ${all[0][NOTE - 1]}`);
}

if (process.argv[1]?.endsWith('record.mjs')) main(process.argv.slice(2));
