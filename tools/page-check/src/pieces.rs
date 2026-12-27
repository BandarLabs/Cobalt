//! `page-check pieces MILLISECONDS|1/N [--saved DIR | FILE...]`: everything on a
//! page is styled and laid out anew in steps of so much time, or of none at all,
//! or in such that end by chance at every Nth place where they may, after each
//! of a few changes that matter to all of it. How long the longest step
//! took is as long as a reader may have to wait for an answer. The boxes have
//! to be where they are when all is done in one go, to the last number.

use crate::Settings;
use kobo_page::flow::{self, Shown};
use kobo_page::live::LivePage;
use std::cell::Cell;
use std::fmt::Write;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// What changes, and how it is taken back.
const CHANGES: [(&str, &str, &str); 4] = [
    ("fonts", "", ""),
    ("size", "", ""),
    (
        "sheet",
        "globalThis.x_ = document.createElement('style'); x_.textContent = '* { --x_: 1 } p { padding-left: 1px }'; document.head.append(x_)",
        "x_.remove()",
    ),
    (
        "root",
        "document.documentElement.style.cssText += ';font-size: 17.5px; letter-spacing: 0.1px'",
        "document.documentElement.style.cssText += ';font-size: 16px; letter-spacing: 0px'",
    ),
];

pub fn pieces(s: &Settings) {
    let how = s.paths.first().map_or("0", |t| t.as_str());
    let slice = match how.strip_prefix("1/") {
        Some(n) => Slice::Chance(n.parse().unwrap_or(1)),
        None => Slice::Time(Duration::from_secs_f64(how.parse().unwrap_or(0.0) / 1e3)),
    };
    let slice = &slice;
    let files = s.paths.get(1..).unwrap_or_default();
    let mut bad = 0;
    if files.is_empty() {
        bad += u32::from(!one_page(s, "", slice, true));
    }
    for f in files {
        eprintln!("{f}");
        bad += u32::from(!one_page(s, f, slice, false));
    }
    if bad > 0 {
        println!("{bad} pages differ");
        std::process::exit(3);
    }
}
/// How long a step is.
enum Slice {
    Time(Duration),
    Chance(u64),
}
impl Slice {
    fn step(&self, p: &mut LivePage, chance: &Rc<Cell<u64>>) -> bool {
        match *self {
            Slice::Time(t) => kobo_page::layout::step(&mut p.vm, Some(kobo_js::clock::now() + t)),
            Slice::Chance(n) => {
                let chance = chance.clone();
                let over = Rc::new(move || {
                    chance.set(chance.get() * 48_271 % 2_147_483_647);
                    chance.get() % n.max(1) == 0
                });
                let done = p.unless(over, |p| kobo_page::layout::step(&mut p.vm, None));
                done == Some(true)
            }
        }
    }
}
/// Whether the boxes are the same after each change.
fn one_page(s: &Settings, address: &str, slice: &Slice, tells: bool) -> bool {
    let mut l = match crate::site::load(s, address, crate::site::SCREEN, true) {
        Ok(l) => l,
        Err(why) => {
            eprintln!("refused: {why}");
            return true;
        }
    };
    let p = &mut l.p;
    p.vm.set_pulse(None);
    kobo_page::layout::step(&mut p.vm, None);
    let mut good = true;
    let chance = Rc::new(Cell::new(address.len() as u64 + 1));
    for (name, there, back) in CHANGES {
        change(p, name, there, 1);
        let mut steps: Vec<f64> = Vec::new();
        loop {
            let from = Instant::now();
            let done = slice.step(p, &chance);
            steps.push(from.elapsed().as_secs_f64() * 1e3);
            if done {
                break;
            }
            if steps.len() == 1_000_000 {
                println!("{address} {name}: NO END");
                return false;
            }
        }
        let in_steps = all(p);
        change(p, name, back, 0);
        kobo_page::layout::step(&mut p.vm, None);
        change(p, name, there, 1);
        let from = Instant::now();
        kobo_page::layout::step(&mut p.vm, None);
        let whole = from.elapsed().as_secs_f64() * 1e3;
        let at_once = all(p);
        let same = in_steps == at_once;
        good &= same;
        if tells {
            tell(name, &steps, whole);
        }
        if !same {
            let other = in_steps.lines().zip(at_once.lines()).find(|(a, b)| a != b);
            println!("{address} {name}: BOXES DIFFER {other:?}");
        }
        change(p, name, back, 0);
        kobo_page::layout::step(&mut p.vm, None);
    }
    good
}
fn tell(name: &str, steps: &[f64], whole: f64) {
    let sum: f64 = steps.iter().sum();
    let mut order: Vec<usize> = (0..steps.len()).collect();
    order.sort_by(|a, b| steps[*b].total_cmp(&steps[*a]));
    let longest = order.iter().take(4).fold(String::new(), |mut t, &i| {
        let _ = write!(t, " {:.1} (no. {i})", steps[i]);
        t
    });
    println!(
        "{name}: {} steps, {sum:.0} ms, at once {whole:.0} ms, longest{longest}",
        steps.len()
    );
}
fn change(p: &mut LivePage, name: &str, code: &str, i: u32) {
    match name {
        "fonts" => p.fonts_changed(),
        "size" => p.resize(536 + 40 * i, crate::site::SCREEN, 2.0),
        _ => {
            if let Err(why) = p.eval(code) {
                eprintln!("{name}: {why}");
            }
        }
    }
}
/// All boxes with their places, to the last bit.
fn all(p: &mut LivePage) -> String {
    let docs: Vec<_> = {
        let p = p.page();
        let main = p.main_doc();
        let frames = kobo_page::frame::documents(p);
        std::iter::once(main)
            .chain(frames.filter(|d| *d != main))
            .collect()
    };
    let out = flow::read(&mut p.vm, |_, tree| {
        let mut out = String::new();
        for d in docs.into_iter().filter_map(|d| tree.document(d)) {
            one(d, &mut out);
        }
        out
    });
    out.unwrap_or_default()
}
fn one(d: Shown, out: &mut String) {
    let mut work = Vec::from_iter(d.root());
    while let Some(id) = work.pop() {
        let p = d.place(id);
        // What is in lines is where its pieces are, and has no place besides.
        let is_text = matches!(d.kind(id), kobo_flow::Kind::Text(_));
        let in_lines = is_text || !d.fragments(id).is_empty();
        let rect = (!in_lines).then(|| d.rect(id));
        let _ = write!(
            out,
            "{:?} {rect:?} {:?} {:?}",
            d.source(id),
            p.margin,
            p.moved
        );
        let _ = writeln!(out, " {:?} {:?} {:?}", p.padding, p.border, d.fragments(id));
        work.extend(d.kids(id).iter().rev());
    }
}
