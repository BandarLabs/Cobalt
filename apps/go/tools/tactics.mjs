// Finds problems in the games of the old masters: chains that can be caught,
// and chains that can be saved, by one move and no other.
//
//   node tactics.mjs OUT.jsonl GAME.sgf...
//
// Every position of every game is looked at from both sides. What is kept is
// cut out of the board and proved again on its own, so that nothing off the
// picture is needed to solve it. Black always plays, so a position in which
// White was the one to play has its colours changed over.

import fs from 'node:fs';
import path from 'node:path';
import { moves as played } from './record.mjs';
import {
  BLACK, chain, Doubt, EMPTY, framed, inside, outside, play, Reader, SIDE, WHITE, WIDE,
} from './capture.mjs';
import { name } from './tree.mjs';

const BUDGET = 12_000;
const QUIET = 1;
// With this many liberties a chain has got away.
const CLEAR = 4;
// The most moves Black is asked for. A ladder that works is proved to the end
// and called solved after this many.
const LONGEST = 5;
const [MOST_ACROSS, MOST_DOWN] = [11, 10];

const point = (text) => (text.charCodeAt(1) - 97) * SIDE + text.charCodeAt(0) - 97;

function positions(file) {
  const text = fs.readFileSync(file, 'utf8');
  const setup = text.match(/AB((?:\[[a-s]{2}\])+)/)?.[1].match(/[a-s]{2}/g) ?? [];
  const board = new Uint8Array(SIDE * SIDE);
  for (const at of setup) board[point(at)] = BLACK;
  let position = { board: framed(board), ko: 0 };
  const all = [];
  played(text).forEach((move, index) => {
    if (move.length !== 5) return;
    position = play(position, inside(point(move.slice(2, 4))), move[0] === 'B' ? BLACK : WHITE, false);
    if (position === null) throw new Error(`${file}: move ${index + 1}`);
    all.push({ position, number: index + 1 });
  });
  return all;
}

const swapped = (board) => board.map((stone) => (stone === 1 ? 2 : stone === 2 ? 1 : stone));

const each = function* each(board, colour) {
  const met = new Set();
  for (let at = 0; at < board.length; at += 1) {
    if (board[at] !== colour || met.has(at)) continue;
    const found = chain(board, at);
    for (const stone of found.stones) met.add(stone);
    yield { at, ...found };
  }
};

const reads = (position, target, quiet) => new Reader(BUDGET).attack(position, target, quiet);

// Every point near enough to matter, for trying each as a first move.
function nearby(board, stones, reach) {
  const found = new Set();
  for (const stone of stones) {
    for (let down = -reach; down <= reach; down += 1) {
      for (let across = -reach; across <= reach; across += 1) {
        const x = (stone % WIDE) + across;
        const y = Math.floor(stone / WIDE) + down;
        if (x < 1 || y < 1 || x > SIDE || y > SIDE) continue;
        if (board[y * WIDE + x] === EMPTY) found.add(y * WIDE + x);
      }
    }
  }
  return found;
}

// The part of the board to show: everything that was used, with the edge when
// it is close, or null when that is too much to show large.
function windowed(points) {
  const span = (values, least, most) => {
    let [first, last] = [Math.min(...values), Math.max(...values)];
    first = first <= 3 ? 0 : first - 1;
    last = last >= SIDE - 4 ? SIDE - 1 : last + 1;
    while (last - first + 1 < least) {
      if (first > 0) first -= 1;
      if (last - first + 1 < least && last < SIDE - 1) last += 1;
    }
    return last - first + 1 > most ? null : [first, last - first + 1];
  };
  const across = span(points.map((at) => at % SIDE), 8, MOST_ACROSS);
  const down = span(points.map((at) => Math.floor(at / SIDE)), 7, MOST_DOWN);
  return across && down ? { left: across[0], top: down[0], columns: across[1], rows: down[1] } : null;
}

const within = (view, at) => {
  const [x, y] = [at % SIDE, Math.floor(at / SIDE)];
  return x >= view.left && x < view.left + view.columns && y >= view.top && y < view.top + view.rows;
};

function cropped(board, view) {
  const small = new Uint8Array(SIDE * SIDE);
  for (let at = 0; at < SIDE * SIDE; at += 1) if (within(view, at)) small[at] = board[inside(at)];
  return framed(small);
}

// Whether every chain on a cut-out board can breathe.
const breathes = (board) =>
  [BLACK, WHITE].every((colour) => [...each(board, colour)].every(({ liberties }) => liberties.length > 0));

// Black is to catch the white chain at `target`. One line of the finished
// file for each position in which Black has a move to find.
class Catch {
  constructor(target, view) {
    this.target = target;
    this.view = view;
    this.nodes = [];
    // One memory for the whole problem: its positions are a move apart.
    this.reader = new Reader(BUDGET);
  }

  // What is known is kept and only the count starts again.
  get reads() {
    this.reader.nodes = 0;
    return this.reader;
  }

