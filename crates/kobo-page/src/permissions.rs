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
use crate::shell::{shell, Leave};
use crate::streams;
use kobo_js::{Call, Res, Value, Vm};

/// All names that are known, with whether it is allowed. For the clipboard that
/// is the usual answer, and the program has the last word on it: see
/// [`by_program`].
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
    let t = if c.data == 0 {
        s.0
    } else if s.0 == "geolocation" {
        crate::geolocation::permission(vm)
    } else {
        s.1
    };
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
    let said = by_program(vm, found.0).unwrap_or(found.1);
    let p = page(vm);
    let doc = p.document;
    let is_kept = |p: &mut Page| match (said, doc) {
        ("granted" | "prompt", Some(doc)) => !crate::allow::has(p, doc, found.0),
        _ => false,
    };
    let state = if is_kept(p) { "denied" } else { said };
    let s = new_object(vm, &PERMISSION_STATUS, Status(found.0, state));
    if found.0 == "geolocation" {
        crate::geolocation::observe(vm, s);
    }
    Ok(streams::resolved(vm, s.into()).into())
}
/// What the program around the page says of the clipboard. A page that has to
/// wait for a touch before it can read is told to ask, as it is with a touch
/// that a person says yes to that.
fn by_program(vm: &mut Vm, name: &str) -> Option<&'static str> {
    match name {
        "geolocation" => Some(crate::geolocation::permission(vm)),
        "clipboard-read" => {
            let r = vm.realm();
            if crate::asker::is_stranger(page(vm), r) {
                return Some("denied");
            }
            Some(match shell(vm).may_read_clipboard() {
                Leave::Never => "denied",
                Leave::AfterTouch => "prompt",
                Leave::Always => "granted",
            })
        }
        "clipboard-write" => Some(match shell(vm).may_write_clipboard() {
            Leave::Never => "denied",
            Leave::AfterTouch | Leave::Always => "granted",
        }),
        _ => None,
    }
}

// ---- Storage ----

static STORAGE_MANAGER: Interface = Interface {
    name: "StorageManager",
    methods: &[
        op("estimate", 0, |vm, c| {
            promised(vm, |vm| {
                this_single(vm, c, &STORAGE_MANAGER)?;
                keeps_things(vm)?;
                let usage = crate::idb::usage(vm);
                let quota = crate::idb::quota(vm);
                let all = [
                    ("quota", Value::from_usize(quota)),
                    ("usage", Value::from_usize(usage)),
                ];
                let all = conv::dict(vm, &all);
                Ok(streams::resolved(vm, all.into()).into())
            })
        }),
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
        keeps_things(vm)?;
        Ok(streams::resolved(vm, Value::FALSE).into())
    })
}
/// A page that is nobody's has no place where things are kept for it.
fn keeps_things(vm: &mut Vm) -> Res<()> {
    let is_nobodys = crate::handler::page_origin(vm) == "null";
    if is_nobodys && !crate::handler::page_url(vm).starts_with("file:") {
        return Err(vm.type_error("Nothing can be kept for this page."));
    }
    Ok(())
}

// ---- What a document is allowed ----

/// A frame of another site sees none of what it keeps as a page.
fn storage_access(vm: &mut Vm, c: &Call) -> Res<Value> {
    promised(vm, |vm| {
        let doc = conv::this_document(vm, c)?;
        let p = page(vm);
        if !p.is_shown(doc) {
            let why = "The document is not shown in any window.";
            return Err(dom_error(vm, "InvalidStateError", why));
        }
        let r = p.realm_of_doc(doc);
        let is_own = !crate::asker::is_stranger(p, r);
        // Whoever is on the way of such a page could take what it is given.
        let is_own = is_own && crate::window::is_secure(vm);
        if c.data == 1 && !crate::allow::may(vm, doc, "storage-access") {
            let why = "The page around this one does not lend it its storage.";
            return Err(dom_error(vm, "NotAllowedError", why));
        }
        // A sandbox says no to the question, but takes nothing away.
        let is_given = is_own && crate::frame::may_ask_for_storage(page(vm), r);
        match (c.data, is_given) {
            (0, _) => Ok(streams::resolved(vm, Value::bool(is_own)).into()),
            (_, true) => Ok(streams::resolved(vm, Value::UNDEFINED).into()),
            _ => {
                let why = "The document may not use what its site keeps.";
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
    if crate::window::is_secure(vm) {
        crate::geolocation::install(vm);
        // Only a page can be asked about, and not one of its workers.
        let storage = crate::idl::install(vm, &STORAGE_MANAGER);
        members(vm, storage, &[], &[op("persist", 0, not_kept)]);
    }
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
