//! Ask the page process for a picture independently of the window’s paint schedule.
#[allow(dead_code)]
#[path = "../src/wire.rs"]
mod wire;

use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use wire::Msg;

struct Page(Child);

impl Drop for Page {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn loaded(html: &str) -> (Page, impl FnMut(Msg) -> Msg) {
    opened(html, None)
}
/// The page as a window puts it together from tiles, three bytes a pixel.
type Glass = Arc<Mutex<Vec<u8>>>;
/// Lays what was painted of a tile over what is there.
fn lay(glass: &Glass, m: &Msg) {
    let mut glass = glass.lock().unwrap();
    let [x, y, w, h] = [3, 4, 5, 6].map(|i| m.get::<usize>(i));
    let data = m.bytes(8);
    let each = data.len() / (w * h).max(1);
    if each < 3 {
        return;
    }
    for (row, line) in data.chunks_exact(w * each).enumerate().take(h) {
        for (column, p) in line.chunks_exact(each).enumerate() {
            let at = ((y + row) * 240 + x + column) * 3;
            if x + column < 240 && at + 3 <= glass.len() {
                glass[at..at + 3].copy_from_slice(&p[..3]);
            }
        }
    }
}
fn opened(html: &str, glass: Option<Glass>) -> (Page, impl FnMut(Msg) -> Msg) {
    let mut page = Page(
        Command::new(env!("CARGO_BIN_EXE_browse-engine"))
            .arg("page")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut input = page.0.stdin.take().unwrap();
    let mut output = page.0.stdout.take().unwrap();
    let (send, replies) = mpsc::channel();
    let is_tiled = glass.is_some();
    std::thread::spawn(move || {
        while let Ok(m) = Msg::read(&mut output) {
            if let Some(glass) = glass.as_ref().filter(|_| m.kind == b'i') {
                lay(glass, &m);
            }
            if matches!(m.kind, b'E' | b'S') && send.send(m).is_err() {
                break;
            }
        }
    });

    Msg::new(b'I', 0)
        .num(240)
        .num(200)
        .num(1)
        .with("https://example.test/")
        .num(200)
        .with(html)
        .with("")
        .with("Content-Type")
        .with("text/html")
        .send(&mut input)
        .unwrap();
    let has_tiles = u8::from(is_tiled);
    Msg::new(b'h', 0).num(has_tiles).send(&mut input).unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut ask = move |m: Msg| {
        m.send(&mut input).unwrap();
        let reply = replies
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        assert_eq!(reply.bytes(0), m.bytes(0));
        reply
    };
    while ask(Msg::new(b'e', 0).num(1).with("document.readyState")).text(1) != "complete" {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    (page, ask)
}

#[test]
fn capture_a_loaded_background_before_first_paint() {
    let (_page, mut ask) =
        loaded("<!doctype html><style>html { background:#123456 }</style><body></body>");
    let check = |reply: Msg, color: [u8; 3]| {
        assert_eq!((reply.get::<usize>(1), reply.get::<usize>(2)), (240, 200));
        assert_eq!(reply.bytes(3).len(), 240 * 200 * 3);
        assert!(reply.bytes(3).chunks_exact(3).all(|pixel| pixel == color));
    };
    check(
        ask(Msg::new(b'v', 0).num(2).num(0).num(200)),
        [0x12, 0x34, 0x56],
    );
    ask(Msg::new(b'e', 0)
        .num(3)
        .with("document.documentElement.style.background='#abcd01'"));
    check(
        ask(Msg::new(b'v', 0).num(4).num(0).num(200)),
        [0xab, 0xcd, 1],
    );
}

fn wait_for_frame(ask: &mut impl FnMut(Msg) -> Msg) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let reply = ask(Msg::new(b'q', 0).num(20));
        if reply
            .pairs(1)
            .iter()
            .any(|(k, v)| k == "frames" && v.parse::<u32>().is_ok_and(|n| n > 0))
        {
            return;
        }
        assert!(Instant::now() < deadline, "no initial window frame");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn capture_sees_an_edited_rule_after_a_window_frame() {
    let (_page, mut ask) = loaded(
        "<!doctype html><style>div { background-color:red; width:100px; height:100px }</style><div></div>",
    );
    wait_for_frame(&mut ask);
    ask(Msg::new(b'e', 0)
        .num(2)
        .with("document.styleSheets[0].cssRules[0].style.backgroundColor = 'green'"));
    let reply = ask(Msg::new(b'v', 0).num(3).num(0).num(200));
    let pixel = (20 * 240 + 20) * 3;
    assert_eq!(&reply.bytes(3)[pixel..pixel + 3], &[0, 128, 0]);
}

#[test]
fn capture_sees_each_change_between_window_paints() {
    let (_page, mut ask) = loaded(
        "<!doctype html><body text=red><div style='width:100px;height:100px;background:currentColor'></div>",
    );
    wait_for_frame(&mut ask);
    for (i, color) in ["green", "red", "green", "red"].iter().enumerate() {
        ask(Msg::new(b'e', 0)
            .num(2 + 2 * i)
            .with(format!("document.body.setAttribute('text','{color}')")));
        let reply = ask(Msg::new(b'v', 0).num(3 + 2 * i).num(0).num(200));
        let pixel = (20 * 240 + 20) * 3;
        let expected = if *color == "green" {
            [0, 128, 0]
        } else {
            [255, 0, 0]
        };
        assert_eq!(&reply.bytes(3)[pixel..pixel + 3], &expected, "change {i}");
    }
}

/// Two pictures in one file: red for a twentieth of a second, then green.
const MOVES: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAACGFjVEwAAAACAAAAAYSKo+YAAAAaZmNUTAAAAAAAAAAEAAAABAAAAAAAAAAAAAEAFAAAQcqNmwAAABBJREFUeNpj+M/AAEcMxHEArpMP8ThejBEAAAAaZmNUTAAAAAEAAAAEAAAABAAAAAAAAAAAAAEAFAAA2rlnTwAAABNmZEFUAAAAAnjaY2BoYEAg4jgA0DQIAQ9mNkoAAAAASUVORK5CYII=";

#[test]
fn a_picture_that_moves_goes_on_in_a_window_without_tiles() {
    let (_page, mut ask) = loaded(&format!(
        "<!doctype html><body style='margin:0'><img width=100 height=100 src='{MOVES}'>"
    ));
    wait_for_frame(&mut ask);
    let deadline = Instant::now() + Duration::from_secs(5);
    for n in 3.. {
        let reply = ask(Msg::new(b'v', 0).num(n).num(0).num(200));
        let pixel = (20 * 240 + 20) * 3;
        if reply.bytes(3)[pixel..pixel + 3] == [0, 128, 0] {
            return;
        }
        assert!(Instant::now() < deadline, "it stays at its first picture");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn tiles_show_a_picture_as_the_styles_of_each_element_have_it_move() {
    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [0, 128, 0];
    let glass: Glass = Arc::new(Mutex::new(vec![0; 240 * 200 * 3]));
    let (_page, mut ask) = opened(
        &format!(
            "<!doctype html><style>body{{margin:0}}img{{float:left;width:100px;height:100px}}\
             </style><img id=a src='{MOVES}'>\
             <img id=b style='image-animation:paused' src='{MOVES}'>\
             <div id=c style='clear:both;width:220px;height:100px;image-animation:paused;\
             background:url({MOVES}) 0 0/100px 100px space'></div>"
        ),
        Some(glass.clone()),
    );
    let mut number = 10;
    let mut after = |script: &str, want: [[u8; 3]; 3]| {
        number += 1;
        ask(Msg::new(b'e', 0).num(number).with(script));
        let seen = || {
            let glass = glass.lock().unwrap();
            // The last one is the second copy, after some room.
            [(20, 20), (120, 20), (140, 120)].map(|(x, y)| {
                let at = (y * 240 + x) * 3;
                [glass[at], glass[at + 1], glass[at + 2]]
            })
        };
        let deadline = Instant::now() + Duration::from_secs(3);
        while seen() != want && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        // And it stays so.
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(seen(), want, "{script}");
    };
    after("", [GREEN, RED, RED]);
    after("a.style.imageAnimation = 'paused'", [GREEN, RED, RED]);
    after("b.style.imageAnimation = 'running'", [GREEN, GREEN, RED]);
    after("c.style.imageAnimation = 'running'", [GREEN; 3]);
    after("a.style.imageAnimation = 'stopped'", [RED, GREEN, GREEN]);
    after("a.style.imageAnimation = ''", [GREEN; 3]);
}
