// Finds deals that can be won, and writes down how.
//
//   node solve.mjs klondike FIRST LAST NODES
//   node solve.mjs freecell FIRST LAST NODES
//   node solve.mjs spider1|spider2|spider4 FIRST LAST WIDTH
//
// One line comes out for each deal that was won: its seed and the moves, in
// the notation the app saves its own games in. The moves are played back
// against a separate, plain copy of the rules before the line is written, so
// a fault in the search cannot pass for a win. A deal with no line was not
// solved within NODES positions, or with WIDTH positions kept at each step of
// Spider; it may still be winnable.
//
// Cards are numbers from 0 to 51: rank * 4 + suit, ranks from the ace, suits
// in the order clubs, diamonds, hearts, spades.

const [, , game, first, last, nodes] = process.argv;
const LIMIT = Number(nodes || 50000);

const rank = (c) => c >> 2;
const suit = (c) => c & 3;
const red = (c) => suit(c) === 1 || suit(c) === 2;

// The generator behind the FreeCell numbers people have shared for decades:
// the same number deals the same cards here as in those lists.
function shuffled(cards, seed) {
  let state = BigInt(seed);
  const left = cards.slice();
  const out = [];
  while (left.length) {
    state = (state * 214013n + 2531011n) & 0xffffffffn;
    const pick = Number((state >> 16n) & 0x7fffn) % left.length;
    out.push(left[pick]);
    left[pick] = left[left.length - 1];
    left.pop();
  }
  return out;
}
const pack = [...Array(52).keys()];
function spiderPack(suits) {
  const used = suits === 1 ? [3] : suits === 2 ? [3, 2] : [3, 2, 1, 0];
  const out = [];
  for (let copy = 0; copy < 8 / suits; copy++)
    for (const s of used) for (let r = 0; r < 13; r++) out.push(r * 4 + s);
  return out;
}

export function deal(game, seed) {
  if (game === "freecell") {
    const cards = shuffled(pack, seed);
    const piles = Array.from({ length: 8 }, () => []);
    cards.forEach((c, i) => piles[i % 8].push(c));
    return { piles, down: piles.map(() => 0), cells: [-1, -1, -1, -1], found: [0, 0, 0, 0] };
  }
  if (game === "klondike") {
    const cards = shuffled(pack, seed);
    const piles = Array.from({ length: 7 }, () => []);
    let at = 0;
    for (let row = 0; row < 7; row++) for (let col = row; col < 7; col++) piles[col].push(cards[at++]);
    return { piles, down: piles.map((_, i) => i), stock: cards.slice(at), waste: 0, found: [0, 0, 0, 0] };
  }
  const cards = shuffled(spiderPack(Number(game.slice(6))), seed);
  const piles = Array.from({ length: 10 }, () => []);
  for (let i = 0; i < 54; i++) piles[i % 10].push(cards[i]);
  return { piles, down: piles.map((p) => p.length - 1), stock: cards.slice(54), done: 0 };
}

