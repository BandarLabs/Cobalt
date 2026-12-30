//! What pages ask of a browser before they do something, and what they do in
//! turns, as scripts see it.

use crate::live::{LivePage, Options};
use crate::net::{Arrival, Head, Net, Offline, Request};
use std::time::Duration;

/// What a page has said once all is done.
fn told(script: &str) -> String {
    let net = Box::new(Offline::new());
    let mut p = LivePage::new("https://example.org/", Options::default(), net);
    p.read(&format!(
        "<p id=p>text</p><script>var all = []; const say = t => all.push('' + t);\
         (async () => {{ {script} }})().catch(e => say('!' + e))</script>"
    ));
    p.end();
    p.run(Duration::from_secs(2));
    p.eval("all.join(' ')").unwrap_or_default()
}

#[test]
fn who_asks_for_a_permission_is_answered() {
    let script = "for (const name of ['geolocation', 'clipboard-write']) { \
         const s = await navigator.permissions.query({ name }); say(s.name + '=' + s.state) } \
         await navigator.permissions.query({ name: 'moon' }).catch(e => say(e.name));";
    assert_eq!(
        told(script),
        "geolocation=denied clipboard-write=granted TypeError"
    );
}

#[test]
fn a_page_that_wants_the_whole_screen_is_told_that_it_cannot_have_it() {
    let script = "document.onfullscreenerror = () => say('told'); \
         say(document.fullscreenEnabled); say(document.fullscreenElement); \
         await p.requestFullscreen().catch(e => say(e.name)); \
         await new Promise(done => requestAnimationFrame(done));";
    assert_eq!(told(script), "false null TypeError told");
}

#[test]
fn one_view_passes_into_the_next_at_once_and_in_order() {
    let script = "const t = document.startViewTransition(() => say('change')); say('after'); \
         say(document.activeViewTransition === t); await t.ready; say('ready'); \
         p.animate({ opacity: [0, 0] }, { fill: 'forwards', \
         pseudoElement: '::view-transition-new(root)' }); \
         say(getComputedStyle(p).opacity); await t.finished; say(document.activeViewTransition); \
         const b = document.startViewTransition({ update() { throw new RangeError }, \
         types: ['x'] }); say(b.types.has('x')); \
         await b.updateCallbackDone.catch(e => say(e.name));";
    assert_eq!(
        told(script),
        "after true change ready 1 null true RangeError"
    );
}

#[test]
fn a_view_that_is_left_out_changes_the_page_all_the_same_and_in_turn() {
    let script = "const a = document.startViewTransition(() => say('a')); \
         a.skipTransition(); say(document.activeViewTransition); \
         const b = document.startViewTransition(() => say('b')); \
         const c = document.startViewTransition(() => say('c')); \
         await a.ready.catch(e => say(e.name)); await b.ready.catch(e => say(e.name)); \
         await a.finished; await c.ready; say('ready'); await c.finished; say('end');";
    assert_eq!(told(script), "null AbortError AbortError a b c ready end");
}

#[test]
fn the_pictures_of_two_views_have_styles_and_move_until_they_are_done() {
    let script = "document.head.insertAdjacentHTML('beforeend', '<style>\
         :root { view-transition-name: none } p { width: 50px; height: 20px; margin: 0; \
         view-transition-name: it; view-transition-class: slow } p.on { width: 90px } \
         ::view-transition-group(*.slow) { animation-duration: 40ms; color: red } \
         ::view-transition-old(*):only-child { color: green } </style>'); \
         const on = part => getComputedStyle(document.documentElement, '::view-transition' + part); \
         const t = document.startViewTransition(() => { say(on('-old(it)').position); \
         p.className = 'on' }); await t.ready; \
         const all = document.getAnimations(); say(all.length); \
         say(all.filter(a => a.effect.pseudoElement == '::view-transition-group(it)').length); \
         say(on('-group(it)').animationName); say(on('-old(it)').animationDuration); \
         say(on('-image-pair(it)').color.replaceAll(' ', '')); say(on('-new(it)').mixBlendMode); \
         await t.finished; say(document.getAnimations().length); \
         say(on('-group(it)').animationName); say(on('-old(it)').position);";
    assert_eq!(
        told(script),
        "absolute 5 1 -ua-view-transition-group-anim-it 0.04s rgb(255,0,0) plus-lighter 0 none static"
    );
}

#[test]
fn two_elements_with_one_name_cannot_pass_and_no_frame_comes_while_the_page_changes() {
    let script = "const s = 'view-transition-name: same'; p.style = s; \
         const other = document.body.appendChild(document.createElement('p')); other.append('x'); \
         const t = document.startViewTransition(async () => { \
         requestAnimationFrame(() => say('frame')); \
         await new Promise(r => setTimeout(r, 60)); say('changed'); other.style = s }); \
         t.updateCallbackDone.then(() => say('done')); \
         await t.ready.catch(e => say(e.name)); await t.finished; \
         await new Promise(r => requestAnimationFrame(r)); \
         const u = document.startViewTransition(() => say('again')); \
         await u.ready.catch(e => say(e.name)); await u.finished;";
    assert_eq!(
        told(script),
        "changed done InvalidStateError frame InvalidStateError again"
    );
}

