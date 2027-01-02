// The solver on shapes whose answer every player learns first.
//
//   node --test tools/solve.test.mjs

import assert from 'node:assert/strict';
import test from 'node:test';
import { BLACK, Fight, Prover, regionAround, SIDE, WHITE } from './solve.mjs';

// `x` is the group in question and `o` is around it, from the top left corner.
function settles(rows, claim, defenderFirst) {
  const board = new Int8Array(SIDE * SIDE);
  rows.forEach((row, y) =>
    [...row].forEach((stone, x) => {
      board[y * SIDE + x] = { x: BLACK, o: WHITE }[stone] ?? 0;
    }),
  );
  const group = new Set([...board.keys()].filter((at) => board[at] === BLACK));
  const fight = new Fight(board, regionAround(board, group, BLACK, 3), BLACK);
  return new Prover(fight, claim, 2_000_000).proves({ ...fight.start, ko: -1 }, defenderFirst);
}

const THREE = ['...xo', 'xxxxo', 'ooooo'];
const FOUR = ['....xo', 'xxxxxo', 'oooooo'];
const TWO = ['..xo', 'xxxo', 'oooo'];
const SQUARE = ['..xo', '..xo', 'xxxo', 'oooo'];

test('three points in a row belong to whoever plays first', () => {
  assert.equal(settles(THREE, 'life', true), true);
  assert.equal(settles(THREE, 'death', false), true);
  assert.equal(settles(THREE, 'death', true), false);
  assert.equal(settles(THREE, 'life', false), false);
});

test('four points in a row live even when the other side plays first', () => {
  assert.equal(settles(FOUR, 'life', false), true);
});

test('two points and a square of four are dead even with the first move', () => {
  assert.equal(settles(TWO, 'death', true), true);
  assert.equal(settles(SQUARE, 'death', true), true);
});
