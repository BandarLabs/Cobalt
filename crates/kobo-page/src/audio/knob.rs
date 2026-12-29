//! `AudioParam`: a value of a node that a script sets, now or for later.

use super::param::{Param, Refused, What};
use super::{bad_state, buffer, frame_of, graph_of, not_supported};
use crate::conv;
use crate::idl::{illegal_this, need, new_object, op, ro, rw, Interface, INTERFACE};
use crate::streams::host_data;
use kobo_js::{Call, Obj, Res, Value, Vm};

pub(super) struct Knob {
    pub ctx: u32,
    pub node: u32,
    pub index: usize,
    /// The object of its node, or of its context where that is all there is.
    /// Without it nothing would be left to change.
    pub owner: Obj,
}
host_data!(Knob, |k, m| {
    m.object(k.owner);
});

pub(super) static PARAM: Interface = Interface {
    name: "AudioParam",
    attrs: &[
        rw("value", get_value, set_value),
        rw("automationRate", get_rate, set_rate),
        ro("defaultValue", |vm, c| limit(vm, c, |p| p.spec.default)),
        ro("minValue", |vm, c| limit(vm, c, |p| p.spec.min)),
        ro("maxValue", |vm, c| limit(vm, c, |p| p.spec.max)),
    ],
    methods: &[
        op("setValueAtTime", 2, |vm, c| {
            let (v, t) = two(vm, c)?;
            let t = time(vm, t)?;
            add(vm, c, t, What::Set(v as f32))
        }),
        op("linearRampToValueAtTime", 2, |vm, c| {
            let (v, t) = two(vm, c)?;
            let t = time(vm, t)?;
            add(vm, c, t, What::Line(v as f32))
        }),
        op("exponentialRampToValueAtTime", 2, |vm, c| {
            let (v, t) = two(vm, c)?;
            if v == 0.0 {
                return Err(vm.range_error("Such a curve never reaches zero."));
            }
            let t = time(vm, t)?;
            add(vm, c, t, What::Exp(v as f32))
        }),
        op("setTargetAtTime", 3, |vm, c| {
            let (v, t) = two(vm, c)?;
            let constant = c.arg(vm, 2);
            let constant = conv::float(vm, constant)?;
            let t = time(vm, t)?;
            if constant < 0.0 {
                return Err(vm.range_error("The time constant is negative."));
            }
            add(vm, c, t, What::Target(v as f32, constant))
        }),
        op("setValueCurveAtTime", 3, set_curve),
        op("cancelScheduledValues", 1, |vm, c| {
            let (k, t) = cancel_time(vm, c)?;
            param(vm, &k)?.cancel(t);
            Ok(c.this)
        }),
        op("cancelAndHoldAtTime", 1, |vm, c| {
            let (k, t) = cancel_time(vm, c)?;
            let now = now(vm, &k)?;
            param(vm, &k)?.hold(t.max(now), now);
            Ok(c.this)
        }),
    ],
    ..INTERFACE
};
pub(super) static ALL: &[&Interface] = &[&PARAM];

