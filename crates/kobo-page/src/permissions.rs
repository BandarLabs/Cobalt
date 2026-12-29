//! What a page may do here, for those that ask before they do: the answers of
//! `navigator.permissions`, of the policy of a document, of storage, and of
//! filling the screen, which is not to be had.
//!
//! A page that is told no goes on without. One that finds nothing to ask, or
//! waits for an answer that never comes, often does not.

use crate::conv;
use crate::error::dom_error;
use crate::event::EVENT_TARGET;
use crate::handler::on;
use crate::idl::{
    illegal_this, members, need, new_object, op, promised, ro, this_single, Interface, INTERFACE,
};
use crate::kept::the_one;
use crate::location::this_navigator;
use crate::page::{page, Page};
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
struct Status(&'static str, &'static str);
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
    let t = if c.data == 0 { s.0 } else { s.1 };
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
    let p = page(vm);
    let doc = p.document;
    let is_kept = |p: &mut Page| match (found.1, doc) {
        ("granted", Some(doc)) => !crate::allow::has(p, doc, found.0),
        _ => false,
    };
    let state = if is_kept(p) { "denied" } else { found.1 };
    let s = new_object(vm, &PERMISSION_STATUS, Status(found.0, state));
    Ok(streams::resolved(vm, s.into()).into())
}

// ---- Storage ----

static STORAGE_MANAGER: Interface = Interface {
    name: "StorageManager",
    methods: &[
        op("estimate", 0, |vm, c| {
            promised(vm, |vm| {
                this_single(vm, c, &STORAGE_MANAGER)?;
                let usage = crate::idb::usage(vm);
                let all = [
                    ("quota", Value::num(crate::idb::QUOTA as f64)),
                    ("usage", Value::from_usize(usage)),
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
                crate::files::root(vm)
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

// ---- What a document is allowed ----

/// A frame of another site sees none of what it keeps as a page.
fn storage_access(vm: &mut Vm, c: &Call) -> Res<Value> {
    promised(vm, |vm| {
        let doc = conv::this_document(vm, c)?;
        let r = vm.realm();
        let is_own = !crate::asker::is_stranger(page(vm), r);
        if c.data == 1 && !crate::allow::may(vm, doc, "storage-access") {
            let why = "The page around this one does not lend it its storage.";
            return Err(dom_error(vm, "NotAllowedError", why));
        }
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
        crate::files::install(vm);
    }
}
pub fn install(vm: &mut Vm) {
    install_common(vm);
    crate::idl::install(vm, &FRAGMENT_DIRECTIVE);
    crate::allow::install(vm);
    let doc = crate::idl::install(vm, &crate::document::DOCUMENT);
    members(
        vm,
        doc,
        &[ro("fragmentDirective", |vm, c| {
            conv::this_document(vm, c)?;
            Ok(the_one(vm, &FRAGMENT_DIRECTIVE).into())
        })],
        &[
            op("hasStorageAccess", 0, storage_access),
            op("requestStorageAccess", 0, storage_access).with(1),
        ],
    );
}
