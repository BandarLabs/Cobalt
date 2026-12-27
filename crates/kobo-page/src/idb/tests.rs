use super::data::{Database, Index, Record, Source, Store, Stored, Way};
use super::key::{Key, Path, Range};
use crate::net::Offline;
use crate::shell::{set_shell, Change, Kept, Shell};
use crate::{LivePage, Options};
use kobo_dom::Text;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Duration;

const START: &str = "<script>
    var log = [];
    const say = (...x) => log.push(x.join(' '));
    const got = r => new Promise((y, n) => {
        r.onsuccess = () => y(r.result);
        r.onerror = e => { e.preventDefault(); e.stopPropagation(); n(r.error); };
    });
    const over = t => new Promise(y => {
        t.oncomplete = () => y('complete');
        t.onabort = () => y('abort ' + (t.error && t.error.name));
    });
    const make = (name, version, up) => {
        const r = indexedDB.open(name, version);
        r.onupgradeneeded = e => up(r.result, r.transaction, e);
        return got(r);
    };
    const name = f => { try { f(); return 'fine'; } catch (e) { return e.name; } };
    const list = async (source, ...x) => {
        const out = [];
        const r = source.openCursor(...x);
        await new Promise(y => r.onsuccess = () => {
            const c = r.result;
            if (!c) return y();
            out.push(c.key + ':' + c.primaryKey);
            c.continue();
        });
        return out.join();
    };
</script>";
fn page(url: &str) -> LivePage {
    let mut p = LivePage::new(url, Options::default(), Box::new(Offline::new()));
    p.read(START);
    p.end();
    p
}
/// What the script says once everything it started is over.
#[track_caller]
fn heard(p: &mut LivePage, script: &str) -> String {
    let script = format!(
        "log = []; (async () => {{ {script} }})().catch(e => say('threw', e.name, e.message))"
    );
    p.eval(&script).unwrap();
    p.run(Duration::from_secs(10));
    p.eval("log.join('; ')").unwrap()
}
#[track_caller]
fn says(script: &str, want: &str) {
    let mut p = page("https://example.com/");
    assert_eq!(heard(&mut p, script), want);
}

