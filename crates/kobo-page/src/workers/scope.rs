//! What scripts find in a worker.

use super::{import_scripts, own_id, post_from_worker, workers, Scope, WORKER};
use crate::event::EVENT_TARGET;
use crate::handler::on;
use crate::idl::{members, op, ro, single, Attr, Interface, Method, INTERFACE};
use crate::location::{WORKER_LOCATION, WORKER_NAVIGATOR};
use crate::page::page;
use kobo_js::shape::attr;
use kobo_js::{Obj, Res, Value, Vm};

static WORKER_SCOPE: Interface = Interface {
    name: "WorkerGlobalScope",
    parent: Some(&EVENT_TARGET),
    ..INTERFACE
};
static DEDICATED: Interface = Interface {
    name: "DedicatedWorkerGlobalScope",
    parent: Some(&WORKER_SCOPE),
    ..INTERFACE
};
static SHARED: Interface = Interface {
    name: "SharedWorkerGlobalScope",
    parent: Some(&WORKER_SCOPE),
    ..INTERFACE
};

#[cfg(feature = "offline")]
static SERVICE: Interface = Interface {
    name: "ServiceWorkerGlobalScope",
    parent: Some(&WORKER_SCOPE),
    ..INTERFACE
};
/// What service workers have not, of what the others have: all that would let
/// them stand still, and what lasts only as long as a page.
#[cfg(feature = "offline")]
pub static NOT_SERVICE: &[&str] = &[
    "DedicatedWorkerGlobalScope",
    "FileReaderSync",
    "SharedWorkerGlobalScope",
    "Worker",
    "XMLHttpRequest",
    "XMLHttpRequestEventTarget",
    "XMLHttpRequestUpload",
];

/// The interfaces that workers have. All others are about documents.
pub static NAMES: &[&str] = &[
    "AbortController",
    "AbortSignal",
    "Blob",
    "BroadcastChannel",
    "ByteLengthQueuingStrategy",
    "CanvasGradient",
    "CanvasPattern",
    "CloseEvent",
    "CompressionStream",
    "CountQueuingStrategy",
    "Crypto",
    "CryptoKey",
    "CSSImageValue",
    "CSSKeywordValue",
    "CSSMathClamp",
    "CSSMathInvert",
    "CSSMathMax",
    "CSSMathMin",
    "CSSMathNegate",
    "CSSMathProduct",
    "CSSMathSum",
    "CSSMathValue",
    "CSSMatrixComponent",
    "CSSNumericArray",
    "CSSNumericValue",
    "CSSPerspective",
    "CSSRotate",
    "CSSScale",
    "CSSSkew",
    "CSSSkewX",
    "CSSSkewY",
    "CSSStyleValue",
    "CSSTransformComponent",
    "CSSTransformValue",
    "CSSTranslate",
    "CSSUnitValue",
    "CSSUnparsedValue",
    "CSSVariableReferenceValue",
    "CustomEvent",
    "DOMException",
    "DOMMatrix",
    "DOMMatrixReadOnly",
    "DOMPoint",
    "DOMPointReadOnly",
    "DOMQuad",
    "DOMRect",
    "DOMRectReadOnly",
    "DOMStringList",
    "DecompressionStream",
    "DedicatedWorkerGlobalScope",
    "ErrorEvent",
    "Event",
    "EventSource",
    "EventTarget",
    "File",
    "FileList",
    "FileReader",
    "FileReaderSync",
    "FileSystemDirectoryHandle",
    "FileSystemFileHandle",
    "FileSystemHandle",
    "FileSystemSyncAccessHandle",
    "FileSystemWritableFileStream",
    "FontFace",
    "FontFaceSet",
    "FontFaceSetLoadEvent",
    "FormData",
    "Headers",
    "ImageBitmap",
    "ImageBitmapRenderingContext",
    "ImageData",
    "IDBCursor",
    "IDBCursorWithValue",
    "IDBDatabase",
    "IDBFactory",
    "IDBIndex",
    "IDBKeyRange",
    "IDBObjectStore",
    "IDBOpenDBRequest",
    "IDBRecord",
    "IDBRequest",
    "IDBTransaction",
    "IDBVersionChangeEvent",
    "Lock",
    "LockManager",
    "MessageChannel",
    "MessageEvent",
    "MessagePort",
    "Notification",
    "Observable",
    "OffscreenCanvas",
    "OffscreenCanvasRenderingContext2D",
    "Origin",
    "Path2D",
    "Performance",
    "PerformanceEntry",
    "PerformanceMark",
    "PerformanceMeasure",
    "PerformanceObserver",
    "PerformanceObserverEntryList",
    "PerformanceResourceTiming",
    "PermissionStatus",
    "Permissions",
    "ProgressEvent",
    "PromiseRejectionEvent",
    "QuotaExceededError",
    "ReadableByteStreamController",
    "ReadableStream",
    "ReadableStreamBYOBReader",
    "ReadableStreamBYOBRequest",
    "ReadableStreamDefaultController",
    "ReadableStreamDefaultReader",
    "ReportingObserver",
    "Request",
    "Response",
    "Scheduler",
    "SecurityPolicyViolationEvent",
    "SharedWorkerGlobalScope",
    "StorageManager",
    "Subscriber",
    "SubtleCrypto",
    "TaskController",
    "TaskPriorityChangeEvent",
    "TaskSignal",
    "TextDecoder",
    "TextDecoderStream",
    "TextEncoder",
    "TextEncoderStream",
    "TextMetrics",
    "TransformStream",
    "TransformStreamDefaultController",
    "TrustedHTML",
    "TrustedScript",
    "TrustedScriptURL",
    "TrustedTypePolicy",
    "TrustedTypePolicyFactory",
    "URL",
    "URLPattern",
    "URLSearchParams",
    "WebSocket",
    "Worker",
    "WorkerGlobalScope",
    "WorkerLocation",
    "WorkerNavigator",
    "WritableStream",
    "WritableStreamDefaultController",
    "WritableStreamDefaultWriter",
    "XMLHttpRequest",
    "XMLHttpRequestEventTarget",
    "XMLHttpRequestUpload",
];

