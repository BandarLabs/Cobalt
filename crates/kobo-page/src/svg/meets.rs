//! Which parts of a drawing reach into a rectangle, or lie in it as a whole. A
//! map asks this for what a reader has drawn a frame around.

use super::hit::{line_width, named_by, takes, value};
use super::shape::{self, moved_by, Outline};
use super::to_screen;
use crate::css::matrix::{times, M};
use crate::matrix::{invert, moved, plane};
use crate::page::page;
use crate::rect::Rect;
use kobo_dom::{ns, LocalName, NodeId};
use kobo_js::Vm;

type P = (f64, f64);
/// Left, top, right and bottom.
type Sides = [f64; 4];

/// Whether an element is in a room of the drawing, all of it or a part. What
/// only holds others is there when each of those that are drawn is.
pub fn is_within(vm: &mut Vm, svg: NodeId, n: NodeId, room: Rect, all: bool) -> bool {
    if shape::is_shape(&page(vm).dom, n) {
        return is_one_within(vm, svg, n, room, all);
    }
    let dom = &page(vm).dom;
    let own: Vec<NodeId> = dom.descendants(n).collect();
    let mut any = false;
    for k in own {
        if !shape::is_shape(&page(vm).dom, k) || !shape::is_drawn(vm, k) {
            continue;
        }
        if !is_one_within(vm, svg, k, room, all) {
            return false;
        }
        any = true;
    }
    any
}
/// The same for something that is drawn itself.
pub fn is_one_within(vm: &mut Vm, svg: NodeId, n: NodeId, room: Rect, all: bool) -> bool {
    if !shape::is_drawn(vm, n) {
        return false;
    }
    // What the pointer goes through is left out of these questions as well.
    let touch = value(vm, n, "pointer-events").to_ascii_lowercase();
    if touch == "none" {
        return false;
    }
    let (own, top) = (to_screen(vm, n, true), to_screen(vm, svg, true));
    let Some(back) = invert(&top) else {
        return false;
    };
    let m = times(&back, &own);
    let Some(b) = shape::bounds(vm, n).filter(|r| r.width > 0.0 || r.height > 0.0) else {
        return false;
    };
    let whole = Outline(vec![corners(&b)]);
    let Some([l, t, r, b]) = sides(&whole, &m) else {
        return false;
    };
    let mut room = [room.x, room.y, room.x + room.width, room.y + room.height];
    if all {
        return l >= room[0] && t >= room[1] && r <= room[2] && b <= room[3];
    }
    if !cut(vm, svg, n, &back, &mut room) {
        return false;
    }
    let tag = page(vm).dom.local(n).map(ToString::to_string);
    let tag = tag.unwrap_or_default();
    if touch == "bounding-box" || matches!(&*tag, "image" | "use") {
        return covers(&whole.placed(&m), room);
    }
    if tag == "text" {
        return covers(&super::text::cells(vm, n).placed(&m), room);
    }
    let [fill, stroke] = takes(vm, n, &touch);
    let line = match stroke {
        // Half of the line is outside.
        true => line_width(vm, n) / 2.0 * m[0].hypot(m[1]).max(m[4].hypot(m[5])),
        false => 0.0,
    };
    if !fill && line <= 0.0 {
        return false;
    }
    let near = [
        room[0] - line,
        room[1] - line,
        room[2] + line,
        room[3] + line,
    ];
    if r <= near[0] || b <= near[1] || l >= near[2] || t >= near[3] {
        return false;
    }
    let outline = shape::outline(vm, n).placed(&m);
    if line > 0.0 && reaches(&outline, room, line) {
        return true;
    }
    if !fill || tag == "line" {
        return false;
    }
    let odd = value(vm, n, "fill-rule") == "evenodd";
    let middle = middle(room);
    outline.takes(middle.0, middle.1, odd) || reaches(&closed(outline), room, 0.0)
}
/// Whether something without a hole has a part in the room.
fn covers(o: &Outline, room: Sides) -> bool {
    // A room that lies within it meets none of its sides.
    let middle = middle(room);
    reaches(o, room, 0.0) || o.takes(middle.0, middle.1, false)
}
fn middle(room: Sides) -> P {
    ((room[0] + room[2]) / 2.0, (room[1] + room[3]) / 2.0)
}
/// Leaves of a room what the clip paths of an element, and of those it is in,
/// let be seen, as far as the boxes around them tell. `false` if that is
/// nothing.
fn cut(vm: &mut Vm, svg: NodeId, n: NodeId, back: &M, room: &mut Sides) -> bool {
    let mut at = Some(n);
    while let Some(e) = at.filter(|e| *e != svg) {
        if page(vm)
            .dom
            .element(e)
            .is_none_or(|e| e.name.ns != ns!(svg))
        {
            break;
        }
        let clip = value(vm, e, "clip-path");
        if let Some(by) = Some(clip)
            .filter(|c| c.starts_with("url("))
            .and_then(|c| named_by(vm, e, &c))
        {
            let mut m = times(back, &to_screen(vm, e, true));
            // It is moved in the units of what it cuts, not in shares of the box.
            if let Some(own) = moved_by(vm, by) {
                m = times(&m, &own);
            }
            let of_box = page(vm).dom.attr(by, &LocalName::from("clipPathUnits"));
            if of_box.is_some_and(|u| &*u.to_str() == "objectBoundingBox") {
                let Some(r) = shape::bounds(vm, e) else {
                    return false;
                };
                m = times(&m, &plane([r.width, 0.0, 0.0, r.height, r.x, r.y]));
            }
            let kids: Vec<NodeId> = page(vm).dom.children(by).take(1000).collect();
            let mut seen: Option<Sides> = None;
            for k in kids {
                let Some(r) = shape::bounds(vm, k) else {
                    continue;
                };
                let m = moved_by(vm, k).map_or(m, |own| times(&m, &own));
                Outline(vec![corners(&r)]).around(&m, &mut seen);
            }
            let Some(s) = seen else {
                return false;
            };
            *room = [
                room[0].max(s[0]),
                room[1].max(s[1]),
                room[2].min(s[2]),
                room[3].min(s[3]),
            ];
            if room[0] >= room[2] || room[1] >= room[3] {
                return false;
            }
        }
        at = page(vm).dom.composed_parent(e);
    }
    true
}
fn corners(r: &Rect) -> Vec<P> {
    let (right, low) = (r.x + r.width, r.y + r.height);
    vec![
        (r.x, r.y),
        (right, r.y),
        (right, low),
        (r.x, low),
        (r.x, r.y),
    ]
}
fn sides(o: &Outline, m: &M) -> Option<Sides> {
    let mut all = None;
    for p in o.0.iter().flatten() {
        let [x, y, ..] = moved(m, [p.0, p.1, 0.0, 1.0]);
        let [l, t, r, b] = all.get_or_insert([x, y, x, y]);
        (*l, *t, *r, *b) = (l.min(x), t.min(y), r.max(x), b.max(y));
    }
    all
}
/// What is filled is closed, whether the line around it is or not.
fn closed(mut o: Outline) -> Outline {
    for part in &mut o.0 {
        if let Some(&first) = part.first().filter(|f| part.last() != Some(f)) {
            part.push(first);
        }
    }
    o
}
/// Whether any of the lines, so wide to each side, is in the room. Touching its
/// edge is not enough.
fn reaches(o: &Outline, room: Sides, wide: f64) -> bool {
    let room = [
        room[0] - wide,
        room[1] - wide,
        room[2] + wide,
        room[3] + wide,
    ];
    let mut lines = o.0.iter().flat_map(|p| p.windows(2));
    lines.any(|w| crosses(w[0], w[1], room))
}
/// Whether a line has a part within a room.
fn crosses(a: P, b: P, [l, t, r, low]: Sides) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut from, mut to) = (0.0_f64, 1.0_f64);
    for (way, near, far) in [(dx, l - a.0, r - a.0), (dy, t - a.1, low - a.1)] {
        if way == 0.0 {
            if near >= 0.0 || far <= 0.0 {
                return false;
            }
            continue;
        }
        let (one, two) = (near / way, far / way);
        from = from.max(one.min(two));
        to = to.min(one.max(two));
    }
    from < to
}

