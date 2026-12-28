use super::ops::{more, Reader, Simple, SIMPLE};
use crate::live::{LivePage, Options};
use crate::net::Offline;
use crate::shell::{set_shell, Shell};
use std::cell::RefCell;
use std::rc::Rc;

/// Draws nothing, but keeps what it was told, and answers what it is given.
#[derive(Default)]
struct Told {
    all: Vec<u8>,
    answers: Vec<Vec<u8>>,
    is_gone: bool,
    /// The canvases the window shows, and whether each covers all behind it.
    shown: Vec<(u32, bool)>,
}
struct Desk(Rc<RefCell<Told>>);
impl Shell for Desk {
    fn draws_for_pages(&mut self) -> bool {
        true
    }
    fn shows_drawings(&mut self) -> bool {
        true
    }
    fn shows_drawing(&mut self, _: u32, surface: u32, _: [u32; 2], is_whole: bool) {
        self.0.borrow_mut().shown.push((surface, is_whole));
    }
    fn draws(&mut self, commands: &[u8], asks: bool) -> Option<Vec<u8>> {
        let mut t = self.0.borrow_mut();
        t.all.extend(commands);
        let yes = 1u32.to_le_bytes().to_vec();
        (!t.is_gone).then(|| match asks {
            true => t.answers.pop().unwrap_or(yes),
            false => Vec::new(),
        })
    }
}
fn page(draws: bool) -> (LivePage, Rc<RefCell<Told>>) {
    let mut p = LivePage::new(
        "https://a.test/",
        Options {
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        },
        Box::<Offline>::default(),
    );
    let told = Rc::<RefCell<Told>>::default();
    if draws {
        set_shell(&mut p.vm, Box::new(Desk(told.clone())));
    }
    p.read("<!DOCTYPE html><canvas id=c width=4 height=2></canvas>");
    p.end();
    (p, told)
}
#[track_caller]
fn says(p: &mut LivePage, code: &str, want: &str) {
    assert_eq!(p.eval(code).as_deref(), Ok(want), "{code}");
}

