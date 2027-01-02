//! Pages with numbers that nobody means, painted from their styles to their
//! pixels. One that ends in a panic would close the whole program.

use super::pictures::Decoder;
use crate::live::{LivePage, Options};
use kobo_paint::raster::{Area, Bands, Drawings, Painter, Window};
use kobo_paint::scene::Image;
use kobo_paint::FontBook;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

const NUMBERS: &[&str] = &[
    "0",
    "-0",
    "1",
    "3",
    "-7",
    "0.3",
    "40",
    "250",
    "1e-30",
    "1e30",
    "-1e30",
    "3.4e38",
    "2147483647",
    "-2147483648",
    "4294967296",
    "65536",
    "16777217",
    "1e5",
];
const ODD: &[&str] = &["calc(NaN * U)", "calc(infinity * U)", "calc(-infinity * U)"];
const LENGTHS: &[&str] = &["px", "px", "px", "em", "%", "vw"];
const COLORS: &[&str] = &["#123", "rgb(9 9 9/50%)", "red", "#0000", "currentColor"];

struct Dice(u64);
impl Dice {
    fn next(&mut self) -> u64 {
        // Any row of numbers does, as long as it is the same one each time.
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn of<'a>(&mut self, all: &[&'a str]) -> &'a str {
        all[(self.next() >> 8) as usize % all.len()]
    }
    /// A number with a unit.
    fn number(&mut self, unit: &str) -> String {
        if self.next() % 5 == 0 {
            let one = if unit.is_empty() { "1" } else { unit };
            let one = one.trim_start_matches('1');
            return self.of(ODD).replace('U', &format!("1{one}"));
        }
        format!("{}{unit}", self.of(NUMBERS))
    }
    /// What a `$` letter stands for: a length, a color, an angle and so on.
    fn fill(&mut self, pattern: &str) -> String {
        let mut out = String::new();
        let mut rest = pattern.chars();
        while let Some(c) = rest.next() {
            if c != '$' {
                out.push(c);
                continue;
            }
            let part = match rest.next() {
                Some('l') => {
                    let unit = self.of(LENGTHS);
                    self.number(unit)
                }
                Some('n') => self.number(""),
                Some('a') => self.number("deg"),
                Some('p') => self.number("%"),
                Some('c') => self.of(COLORS).into(),
                Some('s') => self.of(STYLES).into(),
                Some('r') => self.of(REPEATS).into(),
                Some('i') => {
                    let p = self.of(PICTURES);
                    self.fill(p)
                }
                _ => String::new(),
            };
            out.push_str(&part);
        }
        out
    }
}
const STYLES: &[&str] = &[
    "solid", "dashed", "dotted", "double", "groove", "ridge", "inset", "outset", "wavy",
];
const REPEATS: &[&str] = &["repeat", "round", "space", "no-repeat"];
const PICTURES: &[&str] = &[
    "linear-gradient($a, $c $l, $c $p, $c)",
    "repeating-linear-gradient($a, $c $l, $c $l)",
    "radial-gradient(circle $l at $l $l, $c $l, $c)",
    "repeating-radial-gradient($l $l at $p $p, $c, $c $l)",
    "conic-gradient(from $a at $p $p, $c $a, $c $p)",
    "url(data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAYAAACp8Z5+AAAAEUlEQVR4nGP8z8Dwn4EIwESMIgAjvQMFX0GWPQAAAABJRU5ErkJggg==)",
    "url(\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='$n' height='$n' viewBox='0 0 $n $n'/>\")",
];
const DECLARATIONS: &[&str] = &[
    "width:$l",
    "height:$l",
    "padding:$l",
    "margin:$l",
    "position:relative;left:$l;top:$l",
    "position:absolute;inset:$l",
    "position:fixed;top:$l;left:$l",
    "position:sticky;top:$l",
    "z-index:$n",
    "border:$l $s $c",
    "border-width:$l $l $l $l;border-style:$s $s $s $s",
    "border-radius:$l",
    "border-radius:$l $p/$l $l",
    "border-image:$i $n / $l / $l $r",
    "outline:$l $s $c;outline-offset:$l",
    "box-shadow:$l $l $l $l $c",
    "box-shadow:inset $l $l $l $l $c",
    "box-shadow:0 0 $l $c",
    "background:$c $i $l $l/$l $l $r",
    "background:$i $p $p/$p $l $r,$i",
    "background-clip:text",
    "background-attachment:fixed",
    "mask:$i $l $l/$l $l $r",
    "opacity:$n",
    "filter:blur($l) brightness($n) contrast($n)",
    "filter:grayscale($n) invert($p) drop-shadow($l $l $l $c)",
    "transform:scale($n)",
    "transform:scale($n,$n) translate($l,$l)",
    "transform:rotate($a) skew($a,$a)",
    "transform:matrix($n,$n,$n,$n,$n,$n)",
    "transform:perspective($l) rotateX($a)",
    "transform-origin:$l $l",
    "translate:$l $l",
    "scale:$n",
    "rotate:$a",
    "mix-blend-mode:multiply",
    "clip-path:circle($l at $l $l)",
    "clip-path:inset($l $l $l $l round $l)",
    "clip-path:polygon($l $l,$l $l,$l $l)",
    "clip-path:ellipse($p $l)",
    "overflow:hidden",
    "overflow:auto",
    "font-size:$l",
    "font-size:$l;font-weight:900;font-style:italic",
    "line-height:$n",
    "letter-spacing:$l",
    "word-spacing:$l",
    "text-indent:$l",
    "text-shadow:$l $l $l $c",
    "text-decoration:underline $s $l $c;text-underline-offset:$l",
    "column-count:3;column-gap:$l;column-rule:$l $s $c",
    "display:flex;gap:$l",
    "display:grid;grid:$l $l/repeat(3,$l)",
    "display:table-cell;border-spacing:$l",
    "display:list-item;margin-left:40px",
    "object-fit:cover;object-position:$l $l",
    "aspect-ratio:$n",
    "border-collapse:collapse",
    "zoom:$n",
    "color:$c",
    "background-attachment:fixed;background-blend-mode:difference",
    "mix-blend-mode:luminosity",
    "mask:$i $l $l/$l $l $r,$i;mask-composite:exclude",
    "mask:url(#m)",
    "clip-path:url(#c)",
    "-webkit-text-stroke:$l $c;-webkit-text-fill-color:$c",
    "columns:$l;column-gap:$l;column-rule:$l $s $c;orphans:3",
    "columns:2;height:$l;column-fill:auto",
    "float:left;shape-outside:circle($l at $l $l);shape-margin:$l",
    "float:right;shape-outside:polygon($l $l,$l $l,$p $p) border-box",
    "float:left;shape-outside:inset($l $l $l $l round $l)",
    "overflow:auto;scroll-snap-type:both mandatory;scroll-padding:$l",
    "scroll-snap-align:end center;scroll-margin:$l",
    "list-style:own inside",
    "list-style-image:$i",
    "background:rgb(from $c calc(r*$n) g b/$n)",
];