  build(position) {
    this.node(position, 0);
    return this.nodes;
  }

  caught(position) {
    return this.reads.defend(position, this.target, QUIET, 0);
  }

  node(position, depth) {
    const index = this.nodes.length;
    const node = [];
    this.nodes.push(node);
    const { board } = position;
    const { stones } = chain(board, this.target);
    const right = [];
    for (const at of nearby(board, stones, 3)) {
      if (!within(this.view, outside(at))) continue;
      const next = play(position, at, BLACK);
      if (next === null) continue;
      const found = this.caught(next);
      if (found) right.push({ at, next, length: found.length });
      else node.push({ at, kind: 'wrong', line: this.escape(next) });
    }
    if (depth === 0 && right.length !== 1) throw new Doubt('not one answer');
    if (right.length === 0) throw new Doubt('lost');
    for (const { at, next, length } of right) {
      const answer = length === 0 || depth + 1 >= LONGEST ? null : this.stubborn(next);
      if (answer === null) node.push({ at, kind: 'right' });
      else node.push({ at, kind: 'right', reply: answer.at, to: this.node(answer.next, depth + 1) });
    }
    node.push({ at: null, kind: 'wrong', line: this.escape({ board, ko: 0 }) });
    return index;
  }

  // White's longest defence, or null when Black's next move takes the chain
  // whatever White does.
  stubborn(position) {
    if (position.board[this.target] === EMPTY) return null;
    let best = null;
    const { stones, liberties } = chain(position.board, this.target);
    const moves = new Set(liberties);
    for (const at of nearby(position.board, stones, 2)) moves.add(at);
    for (const at of moves) {
      if (!within(this.view, outside(at))) continue;
      const next = play(position, at, WHITE);
      if (next === null) continue;
      const left = this.reads.attack(next, this.target, QUIET);
      if (left === null) throw new Doubt('a defence was missed');
      const beside = liberties.includes(at) ? 1 : 0;
      const worth = left.length * 2 + beside;
      if (left.length > 1 && (best === null || worth > best.worth)) best = { at, next, worth };
    }
    return best;
  }

  // How White gets away after a move that does not work: to four liberties, or
  // to where one more quiet move would not catch it either.
  escape(position) {
    if (position.board[this.target] === EMPTY) throw new Doubt('taken');
    const { stones, liberties } = chain(position.board, this.target);
    let best = null;
    for (const at of new Set([...liberties, ...nearby(position.board, stones, 2)])) {
      const next = play(position, at, WHITE);
      if (next === null || !within(this.view, outside(at))) continue;
      const free = chain(next.board, this.target).liberties.length;
      if (free < 2 || (best !== null && free <= best.free)) continue;
      if (this.reads.attack(next, this.target, QUIET)) continue;
      if (free < CLEAR && this.reads.attack(next, this.target, QUIET + 1)) continue;
      best = { at, free };
      if (free >= CLEAR) break;
    }
    if (best === null) throw new Doubt('gets away off the picture');
    return [best.at];
  }
}

// Black is to save the black chain at `target`.
class Save {
  constructor(target, view) {
    this.target = target;
    this.view = view;
    this.nodes = [];
    // One memory for the whole problem: its positions are a move apart.
    this.reader = new Reader(BUDGET);
  }

  // What is known is kept and only the count starts again.
  get reads() {
    this.reader.nodes = 0;
    return this.reader;
  }

  build(position) {
    this.node(position, 0);
    return this.nodes;
  }

  node(position, depth) {
    const index = this.nodes.length;
    const node = [];
    this.nodes.push(node);
    const { board } = position;
    const { stones } = chain(board, this.target);
    const idle = this.reads.attack({ board, ko: 0 }, this.target, QUIET);
    if (idle === null) throw new Doubt('in no danger');
    const tries = nearby(board, stones, 3);
    for (const at of idle.zone) if (board[at] === EMPTY) tries.add(at);
    let right = 0;
    for (const at of tries) {
      const next = play(position, at, BLACK);
      if (next === null) continue;
      const caught = this.reads.attack(next, this.target, QUIET);
      if (caught) {
        if (within(this.view, outside(at))) node.push({ at, kind: 'wrong', line: this.lost(next) });
        continue;
      }
      if (
        chain(next.board, this.target).liberties.length < CLEAR &&
        this.reads.attack(next, this.target, QUIET + 1)
      ) {
        throw new Doubt('not for long');
      }
      if (!within(this.view, outside(at))) throw new Doubt('saved off the picture');
      right += 1;
      const answer = depth + 1 >= LONGEST ? null : this.pressed(next);
      if (answer === null) node.push({ at, kind: 'right' });
      else node.push({ at, kind: 'right', reply: answer.at, to: this.node(answer.next, depth + 1) });
    }
    if (depth === 0 && right !== 1) throw new Doubt('not one answer');
    if (right === 0) throw new Doubt('lost');
    node.push({ at: null, kind: 'wrong', line: this.lost({ board, ko: 0 }) });
    return index;
  }

