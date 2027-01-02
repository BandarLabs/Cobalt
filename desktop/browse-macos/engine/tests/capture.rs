//! Ask the page process for a picture independently of the window’s paint schedule.
#[allow(dead_code)]
#[path = "../src/wire.rs"]
mod wire;

use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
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
    std::thread::spawn(move || {
        while let Ok(m) = Msg::read(&mut output) {
            if m.kind == b'E' && send.send(m).is_err() {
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
    Msg::new(b'h', 0).num(0).send(&mut input).unwrap();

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

#[test]
fn capture_sees_each_change_between_window_paints() {
    let (_page, mut ask) = loaded(
        "<!doctype html><body text=red><div style='width:100px;height:100px;background:currentColor'></div>",
    );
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
