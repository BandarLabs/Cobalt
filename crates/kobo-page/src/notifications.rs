//! `Notification`. Nothing of a page is shown outside of it here, so whoever
//! asks for permission is told that it is denied, and each notification fails
//! right away, as it does wherever a person has said no. Pages ask that first
//! and go on without.

use crate::conv;
use crate::event::{fire, Target, EVENT_TARGET, QUIET};
use crate::handler::on;
use crate::idl::{construct, illegal_this, members, need, op, promised, ro, Interface, INTERFACE};
use crate::streams::{host_data, resolved};
use kobo_dom::Text;
use kobo_js::{Call, Res, Value, Vm};

struct Notification {
    title: Text,
    dir: &'static str,
    /// The attributes that are text, in the order of [`TEXTS`].
    texts: [Text; 7],
    timestamp: f64,
    renotify: bool,
    silent: Option<bool>,
    stays: bool,
    data: Value,
    actions: Value,
}
host_data!(
    Notification,
    |s, m| {
        m.value(s.data);
        m.value(s.actions);
    },
    |s| 300 + s.title.bytes() + s.texts.iter().map(Text::bytes).sum::<usize>()
);
/// Those that are text, and whether it is an address.
const TEXTS: [(&str, bool); 7] = [
    ("badge", true),
    ("body", false),
    ("icon", true),
    ("image", true),
    ("lang", false),
    ("navigate", true),
    ("tag", false),
];

pub static NOTIFICATION: Interface = Interface {
    name: "Notification",
    parent: Some(&EVENT_TARGET),
    make: Some((1, make)),
    attrs: &[
        on("onclick"),
        on("onshow"),
        on("onerror"),
        on("onclose"),
        ro("title", |vm, c| {
            let title = this(vm, c)?.title.clone();
            Ok(conv::value(vm, &title))
        }),
        ro("dir", |vm, c| {
            let dir = this(vm, c)?.dir;
            Ok(vm.new_str(dir))
        }),
        ro("badge", text).with(0),
        ro("body", text).with(1),
        ro("icon", text).with(2),
        ro("image", text).with(3),
        ro("lang", text).with(4),
        ro("navigate", text).with(5),
        ro("tag", text).with(6),
        ro("timestamp", |vm, c| Ok(Value::num(this(vm, c)?.timestamp))),
        ro("renotify", |vm, c| Ok(Value::bool(this(vm, c)?.renotify))),
        ro("silent", |vm, c| {
            Ok(this(vm, c)?.silent.map_or(Value::NULL, Value::bool))
        }),
        ro("requireInteraction", |vm, c| {
            Ok(Value::bool(this(vm, c)?.stays))
        }),
        ro("data", |vm, c| Ok(this(vm, c)?.data)),
        ro("actions", |vm, c| Ok(this(vm, c)?.actions)),
    ],
    methods: &[op("close", 0, |vm, c| {
        // It never was open.
        this(vm, c)?;
        Ok(Value::UNDEFINED)
    })],
    setup: Some(|vm, _, _, ctor| {
        let permission = ro("permission", |vm, _| Ok(vm.new_str(DENIED)));
        let most = ro("maxActions", |_, _| Ok(Value::from_u32(0)));
        members(vm, ctor, &[permission, most], &[]);
        if !crate::workers::is_worker(vm) {
            members(vm, ctor, &[], &[op("requestPermission", 0, ask)]);
        }
    }),
    ..INTERFACE
};
const DENIED: &str = "denied";

fn this<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a Notification> {
    if vm.host_data::<Notification>(c.this).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data(c.this).expect("just looked"))
}
fn text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this(vm, c)?.texts.get(c.data as usize).cloned();
    Ok(conv::value(vm, &t.unwrap_or_default()))
}
fn ask(vm: &mut Vm, c: &Call) -> Res<Value> {
    promised(vm, |vm| {
        let run = c.arg(vm, 0);
        if !run.is_undefined() {
            conv::callback(vm, run)?;
        }
        let answer = vm.new_str(DENIED);
        vm.root(answer);
        if !run.is_undefined() {
            let job = vm.new_array(vec![run, answer]);
            let tell = |vm: &mut Vm, job: Value| {
                let v = vm.collect(job)?;
                vm.call(v[0], Value::UNDEFINED, &v[1..]).map(|_| ())
            };
            crate::task::queue(vm, tell, job.into());
        }
        Ok(resolved(vm, answer).into())
    })
}