  // White's most awkward try once the chain is safe: one that has to be
  // answered, with the fewest answers. Null when nothing threatens it.
  pressed(position) {
    const { stones, liberties } = chain(position.board, this.target);
    let best = null;
    for (const at of new Set([...liberties, ...nearby(position.board, stones, 1)])) {
      if (!within(this.view, outside(at))) continue;
      const next = play(position, at, WHITE);
      if (next === null) continue;
      const threat = this.reads.attack({ board: next.board, ko: 0 }, this.target, 0);
      if (threat === null) continue;
      let answers = 0;
      for (const reply of nearby(next.board, stones, 3)) {
        const after = play(next, reply, BLACK);
        if (after && this.reads.attack(after, this.target, QUIET) === null) answers += 1;
      }
      if (answers === 0) throw new Doubt('a threat was missed');
      if (best === null || answers < best.answers) best = { at, next, answers };
    }
    return best;
  }

  // The moves that take the chain, White's first.
  lost(start) {
    const line = [];
    let position = start;
    for (let turn = 0; turn < 4; turn += 1) {
      const caught = this.reads.attack(position, this.target, QUIET);
      if (caught === null) throw new Doubt('not caught');
      line.push(caught.move);
      position = play(position, caught.move, WHITE);
      if (position.board[this.target] === EMPTY || turn === 3) return line;
      // Black runs, or takes what there is to take.
      let run = null;
      const { stones, liberties } = chain(position.board, this.target);
      for (const at of new Set([...liberties, ...nearby(position.board, stones, 1)])) {
        const next = play(position, at, BLACK);
        if (next === null || !within(this.view, outside(at))) continue;
        const left = this.reads.attack(next, this.target, QUIET);
        if (left && left.length > 1 && (run === null || left.length > run.left)) {
          run = { at, next, left: left.length };
        }
      }
      if (run === null) return line;
      line.push(run.at);
      position = run.next;
    }
    return line;
  }
}

function look(kind, position, target, found) {
  const stones = chain(position.board, target).stones.map(outside);
  const used = [...stones, ...[...found.zone].map(outside)];
  const view = windowed(used);
  if (view === null) return null;
  const board = cropped(position.board, view);
  if (!breathes(board)) return null;
  const quick = new Reader(BUDGET).attack({ board, ko: 0 }, target, QUIET);
  if (quick === null) return null;
  const tree = kind === 'catch' ? new Catch(target, view) : new Save(target, view);
  const nodes = tree.build({ board, ko: 0 });
  const depth = (index, met = new Set()) => {
    if (met.has(index)) return 0;
    met.add(index);
    return 1 + Math.max(0, ...nodes[index].map((move) => (move.to ? depth(move.to, met) : 0)));
  };
  const small = Array.from({ length: SIDE * SIDE }, (_, at) => board[inside(at)]).join('');
  const put = (at) => (at === null ? '..' : name(outside(at)));
  return {
    kind,
    view,
    board: small,
    marked: stones.map(name).join(''),
    depth: depth(0),
    length: quick.length,
    first: put(nodes[0].find((move) => move.kind === 'right').at),
    nodes: nodes.map((node) =>
      node.map((move) =>
        move.kind === 'right'
          ? `+${put(move.at)}${move.reply === undefined ? '' : `${put(move.reply)}${move.to}`}`
          : `-${put(move.at)}${move.line.map(put).join('')}`,
      ),
    ),
  };
}

if (process.argv[1]?.endsWith('tactics.mjs')) {
  const [out, ...files] = process.argv.slice(2);
  for (const file of files) {
    const met = new Set();
    const counts = { catch: 0, save: 0 };
    for (const { position, number } of positions(file)) {
      for (const mover of [BLACK, WHITE]) {
        const board = mover === BLACK ? position.board : swapped(position.board);
        const start = { board, ko: position.ko };
        for (const [kind, colour] of [['catch', WHITE], ['save', BLACK]]) {
          for (const { at, stones, liberties } of each(board, colour)) {
            if (liberties.length < (kind === 'catch' ? 2 : 1) || liberties.length > 3) continue;
            try {
              const found = reads({ board, ko: 0 }, at, QUIET);
              if (found === null || (kind === 'catch' && found.length < 2)) continue;
              const key = `${kind} ${mover} ${stones[0]} ${stones.length} ${found.move}`;
              if (met.has(key)) continue;
              met.add(key);
              if (kind === 'catch' && position.ko !== 0) continue;
              const problem = look(kind, start, at, found);
              if (problem === null) continue;
              counts[kind] += 1;
              fs.appendFileSync(
                out,
                `${JSON.stringify({ ...problem, from: path.basename(file, '.sgf'), after: number })}\n`,
              );
            } catch (error) {
              if (!(error instanceof Doubt)) throw error;
            }
          }
        }
      }
    }
    console.log(`${path.basename(file)}: ${counts.catch} to catch, ${counts.save} to save`);
  }
}
