// Reads captures out: can a chain be taken whatever its owner does?
//
// A win is a proof. The attacker is only ever given the moves worth trying,
// and the defender every move that could make a difference, so what is said to
// be caught is caught:
//
// - With one liberty left a chain can run or take one of the stones that hold
//   it. Any other move loses it at once.
// - With more, the defender is first made to pass. If the attack still works,
//   only a move on a point that attack made use of can stop it, and each of
//   those is tried.
// - The attacker obeys the ko rule and the defender does not have to, so
//   nothing is caught by way of a ko.
//
// `quiet` is how many moves the attacker may make that are not atari. None is
// a ladder, one is a net or a loose ladder. That a chain is not caught is a
// statement about the quiet moves allowed, not about every game that could
// follow; problems are only made where one more quiet move changes nothing.

export const SIDE = 19;
export const WIDE = SIDE + 2;
export const EMPTY = 0;
export const BLACK = 1;
export const WHITE = 2;
const RIM = 3;
const STEPS = [-WIDE, -1, 1, WIDE];

export const inside = (at) => (Math.floor(at / SIDE) + 1) * WIDE + (at % SIDE) + 1;
export const outside = (at) => (Math.floor(at / WIDE) - 1) * SIDE + (at % WIDE) - 1;

export function framed(board) {
  const wide = new Uint8Array(WIDE * WIDE).fill(RIM);
  for (let at = 0; at < SIDE * SIDE; at += 1) wide[inside(at)] = board[at];
  return wide;
}

export class Doubt extends Error {}

const stamp = new Int32Array(WIDE * WIDE);
let mark = 0;

// The stones of a chain and its liberties, no more than `most` of them.
export function chain(board, start, most = 99) {
  const colour = board[start];
  mark += 1;
  const stones = [start];
  const liberties = [];
  stamp[start] = mark;
  for (let index = 0; index < stones.length; index += 1) {
    for (const step of STEPS) {
      const next = stones[index] + step;
      if (stamp[next] === mark) continue;
      const there = board[next];
      if (there === EMPTY) {
        stamp[next] = mark;
        liberties.push(next);
        if (liberties.length >= most) return { stones, liberties };
      } else if (there === colour) {
        stamp[next] = mark;
        stones.push(next);
      }
    }
  }
  return { stones, liberties };
}

// Two numbers for each stone on each point, so that a position can be told
// from another by what its stones add up to.
const numbers = (() => {
  let state = 0x2545f491;
  return Uint32Array.from({ length: WIDE * WIDE * 6 }, () => {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    return state >>> 0;
  });
})();

// The position's own number, within what a double holds exactly.
function keyed(position) {
  if (position.high === undefined) {
    position.high = 0;
    position.low = 0;
    for (let at = WIDE; at < WIDE * SIDE + WIDE; at += 1) {
      const there = position.board[at];
      if (there !== EMPTY && there !== RIM) turn(position, at, there);
    }
  }
  return (position.high >>> 0) * 0x100000 + (position.low & 0xfffff);
}

// Puts a stone in or out of a position's number.
function turn(position, at, colour) {
  position.high ^= numbers[at * 6 + colour];
  position.low ^= numbers[at * 6 + colour + 3];
}

// The position after a move, or null when the rules refuse it.
export function play(position, at, colour, obeysKo = true) {
  if (position.board[at] !== EMPTY || (obeysKo && position.ko === at)) return null;
  // Most tries that are refused can be told at a glance.
  if (STEPS.every((step) => position.board[at + step] === 3 - colour || position.board[at + step] === RIM)
    && STEPS.every((step) => position.board[at + step] === RIM
      || chain(position.board, at + step, 2).liberties.length > 1)) return null;
  keyed(position);
  const board = position.board.slice();
  const next = { board, ko: 0, taken: 0, high: position.high, low: position.low };
  board[at] = colour;
  turn(next, at, colour);
  let taken = 0;
  let last = 0;
  for (const step of STEPS) {
    if (board[at + step] !== 3 - colour) continue;
    const { stones, liberties } = chain(board, at + step, 1);
    if (liberties.length > 0) continue;
    for (const stone of stones) {
      board[stone] = EMPTY;
      turn(next, stone, 3 - colour);
    }
    taken += stones.length;
    [last] = stones;
  }
  const own = chain(board, at, 2);
  if (own.liberties.length === 0) return null;
  next.ko = taken === 1 && own.stones.length === 1 && own.liberties.length === 1 ? last : 0;
  next.taken = taken;
  return next;
}

// The liberties of the enemy chains touching a chain, for those that have no
// more than two.
const seen = new Int32Array(WIDE * WIDE);
let look = 0;

