//! What a page may do here, for those that ask before they do: the answers of
//! `navigator.permissions`, of the policy of a document, of storage, and of
//! filling the screen, which is not to be had.
//!
//! A page that is told no goes on without. One that finds nothing to ask, or
//! waits for an answer that never comes, often does not.

use crate::conv;
use crate::error::dom_error;
use crate::event::{fire, Target, BUBBLES, EVENT_TARGET};
use crate::handler::on;
use crate::idl::{
    illegal_this, members, need, new_object, op, promised, ro, this_single, Interface, INTERFACE,
};
use crate::kept::the_one;
use crate::location::this_navigator;
use crate::page::page;
use crate::streams;
use kobo_js::{Call, Res, Value, Vm};

/// All names that are known, with whether it is allowed. Text goes to the
/// clipboard after a tap.
const KNOWN: &[(&str, &str)] = &[
    ("accelerometer", "denied"),
    ("ambient-light-sensor", "denied"),
    ("background-fetch", "denied"),
    ("background-sync", "denied"),
    ("camera", "denied"),
    ("clipboard-read", "denied"),
    ("clipboard-write", "granted"),
    ("display-capture", "denied"),
    ("geolocation", "denied"),
    ("gyroscope", "denied"),
    ("idle-detection", "denied"),
    ("local-fonts", "denied"),
    ("magnetometer", "denied"),
    ("microphone", "denied"),
    ("midi", "denied"),
    ("notifications", "denied"),
    ("payment-handler", "denied"),
    ("periodic-background-sync", "denied"),
    ("persistent-storage", "denied"),
    ("push", "denied"),
    ("screen-wake-lock", "denied"),
    ("speaker-selection", "denied"),
    ("storage-access", "granted"),
    ("window-management", "denied"),
];
struct Status(&'static (&'static str, &'static str));
crate::idl::plain_data!(Status);

static PERMISSIONS: Interface = Interface {
    name: "Permissions",
    methods: &[op("query", 1, |vm, c| promised(vm, |vm| query(vm, c)))],
    ..INTERFACE
};
static PERMISSION_STATUS: Interface = Interface {
    name: "PermissionStatus",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("name", status).with(0),
        ro("state", status).with(1),
        on("onchange"),
    ],
    ..INTERFACE
};
fn status(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(s) = vm.host_data::<Status>(c.this) else {
        return illegal_this(vm);
    };
    let t = if c.data == 0 { s.0 .0 } else { s.0 .1 };
    Ok(vm.new_str(t))
}
fn query(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &PERMISSIONS)?;
    need(vm, c, 1)?;
    let asked = c.arg(vm, 0);
    if !asked.is_object() {
        return Err(vm.type_error("The value is not a description of a permission."));
    }
    let Some(name) = conv::member(vm, asked, "name")? else {
        return Err(vm.type_error("The description of the permission has no name."));
    };
    let name = conv::text(vm, name)?.to_str().to_string();
    let Some(found) = KNOWN.iter().find(|k| k.0 == name) else {
        let why = format!("'{name}' is not the name of a permission.");
        return Err(vm.type_error(&why));
    };
    let s = new_object(vm, &PERMISSION_STATUS, Status(found));
    Ok(streams::resolved(vm, s.into()).into())
}

// ---- Storage ----

static STORAGE_MANAGER: Interface = Interface {
    name: "StorageManager",
    methods: &[
        op("estimate", 0, |vm, c| {
            promised(vm, |vm| {
                this_single(vm, c, &STORAGE_MANAGER)?;
                let all = [
                    ("quota", Value::num(crate::idb::QUOTA as f64)),
                    ("usage", Value::ZERO),
                ];
                let all = conv::dict(vm, &all);
                Ok(streams::resolved(vm, all.into()).into())
            })
        }),
        op("persist", 0, not_kept),
        op("persisted", 0, not_kept),
        op("getDirectory", 0, |vm, c| {
            promised(vm, |vm| {
                this_single(vm, c, &STORAGE_MANAGER)?;
                let why = "A page has no files here.";
                Err(dom_error(vm, "SecurityError", why))
            })
        }),
    ],
    ..INTERFACE
};
fn not_kept(vm: &mut Vm, c: &Call) -> Res<Value> {
    promised(vm, |vm| {
        this_single(vm, c, &STORAGE_MANAGER)?;
        Ok(streams::resolved(vm, Value::FALSE).into())
    })
}

// ---- The whole screen ----

fn not_whole(vm: &mut Vm, c: &Call) -> Res<Value> {
    promised(vm, |vm| {
        let n = conv::this_element(vm, c)?;
        fire(vm, Target::Node(n), "fullscreenerror", BUBBLES)?;
        Err(vm.type_error("A page cannot fill the screen here."))
    })
}
fn no_longer_whole(vm: &mut Vm, c: &Call) -> Res<Value> {
    promised(vm, |vm| {
        conv::this_document(vm, c)?;
        Err(vm.type_error("No page fills the screen."))
    })
}
fn nothing_whole(vm: &mut Vm, c: &Call) -> Res<Value> {
    conv::this_document(vm, c)?;
    Ok(if c.data == 0 {
        Value::FALSE
    } else {
        Value::NULL
    })
}

// ---- What a document is allowed ----

