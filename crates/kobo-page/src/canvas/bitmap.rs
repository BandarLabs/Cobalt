//! Pictures that a script holds ready to draw: `ImageBitmap`, and how one is
//! made of a file, of points, of an element or of another one.

use super::pixels::{self, Held, Print};
use super::ImageData;
use crate::cloning::{Cloner, Mover, Packed};
use crate::conv;
use crate::css::color::Space;
use crate::error::dom_error;
use crate::idl::{illegal_this, need, new_object, op, promised, ro, Interface, Method, INTERFACE};
use crate::page::page;
use crate::picture_size::{look, Look};
use crate::scene::pictures;
use kobo_dom::NodeId;
use kobo_js::data::HostData;
use kobo_js::{Call, Res, Value, Vm};
use kobo_paint::canvas::{self, BlendMode, Canvas, Ink, Stamp, Transform, What};
use kobo_paint::scene::{Color, Image};
use std::any::Any;
use std::rc::Rc;
use std::sync::Arc;

/// What a picture that is drawn shows, whatever it was made of.
#[derive(Clone)]
pub struct Bits {
    pub size: [u32; 2],
    /// `None` when there was no room for it: it has its size and shows nothing.
    pub held: Option<Rc<Held>>,
    /// Something of another site is in it, which no script may read.
    pub foreign: bool,
    /// As it was in its file, for a script that wants no color multiplied. Only
    /// if that makes a difference: where nothing is seen a color is lost else.
    pub plain: Option<Image>,
    /// What its colors are numbers of.
    pub space: Space,
}
impl Bits {
    pub fn print(&self) -> Option<Print> {
        Some(Print {
            stamp: self.held.as_ref()?.stamp().clone(),
            foreign: self.foreign,
            space: self.space,
        })
    }
}
/// `None` after it was closed or handed over.
struct Bitmap(Option<Bits>);
impl HostData for Bitmap {
    fn weigh(&self) -> usize {
        let held = self.0.as_ref().and_then(|b| b.held.as_ref());
        let plain = self.0.as_ref().and_then(|b| b.plain.as_ref());
        100 + held.map_or(0, |h| h.stamp().bytes()) + plain.map_or(0, |i| i.rgba.len())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
fn this<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut Bitmap> {
    if vm.host_data::<Bitmap>(c.this).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut::<Bitmap>(c.this).expect("just looked"))
}
fn side(vm: &mut Vm, c: &Call) -> Res<Value> {
    let b = this(vm, c)?.0.as_ref();
    Ok(Value::from_u32(b.map_or(0, |b| b.size[c.data as usize])))
}
pub static IMAGE_BITMAP: Interface = Interface {
    name: "ImageBitmap",
    attrs: &[ro("width", side).with(0), ro("height", side).with(1)],
    methods: &[op("close", 0, |vm, c| {
        this(vm, c)?.0 = None;
        Ok(Value::UNDEFINED)
    })],
    ..INTERFACE
};
/// The same function for windows and for workers.
pub static MAKE: &[Method] = &[op("createImageBitmap", 1, |vm, c| {
    promised(vm, |vm| make(vm, c))
})];

/// What a bitmap shows. `None` for anything else, and an empty one for a bitmap
/// that was closed.
pub fn bits(vm: &mut Vm, v: Value) -> Option<Option<Bits>> {
    vm.host_data::<Bitmap>(v).map(|b| b.0.clone())
}
/// Takes what a bitmap shows, which closes it. `None` for one that is closed.
pub fn take(vm: &mut Vm, v: Value) -> Option<Bits> {
    vm.host_data_mut::<Bitmap>(v)?.0.take()
}
pub fn object(vm: &mut Vm, b: Bits) -> Value {
    new_object(vm, &IMAGE_BITMAP, Bitmap(Some(b))).into()
}

pub static CLONER: Cloner = Cloner {
    pack: |vm, o| match bits(vm, o.into()) {
        None => Ok(None),
        Some(Some(b)) if !b.foreign => {
            let p: Packed = Rc::new(b);
            Ok(Some(p))
        }
        Some(_) => {
            let words = "The bitmap was closed, or something from another site is in it.";
            Err(dom_error(vm, "DataCloneError", words))
        }
    },
    unpack: |vm, p| {
        let b = p.downcast_ref::<Bits>().cloned();
        Ok(b.map(|b| object(vm, b)))
    },
};
/// What was handed over, to be told from what was copied.
struct Handed(Bits);
pub static MOVER: Mover = Mover {
    free: |vm, o| bits(vm, o.into()).map(|b| b.is_some()),
    pack: |vm, o| {
        let b = vm.host_data_mut::<Bitmap>(o.into());
        let b = b.and_then(|b| b.0.take()).expect("it was free");
        let p: Packed = Rc::new(Handed(b));
        Ok(p)
    },
    unpack: |vm, p| {
        let b = p.downcast_ref::<Handed>().map(|h| h.0.clone());
        Ok(b.map(|b| object(vm, b)))
    },
};

// ---- createImageBitmap ----

/// What it is made of, before anything is decoded or copied.
enum From {
    Node(NodeId),
    Bits(Bits),
    /// The points of an `ImageData` as they are now, and its size.
    Points(Vec<u8>, [u32; 2], Space),
    File(crate::blob::Bytes),
}
#[derive(Default)]
struct How {
    /// Left, top, width and height; the last two may be below 0.
    part: Option<[i32; 4]>,
    size: [Option<u32>; 2],
    turned: bool,
    rough: bool,
    /// No color is to be multiplied with how much is seen of it.
    plain: bool,
}
fn unusable<T>(vm: &mut Vm) -> Res<T> {
    let words = "There is no picture in this.";
    Err(dom_error(vm, "InvalidStateError", words))
}
fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    if (3..5).contains(&c.argc) {
        return Err(vm.type_error("A part of a picture is told by four numbers."));
    }
    let v = c.arg(vm, 0);
    let from = source(vm, v)?;
    let mut how = How::default();
    if c.argc >= 5 {
        let mut part = [0; 4];
        for (i, n) in part.iter_mut().enumerate() {
            let v = c.arg(vm, i + 1);
            *n = conv::long(vm, v)?;
        }
        how.part = Some(part);
    }
    let options = c.arg(vm, if c.argc >= 5 { 5 } else { 1 });
    options_of(vm, options, &mut how)?;
    if how.part.is_some_and(|p| p[2] == 0 || p[3] == 0) {
        let o = vm.range_error("A part of a picture has a width and a height.");
        return Err(o);
    }
    if how.size.contains(&Some(0)) {
        return unusable(vm);
    }
    let from = match from {
        Some(f) => f,
        None => return unusable(vm),
    };
    // Files are only looked at after the script is done, which is when it hears
    // of a broken one too.
    let made = shaped(vm, from, &how).map(|b| object(vm, b));
    vm.root(made.unwrap_or(Value::NULL));
    let p = vm.new_promise();
    let both = vm.new_array(vec![p.into(), made.unwrap_or(Value::NULL)]);
    let answer = |vm: &mut Vm, both: Value| {
        let all = conv::sequence(vm, both)?;
        let p = all[0].as_object().expect("a promise");
        if all[1].is_null() {
            let why = dom_error(vm, "InvalidStateError", "The picture cannot be read.");
            vm.reject_promise(p, why.value());
        } else {
            vm.resolve_promise(p, all[1]);
        }
        Ok(())
    };
    crate::task::queue(vm, answer, both.into());
    Ok(p.into())
}
/// `None` for something of the right kind that has nothing to show now.
fn source(vm: &mut Vm, v: Value) -> Res<Option<From>> {
    if let Some(b) = bits(vm, v) {
        return Ok(b.map(From::Bits));
    }
    if let Some(d) = vm.host_data::<ImageData>(v) {
        let (size, data, how) = ([d.width, d.height], d.data, d.numbers);
        let bytes = data.as_object().and_then(|o| vm.buffer_bytes(o));
        // Its buffer may have been handed over since.
        let all = size[0] as usize * size[1] as usize * how.bytes();
        let bytes = bytes.filter(|b| b.len() >= all).map(|b| how.whole(b));
        return Ok(bytes.map(|b| From::Points(b, size, how.space)));
    }
    if let Some(b) = crate::blob::contents(vm, v) {
        return Ok(Some(From::File(b.data)));
    }
    Ok(match super::draw::source(vm, v)? {
        super::draw::Source::Node(n) => {
            let size = super::draw::size_of(vm, n);
            size.is_some_and(|s| !s.contains(&0))
                .then_some(From::Node(n))
        }
        super::draw::Source::Bits(b) => Some(From::Bits(b)),
    })
}
fn options_of(vm: &mut Vm, options: Value, how: &mut How) -> Res<()> {
    let known: [(&str, &[&str]); 4] = [
        ("colorSpaceConversion", &["none", "default"]),
        ("imageOrientation", &["from-image", "none", "flipY"]),
        ("premultiplyAlpha", &["none", "premultiply", "default"]),
        ("resizeQuality", &["pixelated", "low", "medium", "high"]),
    ];
    for (name, all) in known {
        let Some(v) = conv::member(vm, options, name)? else {
            continue;
        };
        let t = vm.to_text(v)?;
        if !all.contains(&&*t) {
            return Err(vm.type_error(&format!("This is no value of {name}.")));
        }
        how.turned |= &*t == "flipY";
        // Only a texture can hold such colors.
        let is_plain = name == "premultiplyAlpha" && &*t == "none";
        how.plain |= is_plain && cfg!(feature = "gl");
        how.rough |= &*t == "pixelated";
    }
    for (i, name) in ["resizeWidth", "resizeHeight"].into_iter().enumerate() {
        if let Some(v) = conv::member(vm, options, name)? {
            how.size[i] = Some(conv::enforce(vm, v, 0.0, f64::from(u32::MAX))? as u32);
        }
    }
    Ok(())
}
/// So many points are more than any picture has.
const MOST_POINTS: u64 = 1 << 30;
/// `None` for a file that cannot be read, and for a size that nothing has.
fn shaped(vm: &mut Vm, from: From, how: &How) -> Option<Bits> {
    let size = match &from {
        From::Bits(b) => b.size,
        From::Points(_, size, _) => *size,
        From::Node(n) => super::draw::size_of(vm, *n)?,
        From::File(file) => match look(file.get()) {
            Look::Size(w, h) => [w, h],
            _ => return None,
        },
    };
    let all = size.map(|x| x as f32);
    let part = how.part.map(|p| p.map(|x| x as f32));
    let [x, y, w, h] = part.unwrap_or([0.0, 0.0, all[0], all[1]]);
    let part = [x.min(x + w), y.min(y + h), w.abs(), h.abs()];
    let own = [part[2], part[3]];
    // One that is told only one of them keeps its shape.
    let out = match how.size {
        [Some(w), Some(h)] => [w, h],
        [Some(w), None] => [w, (w as f32 * own[1] / own[0]).ceil() as u32],
        [None, Some(h)] => [(h as f32 * own[0] / own[1]).ceil() as u32, h],
        _ => own.map(|x| x as u32),
    };
    // Told such a size, no room will ever be enough.
    if u64::from(out[0]) * u64::from(out[1]) > MOST_POINTS {
        return None;
    }
    let scale = [out[0] as f32 / own[0], out[1] as f32 / own[1]];
    let (mut foreign, mut space, mut plain) = (false, Space::Srgb, None);
    let stamp = match from {
        From::Bits(b) => {
            (foreign, space, plain) = (b.foreign, b.space, b.plain);
            b.held.map(|h| h.stamp().clone())
        }
        From::Points(rgba, size, of) => {
            space = of;
            let rgba = rgba.into();
            let image = Image { size, rgba };
            let stamp = Stamp::new(&image, all).map(Arc::new);
            plain = Some(image);
            stamp
        }
        From::Node(n) => pixels::stamp(vm, n, scale).map(|p| {
            (foreign, space) = (p.foreign, p.space);
            p.stamp
        }),
        From::File(file) => {
            // No more of it is read than is kept.
            let need = [0, 1].map(|i| (all[i] * scale[i].min(1.0)).ceil() as u32);
            let image = pictures::of_file(vm, file.get(), Canvas::most(need))?;
            let stamp = Stamp::new(&image, all).map(Arc::new);
            plain = Some(image);
            stamp
        }
    };
    // One that is another size has to be made anew, and is multiplied then.
    let is_same = |i: &Image| how.plain && how.part.is_none() && out == size && i.size == size;
    let is_clear = |i: &Image| i.each() == Some(4) && i.rgba.chunks_exact(4).any(|p| p[3] < 255);
    let mut plain = plain.filter(|i| is_same(i) && is_clear(i));
    if let Some(i) = plain.as_mut().filter(|_| how.turned) {
        let line = i.size[0] as usize * 4;
        let lines = i.rgba.chunks_exact(line).rev().flatten();
        i.rgba = lines.copied().collect::<Vec<u8>>().into();
    }
    let blank = Bits {
        size: out,
        held: None,
        foreign,
        plain: None,
        space,
    };
    let Some(stamp) = stamp else {
        return Some(blank);
    };
    let left = pixels::left(vm);
    let as_it_is = how.part.is_none() && out == size && !how.turned;
    let stamp = match as_it_is && stamp.bytes() <= left.min(canvas::MOST_BYTES) {
        true => stamp,
        false => {
            let Some(mut c) = Canvas::within(out, left) else {
                return Some(blank);
            };
            let to = [0.0, 0.0, out[0] as f32, out[1] as f32];
            if let Some((part, to)) = super::draw::within(part, to, all) {
                let place = match how.turned {
                    true => Transform::from_row(1.0, 0.0, 0.0, -1.0, 0.0, out[1] as f32),
                    false => Transform::identity(),
                };
                let look = canvas::Look {
                    ink: Ink::Color(Color([0, 0, 0, 255])),
                    alpha: 1.0,
                    place: place.post_concat(c.base()),
                    blend: BlendMode::SourceOver,
                    cut: None,
                    shadow: None,
                    smooth: !how.rough,
                    filter: None,
                };
                c.draw(What::Stamp(stamp, part, to), look);
            }
            Arc::new(c.into_stamp())
        }
    };
    let more = plain.as_ref().map_or(0, |i| i.rgba.len());
    page(vm).charge(stamp.bytes() + more);
    let held = Some(pixels::hold(vm, stamp));
    Some(Bits {
        held,
        plain,
        ..blank
    })
}