#[test]
fn a_page_learns_that_nobody_draws_and_goes_on_without() {
    let (mut p, _) = page(false);
    says(&mut p, "typeof WebGL2RenderingContext", "function");
    says(&mut p, "String(c.getContext('webgl'))", "null");
    // The canvas can still be drawn on in the other way.
    says(&mut p, "c.getContext('2d').canvas.id", "c");
}
#[test]
fn a_canvas_has_one_context_of_one_kind() {
    let (mut p, _) = page(true);
    says(
        &mut p,
        "g = c.getContext('webgl'); g.canvas.id + g.drawingBufferWidth",
        "c4",
    );
    says(&mut p, "c.getContext('experimental-webgl') === g", "true");
    says(
        &mut p,
        "[c.getContext('webgl2'), c.getContext('2d')].join()",
        ",",
    );
    says(&mut p, "'drawBuffers' in g", "false");
    let two = "document.createElement('canvas').getContext('webgl2')";
    says(&mut p, &format!("'drawBuffers' in {two}"), "true");
}
#[test]
fn what_a_script_draws_is_told_in_its_order() {
    let (mut p, told) = page(true);
    let code = "g = c.getContext('webgl');
        g.clearColor(1, 0.5, 0, 1); g.clear(g.COLOR_BUFFER_BIT); g.flush(); g.getError()";
    p.eval(code).unwrap();
    let all = told.borrow().all.clone();
    let clears = [1.0f32, 0.5, 0.0, 1.0].map(f32::to_le_bytes).concat();
    let at = |b: &[u8]| all.windows(b.len()).position(|w| w == b);
    let color = at(&[&(Simple::ClearColor as u16).to_le_bytes()[..], &clears].concat());
    let clear = at(&[
        &(Simple::Clear as u16).to_le_bytes()[..],
        &0x4000u32.to_le_bytes(),
    ]
    .concat());
    assert!(color.is_some() && color < clear, "{color:?} {clear:?}");
}
#[test]
fn a_texture_goes_without_the_gaps_between_its_lines() {
    let (mut p, told) = page(true);
    p.eval(
        "g = c.getContext('webgl'); g.bindTexture(g.TEXTURE_2D, g.createTexture()); g.getError()",
    )
    .unwrap();
    told.borrow_mut().all.clear();
    let code = "g.texImage2D(g.TEXTURE_2D, 0, g.LUMINANCE, 3, 2, 0, g.LUMINANCE, g.UNSIGNED_BYTE,
        new Uint8Array([1, 2, 3, 0, 4, 5, 6])); g.flush(); g.getParameter(g.VIEWPORT); 1";
    p.eval(code).unwrap();
    let all = told.borrow().all.clone();
    let at = all
        .windows(2)
        .position(|w| w == more::TEX_IMAGE.to_le_bytes())
        .unwrap();
    let mut r = Reader(&all[at + 2..]);
    let head: Vec<u32> = (0..15).map(|_| r.u()).collect();
    assert_eq!(
        head,
        [0, 0, 0x0DE1, 0, 0x1909, 0, 0, 0, 3, 2, 1, 0x1909, 0x1401, 1, 0]
    );
    assert_eq!(r.bytes(), [1, 2, 3, 4, 5, 6]);
    // One with less in it than the script says is refused here already.
    told.borrow_mut().answers = vec![vec![0; 4]];
    let code = "g.texImage2D(g.TEXTURE_2D, 0, g.RGBA, 3, 2, 0, g.RGBA, g.UNSIGNED_BYTE,
        new Uint8Array(23)); g.getError()";
    says(&mut p, code, "1282");
}
#[test]
fn objects_of_another_context_are_not_told() {
    let (mut p, told) = page(true);
    p.eval("g = c.getContext('webgl'); h = document.createElement('canvas').getContext('webgl'); b = h.createBuffer(); g.getError(); 1")
        .unwrap();
    told.borrow_mut().all.clear();
    says(
        &mut p,
        "g.bindBuffer(g.ARRAY_BUFFER, b); g.getError()",
        "1282",
    );
    assert!(p
        .eval("g.bindBuffer(g.ARRAY_BUFFER, g.createTexture())")
        .is_err());
}
#[test]
fn a_page_hears_when_whoever_draws_is_gone() {
    let (mut p, told) = page(true);
    p.eval("said = []; g = c.getContext('webgl'); c.addEventListener('webglcontextlost', e => said.push(e.type)); 1")
        .unwrap();
    told.borrow_mut().is_gone = true;
    p.eval("g.clear(16384); g.getParameter(g.VIEWPORT); 1")
        .unwrap();
    p.run(std::time::Duration::from_millis(50));
    says(
        &mut p,
        "[said, g.isContextLost(), g.getError(), g.getError()].join()",
        "webglcontextlost,true,37442,0",
    );
    says(
        &mut p,
        "String(document.createElement('canvas').getContext('webgl'))",
        "null",
    );
}
#[test]
fn every_simple_command_is_there_for_scripts() {
    let (mut p, _) = page(true);
    p.eval(
        "g = document.createElement('canvas').getContext('webgl2'); f = c.getContext('webgl'); 1",
    )
    .unwrap();
    for (_, name, _, two) in SIMPLE {
        says(
            &mut p,
            &format!("[typeof g.{name}, '{name}' in f].join()"),
            &format!("function,{}", !two),
        );
    }
}
#[test]
fn a_bitmap_keeps_the_colors_of_what_is_not_seen_if_a_script_asks_for_that() {
    let (mut p, told) = page(true);
    let code = "g = c.getContext('webgl'); g.bindTexture(g.TEXTURE_2D, g.createTexture());
        const d = new ImageData(new Uint8ClampedArray([9, 8, 7, 0, 100, 0, 0, 255]), 1, 2);
        const all = [['none', 'none'], ['none', 'flipY'], ['premultiply', 'none']];
        Promise.all(all.map(([a, b]) => createImageBitmap(d, {premultiplyAlpha: a, imageOrientation: b})))
            .then(all => { for (const b of all) g.texImage2D(g.TEXTURE_2D, 0, g.RGBA, g.RGBA, g.UNSIGNED_BYTE, b);
                g.getParameter(g.VIEWPORT); }); 1";
    p.eval(code).unwrap();
    for _ in 0..5 {
        p.run(std::time::Duration::from_millis(20));
    }
    let all = told.borrow().all.clone();
    let has = |b: &[u8]| all.windows(b.len()).any(|w| w == b);
    assert!(has(&[9, 8, 7, 0, 100, 0, 0, 255]));
    assert!(has(&[100, 0, 0, 255, 9, 8, 7, 0]));
    assert!(has(&[0, 0, 0, 0, 100, 0, 0, 255]));
}