function holders(board, stones) {
  const enemy = 3 - board[stones[0]];
  look += 1;
  const found = [];
  for (const stone of stones) {
    for (const step of STEPS) {
      const next = stone + step;
      if (board[next] !== enemy || seen[next] === look) continue;
      seen[next] = look;
      const { liberties } = chain(board, next, 3);
      if (liberties.length > 2) continue;
      for (const one of chain(board, next).stones) seen[one] = look;
      found.push(liberties);
    }
  }
  return found;
}

export class Reader {
  constructor(budget) {
    this.budget = budget;
    this.nodes = 0;
    // What has been read already, for one target.
    this.known = new Map();
    this.target = 0;
  }

  // Remembers what `read` finds. The answer does not depend on how the
  // position came about, so it holds however it is reached again.
  recall(position, target, quiet, side, read) {
    if (this.target !== target) {
      this.known.clear();
      this.target = target;
    }
    const at = `${keyed(position)} ${position.ko} ${quiet} ${side}`;
    let found = this.known.get(at);
    if (found === undefined) {
      found = read();
      this.known.set(at, found);
    }
    return found;
  }

  spend() {
    this.nodes += 1;
    if (this.nodes > this.budget) throw new Doubt('budget');
  }

  // The attacker to move against the chain at `target`. Null when it gets
  // away, or how it is caught: the move, how many moves it takes against the
  // longest defence, and the points the proof rests on.
  attack(position, target, quiet, ply = 0) {
    return this.recall(position, target, quiet, 'a', () => this.attacked(position, target, quiet, ply));
  }

  attacked(position, target, quiet, ply) {
    this.spend();
    const { board } = position;
    const attacker = 3 - board[target];
    const { stones, liberties } = chain(board, target, 6);
    if (ply > 90) return null;
    if (liberties.length === 1) {
      const next = play(position, liberties[0], attacker);
      if (next === null) return null;
      // A single stone taken in a ko comes straight back.
      if (next.ko !== 0 && stones.length === 1) return null;
      return { move: liberties[0], length: 1, zone: new Set(liberties) };
    }
    if (liberties.length > 2 + quiet) return null;
    let best = null;
    const consider = (moves, left) => {
      for (const at of moves) {
        const next = play(position, at, attacker);
        if (next === null) continue;
        const caught = this.defend(next, target, left, ply + 1);
        if (caught && (best === null || caught.length + 1 < best.length)) {
          const zone = new Set([...caught.zone, ...liberties, at]);
          best = { move: at, length: caught.length + 1, zone };
        }
        if (best && best.length <= 2) return;
      }
    };
    if (liberties.length === 2) {
      const ataris = liberties.filter((at) => {
        const next = play(position, at, attacker);
        return next !== null && chain(next.board, target, 2).liberties.length === 1;
      });
      consider(ataris, quiet);
    }
    if (best === null && quiet > 0) consider(this.quietly(position, target), quiet - 1);
    return best;
  }

  // Moves worth trying that are not atari: on the liberties, beside them, and
  // on the last two liberties of the stones that do the holding.
  quietly(position, target) {
    const { board } = position;
    const { stones, liberties } = chain(board, target);
    const moves = new Set(liberties);
    for (const liberty of liberties) {
      for (const step of [...STEPS, -WIDE - 1, -WIDE + 1, WIDE - 1, WIDE + 1]) {
        if (board[liberty + step] === EMPTY) moves.add(liberty + step);
      }
    }
    for (const enemy of holders(board, stones)) for (const at of enemy) moves.add(at);
    return moves;
  }

  // The defender to move. Null when there is a way out.
  defend(position, target, quiet, ply) {
    return this.recall(position, target, quiet, 'd', () => this.defended(position, target, quiet, ply));
  }

  defended(position, target, quiet, ply) {
    this.spend();
    const { board } = position;
    if (board[target] === EMPTY) return { length: 0, zone: new Set() };
    const defender = board[target];
    const { stones, liberties } = chain(board, target, 6);
    const zone = new Set(liberties);
    const moves = new Set(liberties);
    for (const enemy of holders(board, stones)) {
      for (const at of enemy) zone.add(at);
      if (enemy.length === 1) moves.add(enemy[0]);
    }
    let length = 0;
    if (liberties.length > 1) {
      const idle = this.attack({ ...position, ko: 0 }, target, quiet, ply + 1);
      if (idle === null) return null;
      length = idle.length;
      for (const at of idle.zone) {
        zone.add(at);
        if (board[at] === EMPTY) moves.add(at);
        // Beside a point the attack uses, a stone can take a liberty from
        // the attacker or lend one to the chain.
        for (const step of STEPS) if (board[at + step] === EMPTY) moves.add(at + step);
      }
      for (const at of zone) if (board[at] === EMPTY) moves.add(at);
    }
    for (const at of moves) {
      const next = play(position, at, defender, false);
      if (next === null) continue;
      const caught = this.attack(next, target, quiet, ply + 1);
      if (caught === null) return null;
      length = Math.max(length, caught.length);
      for (const one of caught.zone) zone.add(one);
    }
    return { length: Math.max(1, length), zone };
  }
}
