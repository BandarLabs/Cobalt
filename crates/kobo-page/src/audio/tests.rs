//! What scripts see of sound, and what the program around the page does.

use super::{Decoded, Decoder, Means};
use crate::net::Offline;
use crate::{LivePage, Options, Status};
use std::time::Duration;

const RATE: f64 = 48_000.0;

fn open(html: &str) -> LivePage {
    let net = Box::new(Offline::new());
    let mut p = LivePage::new("https://example.org/", Options::default(), net);
    p.read(&format!(
        "<!DOCTYPE html><script>
        var log = [];
        const say = (...x) => log.push(x.join(' '));
        const name = f => {{ try {{ f(); return 'fine'; }} catch (e) {{ return e.name; }} }};
        const late = f => f.then(() => 'fine', e => e.name);
        const module = s => 'data:text/javascript,' + encodeURIComponent(s);
        </script>{html}"
    ));
    p.end();
    p.run(Duration::from_secs(5));
    p
}
fn with_speaker(free: bool) -> LivePage {
    let mut p = open("");
    p.set_sound_means(Means {
        rate: RATE,
        channels: 2,
        delay: 0.01,
        free,
    });
    p
}
/// What the script says once everything it has started is over.
#[track_caller]
fn heard(p: &mut LivePage, script: &str) -> String {
    let script = format!(
        "log = []; (async () => {{ {script} }})().catch(e => say('threw', e.name, e.message))"
    );
    p.eval(&script).unwrap();
    p.run(Duration::from_secs(30));
    p.eval("log.join('; ')").unwrap()
}
/// Plays so many frames, and gives the loudest value of them.
fn play(p: &mut LivePage, frames: usize) -> f32 {
    let mut out = vec![0.0; frames * 2];
    p.pull_sound(RATE, 2, &mut out);
    p.run(Duration::from_secs(5));
    out.iter().fold(0.0, |a, v| a.max(v.abs()))
}
fn touch(p: &mut LivePage) {
    p.act(|vm| {
        crate::ui::touch_now(vm);
        Ok(())
    });
    p.run(Duration::from_secs(5));
}

#[test]
fn a_host_without_live_output_can_render_a_buffer() {
    let options = Options {
        offline_audio_only: true,
        ..Options::default()
    };
    let mut p = LivePage::new("https://example.org/", options, Box::new(Offline::new()));
    p.read("<!DOCTYPE html><script>var log=[]; const say=x=>log.push(x)</script>");
    p.end();
    p.run(Duration::from_secs(5));
    let render = "say(typeof AudioContext);
        const c = new OfflineAudioContext(1, 256, 44100);
        const source = c.createConstantSource();
        source.offset.value = 0.25;
        source.connect(c.destination);
        source.start();
        const buffer = await c.startRendering();
        say(buffer.length); say(buffer.getChannelData(0)[128]); say(c.state)";
    assert_eq!(heard(&mut p, render), "undefined; 256; 0.25; closed");
    assert!(!p.plays_sound());
}

// ---- What is heard ----