// ---- The plain rules, used to check a solution move by move. ----
const COL = "abcdefghij";
function replay(game, seed, text) {
  const s = deal(game, seed);
  const flip = (i) => {
    if (s.piles[i].length && s.down[i] === s.piles[i].length) s.down[i]--;
  };
  const bad = (why) => {
    throw new Error(`${game} ${seed}: ${why}`);
  };
  for (const token of text.match(/.../g) || []) {
    const [from, to, n36] = token;
    const n = parseInt(n36, 36);
    if (from === "s") {
      if (game === "klondike") {
        if (!s.stock.length) bad("empty stock");
        s.waste = s.waste === s.stock.length ? 0 : Math.min(s.waste + 3, s.stock.length);
      } else {
        if (s.stock.length < 10 || s.piles.some((p) => !p.length)) bad("cannot deal");
        const row = s.stock.splice(0, 10);
        row.forEach((c, i) => s.piles[i].push(c));
        for (let i = 0; i < 10; i++) complete(i);
      }
      continue;
    }
    let cards;
    const f = COL.indexOf(from);
    if (from === "W") {
      if (!s.waste) bad("empty waste");
      cards = s.stock.splice(--s.waste, 1);
    } else if ("wxyz".includes(from)) {
      const c = "wxyz".indexOf(from);
      if (s.cells[c] < 0) bad("empty cell");
      cards = [s.cells[c]];
      s.cells[c] = -1;
    } else {
      if (f < 0 || s.piles[f].length - s.down[f] < n) bad("not that many cards");
      cards = s.piles[f].splice(s.piles[f].length - n, n);
      for (let i = 1; i < cards.length; i++) {
        const ok =
          rank(cards[i - 1]) === rank(cards[i]) + 1 &&
          (game.startsWith("spider") ? suit(cards[i - 1]) === suit(cards[i]) : red(cards[i - 1]) !== red(cards[i]));
        if (!ok) bad("not a run");
      }
    }
    if ("ABCD".includes(to)) {
      const k = "ABCD".indexOf(to);
      if (cards.length !== 1 || suit(cards[0]) !== k || s.found[k] !== rank(cards[0])) bad("not next up");
      s.found[k]++;
    } else if ("wxyz".includes(to)) {
      const c = "wxyz".indexOf(to);
      if (s.cells[c] >= 0 || cards.length !== 1) bad("cell taken");
      s.cells[c] = cards[0];
    } else {
      const t = COL.indexOf(to);
      const top = s.piles[t].at(-1);
      if (game === "freecell" && cards.length > 1) {
        const free = s.cells.filter((c) => c < 0).length + 1;
        const empty = s.piles.filter((p, i) => !p.length && i !== t && i !== f).length;
        if (cards.length > free * 2 ** empty) bad("no room to move the run");
      }
      if (top === undefined) {
        if (game === "klondike" && rank(cards[0]) !== 12) bad("only a king");
      } else {
        const ok = rank(top) === rank(cards[0]) + 1 && (game.startsWith("spider") || red(top) !== red(cards[0]));
        if (!ok) bad("does not fit");
      }
      s.piles[t].push(...cards);
      if (game.startsWith("spider")) complete(t);
    }
    if (f >= 0) flip(f);
  }
  function complete(i) {
    const p = s.piles[i];
    if (p.length - s.down[i] < 13) return;
    const run = p.slice(-13);
    if (rank(run[0]) !== 12 || run.some((c, k) => k && (suit(c) !== suit(run[0]) || rank(c) !== 12 - k))) return;
    p.length -= 13;
    s.done++;
    flip(i);
  }
  return game.startsWith("spider") ? s.done === 8 : s.found.every((n) => n === 13);
}

// ---- A small heap, so the search always opens the most hopeful position. ----
class Heap {
  constructor() {
    this.a = [];
  }
  push(key, value) {
    const a = this.a;
    let i = a.length;
    a.push([key, value]);
    while (i) {
      const p = (i - 1) >> 1;
      if (a[p][0] <= a[i][0]) break;
      [a[p], a[i]] = [a[i], a[p]];
      i = p;
    }
  }
  pop() {
    const a = this.a;
    const top = a[0];
    const end = a.pop();
    if (a.length) {
      a[0] = end;
      let i = 0;
      for (;;) {
        let l = 2 * i + 1;
        if (l >= a.length) break;
        if (l + 1 < a.length && a[l + 1][0] < a[l][0]) l++;
        if (a[i][0] <= a[l][0]) break;
        [a[i], a[l]] = [a[l], a[i]];
        i = l;
      }
    }
    return top[1];
  }
  get size() {
    return this.a.length;
  }
}

const path = (node) => {
  const out = [];
  for (let n = node; n; n = n.back) if (n.how) out.push(n.how);
  return out.reverse().join("");
};