#[test]
fn a_new_database_is_made_in_an_upgrade_and_then_opened() {
    says(
        "const r = indexedDB.open('a', 3);
        say(r.readyState, r.transaction, name(() => r.result));
        r.onupgradeneeded = e => {
            say(e.type, e.oldVersion, e.newVersion, e instanceof IDBVersionChangeEvent);
            say(r.transaction.mode, r.result.version, r.result.objectStoreNames.length);
            const s = r.result.createObjectStore('s', {keyPath: 'id'});
            say(s.name, s.keyPath, s.autoIncrement, r.result.objectStoreNames[0]);
            r.transaction.oncomplete = () => say('complete', r.readyState);
        };
        const db = await new Promise(y => r.onsuccess = e => y(e.target.result));
        say(db.name, db.version, r.transaction, r.source, db.objectStoreNames.contains('s'));
        say((await indexedDB.databases()).map(d => d.name + d.version));",
        "pending  InvalidStateError; upgradeneeded 0 3 true; versionchange 3 0; \
        s id false s; complete done; a 3   true; a3",
    );
}
#[test]
fn records_are_put_read_replaced_and_deleted() {
    says(
        "const db = await make('a', 1, d => d.createObjectStore('s'));
        let s = db.transaction('s', 'readwrite').objectStore('s');
        say(await got(s.put({n: [1, new Date(5)], m: new Map([[1, 'x']])}, 'k')));
        const v = await got(s.get('k'));
        say(v.n[0], +v.n[1], v.m.get(1));
        await got(s.put(2, 'k'));
        say(await got(s.get('k')), await got(s.count()), await got(s.getKey('k')));
        say(await got(s.get('none')), await got(s.delete('k')), await got(s.count()));
        await got(s.put(1, 1)); await got(s.put(1, 2)); await got(s.clear());
        say(await got(s.count()));",
        "k; 1 5 x; 2 1 k;   0; 0",
    );
}
#[test]
fn keys_have_the_order_of_the_standard() {
    says(
        "const d = new Date(0);
        const all = [[], [1], ['a'], [[1]], new Uint8Array([2]), new Uint8Array([1, 2]).buffer,
            'b', 'a', '', new Date(5), d, 10, -Infinity, -1, 'a\\u{1f600}', 'a\\uffff'];
        const show = k => k instanceof ArrayBuffer ? 'x' + new Uint8Array(k)
            : k instanceof Date ? 'd' + +k : JSON.stringify(k);
        const db = await make('a', 1, d => d.createObjectStore('s'));
        const s = db.transaction('s', 'readwrite').objectStore('s');
        for (const k of all) s.put(0, k);
        say((await got(s.getAllKeys())).map(show).join(' '));
        say(indexedDB.cmp(1, 2), indexedDB.cmp('b', 'a'), indexedDB.cmp([1], [1]));
        for (const k of [NaN, true, null, undefined, {}, [1, , 2], new Date(NaN), /x/])
            say(name(() => indexedDB.cmp(k, 1)));
        const round = []; round.push(round);
        say(name(() => indexedDB.cmp(round, 1)));",
        "null -1 10 d0 d5 \"\" \"a\" \"a😀\" \"a\u{ffff}\" \"b\" x1,2 x2 [] [1] [\"a\"] [[1]]; \
        -1 1 0; DataError; DataError; DataError; DataError; DataError; DataError; DataError; \
        DataError; DataError",
    );
}
#[test]
fn a_store_makes_up_keys_and_puts_them_where_they_belong() {
    says(
        "const db = await make('a', 1, d => {
            d.createObjectStore('s', {autoIncrement: true});
            d.createObjectStore('t', {autoIncrement: true, keyPath: 'a.id'}).createIndex('i', 'a.id');
            say(name(() => d.createObjectStore('u', {autoIncrement: true, keyPath: ''})),
                name(() => d.createObjectStore('u', {autoIncrement: true, keyPath: ['a']})));
        });
        const tx = db.transaction(['s', 't'], 'readwrite');
        const [s, t] = [tx.objectStore('s'), tx.objectStore('t')];
        say(await got(s.add('x')), await got(s.add('x', 7.5)), await got(s.add('x')));
        say(await got(s.put('x', 3)), await got(s.put('x', 'k')), await got(s.put('x')));
        const v = {b: 1};
        say(await got(t.put(v)), v.a, JSON.stringify(await got(t.get(1))));
        say(JSON.stringify(await got(t.index('i').get(1))));
        say(name(() => t.put({a: 5})), name(() => t.put({a: {id: {}}})), name(() => t.put(v, 1)));",
        "InvalidAccessError InvalidAccessError; 1 7.5 8; 3 k 9; \
        1  {\"b\":1,\"a\":{\"id\":1}}; {\"b\":1,\"a\":{\"id\":1}}; DataError DataError DataError",
    );
}
#[test]
fn an_index_finds_records_by_what_is_in_them() {
    says(
        "const db = await make('a', 1, d => {
            const s = d.createObjectStore('s', {keyPath: 'id'});
            s.put({id: 1, n: 'x', tags: ['a', 'b', 'a', null]});
            s.createIndex('n', 'n');
            s.createIndex('tags', 'tags', {multiEntry: true});
            s.createIndex('both', ['n', 'id'], {unique: true});
        });
        let s = db.transaction('s', 'readwrite').objectStore('s');
        s.put({id: 2, n: 'x', tags: 'b'}); s.put({id: 3}); s.put({id: 4, n: 'w', tags: ['c']});
        say(await list(s.index('n')), await list(s.index('tags')));
        say((await got(s.index('n').get('x'))).id, await got(s.index('n').getKey('x')),
            await got(s.index('n').count('x')), await got(s.index('n').count()));
        say(await got(s.index('both').getKey(['x', 2])), s.index('both').keyPath,
            s.index('both').keyPath === s.index('both').keyPath, s.index('tags').multiEntry);
        s.delete(1); s.put({id: 2, n: 'y'});
        say(await list(s.index('n')), await list(s.index('tags')), [...s.indexNames]);
        say(JSON.stringify(await got(s.index('n').getAll(IDBKeyRange.lowerBound('x')))));",
        "w:4,x:1,x:2 a:1,b:1,b:2,c:4; 1 1 2 3; 2 n,id true true; w:4,y:2 c:4 both,n,tags; \
        [{\"id\":2,\"n\":\"y\"}]",
    );
    let mut p = page("https://example.com/");
    let script = "const db = await make('a', 1, d => {
            const s = d.createObjectStore('s'); s.createIndex('u', 'u', {unique: true}); });
        const tx = db.transaction('s', 'readwrite'), s = tx.objectStore('s');
        s.put({u: 1}, 1);
        await got(s.put({u: 1}, 1));
        await got(s.put({u: 1}, 2)).catch(e => say(e.name));
        say(await got(s.count()));
        s.put({u: 1}, 3);
        say(await over(tx));
        const db2 = make('b', 1, (d, tx) => {
            const s = d.createObjectStore('s');
            s.put({u: 1}, 1); s.put({u: 1}, 2);
            s.createIndex('u', 'u', {unique: true});
            tx.onabort = () => say('abort', tx.error.name);
        });
        await db2.catch(e => say(e.name));
        say((await indexedDB.databases()).length);";
    let want = "ConstraintError; 1; abort ConstraintError; abort ConstraintError; AbortError; 1";
    assert_eq!(heard(&mut p, script), want);
}
#[test]
fn ranges_hold_what_is_between_their_ends() {
    says(
        "const R = IDBKeyRange, r = R.bound(1, 3, true, false);
        say(r.lower, r.upper, r.lowerOpen, r.upperOpen, r.includes(1), r.includes(3));
        say(R.lowerBound(1).upper, R.lowerBound(1).upperOpen, R.only('a').lower);
        say(name(() => R.bound(2, 1)), name(() => R.bound(1, 1, true)), name(() => R.only({})));
        const db = await make('a', 1, d => d.createObjectStore('s'));
        const s = db.transaction('s', 'readwrite').objectStore('s');
        for (const k of [1, 2, 3, 4, 'a', [1]]) s.put(k, k);
        const keys = async (q, n) => (await got(s.getAllKeys(q, n))).join();
        say(await keys(r), await keys(R.lowerBound(3)), await keys(R.upperBound(2, true)));
        say(await keys(null, 2), await keys(R.lowerBound(2, true), 1), await keys(3));
        say(await got(s.count(r)), await got(s.get(R.lowerBound(2, true))));
        await got(s.delete(R.bound(2, 'a')));
        say(await keys());
        say(name(() => s.get()), name(() => s.get(null)), name(() => s.delete(null)));",
        "1 3 true false false true;  true a; DataError DataError DataError; 2,3 3,4,a,1 1; \
        1,2 3 3; 2 3; 1,1; TypeError DataError DataError",
    );
}
#[test]
fn a_cursor_goes_both_ways_and_may_leave_out_what_is_the_same() {
    says(
        "const db = await make('a', 1, d => {
            const s = d.createObjectStore('s', {keyPath: 'id'}); s.createIndex('n', 'n');
            [[1, 'a'], [2, 'b'], [3, 'b'], [4, 'c'], [5, 'c']].forEach(([id, n]) => s.put({id, n}));
        });
        const s = db.transaction('s').objectStore('s'), i = s.index('n');
        say(await list(i, null, 'next'), await list(i, null, 'nextunique'));
        say(await list(i, null, 'prev'), await list(i, null, 'prevunique'));
        say(await list(s, IDBKeyRange.bound(2, 4, true), 'prev'));
        const at = async (r, f) => { f(r.result);
            await got(r); return r.result && r.result.key + ':' + r.result.primaryKey; };
        const r = i.openCursor(); await got(r);
        say(r.result.value.id, r.result.direction, r.result.source === i, r.result.request === r);
        say(await at(r, c => c.advance(2)), await at(r, c => c.continue('c')),
            name(() => r.result.continue('b')), await at(r, c => c.continuePrimaryKey('c', 5)),
            await at(r, c => c.continue()));
        const k = i.openKeyCursor(null, 'prev'); await got(k);
        say(k.result instanceof IDBCursorWithValue, 'value' in k.result,
            await at(k, c => c.continuePrimaryKey('b', 2)), name(() => k.result.update({})));",
        "a:1,b:2,b:3,c:4,c:5 a:1,b:2,c:4; c:5,c:4,b:3,b:2,a:1 c:4,b:2,a:1; 4:4,3:3; \
        1 next true true; b:3 c:4 DataError c:5 ; false false b:2 ReadOnlyError",
    );
}
#[test]
fn a_cursor_changes_and_deletes_the_record_it_is_at() {
    says(
        "const db = await make('a', 1, d => {
            const s = d.createObjectStore('s', {keyPath: 'id'});
            for (const id of [1, 2, 3]) s.put({id});
        });
        const s = db.transaction('s', 'readwrite').objectStore('s'), r = s.openCursor();
        await new Promise(y => r.onsuccess = () => {
            const c = r.result;
            if (!c) return y();
            say(name(() => c.update({id: 9})));
            if (c.key == 2) c.delete(); else c.update({id: c.key, x: c.key * 10});
            c.continue();
            say(name(() => c.continue()));
        });
        say(JSON.stringify(await got(s.getAll())));",
        "DataError; InvalidStateError; DataError; InvalidStateError; DataError; InvalidStateError; \
        [{\"id\":1,\"x\":10},{\"id\":3,\"x\":30}]",
    );
}
#[test]
fn an_aborted_transaction_leaves_everything_as_it_was() {
    says(
        "const db = await make('a', 1, d => {
            const s = d.createObjectStore('s', {autoIncrement: true}); s.createIndex('n', 'n');
            s.put({n: 1}); s.put({n: 2});
        });
        const tx = db.transaction('s', 'readwrite'), s = tx.objectStore('s');
        s.put({n: 3}); s.put({n: 5}, 1); s.delete(2); s.put({n: 7}, 2); await got(s.clear());
        const late = s.put({n: 9});
        late.onerror = e => say(late.error.name, e.bubbles, e.eventPhase, tx.error);
        db.onabort = e => say('at the database', e.target === tx);
        const end = over(tx);
        tx.abort();
        say(await end, name(() => tx.abort()), name(() => tx.objectStore('s')));
        const t = db.transaction('s', 'readwrite').objectStore('s');
        say(await list(t.index('n')), await got(t.put({n: 4})));",
        "AbortError true 2 ; abort null InvalidStateError InvalidStateError; at the database true; \
        1:1,2:2 3",
    );
}
#[test]
fn an_aborted_upgrade_brings_stores_and_indexes_back() {
    says(
        "(await make('a', 1, d => {
            const s = d.createObjectStore('s'); s.createIndex('n', 'n'); s.put({n: 1}, 1);
            d.createObjectStore('t');
        })).close();
        let s, u;
        await make('a', 2, (d, tx) => {
            s = tx.objectStore('s');
            s.put({n: 2}, 2); s.deleteIndex('n'); s.put({n: 3}, 1); s.createIndex('m', 'n');
            s.name = 'x'; d.deleteObjectStore('t'); u = d.createObjectStore('u');
            say(s.name, [...d.objectStoreNames], [...s.indexNames]);
            tx.abort();
            say(s.name, [...d.objectStoreNames], [...s.indexNames], d.version);
        }).catch(e => say(e.name));
        const db = await make('a');
        s = db.transaction('s').objectStore('s');
        say(db.version, [...db.objectStoreNames], await list(s.index('n')), await got(s.count()));",
        "x u,x m; s s,t n 1; AbortError; 1 s,t 1:1 1",
    );
}
#[test]
fn transactions_that_write_the_same_store_wait_for_each_other() {
    says(
        "const db = await make('a', 1, d => { d.createObjectStore('s'); d.createObjectStore('t'); });
        const add = (stores, name, n) => {
            const tx = db.transaction(stores, 'readwrite'), s = tx.objectStore(stores[0]);
            const more = i => { if (i) s.put(i, i).onsuccess = () => { say(name + i); more(i - 1); } };
            more(n);
            return over(tx);
        };
        await Promise.all([add('s', 'a', 3), add('s', 'b', 2), add('t', 'c', 2)]);
        const order = log.join('').replace(/c\\d/g, '');
        const c = log.findIndex(x => x == 'c1'), b = log.findIndex(x => x == 'b2');
        log = [order, c < b];",
        "a3a2a1b2b1; true",
    );
}
#[test]
fn a_transaction_takes_requests_only_while_it_is_active() {
    says(
        "const db = await make('a', 1, d => d.createObjectStore('s'));
        let tx = db.transaction('s', 'readwrite'), s = tx.objectStore('s');
        await null;
        say(name(() => s.put(1, 1)));
        await new Promise(y => setTimeout(y));
        say(name(() => s.put(1, 1)), await got(db.transaction('s').objectStore('s').count()));
        tx = db.transaction('s', 'readwrite'); s = tx.objectStore('s');
        const v = {get a() { say(name(() => s.put(1, 2))); return 1; }};
        s.put(v, 1);
        tx.commit();
        say(name(() => s.put(1, 1)), name(() => tx.commit()), await over(tx));
        say(name(() => db.transaction('none')), name(() => db.transaction([])),
            name(() => db.transaction('s', 'versionchange')), name(() => db.transaction('s', 'x')));
        tx = db.transaction('s', 'readonly', {durability: 'relaxed'});
        say(tx.mode, tx.durability, [...tx.objectStoreNames], tx.db === db);
        say(name(() => tx.objectStore('s').put(1, 1)));",
        "fine; TransactionInactiveError 1; TransactionInactiveError; \
        TransactionInactiveError InvalidStateError complete; \
        NotFoundError InvalidAccessError TypeError TypeError; readonly relaxed s true; ReadOnlyError",
    );
}
#[test]
fn an_error_ends_the_transaction_unless_somebody_deals_with_it() {
    says(
        "const db = await make('a', 1, d => d.createObjectStore('s').put(0, 0));
        db.onerror = e => say('up here', e.target.error.name);
        let tx = db.transaction('s', 'readwrite'), s = tx.objectStore('s');
        s.put(1, 1); s.add(1, 0).onerror = e => e.preventDefault();
        say(await over(tx));
        tx = db.transaction('s', 'readwrite'); s = tx.objectStore('s');
        s.put(2, 2); s.add(1, 0);
        say(await over(tx));
        window.onerror = m => { say(m); return true; };
        tx = db.transaction('s', 'readwrite'); s = tx.objectStore('s');
        s.put(3, 3).onsuccess = () => { throw new Error('mine'); };
        say(await over(tx));
        say(await got(db.transaction('s').objectStore('s').getAllKeys()));",
        "up here ConstraintError; complete; up here ConstraintError; abort ConstraintError; \
        Uncaught Error: mine; abort AbortError; 0,1",
    );
}
#[test]
fn another_version_waits_until_the_others_have_closed() {
    says(
        "const a = await make('a', 1, d => d.createObjectStore('s'));
        a.onversionchange = e => say(e.type, e.oldVersion, e.newVersion);
        const r = indexedDB.open('a', 2);
        r.onblocked = e => { say(e.type, e.oldVersion, e.newVersion);
            const tx = a.transaction('s'); tx.objectStore('s').count(); tx.oncomplete = () => say('over');
            a.close();
            say(name(() => a.transaction('s'))); };
        r.onupgradeneeded = () => say('up');
        const b = await got(r);
        say(b.version, await got(indexedDB.open('a')).then(d => { d.close(); return d.version; }));
        await got(indexedDB.open('a', 1)).catch(e => say(e.name));
        b.onversionchange = e => { say(e.newVersion); b.close(); };
        const d = indexedDB.deleteDatabase('a');
        d.onblocked = () => say('blocked');
        d.onsuccess = e => say(e.type, e.oldVersion, e.newVersion, d.result);
        await new Promise(y => setTimeout(y, 50));
        say((await indexedDB.databases()).length, name(() => indexedDB.open('a', 0)),
            name(() => indexedDB.open('a', -1)), name(() => indexedDB.open()));
        const e = indexedDB.deleteDatabase('never'); e.onsuccess = x => say(x.oldVersion);",
        "versionchange 1 2; blocked 1 2; InvalidStateError; over; up; 2 2; VersionError; ; \
        success 2  ; 0 TypeError TypeError TypeError; 0",
    );
}
#[test]
fn stores_change_only_during_an_upgrade() {
    says(
        "const db = await make('a', 1, d => {
            const s = d.createObjectStore('s');
            say(name(() => d.createObjectStore('s')), name(() => d.createObjectStore('x', {keyPath: 'a b'})),
                name(() => d.deleteObjectStore('x')), name(() => d.transaction('s')));
            s.createIndex('i', 'x');
            say(name(() => s.createIndex('i', 'x')), name(() => s.createIndex('j', '1x')),
                name(() => s.createIndex('j', ['a'], {multiEntry: true})), name(() => s.deleteIndex('x')));
            const t = d.createObjectStore('t'); d.deleteObjectStore('t');
            say(name(() => t.put(1, 1)), name(() => t.createIndex('i', 'x')));
            s.name = 'r'; s.index('i').name = 'k';
            say([...d.objectStoreNames], [...s.indexNames]);
        });
        const s = db.transaction('r', 'readwrite').objectStore('r');
        say(name(() => db.createObjectStore('u')), name(() => s.createIndex('u', 'u')),
            name(() => { s.name = 'z'; }), name(() => s.index('i')));",
        "ConstraintError SyntaxError NotFoundError InvalidStateError; \
        ConstraintError SyntaxError InvalidAccessError NotFoundError; \
        InvalidStateError InvalidStateError; r k; \
        InvalidStateError InvalidStateError InvalidStateError NotFoundError",
    );
}
#[test]
fn an_origin_can_keep_only_so_much() {
    says(
        "const db = await make('a', 1, d => d.createObjectStore('s'));
        const tx = db.transaction('s', 'readwrite'), s = tx.objectStore('s');
        await got(s.put(new Uint8Array(6 << 20), 1));
        await got(s.put(new Uint8Array(6 << 20), 1));
        await got(s.put(new Uint8Array(6 << 20), 2)).catch(e => say(e.name, e.quota > 1e7));
        say(await over(tx));
        const b = await make('b', 1, d => d.createObjectStore('s'));
        const t = b.transaction('s', 'readwrite');
        t.objectStore('s').put('x'.repeat(5 << 20), 1);
        say(await over(t), t.error.requested > 5e6);
        const u = db.transaction('s', 'readwrite'); u.objectStore('s').clear(); await over(u);
        const v = b.transaction('s', 'readwrite'); v.objectStore('s').put('x'.repeat(5 << 20), 1);
        say(await over(v));",
        "QuotaExceededError true; complete; abort QuotaExceededError true; complete",
    );
}
#[test]
fn a_page_without_a_site_of_its_own_has_no_databases() {
    let mut p = page("data:text/html,x");
    let script = "say(name(() => indexedDB.open('a')));
        await indexedDB.databases().catch(e => say(e.name))";
    assert_eq!(heard(&mut p, script), "SecurityError; SecurityError");
}
#[test]
fn what_was_asked_of_a_store_before_it_is_deleted_is_still_done() {
    says(
        "await make('a', 1, (db, tx) => {
            const s = db.createObjectStore('s');
            s.createIndex('i', 'x');
            s.put({x: 1}, 1);
            s.count().onsuccess = e => say('counted', e.target.result);
            s.index('i').count().onsuccess = e => say('in the index', e.target.result);
            s.deleteIndex('i');
            say(s.indexNames.length, name(() => s.index('i')));
            db.deleteObjectStore('s');
            say(db.objectStoreNames.length, name(() => s.get(1)), name(() => tx.objectStore('s')));
            // The name is free again at once.
            db.createObjectStore('s').count().onsuccess = e => say('new', e.target.result);
        });",
        "0 NotFoundError; 0 InvalidStateError NotFoundError; counted 1; in the index 1; new 0",
    );
}
#[test]
fn a_record_that_is_refused_uses_up_no_key() {
    says(
        "const db = await make('a', 1, db => {
            db.createObjectStore('s', {autoIncrement: true})
                .createIndex('i', 'x', {unique: true});
        });
        const s = db.transaction('s', 'readwrite').objectStore('s');
        say(await got(s.add({x: 1})), await got(s.add({x: 1})).catch(e => e.name));
        say(await got(s.add({x: 2})), await got(s.add({x: 3}, 2 ** 53)));
        say(await got(s.add({x: 4})).catch(e => e.name));",
        "1 ConstraintError; 2 9007199254740992; ConstraintError",
    );
}
#[test]
fn lists_come_with_keys_and_values_and_in_either_direction() {
    says(
        "const db = await make('a', 1, db => {
            const s = db.createObjectStore('s');
            s.createIndex('i', 'x');
            [5, 5, 7].forEach((x, n) => s.put({x}, n));
        });
        const s = db.transaction('s').objectStore('s'), i = s.index('i');
        const all = async (o, r) => say((await got(o.getAllRecords(r)))
            .map(r => [r.key, r.primaryKey, r.value.x].join(':')).join());
        await all(s);
        await all(i, {direction: 'prev', count: 2});
        await all(i, {direction: 'nextunique'});
        await all(i, {direction: 'prevunique'});
        await all(i, {query: IDBKeyRange.lowerBound(6)});
        say(await got(s.getAllKeys({direction: 'prev'})), await got(s.getAllKeys(null, 2)));
        say((await got(s.getAllRecords()))[0] instanceof IDBRecord);
        say(name(() => s.getAll({direction: 'up'})), name(() => s.getAll([{}])));",
        "0:0:5,1:1:5,2:2:7; 7:2:7,5:1:5; 5:0:5,7:2:7; 7:2:7,5:0:5; 7:2:7; 2,1,0 0,1; \
         true; TypeError DataError",
    );
}
#[test]
fn points_and_matrices_can_be_kept() {
    says(
        "const db = await make('a', 1, db => db.createObjectStore('s'));
        const s = db.transaction('s', 'readwrite').objectStore('s');
        s.put([new DOMPoint(1, 2), new DOMRectReadOnly(1, 2, 3, 4), new DOMMatrix([1, 2, 3, 4, 5, 6]),
            new DOMQuad({x: 1}, {x: 2})], 1);
        const [p, r, m, q] = await got(s.get(1));
        say(p instanceof DOMPoint, p.y, r instanceof DOMRect, r.right, m.f, m.is2D, q.p2.x);",
        "true 2 false 4 6 true 2",
    );
}
#[test]
fn a_worker_and_its_page_share_the_databases() {
    says(
        "const code = `onmessage = async () => {
            const r = indexedDB.open('a', 1);
            r.onupgradeneeded = () => r.result.createObjectStore('s');
            r.onsuccess = () => {
                const tx = r.result.transaction('s', 'readwrite');
                tx.objectStore('s').put(self.constructor.name, 1);
                tx.oncomplete = () => postMessage('kept');
            };
        }`;
        const w = new Worker(URL.createObjectURL(new Blob([code])));
        w.postMessage(1);
        await new Promise(y => w.onmessage = y);
        const db = await make('a', 1);
        say(await got(db.transaction('s').objectStore('s').get(1)));
        // The worker's connection goes with it.
        db.close(); w.terminate();
        say((await make('a', 2, () => {})).version);",
        "DedicatedWorkerGlobalScope; 2",
    );
}

/// Keeps databases as the program around a page would.
#[derive(Default)]
struct Disk {
    plans: BTreeMap<String, Vec<u8>>,
    records: BTreeMap<(String, u32, Vec<u8>), (Vec<u8>, Vec<u8>)>,
    read: usize,
    full: bool,
}
struct Around(Rc<RefCell<Disk>>);
impl Shell for Around {
    fn databases(&mut self, _: &str) -> Vec<(Text, Vec<u8>)> {
        let d = self.0.borrow();
        let all = d.plans.iter();
        all.map(|(n, p)| (Text::from(&**n), p.clone())).collect()
    }
    fn records(&mut self, _: &str, database: &Text) -> Vec<(u32, Vec<u8>)> {
        let d = self.0.borrow();
        let all = d.records.iter().filter(|r| r.0 .0 == database.to_str());
        all.map(|(at, r)| (at.1, r.0.clone())).collect()
    }
    fn record(&mut self, _: &str, database: &Text, store: u32, key: &[u8]) -> Option<Vec<u8>> {
        let mut d = self.0.borrow_mut();
        d.read += 1;
        let at = (database.to_str(), store, key.to_vec());
        d.records.get(&at).map(|r| r.1.clone())
    }
    fn keep(&mut self, _: &str, database: &Text, changes: &[Change]) -> Kept {
        let mut d = self.0.borrow_mut();
        if d.full {
            return Kept::Full;
        }
        let name = database.to_str();
        for c in changes {
            match *c {
                Change::Plan(p) => {
                    d.plans.insert(name.clone(), p.to_vec());
                }
                Change::Gone => {
                    d.plans.remove(&name);
                    d.records.retain(|at, _| at.0 != name);
                }
                Change::StoreGone(s) => d.records.retain(|at, _| at.0 != name || at.1 != s),
                Change::Record {
                    store,
                    key,
                    head,
                    value,
                } => {
                    let r = d
                        .records
                        .entry((name.clone(), store, key.to_vec()))
                        .or_default();
                    r.0 = head.to_vec();
                    if let Some(v) = value {
                        r.1 = v.to_vec();
                    }
                }
                Change::RecordGone { store, key } => {
                    d.records.remove(&(name.clone(), store, key.to_vec()));
                }
            }
        }
        Kept::Yes
    }
}
#[test]
fn the_program_around_the_page_keeps_databases_from_one_page_to_the_next() {
    let disk = Rc::new(RefCell::new(Disk::default()));
    let open = || {
        let mut p = page("https://example.com/");
        set_shell(&mut p.vm, Box::new(Around(disk.clone())));
        p
    };
    let mut p = open();
    let script = "const db = await make('a', 4, d => {
            const s = d.createObjectStore('s', {autoIncrement: true}); s.createIndex('n', 'n');
            d.createObjectStore('t').put(1, 1);
        });
        const s = db.transaction('s', 'readwrite').objectStore('s');
        s.put({n: 'b', at: new Date(7), big: 5n ** 40n, x: new Uint8Array([1, 2]), y: [,1]});
        s.put({n: 'a', f: new File(['text'], 'f.txt', {type: 'a/b'}), z: -0, e: new RangeError('no')});
        s.put({n: 'c'}); s.delete(3);
        await over(s.transaction);
        (await make('b', 1, () => {})).close(); await got(indexedDB.deleteDatabase('b'));
        db.close();
        const again = await make('a', 5, (d, tx) => {
            d.deleteObjectStore('t'); tx.objectStore('s').createIndex('m', 'n', {unique: true}); });
        say(await list(again.transaction('s').objectStore('s').index('m')));";
    assert_eq!(heard(&mut p, script), "a:2,b:1");
    assert_eq!(disk.borrow().records.len(), 2);
    assert!(disk.borrow().read > 0, "values are not kept twice");

    let mut p = open();
    let script = "say((await indexedDB.databases()).map(d => d.name + d.version));
        const db = await make('a');
        const s = db.transaction('s', 'readwrite').objectStore('s');
        say([...db.objectStoreNames], [...s.indexNames], await list(s.index('n')));
        const [b, a] = await got(s.getAll());
        say(+b.at, b.big === 5n ** 40n, b.x, b.y.length, 0 in b.y);
        say(a.f.name, a.f.type, await a.f.text(), Object.is(a.z, -0), a.e instanceof RangeError, a.e.message);";
    let want = "a5; s m,n a:2,b:1; 7 true 1,2 2 false; f.txt a/b text true true no";
    assert_eq!(heard(&mut p, script), want);
    let script = "const db = await make('a');
        say(await got(db.transaction('s', 'readwrite').objectStore('s').put({n: 'd'})));";
    assert_eq!(heard(&mut p, script), "4");

    disk.borrow_mut().full = true;
    let script = "const db = await make('a');
        const tx = db.transaction('s', 'readwrite'); tx.objectStore('s').put({n: 'e'});
        say(await over(tx), await got(db.transaction('s').objectStore('s').count()));";
    assert_eq!(heard(&mut p, script), "abort QuotaExceededError 3");
}

fn number(n: i32) -> Key {
    Key::Number(f64::from(n))
}
#[test]
fn a_database_can_be_taken_back_step_by_step() {
    let value = |n: usize| Stored {
        bytes: Some(vec![0; n].into()),
        size: n,
        others: Rc::new([]),
    };
    let mut d = Database::default();
    d.stores.push(Store {
        id: 1,
        name: "s".into(),
        path: None,
        auto: false,
        next: 1.0,
        records: BTreeMap::new(),
        gone: false,
        indexes: vec![Index {
            id: 2,
            name: "i".into(),
            path: Path::One("n".into()),
            unique: true,
            multi: false,
            entries: BTreeSet::new(),
            gone: false,
        }],
    });
    let record = |n: usize, by: i32| Record {
        value: value(n),
        entries: vec![(2, number(by))],
    };
    assert!(d.replace(1, &number(1), Some(record(10, 5))).is_none());
    let (used, here) = (d.used, d.here);
    assert_eq!(here, 10);
    assert!(d.is_taken(1, &number(2), &[(2, number(5))]));
    assert!(!d.is_taken(1, &number(1), &[(2, number(5))]));
    let i = d.remove_index(1, 0).expect("it was there");
    assert!(d.used < used);
    d.undo(super::data::Undo::IndexGone(1, 0, Box::new(i)));
    assert_eq!((d.used, d.here), (used, here));
    let old = d.replace(1, &number(1), Some(record(30, 6)));
    d.undo(super::data::Undo::Record(1, number(1), old));
    assert_eq!((d.used, d.here), (used, here));
    let s = d.remove_store(0);
    assert_eq!((d.used, d.here), (0, 0));
    d.undo(super::data::Undo::StoreGone(0, Box::new(s)));
    assert_eq!((d.used, d.here), (used, here));
    let index = Source {
        store: 1,
        index: Some(2),
    };
    let found = d.seek(index, &Range::default(), Way::PrevUnique, None, None);
    assert_eq!(found, Some((number(5), number(1))));
}
#[test]
fn what_is_left_of_a_broken_file_does_no_harm() {
    let d = Database::default().plan();
    for n in 0..d.len() {
        assert!(Database::from_plan(&d[..n]).is_none());
    }
    let mut seed = 7_u32;
    for _ in 0..2000 {
        let bytes: Vec<u8> = (0..40)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (seed >> 20) as u8 % 20
            })
            .collect();
        let _ = Database::from_plan(&bytes);
        let _ = Database::default().take_head(1, &bytes);
        let _ = crate::cloning::Message::from_bytes(&bytes, &[]);
    }
}
