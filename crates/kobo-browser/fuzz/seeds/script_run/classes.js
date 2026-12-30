class A { #x = 1; static s = [...'ab']; get x() { return this.#x++ } *g() { yield* A.s } }
const a = new A; for (const v of a.g()) a[v] = a.x; JSON.stringify(a, (k, v) => v);
label: for (let i = 0; i < 3; i++) { try { if (i) continue label } finally { delete a.a } }
