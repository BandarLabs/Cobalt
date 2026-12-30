//! Uses a saved page as somebody at the reader would, one step after the
//! other, and writes down what is seen after each, for comparing it with what
//! another browser shows after the same steps.
//!
//! A step is a line: `tap TARGET`, `at X Y`, `type TARGET => TEXT`,
//! `fill TARGET => TEXT` (replace), `choose TARGET => VALUE`, `send TARGET`, `scroll TOP` or `ask CODE`. The script in the
//! third file finds the targets and tells what is seen; it is the same on both
//! sides.

use crate::site::{load, png, settle, Seen, SCREEN};
use crate::Settings;
use kobo_js::Value;
use kobo_page::ask::Ask;
use kobo_page::conv;
use kobo_page::fill::Entry;
use kobo_page::live::LivePage;
use kobo_paint::raster::{Bands, Painter, Window};
use std::cell::RefCell;
use std::fmt::Write;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Time of its own that a page has after a step, most of which is skipped.
const AFTER: Duration = Duration::from_millis(1500);
const STEP: Duration = Duration::from_millis(270);

/// An interrupted replay must still say where it stopped. Record only stage
/// names, wall times and counts, never page text or requested URLs.
struct Progress {
    start: Instant,
    file: Option<std::fs::File>,
    frame: usize,
}

impl Progress {
    fn mark(&mut self, phase: &str) {
        use std::io::Write;
        if let Some(file) = self.file.as_mut() {
            let _ = writeln!(
                file,
                "{} {phase} {:.1}",
                self.frame,
                ms(self.start.elapsed())
            );
        }
    }
}

