// Proves life-and-death positions, for tools/problems.mjs.
//
// Nothing is taken on trust. A move is called right only when a search has
// shown that the side which played it wins whatever the other side does, and
// wrong only when a search has shown the opposite. Every doubt is settled
// against the claim being tested:
//
// - Ko. The side the claim is about must obey the ko rule and the other side
//   may ignore it, as if it held endless ko threats. A win that needs a ko is
//   therefore never proved, for either side.
// - The open side of the position. The search looks at the points near the
//   group and no further. When the claim is "it lives", the points beyond are
//   taken as solid enemy stones. When the claim is "it dies", reaching any of
//   them counts as an escape, and a stone beside them cannot be captured.
//
// The one thing assumed, as every printed problem assumes it, is that the
// surrounding stones cannot themselves be captured from outside. `walled` takes
// into the region those of them that could be.

export const SIDE = 19;
export const EMPTY = 0;
export const BLACK = 1;
export const WHITE = 2;

export const NEIGHBOURS = Array.from({ length: SIDE * SIDE }, (_, at) => {
  const x = at % SIDE;
  const y = Math.floor(at / SIDE);
  const near = [];
  if (x > 0) near.push(at - 1);
  if (x < SIDE - 1) near.push(at + 1);
  if (y > 0) near.push(at - SIDE);
  if (y < SIDE - 1) near.push(at + SIDE);
  return near;
});

export function chainAt(board, start) {
  const colour = board[start];
  const stones = new Set([start]);
  const liberties = new Set();
  const queue = [start];
  while (queue.length > 0) {
    for (const near of NEIGHBOURS[queue.pop()]) {
      if (board[near] === EMPTY) liberties.add(near);
      else if (board[near] === colour && !stones.has(near)) {
        stones.add(near);
        queue.push(near);
      }
    }
  }
  return { stones, liberties };
}

// The points the fight is about: the group, the empty points within `reach`
// steps of it, and any enemy chain with no liberty outside those points.
export function regionAround(board, group, defender, reach) {
  const attacker = 3 - defender;
  const points = new Set(group);
  let frontier = [...group];
  for (let step = 0; step < reach; step += 1) {
    const next = [];
    const grow = [...frontier];
    while (grow.length > 0) {
      for (const near of NEIGHBOURS[grow.pop()]) {
        if (points.has(near) || board[near] === attacker) continue;
        if (board[near] === defender) {
          // Another stone of the same side within reach is part of the group
          // for as long as it can still be cut off or joined up.
          const { stones } = chainAt(board, near);
          for (const stone of stones) {
            points.add(stone);
            grow.push(stone);
          }
        } else {
          points.add(near);
          next.push(near);
        }
      }
    }
    frontier = next;
  }
  for (let changed = true; changed; ) {
    changed = false;
    for (const at of [...points]) {
      for (const near of NEIGHBOURS[at]) {
        if (board[near] !== attacker || points.has(near)) continue;
        const { stones, liberties } = chainAt(board, near);
        if (![...liberties].every((liberty) => points.has(liberty))) continue;
        for (const stone of stones) points.add(stone);
        changed = true;
      }
    }
    if (!changed) break;
    // A chain that can be captured opens the points behind it.
    for (const at of [...points]) {
      if (board[at] !== attacker) continue;
      for (const near of NEIGHBOURS[at]) {
        if (board[near] === EMPTY) points.add(near);
      }
    }
  }
  return points;
}

// How many moves outside a region it must take to capture a stone round it.
// With one or two, the group could win by taking its own wall, which the
// search would never see.
const SAFE = 3;

// Takes into the region every enemy chain round it that is not safe from
// outside, with the liberties it would be captured on.
export function walled(board, points, defender) {
  const wider = new Set(points);
  for (let changed = true; changed; ) {
    changed = false;
    for (const at of [...wider]) {
      for (const near of NEIGHBOURS[at]) {
        if (board[near] !== 3 - defender || wider.has(near)) continue;
        const { stones, liberties } = chainAt(board, near);
        if ([...liberties].filter((liberty) => !wider.has(liberty)).length >= SAFE) continue;
        for (const taken of [...stones, ...liberties]) wider.add(taken);
        changed = true;
      }
    }
  }
  return wider;
}