static ATTRS: &[Attr] = &[
    ro("self", |vm, _| Ok(crate::windows::this(vm))),
    ro("location", |vm, _| Ok(kept(vm, 0).into())),
    ro("navigator", |vm, _| Ok(kept(vm, 1).into())),
    ro("origin", |vm, _| {
        let o = crate::handler::page_origin(vm);
        Ok(vm.new_str(&o))
    })
    .replaceable(),
    ro("isSecureContext", |vm, _| {
        Ok(Value::bool(crate::window::is_secure(vm)))
    }),
    ro("crossOriginIsolated", |vm, _| {
        Ok(Value::bool(crate::isolation::is_apart(vm)))
    }),
];
static METHODS: &[Method] = &[
    op("importScripts", 0, import_scripts),
    crate::window::REPORT_ERROR,
];
/// What only those have that somebody has made.
static MADE_ATTRS: &[Attr] = &[ro("name", |vm, _| {
    let id = own_id(vm);
    let w = workers(page(vm)).get(id);
    let name = w.map_or(String::new(), |w| w.name.clone());
    Ok(vm.new_str(&name))
})
.replaceable()];
static MADE_METHODS: &[Method] = &[op("close", 0, |vm, _| {
    let id = own_id(vm);
    if let Some(w) = workers(page(vm)).get(id) {
        w.closing = true;
    }
    Ok(Value::UNDEFINED)
})];
static OF_DEDICATED: &[Method] = &[
    op("postMessage", 1, post_from_worker),
    op("requestAnimationFrame", 1, crate::task::frame_of_worker),
    op("cancelAnimationFrame", 1, crate::task::clear_timeout),
];

fn kept(vm: &mut Vm, i: usize) -> Obj {
    page(vm).part::<Scope>().singles[i]
}