#[test]
fn what_a_view_is_about_is_a_set_of_words() {
    let script = "const { types } = document.startViewTransition({ types: ['a', 1, 'a'] }); \
         say(types instanceof ViewTransitionTypeSet); say([...types]); types.add('b').delete('1'); \
         say(types.size); say(types.has('b')); types.forEach((v, k, s) => say(v + (s === types)));";
    assert_eq!(told(script), "true a,1 2 true atrue btrue");
}

#[test]
fn cookies_can_be_kept_and_found_by_name() {
    let script = "cookieStore.onchange = e => say('changed:' + e.changed.map(c => c.name) + \
         ' deleted:' + e.deleted.map(c => c.name)); \
         await cookieStore.set('a', '1'); await cookieStore.set({ name: 'b', value: '2', \
         expires: Date.now() + 1e6 }); say(document.cookie); \
         say((await cookieStore.get('b')).value); say(await cookieStore.get('c')); \
         await cookieStore.delete('a'); say((await cookieStore.getAll()).length); \
         await cookieStore.set('x', 'a;b').catch(e => say(e.name)); \
         await new Promise(r => setTimeout(r, 5));";
    assert_eq!(
        told(script),
        "a=1; b=2 2 null 1 TypeError changed:a deleted: changed:b deleted: changed: deleted:a"
    );
}

#[test]
fn text_that_a_policy_has_looked_at_can_be_put_into_the_page() {
    let script = "const own = trustedTypes.createPolicy('own', { \
         createHTML: (s, more) => s.replace('<', '&lt;') + more }); \
         const h = own.createHTML('<b>', '<i>1</i>'); p.innerHTML = h; \
         say(p.innerHTML); say(trustedTypes.isHTML(h)); say(trustedTypes.isHTML('' + h)); \
         try { own.createScript('1') } catch (e) { say(e.name) } \
         say(trustedTypes.getAttributeType('script', 'src'));";
    assert_eq!(
        told(script),
        "&lt;b&gt;<i>1</i> true false TypeError TrustedScriptURL"
    );
}

#[test]
fn a_lock_goes_from_one_to_the_next() {
    let script = "const wait = ms => new Promise(r => setTimeout(r, ms)); \
         const a = navigator.locks.request('x', async l => { say(l.name + l.mode); \
         await wait(5); say('a'); return 7 }); \
         const b = navigator.locks.request('x', { mode: 'shared' }, async () => say('b')); \
         const c = navigator.locks.request('y', async () => say('c')); await wait(1); \
         const q = await navigator.locks.query(); say(q.held.length + '/' + q.pending.length); \
         await navigator.locks.request('x', { ifAvailable: true }, async l => say(l)); \
         say(await a); await b; await c;";
    assert_eq!(told(script), "xexclusive c 1/1 null a 7 b");
}

#[test]
fn a_page_may_ask_what_it_may_keep() {
    let script = "const e = await navigator.storage.estimate(); say(e.quota > 1e6); \
         say(await navigator.storage.persist()); say(await document.hasStorageAccess()); \
         say(document.featurePolicy.allowsFeature('camera')); say(!!document.fragmentDirective);";
    assert_eq!(told(script), "true false true false true");
}

/// Answers everything with a few bytes, a moment later than the one before.
#[derive(Default)]
struct Slow(Vec<(u64, String)>);
impl Net for Slow {
    fn start(&mut self, id: u64, request: Request) {
        self.0.push((id, request.url));
    }
    fn cancel(&mut self, id: u64) {
        self.0.retain(|a| a.0 != id);
    }
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        let (id, url) = self.0.first_mut()?;
        let id = *id;
        if url.is_empty() {
            self.0.remove(0);
            return Some((id, Arrival::Done));
        }
        if let Some(rest) = url.strip_prefix('#') {
            let body = rest.as_bytes().to_vec();
            url.clear();
            return Some((id, Arrival::Data(body)));
        }
        let allows = url.contains("open").then(|| "https://example.org".into());
        let allows = allows.map(|a| ("Timing-Allow-Origin".into(), a));
        let served = "db;dur=53.2;desc=\"a, b\", miss".into();
        let head = Head {
            status: 200,
            headers: [("Server-Timing".into(), served)]
                .into_iter()
                .chain(allows)
                .collect(),
            url: std::mem::replace(url, "#12345".into()),
            ..Head::default()
        };
        Some((id, Arrival::Head(head)))
    }
    fn busy(&self) -> bool {
        !self.0.is_empty()
    }
}
fn told_of_loads(script: &str) -> String {
    let net = Box::<Slow>::default();
    let mut p = LivePage::new("https://example.org/", Options::default(), net);
    p.read(&format!(
        "<script>var all = []; const say = t => all.push('' + t); onload = () => \
         (async () => {{ {script} }})().catch(e => say('!' + e))</script><script src=a.js></script>"
    ));
    p.end();
    p.run(Duration::from_secs(2));
    p.eval("all.join(' ')").unwrap_or_default()
}