const bits = (mask) => {
  let count = 0;
  for (let rest = mask; rest !== 0; rest &= rest - 1) count += 1;
  return count;
};

export class Fight {
  // At most thirty points, so a set of them fits one machine integer.
  static LIMIT = 30;

  constructor(board, points, defender) {
    this.defender = defender;
    this.points = [...points].sort((a, b) => a - b);
    this.index = new Map(this.points.map((at, i) => [at, i]));
    this.near = [];
    // Points beside a surrounding stone, points beside anything else outside
    // the region, and which of those are beside an empty point there.
    this.wall = 0;
    this.open = 0;
    this.free = 0;
    this.start = { d: 0, a: 0, t: 0 };
    this.points.forEach((at, i) => {
      let mask = 0;
      for (const near of NEIGHBOURS[at]) {
        if (this.index.has(near)) mask |= 1 << this.index.get(near);
        else if (board[near] === 3 - defender) this.wall |= 1 << i;
        else {
          this.open |= 1 << i;
          if (board[near] === EMPTY) this.free |= 1 << i;
        }
      }
      this.near.push(mask);
      if (board[at] === defender) this.start.d |= 1 << i;
      if (board[at] === 3 - defender) this.start.a |= 1 << i;
    });
    this.start.t = this.start.d;
    this.all = this.points.reduce((mask, _, i) => mask | (1 << i), 0);
    // Where a chain can breathe from outside the region: as it is on the real
    // board, and as each claim has to take it. A claim gives the side it is
    // about no liberty it cannot be sure of, and the other side every one.
    this.breath = {
      real: { defends: this.open, attacks: this.wall | this.free },
      life: { defends: 0, attacks: this.wall | this.open },
      death: { defends: this.open, attacks: this.wall },
    };
  }

  chain(mask, i) {
    let stones = 1 << i;
    let frontier = stones;
    while (frontier !== 0) {
      let reached = 0;
      for (let rest = frontier; rest !== 0; rest &= rest - 1) {
        reached |= this.near[31 - Math.clz32(rest & -rest)];
      }
      frontier = reached & mask & ~stones;
      stones |= frontier;
    }
    return stones;
  }

  touching(mask) {
    let reached = 0;
    for (let rest = mask; rest !== 0; rest &= rest - 1) {
      reached |= this.near[31 - Math.clz32(rest & -rest)];
    }
    return reached;
  }

  // Plays `i` and returns the new state, or null when it is not legal.
  // `t` is what is left of the stones the problem started with. `rule` picks
  // one of the ways of breathing above.
  play(state, i, defends, obeysKo, rule = 'real') {
    const side = defends ? 'defends' : 'attacks';
    const other = defends ? 'attacks' : 'defends';
    const bit = 1 << i;
    if (((state.d | state.a) & bit) !== 0) return null;
    if (obeysKo && state.ko === i) return null;
    let mine = (defends ? state.d : state.a) | bit;
    let theirs = defends ? state.a : state.d;
    let captured = 0;
    for (let rest = this.near[i] & theirs; rest !== 0; ) {
      const chain = this.chain(theirs, 31 - Math.clz32(rest & -rest));
      rest &= ~chain;
      if (!this.breathes(chain, mine | theirs, this.breath[rule][other])) captured |= chain;
    }
    theirs &= ~captured;
    const own = this.chain(mine, i);
    if (!this.breathes(own, mine | theirs, this.breath[rule][side])) return null;
    let ko = -1;
    if (own === bit && bits(captured) === 1) {
      const liberties = this.near[i] & this.all & ~(mine | theirs);
      if (bits(liberties) === 1 && (this.breath[rule][side] & bit) === 0) {
        ko = 31 - Math.clz32(captured);
      }
    }
    return defends
      ? { d: mine, a: theirs, t: state.t, ko }
      : { d: theirs, a: mine, t: state.t & theirs, ko };
  }