function search(start, expand, score, key, won, limit) {
  const heap = new Heap();
  const seen = new Set([key(start)]);
  heap.push(score(start), { s: start, back: null, how: "" });
  let opened = 0;
  while (heap.size && opened < limit) {
    const node = heap.pop();
    opened++;
    if (won(node.s)) return path(node);
    for (const [how, next] of expand(node.s)) {
      const k = key(next);
      if (seen.has(k)) continue;
      seen.add(k);
      heap.push(score(next) + how.length * 0.01, { s: next, back: node, how });
    }
  }
  return null;
}

const copy = (s) => ({
  ...s,
  piles: s.piles.slice(),
  down: s.down.slice(),
  found: s.found && s.found.slice(),
  cells: s.cells && s.cells.slice(),
});
const fits = (top, c) => rank(top) === rank(c) + 1 && red(top) !== red(c);

// ---- FreeCell ----
const s0 = (s, c) => s.found[suit(c)] === rank(c);
// How much weight the estimate gives to the cards still to go home, the cards
// on top of the next one wanted, cards out of order, empty columns and cells
// in use. No one set suits every deal, so a deal that beats one is tried with
// the next.
const WEIGHTS = [
  [4, 2, 1, 3, 2],
  [2, 3, 1, 1, 1],
  [3, 1, 2, 6, 4],
  [6, 4, 1, 2, 0],
  [1, 1, 1, 0, 1],
  [5, 1, 3, 4, 1],
  [2, 5, 2, 8, 5],
  [8, 2, 1, 1, 3],
];
let weights = WEIGHTS[0];
const freecell = {
  key: (s) => s.cells.slice().sort((a, b) => a - b).join() + "|" + s.piles.map((p) => p.join()).sort().join("|"),
  won: (s) => s.found.every((n) => n === 13),
  score(s) {
    let v = 0;
    for (const n of s.found) v += (13 - n) * weights[0];
    // Every card lying on top of the next one a foundation wants costs a move.
    for (const p of s.piles) {
      for (let i = 0; i < p.length; i++) {
        if (s.found[suit(p[i])] === rank(p[i])) v += (p.length - 1 - i) * weights[1];
        // A higher card resting on a lower one of any suit has to move first.
        if (i && !fits(p[i - 1], p[i])) v += rank(p[i]) > rank(p[i - 1]) ? 2 * weights[2] : weights[2];
      }
      if (!p.length) v -= weights[3];
    }
    for (const c of s.cells) if (c >= 0) v += weights[4];
    return v;
  },
  // Cards nothing can need any more go home at once, which leaves far fewer
  // positions to tell apart.
  *expand(s) {
    for (const [how, n] of this.moves(s)) {
      let all = how;
      for (let more = true; more; ) {
        more = false;
        const safe = (c) => {
          const [a, b] = red(c) ? [0, 3] : [1, 2];
          return s0(n, c) && (rank(c) < 2 || Math.min(n.found[a], n.found[b]) >= rank(c));
        };
        for (let i = 0; i < 8; i++) {
          const c = n.piles[i].at(-1);
          if (c === undefined || !safe(c)) continue;
          n.piles[i] = n.piles[i].slice(0, -1);
          n.found[suit(c)]++;
          all += COL[i] + "ABCD"[suit(c)] + "1";
          more = true;
        }
        for (let k = 0; k < 4; k++) {
          const c = n.cells[k];
          if (c < 0 || !safe(c)) continue;
          n.cells[k] = -1;
          n.found[suit(c)]++;
          all += "wxyz"[k] + "ABCD"[suit(c)] + "1";
          more = true;
        }
      }
      yield [all, n];
    }
  },
  *moves(s) {
    const free = s.cells.filter((c) => c < 0).length;
    const empty = s.piles.filter((p) => !p.length).length;
    const up = (c) => s.found[suit(c)] === rank(c);
    for (let i = 0; i < 8; i++) {
      const p = s.piles[i];
      if (!p.length) continue;
      const c = p.at(-1);
      if (up(c)) {
        const n = copy(s);
        n.piles[i] = p.slice(0, -1);
        n.found[suit(c)]++;
        yield [COL[i] + "ABCD"[suit(c)] + "1", n];
      }
      let run = 1;
      while (run < p.length && fits(p[p.length - run - 1], p[p.length - run])) run++;
      let usedEmpty = false;
      for (let t = 0; t < 8; t++) {
        if (t === i) continue;
        const q = s.piles[t];
        if (q.length) {
          const want = rank(q.at(-1)) - rank(c);
          if (want < 1 || want > run || want > (free + 1) * 2 ** empty) continue;
          if (!fits(q.at(-1), p[p.length - want])) continue;
          const n = copy(s);
          n.piles[i] = p.slice(0, -want);
          n.piles[t] = q.concat(p.slice(-want));
          yield [COL[i] + COL[t] + want.toString(36), n];
        } else if (!usedEmpty) {
          usedEmpty = true;
          const most = Math.min(run, (free + 1) * 2 ** (empty - 1));
          for (const want of new Set([1, most])) {
            if (want === p.length) continue;
            const n = copy(s);
            n.piles[i] = p.slice(0, -want);
            n.piles[t] = p.slice(-want);
            yield [COL[i] + COL[t] + want.toString(36), n];
          }
        }
      }
      if (free) {
        const k = s.cells.indexOf(-1);
        const n = copy(s);
        n.piles[i] = p.slice(0, -1);
        n.cells[k] = c;
        yield [COL[i] + "wxyz"[k] + "1", n];
      }
    }
    for (let k = 0; k < 4; k++) {
      const c = s.cells[k];
      if (c < 0) continue;
      if (up(c)) {
        const n = copy(s);
        n.cells[k] = -1;
        n.found[suit(c)]++;
        yield ["wxyz"[k] + "ABCD"[suit(c)] + "1", n];
      }
      let usedEmpty = false;
      for (let t = 0; t < 8; t++) {
        const q = s.piles[t];
        if (q.length ? !fits(q.at(-1), c) : usedEmpty) continue;
        if (!q.length) usedEmpty = true;
        const n = copy(s);
        n.cells[k] = -1;
        n.piles[t] = q.concat(c);
        yield ["wxyz"[k] + COL[t] + "1", n];
      }
    }
  },
};

