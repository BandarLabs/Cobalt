use crate::net::Offline;
use crate::{LivePage, Options};
use std::time::Duration;

/// What a page says that has the running of files on hand.
#[track_caller]
fn says(script: &str, want: &str) {
    let mut p = LivePage::new(
        "https://example.com/",
        Options::default(),
        Box::new(Offline::new()),
    );
    p.end();
    let script = format!(
        "var log = [];
        (async () => {{
            const say = (...x) => log.push(x.join(' '));
            const name = p => p.then(() => 'fine', e => e.name);
            const top = await navigator.storage.getDirectory();
            const put = async (at, path, text) => {{
                const f = await at.getFileHandle(path, {{ create: true }});
                const w = await f.createWritable();
                await w.write(text);
                await w.close();
                return f;
            }};
            const list = async d => {{
                const all = [];
                for await (const [name, h] of d) all.push(h.kind + ':' + name);
                return all.join();
            }};
            const read = async f => (await f.getFile()).text();
            {script}
        }})().catch(e => log.push('threw ' + e))"
    );
    p.eval(&script).unwrap();
    p.run(Duration::from_secs(10));
    assert_eq!(p.eval("log.join('; ')").unwrap(), want);
}

#[test]
fn a_site_finds_what_it_has_written_into_a_file_of_its_own() {
    says(
        "const d = await top.getDirectoryHandle('notes', { create: true });
        const f = await put(d, 'today', 'milk');
        say(await read(await d.getFileHandle('today')), await list(top), await list(d));
        say(await top.resolve(f), await f.isSameEntry(await d.getFileHandle('today')));
        say((await indexedDB.databases()).length);",
        "milk directory:notes file:today; notes,today true; 0",
    );
}

#[test]
fn what_is_written_takes_the_place_of_a_file_once_it_is_closed() {
    says(
        "const f = await put(top, 'a', 'before');
        const w = await f.createWritable({ keepExistingData: true });
        await w.write({ type: 'write', position: 2, data: 'XY' });
        await w.truncate(5);
        say(await read(f), w.locked);
        await w.close();
        say(await read(f));
        say(await name(w.write('x')), await name((await f.createWritable()).write({ type: 'seek' })));",
        "before false; beXYr; TypeError SyntaxError",
    );
}

#[test]
fn a_file_that_is_being_written_is_neither_moved_nor_removed() {
    says(
        "const f = await put(top, 'a', 'x');
        const w = await f.createWritable();
        say(await name(f.move('b')), await name(top.removeEntry('a')));
        await w.abort();
        const d = await top.getDirectoryHandle('d', { create: true });
        say(await name(f.move(d, 'b')), await list(top), await list(d), f.name);
        say(await name(top.removeEntry('d')), await name(top.removeEntry('d', { recursive: true })));
        say(await name(f.getFile()), await list(top));",
        "NoModificationAllowedError NoModificationAllowedError; fine directory:d file:b b; \
         InvalidModificationError fine; NotFoundError ",
    );
}

#[test]
fn no_name_leads_out_of_a_directory() {
    says(
        "for (const n of ['', '.', '..', '../a', 'a/b', 'a\\\\b'])
            say(await name(top.getFileHandle(n, { create: true })));
        try { indexedDB.open('\\0files'); } catch (e) { say(e.name); }",
        "TypeError; TypeError; TypeError; TypeError; TypeError; TypeError; SecurityError",
    );
}

#[test]
fn a_site_cannot_have_more_in_files_than_there_is_room_for() {
    says(
        "const f = await top.getFileHandle('a', { create: true });
        const w = await f.createWritable();
        say(await name(w.write({ type: 'write', position: 2 ** 40, data: 'x' })));
        const v = await f.createWritable();
        say(await name(v.truncate(2 ** 40)), (await f.getFile()).size);",
        "QuotaExceededError; QuotaExceededError 0",
    );
}

#[test]
fn a_file_can_be_kept_in_a_database_and_is_found_again() {
    says(
        "const f = await put(top, 'a', 'text');
        const r = indexedDB.open('x');
        r.onupgradeneeded = () => r.result.createObjectStore('s').put({ f }, 1);
        await new Promise(y => r.onsuccess = y);
        const g = r.result.transaction('s').objectStore('s').get(1);
        await new Promise(y => g.onsuccess = y);
        say(g.result.f instanceof FileSystemFileHandle, await read(g.result.f));",
        "true text",
    );
}
#[test]
fn a_directory_moves_with_all_that_is_in_it_but_not_into_itself() {
    says(
        "const a = await top.getDirectoryHandle('a', { create: true });
        const b = await top.getDirectoryHandle('b', { create: true });
        const f = await put(a, 'f', 'text');
        const id = await a.getUniqueId();
        say(await name(a.move(b)), await list(top), await list(b), await list(a));
        say(await read(await a.getFileHandle('f')), await name(f.getFile()));
        say(await a.getUniqueId() === id, (await a.getUniqueId()).length);
        say(await name(a.move(a)), await name(b.move(a, 'c')), await name(a.move('')));
        say(await name(a.move(top, 'c')), a.name, await list(top));",
        "fine directory:b directory:a file:f; text NotFoundError; false 36; \
         InvalidModificationError InvalidModificationError TypeError; \
         fine c directory:b,directory:c",
    );
}
#[test]
fn a_file_is_free_again_after_something_wrong_was_written() {
    says(
        "const f = await put(top, 'a', 'before');
        const w = await f.createWritable({ mode: 'exclusive' });
        say(await name(w.write({ type: 'write' })), await name(top.removeEntry('a')));",
        "SyntaxError fine",
    );
}