#[test]
fn a_page_is_silent_until_somebody_touches_it() {
    let mut p = with_speaker(false);
    let script = "window.c = new AudioContext(); c.onstatechange = () => say(c.state);
        const o = new OscillatorNode(c); o.connect(c.destination); o.start(); say(c.state)";
    assert_eq!(heard(&mut p, script), "suspended");
    assert!(!p.plays_sound());
    assert_eq!(play(&mut p, 4800), 0.0);
    touch(&mut p);
    assert_eq!(p.eval("log.join()").unwrap(), "suspended,running");
    assert!(p.plays_sound());
    assert!(play(&mut p, 4800) > 0.9);
}
#[test]
fn what_a_script_has_suspended_stays_so_when_the_page_is_touched() {
    let mut p = with_speaker(false);
    let script = "window.c = new AudioContext(); await c.suspend(); say(c.state)";
    assert_eq!(heard(&mut p, script), "suspended");
    touch(&mut p);
    assert_eq!(p.eval("c.state").unwrap(), "suspended");
    let script = "await c.resume(); say(c.state)";
    assert_eq!(heard(&mut p, script), "running");
}
#[test]
fn time_goes_by_what_was_asked_for() {
    let mut p = with_speaker(true);
    let script = "window.c = new AudioContext(); window.o = new OscillatorNode(c);
        o.connect(c.destination); o.start(); o.onended = () => say('over')";
    heard(&mut p, script);
    let from: f64 = p.eval("c.currentTime").unwrap().parse().unwrap();
    for _ in 0..10 {
        play(&mut p, 4800);
    }
    let to: f64 = p.eval("c.currentTime").unwrap().parse().unwrap();
    assert!((to - from - 1.0).abs() < 0.01, "{from} {to}");
    p.eval("o.stop()").unwrap();
    play(&mut p, 4800);
    assert_eq!(p.eval("log.join()").unwrap(), "over");
    assert!(!p.plays_sound(), "nothing is left to be heard");
}
#[test]
fn nothing_is_computed_while_nothing_plays() {
    let mut p = with_speaker(true);
    let script = "window.c = new AudioContext();
        window.all = Array.from({length: 500}, () => new GainNode(c));
        all.forEach((g, i) => g.connect(all[i + 1] ?? c.destination)); await c.resume(); say(c.state)";
    assert_eq!(heard(&mut p, script), "running");
    assert!(!p.plays_sound());
    // Its page has nothing to do either, but its clock goes on.
    assert!(matches!(p.step(Duration::ZERO), Status::Idle));
    let from: f64 = p.eval("c.currentTime").unwrap().parse().unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let to: f64 = p.eval("c.currentTime").unwrap().parse().unwrap();
    assert!(to - from > 0.04, "{from} {to}");
}
#[test]
fn what_is_planned_wakes_the_page_in_time() {
    let mut p = with_speaker(true);
    let script = "window.c = new AudioContext(); const o = new OscillatorNode(c);
        o.connect(c.destination); o.start(c.currentTime + 0.4)";
    heard_soon(&mut p, script);
    assert!(!p.plays_sound());
    let Status::Until(t) = p.step(Duration::ZERO) else {
        panic!("the page forgets what it has planned");
    };
    let left = t.saturating_duration_since(p.now());
    assert!(left < Duration::from_millis(200), "{left:?}");
    std::thread::sleep(left + Duration::from_millis(10));
    assert!(p.plays_sound());
}
/// Runs a script without waiting for all that comes of it.
fn heard_soon(p: &mut LivePage, script: &str) {
    p.eval(script).unwrap();
    p.run(Duration::from_millis(5));
}
#[test]
fn a_context_with_a_rate_of_its_own_is_heard_at_that_of_the_device() {
    let mut p = with_speaker(true);
    let script = "window.c = new AudioContext({sampleRate: 22050});
        const s = new ConstantSourceNode(c); s.connect(c.destination); s.start(); say(c.sampleRate)";
    assert_eq!(heard(&mut p, script), "22050");
    let mut out = vec![0.0; 9600];
    assert!(p.pull_sound(RATE, 2, &mut out));
    assert!(out[4000..].iter().all(|v| (v - 1.0).abs() < 0.01));
    let to: f64 = p.eval("c.currentTime").unwrap().parse().unwrap();
    assert!((0.1..0.2).contains(&to), "{to}");
}
#[test]
fn a_window_that_was_left_is_silent() {
    let mut p = with_speaker(true);
    let script = "window.f = document.body.appendChild(document.createElement('iframe'));
        const C = f.contentWindow.AudioContext; window.c = new C();
        const o = c.createOscillator(); o.connect(c.destination); o.start()";
    heard(&mut p, script);
    assert!(play(&mut p, 4800) > 0.9);
    p.eval("f.remove()").unwrap();
    p.run(Duration::from_secs(1));
    assert!(!p.plays_sound());
}
#[test]
fn a_page_that_is_too_much_for_a_device_skips_and_goes_on() {
    let mut p = with_speaker(true);
    let script = "window.c = new AudioContext(); const o = new OscillatorNode(c); o.start();
        for (let i = 0; i < 3000; i++) {
            const n = new PannerNode(c, {panningModel: 'HRTF'}); o.connect(n).connect(c.destination);
        }";
    heard(&mut p, script);
    let from = std::time::Instant::now();
    let mut out = vec![0.0; 9600];
    let before: f64 = p.eval("c.currentTime").unwrap().parse().unwrap();
    for _ in 0..40 {
        p.pull_sound(RATE, 2, &mut out);
    }
    let to: f64 = p.eval("c.currentTime").unwrap().parse().unwrap();
    assert!((to - before - 4.0).abs() < 0.1, "{before} {to}");
    let missed = "c.playbackStats ? c.playbackStats.underrunEvents > 0 : 'none'";
    assert_ne!(p.eval(missed).unwrap(), "false");
    assert!(from.elapsed() < Duration::from_secs(120));
}