#[cfg(test)]
mod tests {
    use super::super::tests::page;

    #[test]
    fn a_line_crosses_a_room_only_where_it_is_inside() {
        let room = [0.0, 0.0, 10.0, 10.0];
        assert!(super::crosses((-5.0, 5.0), (5.0, 5.0), room));
        assert!(!super::crosses((-5.0, 0.0), (5.0, 0.0), room));
        assert!(!super::crosses((-5.0, 5.0), (0.0, 5.0), room));
        assert!(super::crosses((-5.0, 4.0), (4.0, -5.0 + 8.0), room));
    }

    #[test]
    fn what_reaches_into_a_frame_is_found_by_its_shape() {
        let mut p = page(
            "<svg id=s width=300 height=300><rect id=a x=110 y=100 width=100 height=100 />\
             <path id=b stroke=blue fill=none stroke-width=2 d='M100 200 120 110 220 100'/>\
             <rect id=c x=110 y=100 width=100 height=100 pointer-events=none />\
             <clipPath id=k><rect width=300 height=100 /></clipPath>\
             <rect id=d width=300 height=300 clip-path='url(#k)'/></svg>",
        );
        let code = "const at = (x, y, w, h) => { const r = s.createSVGRect(); \
                    r.x = x; r.y = y; r.width = w; r.height = h; \
                    return Array.from(s.getIntersectionList(r, null)).map(e => e.id).join('') }; \
                    [at(160, 130, 40, 40), at(105, 105, 20, 20), at(0, 0, 20, 20)].join(' ')";
        assert_eq!(p.eval(code).as_deref(), Ok("a ab d"));
    }

    #[test]
    fn a_group_is_in_a_frame_when_all_that_is_in_it_is() {
        let mut p = page(
            "<svg id=s width=300 height=300><g id=g><rect width=50 height=50 />\
             <rect x=50 width=50 height=50 /></g></svg>",
        );
        let code = "const at = (x, w) => { const r = s.createSVGRect(); \
                    r.x = x; r.y = 10; r.width = w; r.height = 10; \
                    return s.checkIntersection(g, r) }; [at(10, 80), at(60, 10)].join()";
        assert_eq!(p.eval(code).as_deref(), Ok("true,false"));
    }
}
