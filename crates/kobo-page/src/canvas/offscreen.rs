//! `OffscreenCanvas`: a canvas without a place on the page, or one whose
//! drawing was handed to another script, mostly that of a worker.
//!
//! Each has an element behind it, which has its size and its pixels. For one
//! that was handed over that is the element on the page, so that what a worker
//! draws is seen without being carried anywhere.

use super::{bitmap, pixels, Context, OFF_CONTEXT};
use crate::blob::new_blob;
use crate::cloning::{Mover, Packed};
use crate::conv;
use crate::error::dom_error;
use crate::event::EVENT_TARGET;
use crate::handler::on;
use crate::idl::{
    construct, illegal_this, need, new_object, op, promised, rw, Interface, INTERFACE,
};
use crate::page::{page, wrap};
use kobo_dom::{LocalName, NodeId, Text};
use kobo_js::data::HostData;
use kobo_js::heap::Marker;
use kobo_js::shape::attr;
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;
use std::rc::Rc;

pub struct Offscreen {
    /// `None` after it was handed over.
    node: Option<NodeId>,
    element: Value,
    /// Undefined before anything asked for it.
    context: Value,
    /// Whether its element is one of the page.
    of_page: bool,
}
impl HostData for Offscreen {
    fn weigh(&self) -> usize {
        400
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.element);
        m.value(self.context);
    }
}
fn this<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut Offscreen> {
    if vm.host_data::<Offscreen>(c.this).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut::<Offscreen>(c.this).expect("just looked"))
}
fn gone<T>(vm: &mut Vm) -> Res<T> {
    let words = "The canvas was handed over.";
    Err(dom_error(vm, "InvalidStateError", words))
}
/// The element behind one that was not handed over.
fn node(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    match this(vm, c)?.node {
        Some(n) => Ok(n),
        None => gone(vm),
    }
}
/// The element of a value that is an `OffscreenCanvas`, `None` inside for one
/// that was handed over.
pub fn element(vm: &mut Vm, v: Value) -> Option<Option<NodeId>> {
    vm.host_data::<Offscreen>(v).map(|o| o.node)
}
pub fn context_of(vm: &mut Vm, v: Value) -> Option<Value> {
    vm.host_data::<Offscreen>(v).map(|o| o.context)
}

const SIDES: [&str; 2] = ["width", "height"];
fn size(vm: &mut Vm, v: Value) -> Res<u32> {
    // More than an element can say is as good as nothing to draw on.
    let most = 9_007_199_254_740_991.0;
    Ok(conv::enforce(vm, v, 0.0, most)?.min(f64::from(i32::MAX)) as u32)
}
fn side(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c)?.node;
    let size = n.map_or([0; 2], |n| pixels::size(page(vm), n));
    Ok(Value::from_u32(size[c.data as usize]))
}
fn set_side(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let v = c.arg(vm, 0);
    let x = size(vm, v)?;
    if let Some(n) = this(vm, c)?.node {
        let name = LocalName::from(SIDES[c.data as usize]);
        page(vm).dom.set_attr(n, name, Text::from(x.to_string()));
        crate::changes::settle(vm)?;
    }
    Ok(Value::UNDEFINED)
}
/// A new element that is nowhere on the page.
fn hidden(vm: &mut Vm, size: [u32; 2]) -> Res<Offscreen> {
    let p = page(vm);
    let doc = p.doc();
    let n = p.dom.make_element(doc, kobo_dom::tree::html_name("canvas"));
    for (name, x) in SIDES.into_iter().zip(size) {
        p.dom
            .set_attr(n, LocalName::from(name), Text::from(x.to_string()));
    }
    let element = wrap(vm, n);
    crate::changes::settle(vm)?;
    Ok(Offscreen {
        node: Some(n),
        element,
        context: Value::UNDEFINED,
        of_page: false,
    })
}
/// Has the element know who draws on it now.
fn bind(vm: &mut Vm, v: Value) -> Res<()> {
    let element = vm.host_data::<Offscreen>(v).map(|o| o.element);
    let slot = page(vm).slots.context;
    let Some(e) = element.and_then(|e| e.as_object()) else {
        return Ok(());
    };
    if vm.own_data(e, slot).is_some() {
        return vm.set(e, slot, v);
    }
    vm.put_new(e, slot, v, attr::HIDDEN);
    Ok(())
}