  breathes(chain, taken, outside) {
    return (this.touching(chain) & this.all & ~taken) !== 0 || (chain & outside) !== 0;
  }

  // Whether every chain of the side a claim is about can breathe the way that
  // claim takes it. A search may only start where they all do.
  steady(state, claim) {
    const mine = claim === 'life' ? state.d : state.a;
    const outside = this.breath[claim][claim === 'life' ? 'defends' : 'attacks'];
    for (let rest = mine; rest !== 0; ) {
      const chain = this.chain(mine, 31 - Math.clz32(rest & -rest));
      rest &= ~chain;
      if (!this.breathes(chain, state.d | state.a, outside)) return false;
    }
    return true;
  }

  // Chains that live even if their owner never plays again.
  alive(state) {
    const chains = [];
    for (let rest = state.d; rest !== 0; ) {
      const chain = this.chain(state.d, 31 - Math.clz32(rest & -rest));
      rest &= ~chain;
      chains.push(chain);
    }
    const empty = this.all & ~(state.d | state.a);
    let rooms = [];
    for (let rest = this.all & ~state.d; rest !== 0; ) {
      const room = this.chain(this.all & ~state.d, 31 - Math.clz32(rest & -rest));
      rest &= ~room;
      if ((room & (this.wall | this.open)) === 0) rooms.push(room);
    }
    let living = chains;
    for (;;) {
      const kept = living.filter((chain) => {
        const liberties = this.touching(chain) & empty;
        let vital = 0;
        for (const room of rooms) {
          const inside = room & empty;
          if (inside !== 0 && (inside & ~liberties) === 0) vital += 1;
        }
        return vital >= 2;
      });
      if (kept.length === living.length) break;
      living = kept;
      const wall = kept.reduce((mask, chain) => mask | chain, 0);
      rooms = rooms.filter((room) => (this.touching(room) & state.d & ~wall) === 0);
    }
    return living.reduce((mask, chain) => mask | chain, 0);
  }
}

const INFINITE = 1_000_000_000;

// Positions met so far and what is known of them. Whole positions are kept
// and compared, so two that share a slot number are never taken for one.
class Table {
  constructor(slots) {
    this.slots = slots;
    this.d = new Int32Array(slots);
    this.a = new Int32Array(slots);
    this.t = new Int32Array(slots);
    this.turn = new Int32Array(slots).fill(-1);
    this.proof = new Int32Array(slots);
    this.disproof = new Int32Array(slots);
    this.onPath = new Uint8Array(slots);
    this.used = 0;
  }

  clear() {
    this.turn.fill(-1);
    this.onPath.fill(0);
    this.used = 0;
  }

  // The position's slot. `fresh` is set when nothing was known of it.
  slot(state, turn) {
    let hash = Math.imul(state.d, 0x9e3779b1) ^ Math.imul(state.a, 0x85ebca6b);
    hash = Math.imul(hash ^ (hash >>> 15) ^ Math.imul(state.t, 0xc2b2ae35), 0x27d4eb2f);
    hash = Math.imul(hash ^ (hash >>> 13) ^ turn, 0x165667b1);
    let at = (hash ^ (hash >>> 16)) & (this.slots - 1);
    while (this.turn[at] !== -1) {
      if (
        this.d[at] === state.d &&
        this.a[at] === state.a &&
        this.t[at] === state.t &&
        this.turn[at] === turn
      ) {
        this.fresh = false;
        return at;
      }
      at = (at + 1) & (this.slots - 1);
    }
    if (this.used * 4 > this.slots * 3) throw new Error('budget');
    this.used += 1;
    this.d[at] = state.d;
    this.a[at] = state.a;
    this.t[at] = state.t;
    this.turn[at] = turn;
    this.proof[at] = 1;
    this.disproof[at] = 1;
    this.fresh = true;
    return at;
  }
}