// ---- A canvas that shows bitmaps and nothing else ----

/// The canvas it belongs to, and the element behind that.
struct Shower(Value, NodeId);
impl HostData for Shower {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut kobo_js::Marker) {
        m.value(self.0);
    }
}
pub static RENDERER: Interface = Interface {
    name: "ImageBitmapRenderingContext",
    attrs: &[ro("canvas", |vm, c| match vm.host_data::<Shower>(c.this) {
        Some(s) => Ok(s.0),
        None => illegal_this(vm),
    })],
    methods: &[op("transferFromImageBitmap", 1, |vm, c| {
        let Some(n) = vm.host_data::<Shower>(c.this).map(|s| s.1) else {
            return illegal_this(vm);
        };
        need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        if v.is_null() || v.is_undefined() {
            pixels::replace(vm, n, None);
            return Ok(Value::UNDEFINED);
        }
        if bits(vm, v).is_none() {
            return Err(vm.type_error("This is not a bitmap."));
        }
        let Some(b) = take(vm, v) else {
            let words = "The bitmap was closed or handed over.";
            return Err(dom_error(vm, "InvalidStateError", words));
        };
        let print = b.print().map(|p| (p, b.size));
        pixels::replace(vm, n, print);
        Ok(Value::UNDEFINED)
    })],
    ..INTERFACE
};
pub fn renderer(vm: &mut Vm, canvas: Value, n: NodeId) -> Value {
    new_object(vm, &RENDERER, Shower(canvas, n)).into()
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::Offline;

    fn page_with(code: &str) -> LivePage {
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/", Options::default(), net);
        p.read("<canvas id=c width=4 height=2></canvas>");
        p.end();
        let start = "var x = c.getContext('2d'), out = [];
            x.fillStyle = 'red'; x.fillRect(0, 0, 2, 2); x.fillStyle = 'lime'; x.fillRect(2, 0, 2, 1);
            function points(from) {
                const d = new OffscreenCanvas(from.width, from.height);
                const x = d.getContext('2d');
                x.drawImage(from, 0, 0);
                const all = x.getImageData(0, 0, d.width, d.height).data;
                let out = '';
                for (let i = 0; i < all.length; i += 4) {
                    out += all[i + 3] < 9 ? '.' : all[i] > 99 ? 'r' : all[i + 1] > 99 ? 'g' : '#';
                }
                return out;
            }
            ";
        p.eval(start).expect("it runs");
        p.eval(&format!(
            "(async () => {{ {code} }})().catch(e => out.push('failed ' + e))"
        ))
        .expect("it runs");
        p.run(std::time::Duration::from_secs(5));
        p
    }
    #[track_caller]
    fn says(code: &str, wanted: &str) {
        assert_eq!(page_with(code).eval("out.join()").as_deref(), Ok(wanted));
    }

    #[test]
    fn a_bitmap_shows_what_a_canvas_did_when_it_was_made() {
        says(
            "const b = await createImageBitmap(c); x.clearRect(0, 0, 4, 2);
            out.push(b.width, b.height, points(b)); b.close(); out.push(b.width);
            try { points({ width: 1, height: 1, __proto__: b }) } catch (e) { out.push(e.name) }
            try { x.drawImage(b, 0, 0) } catch (e) { out.push(e.name) }",
            "4,2,rrggrr..,0,TypeError,InvalidStateError",
        );
    }
    #[test]
    fn a_bitmap_is_cut_turned_and_made_smaller_as_it_was_told() {
        says(
            "const all = [[1, 0, 2, 2], [3, 2, -2, -1], [-1, 0, 2, 1]];
            for (const a of all) out.push(points(await createImageBitmap(c, ...a)));
            out.push(points(await createImageBitmap(c, { imageOrientation: 'flipY' })));
            const s = await createImageBitmap(c, { resizeWidth: 2 });
            out.push(s.width + 'x' + s.height);",
            "rgr.,r.,.r,rr..rrgg,2x1",
        );
    }
    #[test]
    fn what_is_no_picture_is_refused_with_a_promise() {
        says(
            "const all = [[{}], [new Blob()], [c, 0, 0], [c, 0, 0, 0, 1], [c, { resizeWidth: 0 }],
                [c, { resizeQuality: 'best' }], [new Image()], [new OffscreenCanvas(0, 1)]];
            for (const a of all) await createImageBitmap(...a).catch(e => out.push(e.name));",
            "TypeError,InvalidStateError,TypeError,RangeError,InvalidStateError,TypeError,\
            InvalidStateError,InvalidStateError",
        );
    }
    #[test]
    fn a_bitmap_can_be_copied_and_handed_over() {
        says(
            "const b = await createImageBitmap(new ImageData(new Uint8ClampedArray([255, 0, 0, 255]), 1));
            const copy = structuredClone([b])[0];
            const moved = structuredClone(b, { transfer: [b] });
            out.push(points(copy), points(moved), b.width);
            try { structuredClone(b) } catch (e) { out.push(e.name) }",
            "r,r,0,DataCloneError",
        );
    }
    #[test]
    fn bitmaps_that_are_let_go_make_room_for_others() {
        says(
            "const all = [], from = new ImageData(1000, 700);
            for (let i = 0; i < 20; i++) all.push(await createImageBitmap(from));
            out.push(all.length, all[19].width);
            all.forEach(b => b.close());
            const d = new OffscreenCanvas(800, 800), y = d.getContext('2d');
            y.fillRect(0, 0, 800, 800); out.push(y.getImageData(5, 5, 1, 1).data[3]);",
            "20,1000,255",
        );
    }
}