/// Fills the realm of a worker.
pub fn install(vm: &mut Vm) {
    let g = vm.global;
    let Scope {
        shared, service, ..
    } = *page(vm).part::<Scope>();
    let own = if shared { &SHARED } else { &DEDICATED };
    #[cfg(feature = "offline")]
    let own = if service { &SERVICE } else { own };
    let proto = crate::idl::install(vm, own);
    let _ = vm.set_proto(g, Some(proto));
    crate::idl::install(vm, &WORKER_LOCATION);
    crate::idl::install(vm, &WORKER_NAVIGATOR);
    let singles = vec![single(vm, &WORKER_LOCATION), single(vm, &WORKER_NAVIGATOR)];
    page(vm).part::<Scope>().singles = singles;
    members(vm, g, ATTRS, METHODS);
    if !service {
        members(vm, g, MADE_ATTRS, MADE_METHODS);
    }
    members(vm, g, &[], crate::task::METHODS);
    let handlers = [
        on("onerror"),
        on("onlanguagechange"),
        on("onoffline"),
        on("ononline"),
        on("onrejectionhandled"),
        on("onunhandledrejection"),
    ];
    members(vm, g, &handlers, &[]);
    if shared {
        members(vm, g, &[on("onconnect")], &[]);
    } else if !service {
        members(
            vm,
            g,
            &[on("onmessage"), on("onmessageerror")],
            OF_DEDICATED,
        );
    }
    crate::event::install(vm);
    crate::abort::install(vm);
    crate::scheduler::install(vm);
    crate::idl::install(vm, &crate::error::DOM_EXCEPTION);
    crate::idl::install(vm, &crate::error::QUOTA_EXCEEDED);
    crate::url_class::install(vm);
    crate::url_pattern::install(vm);
    crate::permissions::install_common(vm);
    crate::reporting::install(vm);
    crate::locks::install(vm);
    crate::notifications::install(vm);
    crate::trusted::install(vm);
    crate::encoding::install(vm);
    crate::blob::install(vm);
    if !service {
        crate::idl::install(vm, &crate::blob::FILE_READER_SYNC);
    }
    crate::cloning::install(vm);
    crate::messaging::install_channels(vm);
    crate::origin::install(vm);
    crate::names::install(vm);
    crate::idb::install(vm);
    crate::sockets::install(vm);
    crate::misc::install_crypto(vm);
    crate::console::install(vm);
    crate::performance::install(vm);
    crate::streams::install(vm);
    #[cfg(all(feature = "wasm-memory", not(feature = "wasm")))]
    crate::wasm_memory::install(vm);
    crate::fetch::install(vm);
    if !service {
        crate::xhr::install(vm);
    } else {
        crate::xhr::event_source::install(vm);
    }
    #[cfg(feature = "wasm")]
    crate::wasm::install(vm);
    crate::rect::install(vm);
    crate::matrix::install(vm);
    crate::css::typed::install(vm);
    crate::canvas::install_in_worker(vm);
    #[cfg(feature = "gl")]
    if !service {
        crate::webgl::install(vm);
    }
    #[cfg(feature = "offline")]
    crate::offline::install(vm);
    crate::fonts::install_in_worker(vm);
    if !service {
        crate::idl::install(vm, &WORKER);
    }
    #[cfg(feature = "offline")]
    if service {
        crate::offline::install_service(vm);
    }
    crate::isolation::hide(vm);
    // Nothing here is a script's, so that nothing of it can fail.
    let _ = share(vm, g);
}
/// What all kinds of workers have belongs to what they have in common, and not
/// to the global object: libraries look for it there.
fn share(vm: &mut Vm, g: Obj) -> Res<()> {
    let common = crate::idl::install(vm, &WORKER_SCOPE);
    let mut chain = Some(g);
    while let Some(o) = chain {
        vm.heap.obj_mut(o).flags |= kobo_js::heap::flag::FIXED_PROTO;
        chain = vm.proto_of(o)?;
    }
    let own = [
        "name",
        "close",
        "postMessage",
        "requestAnimationFrame",
        "cancelAnimationFrame",
        "onconnect",
        "onmessage",
        "onmessageerror",
        "oninstall",
        "onactivate",
        "onfetch",
        "clients",
        "registration",
        "serviceWorker",
        "skipWaiting",
    ];
    for key in vm.own_keys(g)? {
        let Some(p) = vm.get_own(g, key)? else {
            continue;
        };
        // Interfaces cannot be enumerated.
        let is_own = own.contains(&&*vm.heap.atoms.text(key));
        if p.attrs & attr::E != 0 && !is_own {
            vm.define_own(common, key, &p.to_desc())?;
            vm.delete(g, key)?;
        }
    }
    Ok(())
}