#[test]
fn a_stream_takes_the_sound_of_one_context_to_others() {
    let mut p = with_speaker(true);
    let script = "window.a = new AudioContext(); window.b = new AudioContext({sampleRate: 32000});
        const s = new ConstantSourceNode(a, {offset: 0.5}); s.start();
        const to = new MediaStreamAudioDestinationNode(a); s.connect(to);
        const tracks = () => to.stream.getAudioTracks();
        window.copy = tracks()[0].clone(); window.t = tracks()[0];
        b.createMediaStreamSource(to.stream).connect(b.destination);
        new MediaStreamTrackAudioSourceNode(b, {mediaStreamTrack: copy}).connect(b.destination);
        say(tracks().length, t.kind, t.readyState, to.numberOfOutputs, copy.id != t.id);
        say(name(() => b.createMediaStreamSource(new MediaStream())));
        say(name(() => new MediaStream([1])));
        const s2 = new MediaStream(to.stream); s2.addTrack(t); s2.addTrack(copy);
        s2.removeTrack(t); say(s2.getTracks().length, s2.getTrackById(copy.id) == copy, s2.active)";
    let want = "1 audio live 0 true; InvalidStateError; TypeError; 1 true true";
    assert_eq!(heard(&mut p, script), want);
    let loud = |p: &mut LivePage, script: &str| {
        p.eval(script).unwrap();
        play(p, 4800);
        play(p, 4800);
        play(p, 480)
    };
    assert!((loud(&mut p, "") - 1.0).abs() < 1e-3);
    assert!((loud(&mut p, "t.enabled = false") - 0.5).abs() < 1e-3);
    assert_eq!(loud(&mut p, "copy.stop()"), 0.0);
    assert!((loud(&mut p, "t.enabled = true") - 0.5).abs() < 1e-3);
    assert_eq!(loud(&mut p, "a.suspend()"), 0.0);
    assert!((loud(&mut p, "a.resume()") - 0.5).abs() < 1e-3);
    assert_eq!(loud(&mut p, "a.close()"), 0.0);
    play(&mut p, 9600);
    assert!(!p.plays_sound());
}
#[test]
fn a_stream_loses_nothing_between_two_contexts() {
    let mut p = with_speaker(true);
    let script = "window.a = new AudioContext(); window.b = new AudioContext(); window.got = [];
        const s = new OscillatorNode(a, {frequency: 0.0001}); s.start();
        const to = a.createMediaStreamDestination(); s.connect(to);
        window.sp = b.createScriptProcessor(256);
        b.createMediaStreamSource(to.stream).connect(sp);
        sp.onaudioprocess = e => got.push(...e.inputBuffer.getChannelData(0))";
    heard(&mut p, script);
    for _ in 0..20 {
        play(&mut p, 480);
    }
    let script = "const v = got.slice(got.findIndex(v => v > 0)); let holes = 0;
        for (let i = 1; i < v.length; i++) holes += v[i] <= v[i - 1];
        say(v.length > 9000, holes)";
    assert_eq!(heard(&mut p, script), "true 0");
}

// ---- What a script can do ----