/// The page with the reader's place in it.
struct Reader {
    p: LivePage,
    script: String,
    progress: Progress,
    top: f64,
    painter: Painter,
    /// What it asked for that nobody has saved.
    seen: Rc<RefCell<Seen>>,
    /// Where the page wanted to go. Nobody goes there.
    went: Vec<String>,
}
/// Where the time of a step went, in milliseconds.
#[derive(Default)]
struct Took {
    /// The tap or the text itself, with all its listeners.
    act: f64,
    /// What the page did afterwards, and in how many turns.
    after: f64,
    /// Its longest turn, in which the reader waits for an answer.
    longest: f64,
    scene: f64,
    paint: f64,
}
fn ms(t: Duration) -> f64 {
    t.as_secs_f64() * 1000.0
}
fn quoted(t: &str) -> String {
    let mut out = String::from("\"");
    for c in t.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if u32::from(c) < 32 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Reader {
    /// What the script answers, with one of its functions.
    fn ask<T>(&mut self, call: &str, read: impl FnOnce(&mut kobo_js::Vm, Value) -> T) -> Option<T> {
        let code = format!("({}).{call}", self.script);
        let r = self
            .p
            .act(|vm| Ok(vm.eval_script(&code, "steps").map(|v| read(vm, v))));
        match r {
            Some(Ok(t)) => Some(t),
            Some(Err(t)) => {
                println!("the script failed: {}", self.p.vm.describe(t.value()));
                None
            }
            None => None,
        }
    }
    fn ask_text(&mut self, call: &str) -> String {
        let t = self.ask(call, |vm, v| vm.to_text(v).map(|t| t.to_string()));
        t.and_then(Result::ok).unwrap_or_default()
    }
    fn ask_node(&mut self, call: &str) -> Option<u32> {
        self.ask(call, |vm, v| conv::as_node(vm, v).map(|n| n.raw()))?
    }
    fn scroll(&mut self, top: f64) {
        let high = self.p.lay_out().map_or(0.0, |s| f64::from(s[1]));
        self.top = top.min(high - f64::from(SCREEN)).max(0.0).round();
        kobo_page::ui::scrolled_to(&mut self.p.vm, 0.0, self.top);
    }
    /// Does what the page asks for, as far as that is seen on it.
    fn follow(&mut self) {
        for a in self.p.asks() {
            match a {
                Ask::Go(n) => {
                    let body = String::from_utf8_lossy(&n.body).into_owned();
                    let go = format!("{} {} {body}", n.method, n.url);
                    self.went.push(go.trim_end().into());
                }
                Ask::Scroll(_, y) => self.scroll(f64::from(y)),
                Ask::Show(n) => {
                    // Browse turns to the page with it, unless it is there.
                    let r = self.p.act(|vm| Ok(kobo_page::geometry::box_of(vm, n)));
                    if let Some(Some(r)) = r {
                        let view = f64::from(SCREEN);
                        if r.y < 0.0 || r.y + r.height.min(view) > view {
                            self.scroll(self.top + r.y);
                        }
                    }
                }
                other => self
                    .went
                    .push(format!("{other:?}").chars().take(200).collect()),
            }
        }
    }
    fn settle(&mut self) -> Duration {
        let mut longest = Duration::ZERO;
        let start = Instant::now();
        for _ in 0..3 {
            longest = longest.max(settle(&mut self.p, AFTER / 3, None).1);
            self.follow();
        }
        // Timers do not wait here, the clock of the page does. Scripts that
        // do something at most four times in a second go by that clock.
        std::thread::sleep(STEP.saturating_sub(start.elapsed()));
        longest
    }

    /// Does one step. Tells what was under the finger and what it took.
    fn step(&mut self, line: &str, took: &mut Took) -> String {
        let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
        let (target, value) = rest.split_once(" => ").unwrap_or((rest, ""));
        let named = quoted(target);
        if verb == "ask" {
            let code = format!(
                "(() => {{ const U = {}; try {{ return String({rest}); }} catch (e) {{ return 'fails: ' + e; }} }})()",
                self.script
            );
            let r = self.p.act(|vm| {
                let v = vm.eval_script(&code, "steps")?;
                Ok(vm.to_text(v)?.to_string())
            });
            return r.unwrap_or_default();
        }
        if verb == "scroll" {
            self.scroll(target.parse().unwrap_or(0.0));
            return String::new();
        }
        let place = |r: &mut Reader| {
            let t = r.ask_text(&format!("place({named})"));
            let all: Vec<f64> = t.split(' ').filter_map(|x| x.parse().ok()).collect();
            (all.len() == 4).then(|| (all[0], all[1])).ok_or(t)
        };
        let mut at = match verb {
            "at" => {
                let (x, y) = target.split_once(' ').unwrap_or(("0", "0"));
                (x.parse().unwrap_or(0.0), y.parse().unwrap_or(0.0))
            }
            _ => match place(self) {
                Ok(at) => at,
                Err(why) => return why,
            },
        };
        if at.1 < 10.0 || at.1 > f64::from(SCREEN) - 10.0 {
            self.scroll((self.top + at.1 - 250.0).round());
            self.settle();
            at = place(self).unwrap_or(at);
        }
        let Some(under) = self.ask_node(&format!("hit({}, {})", at.0, at.1)) else {
            return String::new();
        };
        let note = self.ask_text(&format!("under({}, {})", at.0, at.1));
        let node = (verb != "at").then(|| self.ask_node(&format!("find({named})")));
        let node = node.flatten();
        let before = Instant::now();
        match (verb, node) {
            ("fill", Some(n)) => {
                // A covered control must not pass by editing the hidden target
                // directly. Its tap must transfer focus before we can type.
                if under != n {
                    return "other_hit".into();
                }
                if self.ask_text(&format!("find({named}).value")) == value {
                    return "unchanged".into();
                }
                self.p.tap(under);
                if self.p.typed_in() == Some(n) {
                    self.p.fill(n, &Entry::Text(value.into()));
                } else {
                    return "unfocused".into();
                }
            }
            ("type", Some(n)) => {
                self.p.tap(under);
                let had = self.ask_text(&format!("find({named}).value"));
                self.p.fill(n, &Entry::Text(had + value));
            }
            ("choose", Some(n)) => {
                self.p.fill(n, &Entry::Chosen(value.into()));
            }
            ("send", Some(n)) => {
                self.p.send(n);
            }
            _ => {
                self.p.tap(under);
            }
        }
        took.act = ms(before.elapsed());
        note
    }

    /// The screen as it is now, and what the page says is on it.
    fn write(&mut self, out: &str, step: &str, note: &str, mut took: Took) {
        let start = Instant::now();
        self.progress.mark("scene");
        let mut scene = self.p.scene();
        took.scene = ms(start.elapsed());
        for _ in 0..4 {
            settle(&mut self.p, Duration::from_millis(100), None);
            if !self.p.pictures().0 {
                break;
            }
            scene = self.p.scene();
        }
        let mut nonuniform = false;
        if let Some(mut scene) = scene {
            self.progress.mark("paint");
            let start = Instant::now();
            let window = Window {
                top: self.top as f32,
                width: 1072,
                height: SCREEN * 2,
                scale: 2.0,
                fixed: true,
                stuck: true,
                color: false,
            };
            let fonts = self.p.fonts();
            let end = window.top + SCREEN as f32;
            self.p.develop(&mut scene, window.top, end);
            let pixels = self
                .painter
                .paint(&scene, &Bands::of(&scene), &fonts, window);
            took.paint = ms(start.elapsed());
            self.progress.mark("encode");
            if self.progress.file.is_some() {
                nonuniform = pixels.data.iter().any(|v| *v != pixels.data[0]);
            }
            if let Err(e) = std::fs::write(format!("{out}.png"), png(&pixels)) {
                eprintln!("{out}: {e}");
            }
        }
        let list = |all: &[String]| {
            let all: Vec<String> = all.iter().map(|t| quoted(t)).collect();
            format!("[{}]", all.join(","))
        };
        let missed = std::mem::take(&mut self.seen.borrow_mut().failed);
        self.went
            .extend(missed.iter().map(|m| format!("fetch {m}")));
        let went = list(&std::mem::take(&mut self.went));
        let wrong = list(&std::mem::take(&mut self.p.page().console));
        let mut extra = String::new();
        let look = if self.progress.file.is_some() {
            let initiators = list(&std::mem::take(
                &mut self.seen.borrow_mut().missing_initiators,
            ));
            let _ = write!(
                extra,
                "\"nonuniform\":{nonuniform},\"missing_initiators\":{initiators},"
            );
            if step.is_empty() && std::env::var_os("PAGE_CHECK_SNAPSHOT").is_some() {
                self.progress.mark("snapshot");
                let bytes = self.p.snapshot().len();
                let _ = write!(extra, "\"snapshot_bytes\":{bytes},");
            }
            self.progress.mark("observe");
            self.ask_text(&format!("look({})", quoted(step)))
        } else {
            self.ask_text("look()")
        };
        let Took {
            act,
            after,
            longest,
            scene,
            paint,
        } = took;
        let all = format!(
            "{{\"step\":{},\"note\":{},\"went\":{went},\"wrong\":{wrong},\
             \"took\":[{act:.1},{after:.1},{longest:.1},{scene:.1},{paint:.1}],{extra}{}",
            quoted(step),
            quoted(note),
            look.strip_prefix('{').unwrap_or("\"text\":[],\"seen\":[]}"),
        );
        if let Err(e) = std::fs::write(format!("{out}.json"), all) {
            eprintln!("{out}: {e}");
        }
        self.progress.mark("done");
    }
}

pub fn take(s: &Settings) {
    let [out, steps, script] = &s.paths[..] else {
        eprintln!("page-check use --saved DIR OUT STEPS PAGE.js");
        std::process::exit(2);
    };
    let read = |path: &str| {
        std::fs::read_to_string(path).unwrap_or_else(|e| {
            eprintln!("{path}: {e}");
            std::process::exit(2);
        })
    };
    let (steps, script) = (read(steps), read(script));
    let cold = std::env::var_os("PAGE_CHECK_JOURNEY").is_some();
    let mut progress = Progress {
        start: Instant::now(),
        file: cold.then(|| {
            std::fs::File::create(format!("{out}.progress")).expect("write replay timings")
        }),
        frame: 0,
    };
    progress.mark("load");
    let l = load(s, "", SCREEN, true).unwrap_or_else(|why| {
        eprintln!("refused: {why}");
        std::process::exit(1);
    });
    progress.mark("loaded");
    let script: Vec<&str> = script.lines().filter(|l| !l.starts_with("//")).collect();
    let mut painter = Painter::with_drawings(Box::new(crate::pictures::Pens::new()));
    // The greys are those of a reader.
    painter.set_paper(true);
    let mut r = Reader {
        p: l.p,
        progress,
        seen: l.seen,
        script: script.join("\n"),
        top: 0.0,
        painter,
        went: Vec::new(),
    };
    r.follow();
    // Keep the usual warmup for the interactive comparison tool. The
    // benchmark starts both browsers cold and records initial request misses.
    if !cold {
        r.went.clear();
        r.seen.borrow_mut().failed.clear();
        for top in [635.0, 1270.0, 0.0] {
            r.scroll(top);
            r.settle();
            let _ = r.p.scene();
            r.settle();
        }
    }
    r.write(&format!("{out}-0"), "", "", Took::default());
    let steps = steps.lines().filter(|l| !l.trim().is_empty());
    for (i, line) in steps.enumerate() {
        r.progress.frame = i + 1;
        r.progress.mark("action");
        let mut took = Took::default();
        let note = r.step(line, &mut took);
        let start = Instant::now();
        took.longest = ms(r.settle());
        took.after = ms(start.elapsed());
        r.write(&format!("{out}-{}", i + 1), line, &note, took);
    }
}