/// Tells which page it was if painting it ends in a panic.
struct Last(String);
impl Drop for Last {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("{}", self.0);
        }
    }
}
struct Pens;
impl Drawings for Pens {
    fn draw(&self, _: &Rc<str>, size: [u32; 2], part: Area) -> Option<Vec<u8>> {
        assert!(part.width() <= size[0] as usize && part.height() <= size[1] as usize);
        Some(vec![90; part.pixels() * 4])
    }
}
struct Dots;
impl Decoder for Dots {
    fn decode(&mut self, _: &str, _: Option<&[u8]>, need: [u32; 2], _: bool) -> Option<Image> {
        let size = need.map(|n| n.clamp(1, 9));
        let rgba = vec![200; (size[0] * size[1] * 4) as usize];
        Some(Image {
            size,
            rgba: rgba.into(),
        })
    }
}

fn page(d: &mut Dice) -> String {
    let (a, b, c) = (d.number("px"), d.number(""), d.number(""));
    let begin = d.number("");
    let mut html = format!(
        "<!DOCTYPE html><style>li::marker{{font-size:{a};color:red}}p::first-line{{color:red}}
         @counter-style own{{system:fixed {begin};symbols:a b;pad:{b} 'x'}}</style>
         <body><svg width=9 height=9><mask id=m><rect width='{b}' height='{c}' /></mask><clipPath
         id=c><circle r='{c}'><animate attributeName=r to='{b}' fill=freeze /></circle></clipPath>
         <foreignObject x='{b}' width='{c}' height=9>words of it</foreignObject></svg>"
    );
    let tags = [
        "div",
        "div",
        "p",
        "span",
        "table><tr><td",
        "a href=x",
        "button",
        "li",
        "math><mfrac><msqrt><mi>x</mi></msqrt><mi>y</mi></mfrac><mrow",
        "math display=block><mrow><mo>(</mo><mfrac><mi>x</mi><mi>y</mi></mfrac><mo",
    ];
    for _ in 0..1 + d.next() % 5 {
        let tag = d.of(&tags);
        html.push_str(&format!("<{tag} style=\""));
        for _ in 0..1 + d.next() % 5 {
            let one = d.of(DECLARATIONS);
            html.push_str(&d.fill(one).replace('"', "&quot;"));
            html.push(';');
        }
        html.push_str("\">Some text ");
        if d.next() % 3 == 0 {
            let (w, h) = (d.number("px"), d.number("%"));
            let image = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAYAAACp8Z5+AAAAEUlEQVR4nGP8z8Dwn4EIwESMIgAjvQMFX0GWPQAAAABJRU5ErkJggg==";
            html.push_str(&format!("<img src='{image}' style='width:{w};height:{h}'>"));
        }
        if d.next() % 2 == 0 {
            html.push_str(&format!(
                "</{}>",
                tag.split([' ', '>']).next().unwrap_or(tag)
            ));
        }
    }
    html
}
/// Ends everything if this process has more memory than any page should take,
/// before the machine it runs on has none left.
fn watch_memory() {
    const MOST: u64 = 400 << 10;
    let mut last = (0, Instant::now());
    std::thread::spawn(move || loop {
        let n = NOW.load(Relaxed);
        if n != last.0 {
            last = (n, Instant::now());
        }
        // One that does not end would never tell which it was.
        if n > 0 && last.1.elapsed() > Duration::from_secs(40) {
            eprintln!("no end with page {n}");
            std::process::exit(9);
        }
        let id = std::process::id().to_string();
        let ps = std::process::Command::new("ps");
        let said = { ps }.args(["-o", "rss=", "-p", &id]).output();
        let text = said.map_or(String::new(), |o| String::from_utf8_lossy(&o.stdout).into());
        if text.trim().parse::<u64>().is_ok_and(|k| k > MOST) {
            eprintln!("more than 1000 MB with page {}", NOW.load(Relaxed));
            std::process::exit(9);
        }
        std::thread::sleep(Duration::from_millis(100));
    });
}
/// The page that is painted now.
static NOW: AtomicU64 = AtomicU64::new(0);
/// Paints pages for so long, or until one makes the painter fall.
fn paint(from: u64, long: Duration) -> u64 {
    let book = Rc::new(FontBook::new());
    let mut painter = Painter::with_drawings(Box::new(Pens));
    painter.set_paper(true);
    let end = Instant::now() + long;
    let mut n = from;
    while Instant::now() < end {
        n += 1;
        NOW.store(n, Relaxed);
        let html = page(&mut Dice(n.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1));
        let _last = Last(format!("{n}: {html}"));
        let begun = Instant::now();
        let options = Options {
            width: 268,
            height: 317,
            scale: 2.0,
            book: Some(book.clone()),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.set_decoder(Box::new(Dots));
        p.read(&html);
        p.end();
        let Some(mut scene) = p.scene() else { continue };
        let bands = Bands::of(&scene);
        for (top, color) in [(0.0, false), (scene.size[1] / 2.0, true)] {
            p.develop(&mut scene, top, top + 317.0);
            let window = Window {
                top,
                width: 536,
                height: 634,
                scale: 2.0,
                fixed: true,
                stuck: true,
                color,
            };
            let pixels = painter.paint(&scene, &bands, &book, window);
            let each = if color { 3 } else { 1 };
            assert_eq!(pixels.data.len(), 536 * 634 * each);
        }
        let took = begun.elapsed();
        assert!(took < Duration::from_secs(20), "{took:?} for {n}");
    }
    n - from
}

#[test]
fn boxes_with_numbers_that_nobody_means_are_painted_without_harm() {
    // In a process of its own, as the memory of all other tests counts in this.
    let me = std::env::current_exe().expect("this program");
    let name = "scene::extreme::a_minute_of_pages_with_numbers_that_nobody_means_does_no_harm";
    let mut child = std::process::Command::new(me);
    child.args(["--ignored", "--exact", name, "--nocapture"]);
    let out = child.env("PAGE", "0").env("SECONDS", "2").output();
    let out = out.expect("it starts");
    let said = String::from_utf8_lossy(&out.stdout);
    let errors = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}{errors}");
    assert!(said.contains(" pages"), "{said}");
}
/// The same for a minute, each time with other pages. To be run by itself.
#[test]
#[ignore = "takes a minute"]
fn a_minute_of_pages_with_numbers_that_nobody_means_does_no_harm() {
    watch_memory();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let from = now.map_or(1, |t| t.as_secs()) << 20;
    // Any page can be painted again by its number.
    let from = std::env::var("PAGE").map_or(from, |n| n.parse().expect("a number"));
    let long = std::env::var("SECONDS").map_or(60, |n| n.parse().expect("a number"));
    let count = paint(from, Duration::from_secs(long));
    assert!(count > 0);
    println!("{count} pages");
}