#[test]
fn an_offline_context_gives_what_its_graph_makes() {
    let mut p = open("");
    let script = "const c = new OfflineAudioContext(1, 256, 8000);
        const s = new ConstantSourceNode(c, {offset: 0.5}); const g = new GainNode(c, {gain: 0.5});
        s.connect(g).connect(c.destination); s.start(128 / 8000);
        c.oncomplete = e => say('event', e.renderedBuffer.length);
        const d = (await c.startRendering()).getChannelData(0);
        say(d[0], d[127], d[128], d[255], c.state)";
    assert_eq!(heard(&mut p, script), "0 0 0.25 0.25 closed; event 256");
}
#[test]
fn a_page_that_looks_at_what_it_is_given_is_asked_once() {
    let mut p = open("");
    let script = "const c = new OfflineAudioContext(1, 128, 8000); let n = 0;
        Object.defineProperty(AudioBuffer.prototype, 'then', {get() { n++; }});
        const b = c.startRendering(); await b; say(n);
        await Promise.all([b]); say(n)";
    assert_eq!(heard(&mut p, script), "1; 1");
}
#[test]
fn a_context_and_its_nodes_go_when_nobody_has_them() {
    let mut p = open("");
    let script = "for (let i = 0; i < 600; i++) {
            const c = new OfflineAudioContext(1, 128, 8000);
            for (let j = 0; j < 100; j++) new GainNode(c).connect(c.destination);
        } say('done')";
    assert_eq!(heard(&mut p, script), "done");
}
#[test]
fn a_page_gets_so_many_nodes_and_connections_and_no_more() {
    let mut p = open("");
    let script = "const c = new OfflineAudioContext(1, 128, 8000); const all = [];
        say(name(() => { for (;;) all.push(new GainNode(c)); }), all.length > 5000);
        say(name(() => { for (const a of all) for (const b of all) a.connect(b); }));
        await c.startRendering(); say('alive')";
    let got = heard(&mut p, script);
    assert_eq!(got, "RangeError true; RangeError; alive");
}
#[test]
fn a_page_gets_so_many_contexts_and_no_more() {
    let mut p = open("");
    let script = "const all = [];
        say(name(() => { for (;;) all.push(new OfflineAudioContext(1, 1, 8000)); }));
        say(all.length > 100 && all.length < 1000)";
    assert_eq!(heard(&mut p, script), "NotSupportedError; true");
}
#[test]
fn sound_cannot_take_all_the_memory_there_is() {
    let mut p = open("");
    let script = "const c = new OfflineAudioContext(1, 128, 48000);
        const all = []; const b = c.createBuffer(1, 2 ** 20, 48000);
        say(name(() => { for (let i = 0; i < 1000; i++) {
            b.getChannelData(0)[0] = i; const s = new AudioBufferSourceNode(c, {buffer: b});
            s.start(); all.push(s);
        } }));
        say(name(() => c.createBuffer(32, 2 ** 31, 48000).getChannelData(0)));
        say(await late(new OfflineAudioContext(32, 2 ** 30, 48000).startRendering()));
        const d = Array.from({length: 2000}, () => new DelayNode(c, {maxDelayTime: 179}));
        const n = new ConstantSourceNode(c, {channelCount: 2}); n.start();
        d.forEach(d => { d.delayTime.value = 170; n.connect(d).connect(c.destination); });
        await c.startRendering(); say('alive')";
    let got = heard(&mut p, script);
    assert_eq!(got, "RangeError; RangeError; RangeError; alive");
}
#[test]
fn files_of_plain_waves_are_read_and_others_by_the_program() {
    struct Own;
    impl Decoder for Own {
        fn decode(&mut self, file: &[u8], most: usize) -> Option<Decoded> {
            assert!(most > 1000);
            file.starts_with(b"own").then(|| Decoded {
                rate: 8000.0,
                channels: vec![vec![0.5; 100]; 2],
            })
        }
    }
    let mut p = open("");
    let wave = "const c = new OfflineAudioContext(1, 128, 8000);
        const wave = () => { const b = new DataView(new ArrayBuffer(48));
            const put = (at, s) => [...s].forEach((l, i) => b.setUint8(at + i, l.charCodeAt()));
            put(0, 'RIFF'); b.setUint32(4, 40, true); put(8, 'WAVEfmt '); b.setUint32(16, 16, true);
            b.setUint16(20, 1, true); b.setUint16(22, 1, true); b.setUint32(24, 8000, true);
            b.setUint32(28, 16000, true); b.setUint16(32, 2, true); b.setUint16(34, 16, true);
            put(36, 'data'); b.setUint32(40, 4, true); b.setInt16(44, 16384, true);
            b.setInt16(46, -16384, true); return b.buffer; };
        const own = () => new TextEncoder().encode('own').buffer;";
    let script = "const w = wave(); const b = await c.decodeAudioData(w);
        say(b.length, b.numberOfChannels, ...b.getChannelData(0), w.byteLength);
        say(await late(c.decodeAudioData(w))); say(await late(c.decodeAudioData(own())))";
    let got = heard(&mut p, &format!("{wave}{script}"));
    assert_eq!(got, "2 1 0.5 -0.5 0; DataCloneError; EncodingError");
    p.set_sound_decoder(Box::new(Own));
    let script = "const b = await c.decodeAudioData(own());
        say(b.length, b.numberOfChannels, b.getChannelData(1)[50])";
    assert_eq!(heard(&mut p, &format!("{wave}{script}")), "100 2 0.5");
}

