// Turns one position into everything the app needs to answer a tap: which
// moves win and what the other side tries next, which lose and how, and which
// only make a ko. Every one of those verdicts is a proof from solve.mjs.

import { BLACK, SIDE, Views } from './solve.mjs';

const letter = (n) => String.fromCharCode(97 + n);
export const name = (at) => letter(at % SIDE) + letter(Math.floor(at / SIDE));
export const point = (text) =>
  (text.charCodeAt(1) - 97) * SIDE + text.charCodeAt(0) - 97;

const LONGEST_LINE = 9;
const MOST_NODES = 40;
const MOST_WORK = 6_000_000;

class Doubt extends Error {}

// Black always plays first. `defender` says whose group is in question: with
// Black defending the claim is that it lives, otherwise that White's dies.
export class Tree {
  // `regions` go from small to large, as `regionsAround` gives them.
  constructor(board, regions, defender, budget) {
    this.defends = defender === BLACK;
    this.views = new Views(board, regions, defender, budget);
    this.fight = this.views.main;
    this.mine = this.defends ? 'life' : 'death';
    this.theirs = this.defends ? 'death' : 'life';
    this.nodes = [];
    this.known = new Map();
    this.work = 0;
  }

  // The positions, or null when any move in any of them cannot be settled.
  build() {
    const start = { ...this.fight.start, ko: -1 };
    try {
      // With nothing to find, or nothing that helps, there is no problem.
      if (!this.holds('mine', start, true) || this.holds('mine', start, false)) return null;
      this.node(start);
      return this.nodes;
    } catch (error) {
      if (!(error instanceof Doubt)) throw error;
      return null;
    }
  }

  // Whether a claim is proved with the given side to move: `ours` is Black.
  holds(claim, state, ours) {
    const proved = this.views.proves(
      claim === 'theirs' ? this.theirs : this.mine,
      state,
      ours === this.defends,
      { helped: claim === 'ko' },
    );
    this.work = this.views.nodes;
    if (this.work > MOST_WORK) throw new Doubt('too much work');
    return proved;
  }

  moves(state, ours, obeysKo) {
    const { fight } = this;
    const found = [];
    fight.points.forEach((at, i) => {
      const next = fight.play(state, i, ours === this.defends, obeysKo);
      if (next) found.push({ at, next });
    });
    return found;
  }

  // The hardest move to answer once `claim` holds with the other side to
  // play, or null when every move can be ignored. It is shown on a board, so
  // it has to obey the ko rule, though the proof held without that.
  resistance(claim, state, ours) {
    let best = null;
    for (const move of this.moves(state, ours, true)) {
      if (this.holds(claim, move.next, ours)) continue;
      // The fewer good answers there are, the better the try.
      const answers = this.moves(move.next, !ours, true).filter(({ next }) =>
        this.holds(claim, next, ours),
      ).length;
      if (answers === 0) throw new Doubt('no answer found');
      if (best === null || answers < best.answers) best = { ...move, answers };
    }
    return best;
  }

  refutation(state) {
    const line = [];
    let now = state;
    while (line.length < LONGEST_LINE) {
      let reply = null;
      for (const { at, next } of this.moves(now, false, true)) {
        if (!this.holds('theirs', next, true)) continue;
        const further = this.resistance('theirs', next, true);
        if (reply === null || further === null) reply = { at, further };
        if (further === null) break;
      }
      if (reply === null) {
        // Nothing to do is an answer too: the group was already settled.
        return line;
      }
      line.push(reply.at);
      if (reply.further === null || line.length + 1 >= LONGEST_LINE) return line;
      line.push(reply.further.at);
      now = reply.further.next;
    }
    return line;
  }

  node(state) {
    const key = `${state.d},${state.a},${state.t},${state.ko}`;
    if (this.known.has(key)) return this.known.get(key);
    const index = this.nodes.length;
    if (index >= MOST_NODES) throw new Doubt('too large');
    const node = [];
    this.nodes.push(node);
    this.known.set(key, index);
    for (const { at, next } of this.moves(state, true, true)) {
      if (this.holds('mine', next, false)) node.push({ at, next, kind: 'right' });
      else if (this.holds('theirs', next, false)) node.push({ at, next, kind: 'wrong' });
      else if (this.holds('ko', next, false)) node.push({ at, next, kind: 'ko' });
      else throw new Doubt('a move is not settled');
    }
    // Playing somewhere else altogether.
    if (this.holds('theirs', { ...state, ko: -1 }, false)) {
      node.push({ at: -1, next: { ...state, ko: -1 }, kind: 'wrong' });
    } else if (this.holds('ko', { ...state, ko: -1 }, false)) node.push({ at: -1, kind: 'ko' });
    else throw new Doubt('playing elsewhere is not settled');
    for (const move of node) {
      if (move.kind === 'wrong') move.line = this.refutation(move.next);
      if (move.kind === 'right') {
        const reply = this.resistance('mine', move.next, false);
        if (reply !== null) {
          move.reply = reply.at;
          move.then = this.node(reply.next);
        }
      }
      delete move.next;
    }
    return index;
  }
}

// How many moves Black has to find in the longest line.
export function depth(nodes, index = 0) {
  return (
    1 +
    Math.max(
      0,
      ...nodes[index]
        .filter((move) => move.then !== undefined)
        .map((move) => depth(nodes, move.then)),
    )
  );
}

export function written(nodes) {
  return nodes.map((node) =>
    node
      .map((move) => {
        const at = move.at < 0 ? '..' : name(move.at);
        if (move.kind === 'ko') return `~${at}`;
        if (move.kind === 'wrong') return `-${at}${move.line.map(name).join('')}`;
        return move.then === undefined ? `+${at}` : `+${at}${name(move.reply)}${move.then}`;
      })
      .join(' '),
  );
}