// ---- Klondike, three cards at a time ----
const klondike = {
  key: (s) => s.waste + ":" + s.stock.join() + "|" + s.piles.map((p, i) => s.down[i] + "/" + p.join()).sort().join("|"),
  won: (s) => s.found.every((n) => n === 13),
  score(s) {
    let v = 0;
    for (const n of s.found) v += (13 - n) * 3;
    for (let i = 0; i < 7; i++) {
      v += s.down[i] * 6;
      const p = s.piles[i];
      // A lower card of the same suit under a higher one is a knot to undo.
      for (let a = 0; a < p.length; a++)
        for (let b = a + 1; b < p.length; b++) if (suit(p[a]) === suit(p[b]) && rank(p[a]) < rank(p[b])) v += 2;
    }
    v += s.stock.length * 1.5;
    return v;
  },
  *expand(s) {
    const up = (c) => s.found[suit(c)] === rank(c);
    const take = (n, i, count) => {
      n.piles[i] = n.piles[i].slice(0, n.piles[i].length - count);
      if (n.piles[i].length && n.down[i] === n.piles[i].length) n.down[i]--;
    };
    for (let i = 0; i < 7; i++) {
      const p = s.piles[i];
      if (!p.length) continue;
      const c = p.at(-1);
      if (up(c)) {
        const n = copy(s);
        take(n, i, 1);
        n.found[suit(c)]++;
        yield [COL[i] + "ABCD"[suit(c)] + "1", n];
      }
      const run = p.length - s.down[i];
      let usedEmpty = false;
      for (let t = 0; t < 7; t++) {
        if (t === i) continue;
        const q = s.piles[t];
        let want;
        if (q.length) {
          want = rank(q.at(-1)) - rank(c);
          if (want < 1 || want > run || !fits(q.at(-1), p[p.length - want])) continue;
          // Splitting a run only helps when it frees a card to go up.
          if (want < run && !up(p[p.length - want - 1])) continue;
        } else {
          if (usedEmpty || rank(p[p.length - run]) !== 12 || run === p.length) continue;
          usedEmpty = true;
          want = run;
        }
        const n = copy(s);
        n.piles[t] = q.concat(p.slice(-want));
        take(n, i, want);
        yield [COL[i] + COL[t] + want.toString(36), n];
      }
    }
    // Every card the stock can be turned to, with the turns that reach it.
    const size = s.stock.length;
    const reach = new Map();
    let at = s.waste;
    let how = "";
    for (let step = 0; step <= Math.ceil(size / 3) * 2 + 2; step++) {
      if (at && !reach.has(at)) reach.set(at, how);
      at = at === size ? 0 : Math.min(at + 3, size);
      how += "ss1";
    }
    for (const [pos, turns] of reach) {
      const c = s.stock[pos - 1];
      const drawn = () => {
        const n = copy(s);
        n.stock = s.stock.slice(0, pos - 1).concat(s.stock.slice(pos));
        n.waste = pos - 1;
        return n;
      };
      if (up(c)) {
        const n = drawn();
        n.found[suit(c)]++;
        yield [turns + "W" + "ABCD"[suit(c)] + "1", n];
      }
      let usedEmpty = false;
      for (let t = 0; t < 7; t++) {
        const q = s.piles[t];
        if (q.length ? !fits(q.at(-1), c) : usedEmpty || rank(c) !== 12) continue;
        if (!q.length) usedEmpty = true;
        const n = drawn();
        n.piles[t] = q.concat(c);
        yield [turns + "W" + COL[t] + "1", n];
      }
    }
  },
};