pub static OFFSCREEN: Interface = Interface {
    name: "OffscreenCanvas",
    parent: Some(&EVENT_TARGET),
    make: Some((2, |vm, c| {
        need(vm, c, 2)?;
        let mut sides = [0; 2];
        for (i, x) in sides.iter_mut().enumerate() {
            let v = c.arg(vm, i);
            *x = size(vm, v)?;
        }
        let data = hidden(vm, sides)?;
        let v = construct(vm, c, &OFFSCREEN, data)?;
        vm.root(v);
        bind(vm, v)?;
        Ok(v)
    })),
    attrs: &[
        rw("width", side, set_side).with(0),
        rw("height", side, set_side).with(1),
        on("oncontextlost"),
        on("oncontextrestored"),
    ],
    methods: &[
        op("getContext", 1, |vm, c| {
            this(vm, c)?;
            need(vm, c, 1)?;
            let v = c.arg(vm, 0);
            match &*vm.to_text(v)? {
                "2d" => {}
                #[cfg(feature = "gl")]
                kind @ ("webgl" | "webgl2") => {
                    let (n, two, how) = (node(vm, c)?, kind == "webgl2", c.arg(vm, 1));
                    if !this(vm, c)?.context.is_undefined() && !crate::webgl::is_here(vm, n) {
                        return Ok(Value::NULL);
                    }
                    let v = crate::webgl::context(vm, c.this, n, two, how)?;
                    if v.is_object() {
                        this(vm, c)?.context = v;
                    }
                    return Ok(v);
                }
                #[cfg(not(feature = "gl"))]
                "webgl" | "webgl2" => {
                    node(vm, c)?;
                    return Ok(Value::NULL);
                }
                "bitmaprenderer" | "webgpu" => {
                    node(vm, c)?;
                    return Ok(Value::NULL);
                }
                _ => return Err(vm.type_error("This is no kind of context.")),
            }
            let n = node(vm, c)?;
            let known = this(vm, c)?.context;
            #[cfg(feature = "gl")]
            if crate::webgl::is_here(vm, n) {
                return Ok(Value::NULL);
            }
            if !known.is_undefined() {
                return Ok(known);
            }
            let data = Context::new(c.this, n);
            let v: Value = new_object(vm, &OFF_CONTEXT, data).into();
            this(vm, c)?.context = v;
            Ok(v)
        }),
        op("transferToImageBitmap", 0, |vm, c| {
            let n = node(vm, c)?;
            if this(vm, c)?.context.is_undefined() {
                let words = "Nothing was asked to draw here.";
                return Err(dom_error(vm, "InvalidStateError", words));
            }
            let size = pixels::size(page(vm), n);
            let foreign = pixels::is_foreign(vm, n);
            let held = pixels::take(vm, n);
            let b = bitmap::Bits {
                size,
                held,
                foreign,
                plain: None,
            };
            Ok(bitmap::object(vm, b))
        }),
        op("convertToBlob", 0, |vm, c| {
            promised(vm, |vm| {
                let n = node(vm, c)?;
                let how = c.arg(vm, 0);
                let mut of = |name| Ok(conv::member(vm, how, name)?.unwrap_or(Value::UNDEFINED));
                let (kind, quality) = (of("type")?, of("quality")?);
                let Some((file, kind)) = super::file(vm, n, kind, quality)? else {
                    let words = "The canvas has no pixels.";
                    return Err(dom_error(vm, "IndexSizeError", words));
                };
                let b = new_blob(vm, file, kind.into());
                vm.root(b.into());
                let p = vm.new_promise();
                let both = vm.new_array(vec![p.into(), b.into()]).into();
                let answer = |vm: &mut Vm, both: Value| {
                    let all = conv::sequence(vm, both)?;
                    vm.resolve_promise(all[0].as_object().expect("a promise"), all[1]);
                    Ok(())
                };
                crate::task::queue(vm, answer, both);
                Ok(p.into())
            })
        }),
    ],
    ..INTERFACE
};
/// `transferControlToOffscreen`
pub fn hand_over(vm: &mut Vm, element: Value) -> Res<Value> {
    let n = conv::node(vm, element)?;
    let slot = page(vm).slots.context;
    let o = element.as_object().expect("an element");
    if vm.own_data(o, slot).is_some() {
        let words = "Something draws on this canvas already.";
        return Err(dom_error(vm, "InvalidStateError", words));
    }
    let data = Offscreen {
        node: Some(n),
        element,
        context: Value::UNDEFINED,
        of_page: true,
    };
    let v = new_object(vm, &OFFSCREEN, data).into();
    vm.root(v);
    bind(vm, v)?;
    Ok(v)
}