#[test]
fn a_page_learns_how_its_own_things_were_loaded_and_little_of_those_of_others() {
    let script = "for (const u of ['/own', 'https://b.test/shut', 'https://b.test/open']) \
         await fetch(u, { mode: 'no-cors' }).then(r => r.text()); \
         await new Promise(r => setTimeout(r, 5)); \
         for (const e of performance.getEntriesByType('resource')) \
         say([e.name.split('/').pop(), e.initiatorType, e.decodedBodySize, e.responseStatus, \
         e.serverTiming.map(s => s.name + s.duration + s.description).join('/'), \
         e.responseStart > 0, e.responseEnd >= e.startTime]); \
         performance.clearResourceTimings(); say(performance.getEntriesByType('resource').length)";
    assert_eq!(
        told_of_loads(script),
        "a.js,script,5,200,db53.2a, b/miss0,true,true own,fetch,5,200,db53.2a, b/miss0,true,true \
         shut,fetch,0,0,,false,true open,fetch,5,0,db53.2a, b/miss0,true,true 0"
    );
}

#[test]
fn a_page_is_told_when_there_is_no_room_for_more_loads_and_can_make_some() {
    let script = "const get = async n => { await fetch('/' + n).then(r => r.text()); \
         await new Promise(r => setTimeout(r, 5)) }; \
         const seen = () => performance.getEntriesByType('resource').map(e => e.name.split('/').pop()); \
         performance.setResourceTimingBufferSize(2); \
         performance.onresourcetimingbufferfull = e => { say(e.type + seen()); \
         if (seen().includes('c')) return; \
         performance.clearResourceTimings(); performance.setResourceTimingBufferSize(1) }; \
         await get('b'); await get('c'); say(seen()); await get('d'); say(seen());";
    assert_eq!(
        told_of_loads(script),
        "resourcetimingbufferfulla.js,b c resourcetimingbufferfullc c"
    );
}

#[test]
fn who_watches_for_loads_hears_of_new_ones_and_of_old_ones_only_when_asked() {
    let script = "const names = l => l.getEntries().map(e => e.name.split('/').pop()); \
         new PerformanceObserver(l => say('new:' + names(l))) .observe({ entryTypes: ['resource'] }); \
         new PerformanceObserver(l => say('all:' + names(l))) \
         .observe({ type: 'resource', buffered: true }); \
         await new Promise(r => setTimeout(r, 1)); await fetch('/x').then(r => r.text()); \
         await new Promise(r => setTimeout(r, 5));";
    assert_eq!(told_of_loads(script), "all:a.js new:x all:x");
}

#[test]
fn what_the_server_said_with_the_page_can_be_asked_for() {
    let mut options = Options::default();
    let mut says = |n: &str, v: &str| options.headers.push((n.into(), v.into()));
    says("Server-Timing", "cache;desc=hit, app;dur=12");
    says(
        "Permissions-Policy",
        "camera=(), clipboard-write=(), autoplay=(self)",
    );
    let mut p = LivePage::new("https://example.org/", options, Box::new(Offline::new()));
    p.read("<p>text</p>");
    p.end();
    let script = "const [n] = performance.getEntriesByType('navigation'); \
         JSON.stringify(n.serverTiming) + document.featurePolicy.allowedFeatures()";
    assert_eq!(
        p.eval(script).unwrap_or_default(),
        "[{\"name\":\"cache\",\"duration\":0,\"description\":\"hit\"},\
         {\"name\":\"app\",\"duration\":12,\"description\":\"\"}]autoplay,cross-origin-isolated,\
         deferred-fetch,deferred-fetch-minimal,fullscreen,storage-access,sync-xhr"
    );
}
/// A small device has nothing to play it with, and its pages are to see that.
#[cfg(not(feature = "sound"))]
#[test]
fn a_program_without_sound_has_no_interfaces_for_it() {
    let net = Box::new(crate::net::Offline::new());
    let mut p = crate::LivePage::new("https://example.org/", crate::Options::default(), net);
    p.read("<!DOCTYPE html><body>");
    p.end();
    let script =
        "[typeof AudioContext, typeof OfflineAudioContext, typeof AudioWorkletNode].join()";
    assert_eq!(p.eval(script).unwrap(), "undefined,undefined,undefined");
}