/// What an action needs.
fn action(vm: &mut Vm, v: Value) -> Res<Value> {
    if !v.is_object() && !v.is_nullish() {
        return Err(vm.type_error("The value is not a description of an action."));
    }
    let mut all = Vec::new();
    for (name, must) in [
        ("action", true),
        ("icon", false),
        ("navigate", false),
        ("title", true),
    ] {
        match conv::member(vm, v, name)? {
            Some(t) => {
                let t = conv::text(vm, t)?;
                let t = conv::value(vm, &t);
                all.push((name, vm.root(t)));
            }
            None if must => {
                return Err(vm.type_error(&format!("The action has no {name}.")));
            }
            None => {}
        }
    }
    let o = conv::dict(vm, &all);
    vm.set_integrity(o, true)?;
    Ok(vm.root(o.into()))
}
/// Reads what a script says of a notification, in the order of the names.
fn read(vm: &mut Vm, title: Value, options: Value) -> Res<Notification> {
    let title = conv::text(vm, title)?;
    if !options.is_object() && !options.is_nullish() {
        return Err(vm.type_error("The options are not an object."));
    }
    let mut actions = Vec::new();
    if let Some(list) = conv::member(vm, options, "actions")? {
        conv::each(vm, list, |vm, v| {
            actions.push(action(vm, v)?);
            Ok(())
        })?;
    }
    let mut n = Notification {
        title,
        dir: "auto",
        texts: Default::default(),
        timestamp: 0.0,
        renotify: false,
        silent: None,
        stays: false,
        data: Value::NULL,
        actions: Value::NULL,
    };
    let get = |vm: &mut Vm, n: &mut Notification, at: usize| -> Res<()> {
        if let Some(v) = conv::member(vm, options, TEXTS[at].0)? {
            n.texts[at] = conv::text(vm, v)?;
        }
        Ok(())
    };
    get(vm, &mut n, 0)?;
    get(vm, &mut n, 1)?;
    let data = conv::member(vm, options, "data")?;
    if let Some(v) = conv::member(vm, options, "dir")? {
        let word = conv::text(vm, v)?.to_str().to_string();
        let known = ["auto", "ltr", "rtl"].into_iter().find(|w| *w == word);
        let Some(known) = known else {
            return Err(vm.type_error("There is no such direction."));
        };
        n.dir = known;
    }
    for at in 2..6 {
        get(vm, &mut n, at)?;
    }
    n.renotify = conv::member_bool(vm, options, "renotify", false)?;
    n.stays = conv::member_bool(vm, options, "requireInteraction", false)?;
    if let Some(v) = conv::member(vm, options, "silent")? {
        n.silent = (!v.is_null()).then(|| vm.truthy(v));
    }
    get(vm, &mut n, 6)?;
    n.timestamp = match conv::member(vm, options, "timestamp")? {
        Some(v) => {
            let t = vm.to_number(v)?;
            if t.is_finite() {
                t.trunc()
            } else {
                0.0
            }
        }
        None => (vm.clock)().floor(),
    };
    if n.renotify && n.texts[6].is_empty() {
        return Err(vm.type_error("Without a tag there is nothing to tell of again."));
    }
    // It would be kept until it is closed, so it is no longer the script's own.
    if let Some(v) = data {
        let mut copy = crate::cloning::write_to_keep(vm, v)?;
        n.data = crate::cloning::read(vm, &mut copy)?.0;
        vm.root(n.data);
    }
    for (at, (_, is_address)) in TEXTS.iter().enumerate() {
        if *is_address && !n.texts[at].is_empty() {
            let found = crate::url_class::found(vm, &n.texts[at]);
            n.texts[at] = found.map_or(Text::new(), |u| Text::from(&*u));
        }
    }
    n.actions = conv::frozen(vm, actions)?;
    vm.root(n.actions);
    Ok(n)
}
fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    #[cfg(feature = "offline")]
    if crate::workers::is_service(vm) {
        return Err(vm.type_error("A service worker shows notifications by its registration."));
    }
    let (title, options) = (c.arg(vm, 0), c.arg(vm, 1));
    let n = read(vm, title, options)?;
    let o = construct(vm, c, &NOTIFICATION, n)?;
    let fail = |vm: &mut Vm, o: Value| match o.as_object() {
        Some(o) => fire(vm, Target::Obj(o), "error", QUIET).map(|_| ()),
        None => Ok(()),
    };
    crate::task::queue(vm, fail, o);
    Ok(o)
}
/// `showNotification`
#[cfg(feature = "offline")]
pub fn show(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let (title, options) = (c.arg(vm, 0), c.arg(vm, 1));
    read(vm, title, options)?;
    Err(vm.type_error("There is no permission to show notifications."))
}
/// `getNotifications`: there never are any.
#[cfg(feature = "offline")]
pub fn shown(vm: &mut Vm, c: &Call) -> Res<Value> {
    let filter = c.arg(vm, 0);
    if let Some(tag) = conv::member(vm, filter, "tag")? {
        conv::text(vm, tag)?;
    }
    let none: kobo_js::Obj = vm.new_array(Vec::new());
    vm.root(none.into());
    Ok(resolved(vm, none.into()).into())
}

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &NOTIFICATION);
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::Offline;
    use std::time::Duration;

    /// What a script on a page says in the end.
    fn told(script: &str) -> String {
        let mut p = LivePage::new(
            "https://a.test/shop/cart",
            Options::default(),
            Box::new(Offline::new()),
        );
        p.read(&format!(
            "<script>const all = [], say = t => all.push('' + t); \
             (async () => {{ {script} }})().catch(e => say('!' + e))</script>"
        ));
        p.end();
        p.run(Duration::from_secs(1));
        p.eval("all.join(' ')").unwrap_or_default()
    }

    #[test]
    fn whoever_asks_is_told_no_and_a_notification_fails() {
        let all = told(
            "say(Notification.permission);
             say(await Notification.requestPermission(p => say('old ' + p)));
             const n = new Notification('Hi', { icon: 'a.png', data: { x: 1 }, silent: null });
             say([n.title, n.icon, n.body, n.dir, n.data.x, n.silent, n.actions.length]);
             await new Promise(f => n.onerror = e => { say(e.type); f() });
             for (const wrong of [
                 () => new Notification(),
                 () => new Notification('a', { dir: 'up' }),
                 () => new Notification('a', { renotify: true }),
                 () => new Notification('a', { data: () => {} }),
             ]) try { wrong(); say('fine') } catch (e) { say(e.name) }",
        );
        assert_eq!(
            all,
            "denied denied Hi,https://a.test/shop/a.png,,auto,1,,0 old denied error \
             TypeError TypeError TypeError DataCloneError"
        );
    }
}
