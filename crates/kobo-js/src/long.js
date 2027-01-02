// Long rounds over everything that calls back or goes on in steps. Each gives
// what a plain loop makes of the same numbers. `N` is how many there are, and
// `failed` in the end what came out wrong.
var failed = [];
(() => {
    const list = [], holes = [], half = N >> 1;
    let sum = 0, odd = 0;
    for (let i = 0; i < N; i++) {
        list.push(i);
        sum += i;
        if (i % 2) { holes[i] = i; odd += i }
    }
    holes.length = N;
    const same = (a, b) => a.length === b.length && !a.some((x, i) => x !== b[i]);
    const check = (name, run, wanted) => {
        let got;
        try { got = run() } catch (e) { got = 'threw ' + e }
        if (got !== wanted) failed.push(`${name}: ${String(got).slice(0, 80)}, not ${String(wanted).slice(0, 80)}`);
    };
    // The same with a function of three kinds: a script's, a bound one, and
    // one that takes its values apart.
    const summed = (name, each, wanted) => {
        let s = 0;
        const add = x => { s += x };
        for (const [kind, f] of [['', add], [' bound', add.bind(null)], [' rest', (...a) => { s += a[0] }]]) {
            check(name + kind, () => { s = 0; each(f); return s }, wanted);
        }
    };
    const typed = Float64Array.from(list), small = Uint8Array.from(list);
    let low = 0;
    for (let i = 0; i < N; i++) low += i & 255;
    for (const [name, a, all, count] of [
        ['list', list, sum, N], ['holes', holes, odd, half], ['typed', typed, sum, N], ['bytes', small, low, N],
        ['arguments', (function () { return arguments })(...list.slice(0, 5000)), 12497500, 5000],
    ]) {
        const on = name === 'typed' || name === 'bytes' ? Object.getPrototypeOf(Int8Array.prototype) : Array.prototype;
        const go = (method, ...rest) => on[method].apply(a, rest);
        summed(name + ' forEach', f => go('forEach', f), all);
        summed(name + ' map', f => go('map', f), all);
        summed(name + ' filter', f => go('filter', f), all);
        summed(name + ' some', f => go('some', f), all);
        summed(name + ' every', f => go('every', x => { f(x); return true }), all);
        for (const m of ['find', 'findIndex', 'findLast', 'findLastIndex']) {
            summed(`${name} ${m}`, f => go(m, (x = 0) => f(x)), all);
        }
        check(name + ' reduce', () => go('reduce', (s, x) => s + x, 0), all);
        check(name + ' reduceRight', () => go('reduceRight', (s, x) => s + x, 0), all);
        let n = 0;
        go('forEach', () => { n++ });
        check(name + ' count', () => n, count);
        check(name + ' of', () => { let s = 0; for (const x of a) s += x ?? 0; return s }, all);
        check(name + ' in order', () => { let last = -1; return go('every', (x, i) => { const r = i > last; last = i; return r }) }, true);
        check(name + ' entries', () => { let s = 0; for (const [i, x] of on.entries.call(a)) s += x ?? 0; return s }, all);
    }
    check('map gives', () => same(list.map(x => x * 2), list.map((x, i) => i + i)), true);
    check('filter gives', () => list.filter(x => x % 2).length, half);
    check('some ends', () => list.some(x => x === N - 1), true);
    check('indexOf', () => list.indexOf(N - 1) + list.lastIndexOf(0) + holes.indexOf(N), N - 2);
    check('flatMap', () => list.flatMap(x => [x, x]).length, 2 * N);
    check('flat', () => list.map(x => [x]).flat().length, N);
    check('Array.from', () => Array.from({ length: N }, (_, i) => i).reduce((s, x) => s + x), sum);
    check('Array.from iterator', () => Array.from(list.values(), x => x + 1).length, N);
    check('sort', () => same([...list].reverse().sort((a, b) => a - b), list), true);
    check('sort holes', () => holes.toSorted((a, b) => b - a)[0], N % 2 ? N - 2 : N - 1);
    check('typed sort', () => typed.slice().sort((a, b) => b - a)[0], N - 1);

    const map = new Map(list.map(x => [x, x])), set = new Set(list);
    summed('Map forEach', f => map.forEach(f), sum);
    summed('Set forEach', f => set.forEach(f), sum);
    check('Map of', () => { let s = 0; for (const [k, v] of map) s += v; return s }, sum);
    check('Set of', () => { let s = 0; for (const v of set) s += v; return s }, sum);
    check('Map shrinks', () => { let n = 0; const m = new Map(map); m.forEach((v, k) => { n++; m.delete(k) }); return n + m.size }, N);
    check('groupBy', () => Map.groupBy(list, x => x % 2).get(1).length, half);
    check('union', () => set.union(new Set([-1])).size, N + 1);

    const iterable = { [Symbol.iterator]() { let i = 0; return { next: () => ({ done: i >= N, value: i++ }) } } };
    const numbers = function* () { for (let i = 0; i < N; i++) yield i };
    const inside = function* () { yield* numbers() };
    for (const [name, make] of [['iterator', () => iterable], ['generator', numbers], ['generator in another', inside]]) {
        check(name + ' of', () => { let s = 0; for (const x of make()) s += x; return s }, sum);
        check(name + ' spread', () => [...make()].length, N);
        check(name + ' Set', () => new Set(make()).size, N);
    }
    summed('iterator forEach', f => numbers().forEach(f), sum);
    check('iterator chain', () => numbers().map(x => x + 1).filter(x => x % 2).reduce((s, x) => s + 1, 0), N - half);

    const text = 'ab'.repeat(half);
    check('replace', () => { let n = 0; const r = text.replace(/a/g, x => { n++; return x }); return n + r.length }, half + text.length);
    check('replaceAll', () => text.replaceAll('b', () => 'cd').length, half * 3);
    check('matchAll', () => { let n = 0; for (const m of text.matchAll(/b/g)) n++; return n }, half);
    check('letters', () => { let n = 0; for (const c of text) n++; return n }, text.length);
    check('split and join', () => text.split('').join('').length, text.length);

    const json = JSON.stringify(list), object = {};
    for (let i = 0; i < N; i++) object['k' + i] = i;
    check('JSON.parse', () => { let n = 0; JSON.parse(json, (k, v) => { n++; return v }); return n }, N + 1);
    check('JSON.stringify', () => { let n = 0; JSON.stringify(list, (k, v) => { n++; return v }); return n }, N + 1);
    check('toJSON', () => JSON.stringify(list.map(x => ({ toJSON: () => 1 }))).length, 2 * N + 1);
    check('Object.entries', () => Object.entries(object).reduce((s, [k, v]) => s + v, 0), sum);
    check('Object.fromEntries', () => Object.keys(Object.fromEntries(map)).length, N);
    check('for in', () => { let s = 0; for (const k in object) s += object[k]; return s }, sum);
    check('assign and spread', () => Object.keys({ ...Object.assign({}, object) }).length, N);
    check('defineProperties', () => Object.keys(Object.defineProperties({}, Object.getOwnPropertyDescriptors(object))).length, N);

    // Functions that lead to functions. Deeper than this they may fail, as
    // calls that nest do.
    let bound = x => x + 1;
    for (let i = 0; i < 100; i++) bound = bound.bind(null);
    check('bind on bind', () => { let s = 0; for (let i = 0; i < N; i++) s = bound(s); return s }, N);
    const count = function () { return arguments.length }, rest = (...a) => a.length;
    const some = list.slice(0, 20000);
    check('long lists', () => {
        const all = [count.apply(null, some), count(...some), rest(...some), rest.call(null, ...some), Reflect.apply(rest, null, some),
            rest.bind(null, ...some)(...some) - some.length, new class { constructor(...a) { this.n = a.length } }(...some).n];
        return all.every(n => n === some.length);
    }, true);
    check('Math.max', () => Math.max(...some), some.length - 1);
    check('apply', () => { let s = 0; const f = function (x) { s += x }; for (let i = 0; i < N; i++) f.apply(null, [i]); return s }, sum);
    check('handed on', () => { let s = 0; const f = x => { s += x }, g = function () { f.apply(this, arguments) }; for (let i = 0; i < N; i++) g(i); return s }, sum);

    let read = 0;
    const o = { get x() { return ++read }, set x(v) { read += v } };
    check('getters', () => { for (let i = 0; i < N; i++) o.x; return read }, N);
    check('setters', () => { read = 0; for (let i = 0; i < N; i++) o.x = 2; return read }, 2 * N);
    const proxy = new Proxy(list, { get: (t, k, r) => Reflect.get(t, k, r), has: (t, k) => k in t });
    check('proxy', () => { let s = 0; for (let i = 0; i < N; i++) s += proxy[i]; return s }, sum);
    summed('proxy forEach', f => Array.prototype.forEach.call(proxy, f), sum);
    const plus = { valueOf() { return 1 } };
    check('valueOf', () => { let s = 0; for (let i = 0; i < N; i++) s += +plus; return s }, N);
    check('thrown', () => { let n = 0; for (let i = 0; i < N; i++) try { list.forEach(() => { throw 1 }) } catch { n++ } return n }, N);
    check('classes', () => {
        class A { #n = 1; get n() { return this.#n } } class B extends A { constructor() { super() } }
        let s = 0;
        for (let i = 0; i < N; i++) s += new B().n;
        return s;
    }, N);
    check('new Promise', () => { let n = 0; for (let i = 0; i < N; i++) new Promise(done => { n++; done() }); return n }, N);
    check('ends by itself', () => { const f = n => n ? f(n - 1) : 'end'; return f(1000) }, 'end');

    // These are done when all jobs are.
    var waiting = 0;
    const later = (name, make, wanted) => {
        waiting++;
        make().then(got => { waiting--; check(name, () => got, wanted) }, e => { waiting--; failed.push(`${name} threw ${e}`) });
    };
    later('a chain of promises', () => { let p = Promise.resolve(0); for (let i = 0; i < N; i++) p = p.then(x => x + i); return p }, sum);
    later('Promise.all', () => Promise.all(list.map(async x => x)).then(a => a.length), N);
    later('await', async () => { let s = 0; for (let i = 0; i < N; i++) s += await i; return s }, sum);
    later('for await', async () => { let s = 0; for await (const x of numbers()) s += x; return s }, sum);
    later('async generator', async () => {
        let s = 0;
        for await (const x of async function* () { yield* numbers() }()) s += x;
        return s;
    }, sum);
    later('Array.fromAsync', () => Array.fromAsync(list, async x => x).then(a => a.length), N);
    globalThis.unfinished = () => waiting;
})();