/// A frame of another site sees none of what it keeps as a page.
fn storage_access(vm: &mut Vm, c: &Call) -> Res<Value> {
    promised(vm, |vm| {
        conv::this_document(vm, c)?;
        let r = vm.realm();
        let is_own = !crate::asker::is_stranger(page(vm), r);
        match (c.data, is_own) {
            (0, _) => Ok(streams::resolved(vm, Value::bool(is_own)).into()),
            (_, true) => Ok(streams::resolved(vm, Value::UNDEFINED).into()),
            _ => {
                let why = "A frame of another site has no storage of its own.";
                Err(dom_error(vm, "NotAllowedError", why))
            }
        }
    })
}
static FEATURE_POLICY: Interface = Interface {
    name: "FeaturePolicy",
    methods: &[
        op("allowsFeature", 1, |vm, c| {
            this_single(vm, c, &FEATURE_POLICY)?;
            need(vm, c, 1)?;
            let name = c.arg(vm, 0);
            let name = conv::text(vm, name)?;
            let is = allowed(vm).contains(&&*name.to_str());
            Ok(Value::bool(is))
        }),
        op("features", 0, |vm, c| {
            this_single(vm, c, &FEATURE_POLICY)?;
            Ok(names(vm, WHAT))
        }),
        op("allowedFeatures", 0, |vm, c| {
            this_single(vm, c, &FEATURE_POLICY)?;
            let all = allowed(vm);
            Ok(names(vm, &all))
        }),
        op("getAllowlistForFeature", 1, |vm, c| {
            this_single(vm, c, &FEATURE_POLICY)?;
            need(vm, c, 1)?;
            let name = c.arg(vm, 0);
            let name = conv::text(vm, name)?;
            let list = match allowed(vm).contains(&&*name.to_str()) {
                true => vec![vm.new_str("*")],
                false => Vec::new(),
            };
            Ok(vm.new_array(list).into())
        }),
    ],
    ..INTERFACE
};
/// What works here and what a page may keep itself from.
const WHAT: &[&str] = &["autoplay", "clipboard-write", "storage-access", "sync-xhr"];
/// All of it that the page's own server has not forbidden, as in
/// `Permissions-Policy: autoplay=()`.
fn allowed(vm: &mut Vm) -> Vec<&'static str> {
    let of = page(vm).options.headers.iter();
    let of = of.filter(|h| h.0.eq_ignore_ascii_case("permissions-policy"));
    let forbidden = of.flat_map(|h| h.1.split(','));
    let forbidden = forbidden.filter_map(|p| p.trim().strip_suffix("=()"));
    let forbidden: Vec<&str> = forbidden.collect();
    let all = WHAT.iter().copied();
    all.filter(|w| !forbidden.contains(w)).collect()
}
fn names(vm: &mut Vm, all: &[&str]) -> Value {
    let all = all.iter().map(|n| vm.new_str(n)).collect();
    vm.new_array(all).into()
}
/// Where in the text a link led to. There is nothing to read there, but that
/// it is there tells a page that such links work.
static FRAGMENT_DIRECTIVE: Interface = Interface {
    name: "FragmentDirective",
    ..INTERFACE
};

/// What a worker has of this too.
pub fn install_common(vm: &mut Vm) {
    for i in [&PERMISSIONS, &PERMISSION_STATUS] {
        crate::idl::install(vm, i);
    }
    let nav = crate::location::navigator(vm);
    let nav = crate::idl::install(vm, nav);
    let permissions = ro("permissions", |vm, c| {
        this_navigator(vm, c)?;
        Ok(the_one(vm, &PERMISSIONS).into())
    });
    members(vm, nav, &[permissions], &[]);
    if crate::window::is_secure(vm) {
        crate::idl::install(vm, &STORAGE_MANAGER);
        let storage = ro("storage", |vm, c| {
            this_navigator(vm, c)?;
            Ok(the_one(vm, &STORAGE_MANAGER).into())
        });
        members(vm, nav, &[storage], &[]);
    }
}
pub fn install(vm: &mut Vm) {
    install_common(vm);
    for i in [&FRAGMENT_DIRECTIVE, &FEATURE_POLICY] {
        crate::idl::install(vm, i);
    }
    let element = crate::idl::install(vm, &crate::element::ELEMENT);
    members(
        vm,
        element,
        &[on("onfullscreenchange"), on("onfullscreenerror")],
        &[
            op("requestFullscreen", 0, not_whole),
            op("webkitRequestFullscreen", 0, not_whole),
        ],
    );
    let doc = crate::idl::install(vm, &crate::document::DOCUMENT);
    members(
        vm,
        doc,
        &[
            ro("fullscreenEnabled", nothing_whole),
            ro("fullscreen", nothing_whole),
            ro("fullscreenElement", nothing_whole).with(1),
            ro("webkitFullscreenEnabled", nothing_whole),
            ro("webkitFullscreenElement", nothing_whole).with(1),
            on("onfullscreenchange"),
            on("onfullscreenerror"),
            ro("featurePolicy", |vm, c| {
                conv::this_document(vm, c)?;
                Ok(the_one(vm, &FEATURE_POLICY).into())
            }),
            ro("fragmentDirective", |vm, c| {
                conv::this_document(vm, c)?;
                Ok(the_one(vm, &FRAGMENT_DIRECTIVE).into())
            }),
        ],
        &[
            op("exitFullscreen", 0, no_longer_whole),
            op("webkitExitFullscreen", 0, no_longer_whole),
            op("hasStorageAccess", 0, storage_access),
            op("requestStorageAccess", 0, storage_access).with(1),
        ],
    );
}