// Whether `claim` ("life" or "death") can be forced: a proof-number search.
//
// A line that comes back to a position it has already been through counts as a
// failure of the claim, so nothing is ever proved by going round in circles.
// That can leave a true claim unproved. It cannot prove a false one.
//
// `helped` turns the ko rule round, for telling a ko from a plain failure: the
// side the claim is about may then retake at once and the other side may not.
export class Prover {
  constructor(fight, claim, budget, helped = false) {
    this.fight = fight;
    this.claim = claim;
    this.life = claim === 'life';
    this.budget = budget;
    this.helped = helped;
    this.nodes = 0;
    // A power of two with room for every position the budget can meet, up to
    // two million of them.
    this.table = new Table(1 << Math.min(21, Math.ceil(Math.log2(budget * 12))));
  }

  settled(state) {
    const { fight, life } = this;
    if (state.t === 0) return !life;
    if (life) return (fight.alive(state) & state.t) !== 0 ? true : null;
    // Joining the group to the open side is an escape. A stone out there on
    // its own is not one until it is connected.
    for (let rest = state.d & fight.open; rest !== 0; ) {
      const chain = fight.chain(state.d, 31 - Math.clz32(rest & -rest));
      rest &= ~chain;
      if ((chain & state.t) !== 0) return false;
    }
    return (fight.alive(state) & state.t) !== 0 ? false : null;
  }

  place(state, defends, passed) {
    const turn = (state.ko + 1) * 4 + (defends ? 2 : 0) + (passed ? 1 : 0);
    const { table } = this;
    const slot = table.slot(state, turn);
    if (table.fresh) {
      const known = this.settled(state);
      if (known !== null) {
        table.proof[slot] = known ? 0 : INFINITE;
        table.disproof[slot] = known ? INFINITE : 0;
      }
    }
    return slot;
  }

  // Every way on from here, a pass included. A pass that ends the game leads
  // nowhere (slot -1): a group still on the board has then lived.
  children(state, defends, passed) {
    const { fight } = this;
    const obeys = (defends === this.life) !== this.helped;
    const found = [];
    for (let rest = fight.all & ~(state.d | state.a); rest !== 0; rest &= rest - 1) {
      const i = 31 - Math.clz32(rest & -rest);
      const next = fight.play(state, i, defends, obeys, this.claim);
      if (next === null) continue;
      found.push({ i, next, passed: false, slot: this.place(next, !defends, false) });
    }
    if (passed) found.push({ i: -1, next: null, passed: true, slot: -1 });
    else {
      const next = { d: state.d, a: state.a, t: state.t, ko: -1 };
      found.push({ i: -1, next, passed: true, slot: this.place(next, !defends, true) });
    }
    return found;
  }

  search(state, defends, passed, slot, proofLimit, disproofLimit) {
    this.nodes += 1;
    if (this.nodes > this.budget) throw new Error('budget');
    const { table } = this;
    const claimant = defends === this.life;
    const children = this.children(state, defends, passed);
    table.onPath[slot] = 1;
    let proof;
    let disproof;
    for (;;) {
      // The claimant needs one child proved; the other side must have all of
      // them proved against it.
      let best = null;
      let first = INFINITE;
      let second = INFINITE;
      let total = 0;
      let other = 0;
      for (const child of children) {
        let p;
        let d;
        if (child.slot === -1) {
          p = this.life ? 0 : INFINITE;
          d = this.life ? INFINITE : 0;
        } else if (table.onPath[child.slot] === 1) {
          p = INFINITE;
          d = 0;
        } else {
          p = table.proof[child.slot];
          d = table.disproof[child.slot];
        }
        const least = claimant ? p : d;
        const sum = claimant ? d : p;
        total = Math.min(INFINITE, total + sum);
        if (least < first || best === null) {
          second = first;
          first = least;
          best = child;
          other = sum;
        } else if (least < second) second = least;
      }
      proof = claimant ? first : total;
      disproof = claimant ? total : first;
      if (proof >= proofLimit || disproof >= disproofLimit || proof === 0 || disproof === 0) break;
      const least = Math.min(claimant ? proofLimit : disproofLimit, second + 1 + (second >> 2));
      const rest = (claimant ? disproofLimit : proofLimit) - total + other;
      this.search(
        best.next,
        !defends,
        best.passed,
        best.slot,
        claimant ? least : rest,
        claimant ? rest : least,
      );
    }
    table.onPath[slot] = 0;
    table.proof[slot] = proof;
    table.disproof[slot] = disproof;
  }