// ---- Spider ----
const spider = {
  key: (s) => s.stock.length + "|" + s.piles.map((p, i) => s.down[i] + "/" + p.join()).sort().join("|"),
  won: (s) => s.done === 8,
  score(s) {
    let v = -s.done * 60 + s.stock.length * 0.6;
    for (let i = 0; i < 10; i++) {
      const p = s.piles[i];
      v += s.down[i] * 9;
      if (!p.length) v -= 14;
      let run = 1;
      for (let k = s.down[i] + 1; k < p.length; k++) {
        const one = rank(p[k - 1]) === rank(p[k]) + 1;
        if (one && suit(p[k - 1]) === suit(p[k])) {
          run++;
          v -= 2 + run * 0.35;
        } else {
          run = 1;
          v += one ? 2 : 7;
        }
      }
    }
    return v;
  },
  *expand(s) {
    const settle = (n, i) => {
      const p = n.piles[i];
      if (p.length - n.down[i] >= 13) {
        const run = p.slice(-13);
        if (rank(run[0]) === 12 && run.every((c, k) => suit(c) === suit(run[0]) && rank(c) === 12 - k)) {
          n.piles[i] = p.slice(0, -13);
          n.done++;
        }
      }
      if (n.piles[i].length && n.down[i] === n.piles[i].length) n.down[i]--;
    };
    for (let i = 0; i < 10; i++) {
      const p = s.piles[i];
      let usedEmpty = false;
      for (let want = 1; want <= p.length - s.down[i]; want++) {
        const c = p[p.length - want];
        if (want > 1) {
          const under = p[p.length - want + 1];
          if (rank(c) !== rank(under) + 1 || suit(c) !== suit(under)) break;
        }
        for (let t = 0; t < 10; t++) {
          if (t === i) continue;
          const q = s.piles[t];
          if (q.length) {
            if (rank(q.at(-1)) !== rank(c) + 1) continue;
          } else {
            if (usedEmpty === want || want === p.length) continue;
            usedEmpty = want;
          }
          const n = copy(s);
          n.piles[t] = q.concat(p.slice(-want));
          n.piles[i] = p.slice(0, -want);
          settle(n, t);
          settle(n, i);
          yield [COL[i] + COL[t] + want.toString(36), n];
        }
      }
    }
    if (s.stock.length && s.piles.every((p) => p.length)) {
      const n = copy(s);
      for (let i = 0; i < 10; i++) {
        n.piles[i] = n.piles[i].concat(s.stock[i]);
        settle(n, i);
      }
      n.stock = s.stock.slice(10);
      yield ["ss1", n];
    }
  },
};