// ---- Scripts that make sound ----

const NOISE: &str = "const code = `registerProcessor('own', class extends AudioWorkletProcessor {
        static parameterDescriptors = [{name: 'size', defaultValue: 0.25}];
        constructor(o) { super(); this.port.postMessage(Object.keys(o).sort().join());
            this.port.onmessage = e => { this.add = e.data; }; this.add = 0; }
        process(ins, outs, p) {
            if (this.add < 0) throw new Error('enough');
            outs[0][0].fill(p.size[0] + this.add); return true; }
    })`;";
#[test]
fn a_script_of_a_page_makes_sound_block_by_block() {
    let mut p = open("");
    let script = "const c = new OfflineAudioContext(1, 256, 8000);
        await c.audioWorklet.addModule(module(code));
        say(name(() => new AudioWorkletNode(c, 'other')));
        const n = new AudioWorkletNode(c, 'own', {parameterData: {size: 0.5}});
        n.port.onmessage = e => say(e.data); n.connect(c.destination);
        say(n.parameters.size, n.parameters.get('size').value);
        const d = (await c.startRendering()).getChannelData(0); say(d[0], d[255])";
    let got = heard(&mut p, &format!("{NOISE}{script}"));
    let first = "InvalidStateError; 1 0.5";
    assert!(got.starts_with(first), "{got}");
    assert!(got.contains("numberOfInputs,numberOfOutputs"), "{got}");
    assert!(got.contains("0.5 0.5"), "{got}");
}
#[test]
fn a_script_that_fails_is_silent_and_its_node_is_told() {
    let mut p = with_speaker(true);
    let script = "window.c = new AudioContext(); await c.audioWorklet.addModule(module(code));
        window.n = new AudioWorkletNode(c, 'own'); n.connect(c.destination);
        n.onprocessorerror = e => say(e.type, e.message)";
    heard(&mut p, &format!("{NOISE}{script}"));
    assert_eq!(play(&mut p, 4800), 0.25);
    p.eval("n.port.postMessage(-1)").unwrap();
    p.run(Duration::from_secs(1));
    // A part of a block was there already.
    play(&mut p, 480);
    assert_eq!(play(&mut p, 4800), 0.0);
    assert_eq!(
        p.eval("log.join()").unwrap(),
        "processorerror Uncaught Error: enough"
    );
    assert_eq!(play(&mut p, 4800), 0.0);
}
#[test]
fn a_script_that_never_ends_is_ended_with_the_page_s_scripts() {
    let net = Box::new(Offline::new());
    let options = Options {
        patience: Duration::from_millis(300),
        ..Options::default()
    };
    let mut p = LivePage::new("https://example.org/", options, net);
    p.read("<!DOCTYPE html><body>");
    p.end();
    p.set_sound_means(Means {
        rate: RATE,
        channels: 2,
        delay: 0.0,
        free: true,
    });
    let script = "const code = `registerProcessor('own', class extends AudioWorkletProcessor {
            process() { for (;;); } })`;
        const c = new AudioContext();
        c.audioWorklet.addModule('data:text/javascript,' + encodeURIComponent(code)).then(() =>
            new AudioWorkletNode(c, 'own').connect(c.destination))";
    p.eval(script).unwrap();
    p.run(Duration::from_secs(5));
    let mut out = vec![1.0; 9600];
    assert!(!p.pull_sound(RATE, 2, &mut out));
    assert!(out.iter().all(|v| *v == 0.0));
}
#[test]
fn a_node_whose_script_cannot_be_made_is_told_so_and_silent() {
    let mut p = open("");
    let script = "const code = `let one; const Own = class extends AudioWorkletProcessor {
            constructor() { super(); one ??= this; return one; }
            process(i, o) { o[0][0].fill(1); return true; } };
        registerProcessor('own', Own); registerProcessor('fine', class extends AudioWorkletProcessor {
            process(i, o) { o[0][0].fill(1); return true; } });`;
        const loud = async (kind, options) => {
            const c = new OfflineAudioContext(1, 128, 8000); let n;
            await c.audioWorklet.addModule(module(code));
            const made = () => { n = new AudioWorkletNode(c, kind, options)
                n.onprocessorerror = e => say(e.type); n.connect(c.destination); };
            made(); if (kind == 'own') { n.disconnect(); made(); }
            const b = await c.startRendering(); await new Promise(r => setTimeout(r))
            return b.getChannelData(0)[0]; };
        say(await loud('fine', {processorOptions: {a: 1}}));
        say(await loud('fine', {processorOptions: {a: new Blob(['x'])}}));
        say(await loud('own'))";
    assert_eq!(
        heard(&mut p, script),
        "1; processorerror; 0; processorerror; 0"
    );
}
#[test]
fn what_is_wrong_with_a_module_is_an_error_of_the_window() {
    let mut p = open("");
    let script = "const c = new OfflineAudioContext(1, 128, 8000);
        const of = s => c.audioWorklet.addModule(module(s)).catch(e => e);
        say(await of('let let') instanceof SyntaxError, await of('import \"bare\"') instanceof TypeError)";
    assert_eq!(heard(&mut p, script), "true true");
}
#[test]
fn the_window_hears_what_its_rules_have_kept_from_its_worklet() {
    let net = Box::new(Offline::new());
    let mut p = LivePage::new("https://example.org/", Options::default(), net);
    p.read(
        "<!DOCTYPE html><meta http-equiv=content-security-policy content=\"script-src 'unsafe-inline'\">
        <script>document.title = ''; addEventListener('securitypolicyviolation', e =>
            document.title += e.blockedURI + ' ' + e.effectiveDirective);
        new OfflineAudioContext(1, 128, 8000).audioWorklet.addModule('https://example.com/a.js')
            .catch(e => document.title += ' ' + e.name)</script>",
    );
    p.end();
    p.run(Duration::from_secs(5));
    let got = p.eval("document.title").unwrap();
    assert!(got.contains("https://example.com/a.js script-src"), "{got}");
    assert!(got.contains("AbortError"), "{got}");
}
#[test]
fn what_a_worklet_asks_for_counts_as_asked_for_by_its_window() {
    let mut p = open("");
    let script = "window.c = new OfflineAudioContext(1, 128, 8000);
        await c.audioWorklet.addModule(module(''))";
    heard(&mut p, script);
    p.act(|vm| {
        let all = super::audio(vm).all.values();
        let r = all.filter_map(|c| Some(c.scope.as_ref()?.realm)).next();
        let front = crate::asker::front(crate::page::page(vm), r.expect("there is a scope"));
        assert_eq!(front, "https://example.org");
        Ok(())
    });
}
#[test]
fn a_context_does_what_it_is_told_in_that_order() {
    let mut p = with_speaker(true);
    let script = "const c = new AudioContext(); c.onstatechange = () => say(c.state);
        const all = [c.resume(), c.suspend(), c.resume(), c.close()];
        await Promise.all(all); await new Promise(r => setTimeout(r)); say('over');
        say(c.destination.numberOfOutputs, name(() => c.createGain()));
        const s = c.playbackStats; say(!s || s.totalDuration === s.totalDuration)";
    let got = heard(&mut p, script);
    assert!(got.contains("closed; over; 1 fine; true"), "{got}");
}
#[test]
fn a_parameter_shows_no_value_that_it_cannot_have() {
    let mut p = open("");
    let script = "const c = new OfflineAudioContext(1, 128, 8000);
        const d = c.createDelay(2).delayTime; d.value = -1; const low = d.value; d.value = 9;
        say(low, d.value); const f = c.createBiquadFilter().frequency; f.value = 1e6; say(f.value)";
    assert_eq!(heard(&mut p, script), "0 2; 4000");
}