pub(super) fn object(vm: &mut Vm, k: Knob) -> Obj {
    new_object(vm, &PARAM, k)
}
pub(super) fn known(vm: &Vm, v: Value) -> Option<Knob> {
    let k = vm.host_data::<Knob>(v)?;
    Some(Knob { ..*k })
}
fn this(vm: &mut Vm, c: &Call) -> Res<Knob> {
    match known(vm, c.this) {
        Some(k) => Ok(k),
        None => illegal_this(vm),
    }
}
fn param<'a>(vm: &'a mut Vm, k: &Knob) -> Res<&'a mut Param> {
    let there = graph_of(vm, k.ctx)?
        .node(k.node)
        .is_some_and(|n| k.index < n.params.len());
    if !there {
        return Err(bad_state(vm, "The node is gone."));
    }
    let n = graph_of(vm, k.ctx)?.node_mut(k.node);
    Ok(&mut n.expect("looked for just now").params[k.index])
}
fn now(vm: &mut Vm, k: &Knob) -> Res<f64> {
    let frame = frame_of(vm, k.ctx)?;
    Ok(frame as f64 / super::ctx(vm, k.ctx)?.rate)
}
fn refused(vm: &mut Vm, r: Result<(), Refused>) -> Res<()> {
    r.map_err(|e| match e {
        Refused::Overlap => not_supported(vm, "A curve has that time for itself."),
        Refused::TooMany => vm.range_error("Too much has been planned already."),
    })
}
fn limit(vm: &mut Vm, c: &Call, of: fn(&Param) -> f32) -> Res<Value> {
    let k = this(vm, c)?;
    param(vm, &k).map(|p| Value::num(of(p).into()))
}
fn get_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let k = this(vm, c)?;
    let frame = frame_of(vm, k.ctx)?;
    let ctx = super::ctx(vm, k.ctx)?;
    let (block, rate, was) = (ctx.block, ctx.rate, ctx.live.changed);
    let v = param(vm, &k)?.shown(frame, block, rate);
    // Looking at it changes nothing.
    super::ctx(vm, k.ctx)?.live.changed = was;
    Ok(Value::num(v.into()))
}
fn set_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let k = this(vm, c)?;
    let v = c.arg(vm, 0);
    let v = conv::float(vm, v)?;
    write(vm, &k, v as f32)?;
    Ok(Value::UNDEFINED)
}
pub(super) fn write(vm: &mut Vm, k: &Knob, v: f32) -> Res<()> {
    let frame = frame_of(vm, k.ctx)?;
    let rate = super::ctx(vm, k.ctx)?.rate;
    let r = param(vm, k)?.write(v, frame, rate);
    refused(vm, r)
}
const HOW_OFTEN: [&str; 2] = ["a-rate", "k-rate"];
fn get_rate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let k = this(vm, c)?;
    let fine = param(vm, &k)?.fine;
    Ok(vm.new_str(HOW_OFTEN[usize::from(!fine)]))
}
fn set_rate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let k = this(vm, c)?;
    let v = c.arg(vm, 0);
    let Some(i) = super::word(vm, v, &HOW_OFTEN)? else {
        return Ok(Value::UNDEFINED);
    };
    let p = param(vm, &k)?;
    if p.spec.fixed && p.fine != (i == 0) {
        let why = "How often this one is looked at cannot be changed.";
        return Err(bad_state(vm, why));
    }
    p.fine = i == 0;
    Ok(Value::UNDEFINED)
}
/// The first two arguments: a value and a time.
fn two(vm: &mut Vm, c: &Call) -> Res<(f64, f64)> {
    this(vm, c)?;
    need(vm, c, 2)?;
    let (v, t) = (c.arg(vm, 0), c.arg(vm, 1));
    let v = conv::float(vm, v)?;
    Ok((v, conv::double(vm, t)?))
}
pub(super) fn time(vm: &mut Vm, t: f64) -> Res<f64> {
    if t < 0.0 {
        return Err(vm.range_error("The time is negative."));
    }
    Ok(t)
}
fn cancel_time(vm: &mut Vm, c: &Call) -> Res<(Knob, f64)> {
    let k = this(vm, c)?;
    need(vm, c, 1)?;
    let t = c.arg(vm, 0);
    let t = conv::double(vm, t)?;
    Ok((k, time(vm, t)?))
}
fn add(vm: &mut Vm, c: &Call, t: f64, what: What) -> Res<Value> {
    let k = this(vm, c)?;
    let frame = frame_of(vm, k.ctx)?;
    let rate = super::ctx(vm, k.ctx)?.rate;
    // What was to be some time ago is to be now.
    let t = t.max(frame as f64 / rate);
    let r = param(vm, &k)?.add(t, what, frame, rate);
    refused(vm, r)?;
    Ok(c.this)
}
fn set_curve(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    need(vm, c, 3)?;
    let (points, t, long) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let points = numbers(vm, points)?;
    let t = conv::double(vm, t)?;
    let long = conv::double(vm, long)?;
    if points.len() < 2 {
        return Err(bad_state(vm, "A curve needs two points."));
    }
    let t = time(vm, t)?;
    if long <= 0.0 {
        return Err(vm.range_error("The curve takes no time."));
    }
    let curve = What::Curve {
        points: points.into(),
        long,
        held: None,
    };
    add(vm, c, t, curve)
}
/// `sequence<float>`
pub(super) fn numbers(vm: &mut Vm, v: Value) -> Res<Vec<f32>> {
    // By far the most are arrays of just that, which need no conversion.
    let plain = v.as_object().and_then(|o| buffer::floats(vm, o));
    if let Some(all) = plain.map(Iterator::collect::<Vec<f32>>) {
        if all.iter().all(|v| v.is_finite()) {
            return Ok(all);
        }
        return Err(vm.type_error("One of the numbers is not finite."));
    }
    let mut all = Vec::new();
    conv::each(vm, v, |vm, v| {
        all.push(conv::float(vm, v)? as f32);
        Ok(())
    })?;
    Ok(all)
}