// Spider is won or lost between deals from the stock, so its search goes in
// the same six stages. Each stage walks forward from a few hundred positions
// at once, keeps the best it met at any depth, deals on those, and goes on.
function staged(start, wide) {
  let front = [{ s: start, back: null, how: "" }];
  for (let stage = 0; stage < 6; stage++) {
    const seen = new Set(front.map((n) => spider.key(n.s)));
    let best = front.map((n) => [spider.score(n.s), n]);
    let row = front;
    for (let depth = 0; depth < (stage === 5 ? 160 : 45) && row.length; depth++) {
      const next = [];
      for (const node of row) {
        for (const [how, s] of spider.expand(node.s)) {
          if (how === "ss1") continue;
          const k = spider.key(s);
          if (seen.has(k)) continue;
          seen.add(k);
          const n = { s, back: node, how };
          if (s.done === 8) return path(n);
          next.push([spider.score(s), n]);
        }
      }
      next.sort((a, b) => a[0] - b[0]);
      next.length = Math.min(next.length, wide);
      row = next.map((e) => e[1]);
      best = best.concat(next).sort((a, b) => a[0] - b[0]);
      best.length = Math.min(best.length, wide * 4);
    }
    if (stage === 5) return null;
    front = [];
    for (const [, open] of best) {
      const node = filled(open);
      if (!node) continue;
      for (const [how, s] of spider.expand(node.s)) if (how === "ss1") front.push({ s, back: node, how });
    }
    front.sort((a, b) => spider.score(a.s) - spider.score(b.s));
    front.length = Math.min(front.length, wide);
  }
  return null;
}
// The stock cannot be dealt while a column is empty, so the cheapest cards to
// spare are moved into the gaps first.
function filled(node) {
  const gaps = (s) => s.piles.filter((p) => !p.length).length;
  while (gaps(node.s)) {
    let pick = null;
    for (const [how, s] of spider.expand(node.s)) {
      if (gaps(s) >= gaps(node.s)) continue;
      const v = spider.score(s);
      if (!pick || v < pick[0]) pick = [v, { s, back: node, how }];
    }
    if (!pick) return null;
    node = pick[1];
  }
  return node;
}

const rules = game === "freecell" ? freecell : klondike;
for (let seed = Number(first); seed <= Number(last); seed++) {
  let found = null;
  if (game.startsWith("spider")) found = staged(deal(game, seed), LIMIT);
  // A short try first: most deals that can be won are won quickly.
  else
    for (const size of [LIMIT / 8, LIMIT]) {
      for (weights of game === "freecell" ? WEIGHTS : WEIGHTS.slice(0, 1)) {
        found = search(deal(game, seed), (s) => rules.expand(s), rules.score, rules.key, rules.won, size);
        if (found) break;
      }
      if (found) break;
    }
  if (found && !replay(game, seed, found)) throw new Error(`${game} ${seed}: the moves do not win`);
  if (found) console.log(`${seed} ${found}`);
  else console.error(`${seed} not solved`);
}
