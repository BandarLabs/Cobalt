//! `Origin`: where a page or a message is from, as an object to compare.

use crate::idl::{need, op, plain_data, ro, Interface, INTERFACE};
use crate::page::page;
use crate::url::{Host, Url};
use kobo_dom::{local_name, ns};
use kobo_js::{Call, Res, Value, Vm};
use std::rc::Rc;

/// An origin that is not written as an address is the same as no other, so it
/// is known by the place it has in memory.
#[derive(Clone)]
enum Origin {
    Opaque(Rc<()>),
    /// That of a page or worker without an address of its own, which is the
    /// same each time one asks.
    Page(u64),
    Known(Rc<Url>),
}
plain_data!(Origin);

pub static ORIGIN: Interface = Interface {
    name: "Origin",
    make: Some((0, |vm, c| {
        crate::idl::construct(vm, c, &ORIGIN, Origin::Opaque(Rc::new(())))
    })),
    attrs: &[ro("opaque", |vm, c| {
        Ok(Value::bool(matches!(
            this(vm, c)?,
            Origin::Opaque(_) | Origin::Page(_)
        )))
    })],
    methods: &[
        op("isSameOrigin", 1, compare).with(0),
        op("isSameSite", 1, compare).with(1),
    ],
    statics: &[op("from", 1, from)],
    ..INTERFACE
};

fn this(vm: &mut Vm, c: &Call) -> Res<Origin> {
    match vm.host_data::<Origin>(c.this) {
        Some(o) => Ok(o.clone()),
        None => crate::idl::illegal_this(vm),
    }
}
fn of_url(url: &Url) -> Origin {
    match &*url.origin() {
        "null" => Origin::Opaque(Rc::new(())),
        o => match Url::parse(o, None) {
            Some(u) => Origin::Known(Rc::new(u)),
            None => Origin::Opaque(Rc::new(())),
        },
    }
}

fn from(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let found = match v.as_object() {
        Some(_) => of_object(vm, v)?,
        None if v.is_string() => {
            let s = vm.to_text(v)?;
            Url::parse(&s, None).map(|u| of_url(&u))
        }
        None => None,
    };
    match found {
        Some(o) => Ok(crate::idl::new_object(vm, &ORIGIN, o).into()),
        None => Err(vm.type_error("The value has no origin.")),
    }
}
fn of_object(vm: &mut Vm, v: Value) -> Res<Option<Origin>> {
    if let Some(o) = vm.host_data::<Origin>(v) {
        return Ok(Some(o.clone()));
    }
    if let Some(r) = crate::windows::realm_behind(vm, v) {
        let own = vm.realm();
        if !crate::windows::may_look(page(vm), own, r) {
            return Ok(None);
        }
        if let Some(crate::windows::Origin::Opaque(n)) = page(vm).origin_of(r) {
            return Ok(Some(Origin::Page(u64::from(*n))));
        }
        let url = vm.in_realm(r, crate::windows::address);
        return Ok(Url::parse(&url, None).map(|u| of_url(&u)));
    }
    let key = vm.intern("origin");
    let number = vm.intern(crate::messaging::NUMBER);
    if let Some(e) = vm.host_data::<crate::event::Event>(v) {
        // One that a script made only says where it is from.
        let find = |key| {
            let mut all = e.fields.iter();
            all.find(|f| e.trusted && f.0 == key).map(|f| f.1)
        };
        let (v, number) = (find(key), find(number));
        if let Some(n) = number.and_then(|v| v.as_num()) {
            return Ok(Some(Origin::Page(n as u64)));
        }
        let s = match v {
            Some(v) => vm.to_text(v)?,
            None => return Ok(None),
        };
        return Ok(match &*s {
            "" => None,
            "null" => Some(Origin::Opaque(Rc::new(()))),
            s => Url::parse(s, None).map(|u| of_url(&u)),
        });
    }
    if crate::url_class::is_url(vm, v) {
        let href = vm.to_text(v)?;
        return Ok(Url::parse(&href, None).map(|u| of_url(&u)));
    }
    let Some(n) = crate::conv::as_node(vm, v) else {
        return Ok(None);
    };
    let dom = &page(vm).dom;
    let link = dom
        .element(n)
        .filter(|e| matches!(&*e.name.local, "a" | "area"));
    let href = link.and_then(|_| {
        let plain = dom.attr(n, &local_name!("href"));
        plain.or_else(|| dom.attr_ns(n, &ns!(xlink), &local_name!("href")))
    });
    let Some(href) = href else {
        return Ok(None);
    };
    let href = href.to_str();
    let doc = dom.node(n).doc;
    let base = crate::document::base_url(vm, doc);
    let url = crate::url::resolve(&base, &href).and_then(|u| Url::parse(&u, None));
    Ok(url.map(|u| of_url(&u)))
}

/// The part of a host that one owner has. Which endings are shared between
/// owners is a long list that changes; this takes the last two labels, or
/// three where a country has a short second level, as in `co.uk`.
fn site(host: &str) -> &str {
    let mut ends = host.rmatch_indices('.').map(|x| x.0);
    let (Some(a), Some(b)) = (ends.next(), ends.next()) else {
        return host;
    };
    let country = host.len() - a == 3 && a - b <= 4;
    match (country, ends.next()) {
        (true, Some(c)) => &host[c + 1..],
        (true, None) => host,
        (false, _) => &host[b + 1..],
    }
}
fn compare(vm: &mut Vm, c: &Call) -> Res<Value> {
    let a = this(vm, c)?;
    need(vm, c, 1)?;
    let b = c.arg(vm, 0);
    let Some(b) = vm.host_data::<Origin>(b).cloned() else {
        return Err(vm.type_error("The value is not of type 'Origin'."));
    };
    Ok(Value::bool(match (&a, &b) {
        (Origin::Opaque(a), Origin::Opaque(b)) => Rc::ptr_eq(a, b),
        (Origin::Page(a), Origin::Page(b)) => a == b,
        (Origin::Known(a), Origin::Known(b)) if c.data == 0 => a.origin() == b.origin(),
        (Origin::Known(a), Origin::Known(b)) => {
            a.scheme == b.scheme
                && match (&a.host, &b.host) {
                    (Some(Host::Domain(a)), Some(Host::Domain(b))) => site(a) == site(b),
                    (a, b) => a == b,
                }
        }
        _ => false,
    }))
}

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &ORIGIN);
}

#[cfg(test)]
mod tests {
    use super::site;

    #[test]
    fn a_site_is_what_one_owner_has() {
        assert_eq!(site("a.b.example"), "b.example");
        assert_eq!(site("example"), "example");
        assert_eq!(site("a.shop.co.uk"), "shop.co.uk");
        assert_eq!(site("shop.co.uk"), "shop.co.uk");
    }
}