enum Handed {
    /// One that nobody has drawn on, by its size.
    Blank([u32; 2]),
    /// An element of the page, which stays alive on the way.
    OfPage(NodeId),
}
pub static MOVER: Mover = Mover {
    free: |vm, o| element(vm, o.into()).map(|n| n.is_some()),
    pack: |vm, o| {
        let Some(d) = vm.host_data::<Offscreen>(o.into()) else {
            return illegal_this(vm);
        };
        if !d.context.is_undefined() {
            let words = "Something draws on this canvas already.";
            return Err(dom_error(vm, "InvalidStateError", words));
        }
        let (n, of_page) = (d.node.expect("it was free"), d.of_page);
        let handed = match of_page {
            true => Handed::OfPage(n),
            false => Handed::Blank(pixels::size(page(vm), n)),
        };
        if of_page {
            pixels::on_its_way(vm, n, true);
        }
        if let Some(d) = vm.host_data_mut::<Offscreen>(o.into()) {
            (d.node, d.element) = (None, Value::UNDEFINED);
        }
        let p: Packed = Rc::new(handed);
        Ok(p)
    },
    unpack: |vm, p| {
        let Some(handed) = p.downcast_ref::<Handed>() else {
            return Ok(None);
        };
        // Such a worker may belong to other pages, whose canvases it cannot
        // draw on.
        if crate::workers::is_shared(vm) {
            let words = "A canvas stays with those who share memory.";
            return Err(dom_error(vm, "DataCloneError", words));
        }
        let data = match *handed {
            Handed::Blank(size) => hidden(vm, size)?,
            Handed::OfPage(n) => {
                let element = wrap(vm, n);
                pixels::on_its_way(vm, n, false);
                Offscreen {
                    node: Some(n),
                    element,
                    context: Value::UNDEFINED,
                    of_page: true,
                }
            }
        };
        let v = new_object(vm, &OFFSCREEN, data).into();
        vm.root(v);
        bind(vm, v)?;
        Ok(Some(v))
    },
};

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::Offline;

    fn page_with(code: &str) -> LivePage {
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/", Options::default(), net);
        p.read("<canvas id=c width=4 height=2></canvas>");
        p.end();
        p.eval(&format!(
            "var out = []; (async () => {{ {code} }})().catch(e => out.push('failed ' + e))"
        ))
        .expect("it runs");
        p.run(std::time::Duration::from_secs(5));
        p
    }

    #[test]
    fn a_canvas_without_a_place_is_drawn_on_like_any_other() {
        let code = "const d = new OffscreenCanvas(3, 2), x = d.getContext('2d');
            out.push(x.canvas === d, x === d.getContext('2d'), x.constructor.name, d.getContext('webgl'));
            x.fillRect(0, 0, 3, 2); d.width = 5;
            out.push(d.width, d.height, x.getImageData(0, 0, 1, 1).data[3]);
            x.fillRect(0, 0, 3, 2);
            const b = d.transferToImageBitmap();
            out.push(b.width, x.getImageData(0, 0, 1, 1).data[3]);
            const f = await d.convertToBlob(); out.push(f.type);
            const back = await createImageBitmap(d); out.push(back.width);
            c.getContext('2d').drawImage(b, 0, 0);
            out.push([...c.getContext('2d').getImageData(2, 0, 2, 1).data].join('.'));
            try { new OffscreenCanvas(-1, 1) } catch (e) { out.push(e.name) }";
        let mut p = page_with(code);
        assert_eq!(
            p.eval("out.join()").as_deref(),
            Ok("true,true,OffscreenCanvasRenderingContext2D,,5,2,0,5,0,image/png,5,0.0.0.255.0.0.0.0,TypeError")
        );
    }
    #[test]
    fn a_worker_draws_on_a_canvas_of_the_page_that_was_handed_to_it() {
        let code = "const text = `onmessage = async e => {
                const x = e.data.getContext('2d'); x.fillStyle = 'lime'; x.fillRect(0, 0, 1, 1);
                const b = await createImageBitmap(new ImageData(2, 1));
                const names = [typeof HTMLCanvasElement, typeof CanvasRenderingContext2D, typeof Path2D];
                postMessage([b, names.join()], [b]);
            }`;
            const w = new Worker(URL.createObjectURL(new Blob([text])));
            const o = c.transferControlToOffscreen();
            try { c.getContext('2d') } catch (e) { out.push(e.name) }
            try { c.transferControlToOffscreen() } catch (e) { out.push(e.name) }
            w.postMessage(o, [o]); out.push(o.width);
            const got = await new Promise(r => w.onmessage = e => r(e.data));
            out.push(got[0].width, got[1]);
            const b = await createImageBitmap(c), d = new OffscreenCanvas(4, 2), x = d.getContext('2d');
            x.drawImage(b, 0, 0); out.push([...x.getImageData(0, 0, 1, 1).data].join('.'));
            try { structuredClone(d, { transfer: [d] }) } catch (e) { out.push(e.name) }
            try { structuredClone(d) } catch (e) { out.push(e.name) }";
        let mut p = page_with(code);
        assert_eq!(
            p.eval("out.join()").as_deref(),
            Ok("InvalidStateError,InvalidStateError,0,2,undefined,undefined,function,0.255.0.255,InvalidStateError,DataCloneError")
        );
    }
}