/// What the page has in the place of a canvas that something was drawn on, and
/// what the window was told to show there.
fn put(style: &str, how: &str) -> (LivePage, Rc<RefCell<Told>>, Rc<kobo_paint::Scene>) {
    let (mut p, told) = page(true);
    let code = format!(
        "document.body.innerHTML = '<div style=\"{style}\"><canvas id=c width=4 height=2></canvas></div>';
        g = document.querySelector('canvas').getContext('webgl', {how}); g.clear(16384); g.getError()"
    );
    p.eval(&code).unwrap();
    let words = |all: [u32; 3]| all.map(u32::to_le_bytes).concat();
    told.borrow_mut().answers = vec![words([4, 2, 77])];
    let scene = p.scene().expect("a page");
    (p, told, scene)
}
fn film(s: &kobo_paint::Scene) -> Option<u8> {
    use kobo_paint::scene::{Brush, Item};
    s.items.iter().find_map(|i| match i {
        Item::Fill {
            brush: Brush::Film(_, c),
            ..
        } => Some(c.0[3]),
        _ => None,
    })
}
#[test]
fn a_canvas_is_shown_by_the_window_and_leaves_a_hole() {
    let (_, told, s) = put("", "{alpha: false}");
    assert_eq!(
        (film(&s), &told.borrow().shown[..]),
        (Some(255), &[(77, true)][..])
    );
    // One that is seen through leaves what is behind it as it is.
    let (_, told, s) = put("", "{}");
    assert_eq!(
        (film(&s), &told.borrow().shown[..]),
        (Some(0), &[(77, false)][..])
    );
}
#[test]
fn a_canvas_that_is_seen_through_is_painted_if_something_cuts_it() {
    for style in [
        "width:2px;overflow:hidden",
        "opacity:.5",
        "transform:rotate(9deg)",
    ] {
        let (_, told, s) = put(style, "{}");
        assert_eq!((film(&s), told.borrow().shown.len()), (None, 0), "{style}");
    }
    // A box that has room for all of it does nothing to it.
    let (_, _, s) = put("width:20px;overflow:hidden", "{}");
    assert_eq!(film(&s), Some(0));
}
#[test]
fn a_picture_of_a_page_has_what_is_on_its_canvases() {
    let (mut p, told, mut s) = put("", "{alpha: false}");
    let mut answer = [4u32, 2, 32].map(u32::to_le_bytes).concat();
    answer.extend([9; 32]);
    told.borrow_mut().answers = vec![answer];
    p.develop_all(&mut s, 0.0, 100.0);
    assert_eq!(film(&s), None);
    let is_there = |i: &kobo_paint::scene::Item| matches!(i, kobo_paint::scene::Item::Image { image, .. } if image.rgba[..4] == [9, 9, 9, 255]);
    assert!(s.items.iter().any(is_there));
}
