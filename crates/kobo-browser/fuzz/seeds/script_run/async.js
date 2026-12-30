(async () => { for await (const n of (async function* () { yield 1n ** 3n })()) await n })()
  .catch(e => e.stack).finally(() => new WeakRef({}).deref());
new Proxy([], { get: (t, k, r) => Reflect.get(t, k, r) }).concat([3, 1, 2].sort((x, y) => x - y));