  // Keeps what has been proved and forgets every failure. A failure can come
  // from having gone round in a circle on one path, and the same position may
  // well be won when it is reached by another.
  forget() {
    const { table } = this;
    for (let slot = 0; slot < table.slots; slot += 1) {
      if (table.turn[slot] === -1 || table.proof[slot] === 0) continue;
      const known = this.settled({ d: table.d[slot], a: table.a[slot], t: table.t[slot] });
      if (known !== null) continue;
      table.proof[slot] = 1;
      table.disproof[slot] = 1;
    }
  }

  // Tries again as long as a new try may find what the last one missed.
  provesInTries(state, defends, tries) {
    for (let count = 0; count < tries; count += 1) {
      if (this.proves(state, defends)) return true;
      this.forget();
    }
    return false;
  }

  // True when the claim is proved; false when it is not, for any reason.
  proves(state, defends, passed = false) {
    const { table } = this;
    this.nodes = 0;
    if (!this.fight.steady(state, this.claim)) return false;
    try {
      const slot = this.place(state, defends, passed);
      if (table.proof[slot] !== 0 && table.disproof[slot] !== 0) {
        this.search(state, defends, passed, slot, INFINITE, INFINITE);
      }
      return table.proof[slot] === 0;
    } catch (error) {
      if (error.message !== 'budget') throw error;
      // The path was abandoned part way, so its marks mean nothing now.
      table.clear();
      return false;
    }
  }
}

// The regions worth searching round a group, from the smallest up. A wall that
// is safe for a small region is safe for a larger one, so each holds the last.
export function regionsAround(board, group, defender) {
  const regions = [];
  for (let reach = 1; reach <= 6; reach += 1) {
    const points = walled(board, regionAround(board, group, defender, reach), defender);
    if (points.size > Fight.LIMIT) break;
    if (points.size !== regions.at(-1)?.size) regions.push(points);
  }
  return regions;
}

// One position looked at through several regions at once. A small region is
// quick and often enough; a large one sees more ways out. A claim proved in any
// of them is true on the whole board, as long as nothing that has been played
// since the start lies outside that region.
export class Views {
  constructor(board, regions, defender, budget) {
    this.fights = regions.map((points) => new Fight(board, points, defender));
    // What is played is played on the largest.
    this.main = this.fights.at(-1);
    this.budget = budget;
    this.provers = new Map();
    this.nodes = 0;
  }

  // The state of the main region as a smaller one sees it, or null when the
  // smaller one cannot speak for it.
  seen(state, fight, claim) {
    const { main } = this;
    if (fight === main) return state;
    const moved = { d: 0, a: 0, t: 0, ko: -1 };
    for (let i = 0; i < main.points.length; i += 1) {
      const bit = 1 << i;
      const there = fight.index.get(main.points[i]);
      if (there === undefined) {
        if (((state.d ^ main.start.d) & bit) !== 0 || ((state.a ^ main.start.a) & bit) !== 0) {
          return null;
        }
        // Every stone in question must die, and this region holds only some.
        if (claim === 'death' && (state.t & bit) !== 0) return null;
        continue;
      }
      if ((state.d & bit) !== 0) moved.d |= 1 << there;
      if ((state.a & bit) !== 0) moved.a |= 1 << there;
      if ((state.t & bit) !== 0) moved.t |= 1 << there;
      if (state.ko === i) moved.ko = there;
    }
    return moved;
  }

  proves(claim, state, defends, { helped = false, tries = 1 } = {}) {
    return this.fights.some((fight, view) => {
      const seen = this.seen(state, fight, claim);
      if (seen === null) return false;
      const key = `${claim} ${helped} ${view}`;
      if (!this.provers.has(key)) {
        this.provers.set(key, new Prover(fight, claim, this.budget, helped));
      }
      const prover = this.provers.get(key);
      const proved = prover.provesInTries(seen, defends, tries);
      this.nodes += prover.nodes;
      return proved;
    });
  }
}
