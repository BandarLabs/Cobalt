//! The kinds of events: every interface below `Event`, as one table.
//!
//! What an event adds to its parent nearly always comes from its dictionary
//! unchanged, so a name and a type describe an attribute in full.

use crate::conv::{self, as_node};
use crate::event::{data, make_event, retarget, Event, Target, EVENT};
use crate::idl::{op, ro, rw, Interface, Method, INTERFACE};
use crate::page::page;
use kobo_js::atom::Atom;
use kobo_js::shape::attr;
use kobo_js::vm::NativeFn;
use kobo_js::{Call, Obj, Res, Value, Vm};

/// What an attribute of an event holds, and with it what it is when missing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ty {
    Bool,
    /// A key that is held, known only to `getModifierState`.
    Modifier,
    Long,
    ULong,
    Short,
    UShort,
    Double,
    /// A `double` that is 1 when missing.
    One,
    /// A `double` that is a right angle when missing.
    Upright,
    Float,
    Text,
    /// Text that must be well formed.
    Usv,
    /// Text or null.
    TextOrNull,
    /// Any value; null when missing.
    Any,
    /// Any value; undefined when missing.
    Undefined,
    /// An object that must be given.
    Object,
    /// An `EventTarget` or null.
    Target,
    /// The window or null.
    Window,
    /// An `Element` or null.
    Element,
    /// An object of the interface with this name, or null.
    Of(&'static str),
    /// The same, but it must be given.
    Must(&'static str),
    /// A frozen list of `MessagePort`s.
    Ports,
    /// A frozen list of `FontFace`s.
    Fonts,
    /// A `TouchList`.
    Touches,
    /// A frozen list of cookies, each a name and a value.
    Cookies,
    /// How a move through the history is made; "push" when missing.
    Way,
    /// The same or null.
    WayOrNull,
    /// Whether a rule holds or only tells; "enforce" when missing.
    Force,
    /// A list of objects of an interface that only a method gives away.
    List(&'static str),
    /// A promise, which is one of nothing when missing.
    #[cfg(feature = "offline")]
    Promise,
}
impl Ty {
    fn hidden(self) -> bool {
        matches!(self, Ty::Modifier | Ty::List(_))
    }
}

type Make = Option<(u8, NativeFn)>;
const NEW: Make = Some((1, make_event));
/// For events whose dictionary must be given.
const NEW_WITH: Make = Some((2, make_event));
/// For events that only the browser makes.
const NEVER: Make = None;

/// An event interface whose extra attributes all come from its dictionary.
macro_rules! events {
    ($($id:ident $name:literal : $parent:ident $make:ident [$(($field:literal, $ty:expr)),* $(,)?] $({$($k:ident : $v:expr),* $(,)?})?)*) => {
        $(pub static $id: Interface = Interface {
            name: $name,
            parent: Some(&$parent),
            make: $make,
            later: Some(add_fields),
            $($($k: $v,)*)?
            ..INTERFACE
        };)*
        /// Every event interface with what it adds to its parent.
        pub static KINDS: &[(&Interface, &[(&str, Ty)])] = &[$((&$id, &[$(($field, $ty)),*])),*];
    };
}
events! {
    CUSTOM_EVENT "CustomEvent": EVENT NEW [("detail", Ty::Any)] {
        methods: &[op("initCustomEvent", 1, init).with(0)],
    }
    UI_EVENT "UIEvent": EVENT NEW [
        ("view", Ty::Window), ("detail", Ty::Long), ("which", Ty::ULong),
    ] {
        // Events here are never about something a style sheet made up.
        attrs: &[ro("pseudoTarget", |_, _| Ok(Value::NULL))],
        methods: &[op("initUIEvent", 1, init).with(1)],
    }
    TIME_EVENT "TimeEvent": EVENT NEVER [("view", Ty::Window), ("detail", Ty::Long)]
    FOCUS_EVENT "FocusEvent": UI_EVENT NEW [("relatedTarget", Ty::Target)]
    MOUSE_EVENT "MouseEvent": UI_EVENT NEW [
        ("screenX", Ty::Double), ("screenY", Ty::Double),
        ("clientX", Ty::Double), ("clientY", Ty::Double),
        ("ctrlKey", Ty::Bool), ("shiftKey", Ty::Bool), ("altKey", Ty::Bool), ("metaKey", Ty::Bool),
        ("modifierAltGraph", Ty::Modifier), ("modifierCapsLock", Ty::Modifier),
        ("modifierFn", Ty::Modifier), ("modifierFnLock", Ty::Modifier),
        ("modifierHyper", Ty::Modifier), ("modifierNumLock", Ty::Modifier),
        ("modifierScrollLock", Ty::Modifier), ("modifierSuper", Ty::Modifier),
        ("modifierSymbol", Ty::Modifier), ("modifierSymbolLock", Ty::Modifier),
        ("button", Ty::Short), ("buttons", Ty::UShort), ("relatedTarget", Ty::Target),
        ("movementX", Ty::Double), ("movementY", Ty::Double),
    ] {
        attrs: &[
            ro("pageX", place).with(0), ro("pageY", place).with(1),
            ro("x", place).with(2), ro("y", place).with(3),
            ro("offsetX", place).with(4), ro("offsetY", place).with(5),
            ro("layerX", place).with(0), ro("layerY", place).with(1),
            ro("fromElement", side).with(0), ro("toElement", side).with(1),
        ],
        methods: &[MODIFIER_STATE, op("initMouseEvent", 1, init).with(2)],
    }
    WHEEL_EVENT "WheelEvent": MOUSE_EVENT NEW [
        ("deltaX", Ty::Double), ("deltaY", Ty::Double), ("deltaZ", Ty::Double),
        ("deltaMode", Ty::ULong), ("momentum", Ty::Bool),
    ] {
        consts: &[("DOM_DELTA_PIXEL", 0), ("DOM_DELTA_LINE", 1), ("DOM_DELTA_PAGE", 2)],
        attrs: &[
            ro("wheelDelta", turned).with(0), ro("wheelDeltaX", turned).with(1),
            ro("wheelDeltaY", turned).with(2),
        ],
    }
    DRAG_EVENT "DragEvent": MOUSE_EVENT NEW [("dataTransfer", Ty::Of("DataTransfer"))]
    POINTER_EVENT "PointerEvent": MOUSE_EVENT NEW [
        ("pointerId", Ty::Long), ("width", Ty::One), ("height", Ty::One),
        ("pressure", Ty::Float), ("tangentialPressure", Ty::Float),
        ("tiltX", Ty::Long), ("tiltY", Ty::Long), ("twist", Ty::Long),
        ("altitudeAngle", Ty::Upright), ("azimuthAngle", Ty::Double),
        ("pointerType", Ty::Text), ("isPrimary", Ty::Bool), ("persistentDeviceId", Ty::Long),
        ("coalescedEvents", Ty::List("PointerEvent")),
        ("predictedEvents", Ty::List("PointerEvent")),
    ] {
        methods: &[
            op("getPredictedEvents", 0, hidden_list).with(1),
        ],
    }
    KEYBOARD_EVENT "KeyboardEvent": UI_EVENT NEW [
        ("key", Ty::Text), ("code", Ty::Text), ("location", Ty::ULong),
        ("ctrlKey", Ty::Bool), ("shiftKey", Ty::Bool), ("altKey", Ty::Bool), ("metaKey", Ty::Bool),
        ("modifierAltGraph", Ty::Modifier), ("modifierCapsLock", Ty::Modifier),
        ("modifierFn", Ty::Modifier), ("modifierFnLock", Ty::Modifier),
        ("modifierHyper", Ty::Modifier), ("modifierNumLock", Ty::Modifier),
        ("modifierScrollLock", Ty::Modifier), ("modifierSuper", Ty::Modifier),
        ("modifierSymbol", Ty::Modifier), ("modifierSymbolLock", Ty::Modifier),
        ("repeat", Ty::Bool), ("isComposing", Ty::Bool),
        ("charCode", Ty::ULong), ("keyCode", Ty::ULong),
    ] {
        methods: &[MODIFIER_STATE, op("initKeyboardEvent", 1, init).with(3)],
        consts: &[
            ("DOM_KEY_LOCATION_STANDARD", 0), ("DOM_KEY_LOCATION_LEFT", 1),
            ("DOM_KEY_LOCATION_RIGHT", 2), ("DOM_KEY_LOCATION_NUMPAD", 3),
        ],
    }
    COMPOSITION_EVENT "CompositionEvent": UI_EVENT NEW [("data", Ty::Usv)] {
        methods: &[op("initCompositionEvent", 1, init).with(4)],
    }
    TEXT_EVENT "TextEvent": UI_EVENT NEVER [("data", Ty::Text)] {
        methods: &[op("initTextEvent", 1, init).with(5)],
    }
    INPUT_EVENT "InputEvent": UI_EVENT NEW [
        ("data", Ty::TextOrNull), ("isComposing", Ty::Bool), ("inputType", Ty::Text),
        ("dataTransfer", Ty::Of("DataTransfer")), ("targetRanges", Ty::List("StaticRange")),
    ] {
        methods: &[op("getTargetRanges", 0, hidden_list).with(2)],
    }
    TOUCH_EVENT "TouchEvent": UI_EVENT NEW [
        ("touches", Ty::Touches), ("targetTouches", Ty::Touches), ("changedTouches", Ty::Touches),
        ("ctrlKey", Ty::Bool), ("shiftKey", Ty::Bool), ("altKey", Ty::Bool), ("metaKey", Ty::Bool),
        ("modifierAltGraph", Ty::Modifier), ("modifierCapsLock", Ty::Modifier),
        ("modifierFn", Ty::Modifier), ("modifierFnLock", Ty::Modifier),
        ("modifierHyper", Ty::Modifier), ("modifierNumLock", Ty::Modifier),
        ("modifierScrollLock", Ty::Modifier), ("modifierSuper", Ty::Modifier),
        ("modifierSymbol", Ty::Modifier), ("modifierSymbolLock", Ty::Modifier),
    ] {
        methods: &[MODIFIER_STATE],
    }
    CLIPBOARD_EVENT "ClipboardEvent": EVENT NEW [("clipboardData", Ty::Of("DataTransfer"))]
    MESSAGE_EVENT "MessageEvent": EVENT NEW [
        ("data", Ty::Any), ("origin", Ty::Usv), ("lastEventId", Ty::Text),
        ("source", Ty::Target), ("ports", Ty::Ports),
    ] {
        methods: &[op("initMessageEvent", 1, init).with(6)],
    }
    ERROR_EVENT "ErrorEvent": EVENT NEW [
        ("message", Ty::Text), ("filename", Ty::Usv), ("lineno", Ty::ULong), ("colno", Ty::ULong),
        ("error", Ty::Undefined),
    ]
    PROMISE_REJECTION_EVENT "PromiseRejectionEvent": EVENT NEW_WITH [
        ("promise", Ty::Object), ("reason", Ty::Undefined),
    ]
    PROGRESS_EVENT "ProgressEvent": EVENT NEW [
        ("lengthComputable", Ty::Bool), ("loaded", Ty::Double), ("total", Ty::Double),
    ]
    HASH_CHANGE_EVENT "HashChangeEvent": EVENT NEW [("oldURL", Ty::Usv), ("newURL", Ty::Usv)]
    POP_STATE_EVENT "PopStateEvent": EVENT NEW [
        ("state", Ty::Any), ("hasUAVisualTransition", Ty::Bool),
    ]
    NAVIGATE_EVENT "NavigateEvent": EVENT NEW_WITH [
        ("navigationType", Ty::Way), ("destination", Ty::Must("NavigationDestination")),
        ("canIntercept", Ty::Bool), ("userInitiated", Ty::Bool), ("hashChange", Ty::Bool),
        ("signal", Ty::Must("AbortSignal")), ("formData", Ty::Of("FormData")),
        ("downloadRequest", Ty::TextOrNull), ("info", Ty::Undefined),
        ("hasUAVisualTransition", Ty::Bool), ("sourceElement", Ty::Element),
    ] {
        methods: crate::navigation::EVENT_METHODS,
    }
    NAVIGATION_CURRENT_ENTRY_CHANGE_EVENT "NavigationCurrentEntryChangeEvent": EVENT NEW_WITH [
        ("navigationType", Ty::WayOrNull), ("from", Ty::Must("NavigationHistoryEntry")),
    ]
    FONT_LOAD_EVENT "FontFaceSetLoadEvent": EVENT NEW [("fontfaces", Ty::Fonts)]
    PAGE_TRANSITION_EVENT "PageTransitionEvent": EVENT NEW [("persisted", Ty::Bool)]
    PAGE_SWAP_EVENT "PageSwapEvent": EVENT NEW [
        ("activation", Ty::Of("NavigationActivation")),
        ("viewTransition", Ty::Of("ViewTransition")),
    ]
    PAGE_REVEAL_EVENT "PageRevealEvent": EVENT NEW [
        ("viewTransition", Ty::Of("ViewTransition")),
    ]
    STORAGE_EVENT "StorageEvent": EVENT NEW [
        ("key", Ty::TextOrNull), ("oldValue", Ty::TextOrNull), ("newValue", Ty::TextOrNull),
        ("url", Ty::Usv), ("storageArea", Ty::Of("Storage")),
    ] {
        methods: &[op("initStorageEvent", 1, init).with(7)],
    }
    ANIMATION_PLAYBACK_EVENT "AnimationPlaybackEvent": EVENT NEW [
        ("currentTime", Ty::Any), ("timelineTime", Ty::Any),
    ]
    SECURITY_POLICY_VIOLATION_EVENT "SecurityPolicyViolationEvent": EVENT NEW [
        ("documentURI", Ty::Usv), ("referrer", Ty::Usv), ("blockedURI", Ty::Usv),
        ("violatedDirective", Ty::Text), ("effectiveDirective", Ty::Text),
        ("originalPolicy", Ty::Text), ("sourceFile", Ty::Usv), ("sample", Ty::Text),
        ("disposition", Ty::Force), ("statusCode", Ty::UShort), ("lineNumber", Ty::ULong),
        ("columnNumber", Ty::ULong), ("urlHash", Ty::Text), ("evalHash", Ty::Text),
    ]
    SUBMIT_EVENT "SubmitEvent": EVENT NEW [("submitter", Ty::Of("HTMLElement"))]
    FORM_DATA_EVENT "FormDataEvent": EVENT NEW_WITH [("formData", Ty::Must("FormData"))]
    CLOSE_EVENT "CloseEvent": EVENT NEW [
        ("wasClean", Ty::Bool), ("code", Ty::UShort), ("reason", Ty::Usv),
    ]
    VERSION_CHANGE_EVENT "IDBVersionChangeEvent": EVENT NEW [
        ("oldVersion", Ty::Double), ("newVersion", Ty::Any),
    ]
    TOGGLE_EVENT "ToggleEvent": EVENT NEW [
        ("oldState", Ty::Text), ("newState", Ty::Text), ("source", Ty::Element),
    ]
    AUTO_STATE_EVENT "ContentVisibilityAutoStateChangeEvent": EVENT NEW [("skipped", Ty::Bool)]
    COMMAND_EVENT "CommandEvent": EVENT NEW [("source", Ty::Element), ("command", Ty::Text)]
    ANIMATION_EVENT "AnimationEvent": EVENT NEW [
        ("animationName", Ty::Text), ("elapsedTime", Ty::Double), ("pseudoElement", Ty::Text),
        ("animation", Ty::Of("Animation")),
    ]
    TRANSITION_EVENT "TransitionEvent": EVENT NEW [
        ("propertyName", Ty::Text), ("elapsedTime", Ty::Double), ("pseudoElement", Ty::Text),
        ("animation", Ty::Of("Animation")),
    ]
    MEDIA_ENCRYPTED_EVENT "MediaEncryptedEvent": EVENT NEW [
        ("initDataType", Ty::Text), ("initData", Ty::Any),
    ]
    MEDIA_KEY_MESSAGE_EVENT "MediaKeyMessageEvent": EVENT NEW_WITH [
        ("messageType", Ty::Text), ("message", Ty::Any),
    ]
    MEDIA_QUERY_LIST_EVENT "MediaQueryListEvent": EVENT NEW [
        ("media", Ty::Text), ("matches", Ty::Bool),
    ]
    BEFORE_UNLOAD_EVENT "BeforeUnloadEvent": EVENT NEVER [] {
        attrs: &[rw("returnValue", unload_text, set_unload_text)],
    }
    COOKIE_CHANGE_EVENT "CookieChangeEvent": EVENT NEW [
        ("changed", Ty::Cookies), ("deleted", Ty::Cookies),
    ]
    TRACK_EVENT "TrackEvent": EVENT NEW [("track", Ty::Any)]
    TASK_PRIORITY_CHANGE_EVENT "TaskPriorityChangeEvent": EVENT NEW_WITH [
        ("previousPriority", Ty::Text),
    ]
}

pub fn install(vm: &mut Vm) {
    for (i, _) in KINDS {
        if crate::workers::shows(vm, i.name) {
            crate::idl::install(vm, i);
        }
    }
}

pub fn add_fields(vm: &mut Vm, i: &'static Interface, proto: Obj) {
    for (name, ty) in own_fields(i) {
        if ty.hidden() {
            continue;
        }
        let key = vm.intern(name);
        let label = vm.intern(&format!("get {name}"));
        let get = vm.new_native_data(label, 0, field, key.0);
        let pair = vm.heap.pair(get.into(), Value::UNDEFINED);
        vm.put_new(proto, key, pair, attr::E | attr::C | attr::ACCESSOR);
    }
    // A page that anybody on the way may have changed is not to know as much.
    if std::ptr::eq(i, &POINTER_EVENT) && crate::window::is_secure(vm) {
        let get = op("getCoalescedEvents", 0, hidden_list).with(0);
        crate::idl::members(vm, proto, &[], &[get]);
    }
}
fn own_fields(i: &'static Interface) -> &'static [(&'static str, Ty)] {
    let all = KINDS.iter();
    #[cfg(feature = "offline")]
    let all = all.chain(crate::offline::events::FIELDS);
    #[cfg(feature = "sound")]
    let all = all.chain(crate::audio::events::FIELDS);
    let mut all = all;
    all.find(|k| std::ptr::eq(k.0, i)).map_or(&[], |k| k.1)
}
fn is_modifier(name: &str) -> bool {
    name.starts_with("modifier") || matches!(name, "ctrlKey" | "shiftKey" | "altKey" | "metaKey")
}
/// The fields of an interface with those of its parents, in the order a script
/// can see them being read: the parent's first, each dictionary's by name. The
/// modifiers have a dictionary of their own, which comes before the interface's.
pub fn all_fields(i: &'static Interface) -> Vec<(&'static str, Ty)> {
    let mut out = i.parent.map(all_fields).unwrap_or_default();
    let mut own = own_fields(i).to_vec();
    own.sort_by_key(|f| (!is_modifier(f.0), f.0));
    out.extend(own);
    out
}

fn fractional_pointer(vm: &Vm, e: &Event) -> bool {
    e.is(&POINTER_EVENT)
        && !["click", "auxclick", "contextmenu"]
            .iter()
            .any(|name| vm.heap.atoms.is_named(e.kind, name))
}

/// The old names for what a mouse left and what it came to. The events of a
/// pointer never had them.
fn side(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(e) = vm.host_data::<Event>(c.this) else {
        return crate::idl::illegal_this(vm);
    };
    if e.is(&POINTER_EVENT) {
        return Ok(Value::NULL);
    }
    let mut leaves = ["mouseout", "mouseleave"].iter();
    let leaves = leaves.any(|name| vm.heap.atoms.is_named(e.kind, name));
    // The target is on one side, and what the event also tells of on the other.
    if leaves == (c.data == 0) {
        return Ok(e.target());
    }
    let related = e.related;
    Ok(related.map_or(Value::NULL, |t| t.value(vm)))
}
fn field(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(e) = vm.host_data::<Event>(c.this) else {
        return crate::idl::illegal_this(vm);
    };
    let key = Atom(c.data);
    if let Some(f) = e.fields.iter().find(|f| f.0 == key) {
        let (v, at) = (f.1, e.current);
        // Preserve the original position for offsetX/Y. Only round after
        // mapping into the target's coordinate system.
        if (vm.heap.atoms.is_named(key, "clientX") || vm.heap.atoms.is_named(key, "clientY"))
            && !fractional_pointer(vm, e)
        {
            return Ok(Value::num(vm.to_number(v)?.floor()));
        }
        if let Some(n) = as_node(vm, v).filter(|_| {
            ["source", "sourceElement"]
                .iter()
                .any(|n| vm.intern(n) == key)
        }) {
            // What is behind an event may stand in a shadow tree that whoever
            // listens is not to look into.
            let at = as_node(vm, at);
            let shown = retarget(&page(vm).dom, Target::Node(n), at);
            return Ok(shown.value(vm));
        }
        return Ok(v);
    }
    // `relatedTarget` changes from step to step, so it is kept apart.
    match e.related {
        Some(t) => Ok(t.value(vm)),
        None => Ok(Value::NULL),
    }
}
/// What an event holds under a name.
pub fn field_of(vm: &mut Vm, e: Obj, name: &str) -> Option<Value> {
    let key = vm.intern(name);
    let e = data(vm, e);
    e.fields.iter().find(|f| f.0 == key).map(|f| f.1)
}

/// The value of a member that was given.
pub fn convert(vm: &mut Vm, ty: Ty, v: Value) -> Res<Value> {
    Ok(match ty {
        Ty::Bool | Ty::Modifier => Value::bool(vm.truthy(v)),
        Ty::Long => Value::int(vm.to_int32(v)?),
        Ty::ULong => Value::from_u32(vm.to_uint32(v)?),
        Ty::Short => Value::int(i32::from(vm.to_int32(v)? as i16)),
        Ty::UShort => Value::int(i32::from(vm.to_int32(v)? as u16)),
        Ty::Double | Ty::One | Ty::Upright => Value::num(conv::double(vm, v)?),
        Ty::Float => {
            let x = conv::double(vm, v)? as f32;
            if x.is_infinite() {
                return Err(vm.type_error("The provided float value is non-finite."));
            }
            Value::num(f64::from(x))
        }
        Ty::Text => Value::string(vm.to_string(v)?),
        Ty::Usv => {
            let t = conv::usv(vm, v)?;
            conv::value(vm, &t)
        }
        Ty::TextOrNull if v.is_nullish() => Value::NULL,
        Ty::TextOrNull => Value::string(vm.to_string(v)?),
        Ty::Any | Ty::Undefined => v,
        Ty::Object if v.is_object() => v,
        Ty::Object => return Err(vm.type_error("The provided value is not an object.")),
        Ty::Target | Ty::Window | Ty::Element | Ty::Of(_) if v.is_nullish() => Value::NULL,
        Ty::Target => {
            if Target::of(vm, v).is_none() {
                return Err(vm.type_error("The provided value is not of type 'EventTarget'."));
            }
            v
        }
        Ty::Window => {
            if crate::windows::realm_behind(vm, v).is_none() {
                return Err(vm.type_error("The provided value is not of type 'Window'."));
            }
            v
        }
        Ty::Element => {
            conv::element(vm, v)?;
            v
        }
        Ty::Of(name) | Ty::Must(name) => {
            of_interface(vm, v, name)?;
            v
        }
        Ty::Ports => {
            let list = conv::sequence(vm, v)?;
            for &p in &list {
                of_interface(vm, p, "MessagePort")?;
            }
            conv::frozen(vm, list)?
        }
        Ty::Fonts => {
            let list = conv::sequence(vm, v)?;
            for &f in &list {
                of_interface(vm, f, "FontFace")?;
            }
            conv::frozen(vm, list)?
        }
        Ty::WayOrNull if v.is_null() => v,
        Ty::Way | Ty::WayOrNull => {
            let word = vm.to_text(v)?;
            if !matches!(&*word, "push" | "replace" | "reload" | "traverse") {
                return Err(vm.type_error("The provided value is not a valid NavigationType."));
            }
            vm.new_str(&word)
        }
        Ty::Force => {
            let word = vm.to_text(v)?;
            if !matches!(&*word, "enforce" | "report") {
                let why = "The provided value is not a SecurityPolicyViolationEventDisposition.";
                return Err(vm.type_error(why));
            }
            vm.new_str(&word)
        }
        Ty::Cookies => {
            let mut list = conv::sequence(vm, v)?;
            for x in &mut list {
                *x = crate::cookie_store::copied(vm, *x)?;
            }
            conv::frozen(vm, list)?
        }
        Ty::Touches => {
            let list = conv::sequence(vm, v)?;
            for &t in &list {
                of_interface(vm, t, "Touch")?;
            }
            crate::transfer::touch_list(vm, list)
        }
        Ty::List(name) => {
            let list = conv::sequence(vm, v)?;
            for &x in &list {
                of_interface(vm, x, name)?;
            }
            vm.new_array(list).into()
        }
        #[cfg(feature = "offline")]
        Ty::Promise => crate::streams::resolved(vm, v).into(),
    })
}
/// Throws unless a value is one of the page's own objects of this interface.
fn of_interface(vm: &mut Vm, v: Value, name: &str) -> Res<()> {
    if conv::is_a(vm, v, name) {
        return Ok(());
    }
    Err(vm.type_error(&format!("The provided value is not of type '{name}'.")))
}
/// The value of a member that was not given. Throws when it had to be.
pub fn missing(vm: &mut Vm, ty: Ty) -> Res<Value> {
    Ok(match ty {
        Ty::Bool | Ty::Modifier => Value::FALSE,
        Ty::Long | Ty::ULong | Ty::Short | Ty::UShort | Ty::Double | Ty::Float => Value::ZERO,
        Ty::One => Value::int(1),
        Ty::Upright => Value::num(std::f64::consts::FRAC_PI_2),
        Ty::Text | Ty::Usv => vm.new_str(""),
        Ty::TextOrNull | Ty::Any | Ty::Target | Ty::Window | Ty::Element | Ty::Of(_) => Value::NULL,
        Ty::Undefined => Value::UNDEFINED,
        Ty::Way => vm.new_str("push"),
        Ty::WayOrNull => Value::NULL,
        Ty::Force => vm.new_str("enforce"),
        Ty::Ports | Ty::Fonts | Ty::Cookies => conv::frozen(vm, Vec::new())?,
        Ty::Touches => crate::transfer::touch_list(vm, Vec::new()),
        Ty::List(_) => vm.new_array(Vec::new()).into(),
        #[cfg(feature = "offline")]
        Ty::Promise => crate::streams::resolved(vm, Value::UNDEFINED).into(),
        Ty::Object | Ty::Must(_) => {
            return Err(vm.type_error("A required member of the dictionary is missing."))
        }
    })
}

/// Works out what follows from the members of an event's dictionary together.
/// `given` says which of them were there.
pub fn complete(vm: &mut Vm, e: &mut Event, given: &dyn Fn(&str) -> bool) {
    if e.is(&MOUSE_EVENT) {
        // Only the position of a pointer itself is known in fractions.
        if !fractional_pointer(vm, e) {
            for name in ["screenX", "screenY"] {
                change(vm, e, name, f64::floor);
            }
        }
    }
    if e.is(&POINTER_EVENT) {
        let tilt = given("tiltX") || given("tiltY");
        let angle = given("altitudeAngle") || given("azimuthAngle");
        let read = |vm: &mut Vm, e: &Event, name: &str| {
            let key = vm.intern(name);
            let v = e.fields.iter().find(|f| f.0 == key).map(|f| f.1);
            v.and_then(|v| vm.to_number(v).ok()).unwrap_or(0.0)
        };
        if tilt && !angle {
            let (x, y) = (read(vm, e, "tiltX"), read(vm, e, "tiltY"));
            let (altitude, azimuth) = tilt_to_angles(x, y);
            change(vm, e, "altitudeAngle", |_| altitude);
            change(vm, e, "azimuthAngle", |_| azimuth);
        } else if angle && !tilt {
            let (al, az) = (read(vm, e, "altitudeAngle"), read(vm, e, "azimuthAngle"));
            let (x, y) = angles_to_tilt(al, az);
            change(vm, e, "tiltX", |_| x);
            change(vm, e, "tiltY", |_| y);
        }
    }
}
fn change(vm: &mut Vm, e: &mut Event, name: &str, f: impl Fn(f64) -> f64) {
    let key = vm.intern(name);
    if let Some(x) = e.fields.iter_mut().find(|x| x.0 == key) {
        if let Ok(n) = vm.to_number(x.1) {
            x.1 = Value::num(f(n));
        }
    }
}
/// How a pen leans, from its lean to either side in degrees to its height and
/// direction in radians.
fn tilt_to_angles(x: f64, y: f64) -> (f64, f64) {
    use std::f64::consts::{FRAC_PI_2, PI};
    let azimuth = if x == 0.0 {
        match y {
            y if y > 0.0 => FRAC_PI_2,
            y if y < 0.0 => 3.0 * FRAC_PI_2,
            _ => 0.0,
        }
    } else if y == 0.0 {
        if x < 0.0 {
            PI
        } else {
            0.0
        }
    } else if x.abs() == 90.0 || y.abs() == 90.0 {
        // It lies flat both ways, which no direction describes.
        0.0
    } else {
        let a = y.to_radians().tan().atan2(x.to_radians().tan());
        if a < 0.0 {
            a + 2.0 * PI
        } else {
            a
        }
    };
    let altitude = if x.abs() == 90.0 || y.abs() == 90.0 {
        0.0
    } else if x == 0.0 {
        FRAC_PI_2 - y.to_radians().abs()
    } else if y == 0.0 {
        FRAC_PI_2 - x.to_radians().abs()
    } else {
        let (a, b) = (x.to_radians().tan(), y.to_radians().tan());
        (1.0 / (a * a + b * b).sqrt()).atan()
    };
    (altitude, azimuth)
}
fn angles_to_tilt(altitude: f64, azimuth: f64) -> (f64, f64) {
    use std::f64::consts::PI;
    if altitude == 0.0 {
        // Flat on the ground: all that is left is which way it points.
        let turn = azimuth.rem_euclid(2.0 * PI);
        let half = PI / 2.0;
        let x = if turn == half || turn == 3.0 * half {
            0.0
        } else if turn < half || turn > 3.0 * half {
            90.0
        } else {
            -90.0
        };
        let y = if turn == 0.0 || turn == PI {
            0.0
        } else if turn < PI {
            90.0
        } else {
            -90.0
        };
        return (x, y);
    }
    let t = altitude.tan();
    let x = (azimuth.cos() / t).atan().to_degrees().round();
    let y = (azimuth.sin() / t).atan().to_degrees().round();
    (x + 0.0, y + 0.0)
}

// ---- Setting one up again ----

/// What each `init...Event` method takes after the type and the two flags.
static INITS: &[&[(&str, Ty)]] = &[
    &[("detail", Ty::Any)],
    &[("view", Ty::Window), ("detail", Ty::Long)],
    &[
        ("view", Ty::Window),
        ("detail", Ty::Long),
        ("screenX", Ty::Long),
        ("screenY", Ty::Long),
        ("clientX", Ty::Long),
        ("clientY", Ty::Long),
        ("ctrlKey", Ty::Bool),
        ("altKey", Ty::Bool),
        ("shiftKey", Ty::Bool),
        ("metaKey", Ty::Bool),
        ("button", Ty::Short),
        ("relatedTarget", Ty::Target),
    ],
    &[
        ("view", Ty::Window),
        ("key", Ty::Text),
        ("location", Ty::ULong),
        ("ctrlKey", Ty::Bool),
        ("altKey", Ty::Bool),
        ("shiftKey", Ty::Bool),
        ("metaKey", Ty::Bool),
    ],
    &[("view", Ty::Window), ("data", Ty::Text)],
    &[("view", Ty::Window), ("data", Ty::Text)],
    &[
        ("data", Ty::Any),
        ("origin", Ty::Usv),
        ("lastEventId", Ty::Text),
        ("source", Ty::Target),
        ("ports", Ty::Ports),
    ],
    &[
        ("key", Ty::TextOrNull),
        ("oldValue", Ty::TextOrNull),
        ("newValue", Ty::TextOrNull),
        ("url", Ty::Usv),
        ("storageArea", Ty::Of("Storage")),
    ],
];
/// The text of a `TextEvent` that is given none really is this word.
const TEXT_INIT: u32 = 5;

fn init(vm: &mut Vm, c: &Call) -> Res<Value> {
    if vm.host_data::<Event>(c.this).is_none() {
        return crate::idl::illegal_this(vm);
    }
    let (kind, bubbles, cancelable) = crate::event::init_args(vm, c)?;
    let mut fields = Vec::new();
    for (i, &(name, ty)) in INITS[c.data as usize].iter().enumerate() {
        let v = c.arg(vm, 3 + i);
        let v = match v.is_undefined() {
            true if c.data == TEXT_INIT && name == "data" => vm.new_str("undefined"),
            true => missing(vm, ty)?,
            false => convert(vm, ty, v)?,
        };
        vm.root(v);
        fields.push((vm.intern(name), name, v));
    }
    let Some(o) = c.this.as_object() else {
        return crate::idl::illegal_this(vm);
    };
    if !data(vm, o).restart(kind, bubbles, cancelable) {
        return Ok(Value::UNDEFINED);
    }
    for (key, name, v) in fields {
        if name == "relatedTarget" {
            let t = Target::of(vm, v);
            data(vm, o).related = t;
        } else {
            data(vm, o).set_field(key, v);
        }
    }
    Ok(Value::UNDEFINED)
}

// ---- What is more than a field ----

const MODIFIER_STATE: Method = op("getModifierState", 1, |vm, c| {
    if vm.host_data::<Event>(c.this).is_none() {
        return crate::idl::illegal_this(vm);
    }
    crate::idl::need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let name = vm.to_text(v)?;
    let field = match &*name {
        "Control" => "ctrlKey".to_string(),
        "Shift" => "shiftKey".into(),
        "Alt" => "altKey".into(),
        "Meta" => "metaKey".into(),
        n => format!("modifier{n}"),
    };
    let on = match c.this.as_object() {
        Some(o) => field_of(vm, o, &field) == Some(Value::TRUE),
        None => false,
    };
    Ok(Value::bool(on))
});

/// The positions of a mouse event that follow from the one it was given.
fn place(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(event) = vm.host_data::<Event>(c.this) else {
        return crate::idl::illegal_this(vm);
    };
    let fine = fractional_pointer(vm, event);
    let target = event.target_node();
    let Some(o) = c.this.as_object() else {
        return crate::idl::illegal_this(vm);
    };
    let client = |vm: &mut Vm, name| {
        let v = field_of(vm, o, name).unwrap_or(Value::ZERO);
        vm.to_number(v)
    };
    if matches!(c.data, 4 | 5) {
        // Activating a button without a pointer does not mean a click
        // at the top left of the viewport. Image submitters send (0, 0).
        if event.click_without_position {
            return Ok(Value::ZERO);
        }
        // Scripts may read a retained event after dispatch, when
        // currentTarget is already null but target is still available.
        let point = (client(vm, "clientX")?, client(vm, "clientY")?);
        // Without one it is where the page is told that it was.
        let point = match target {
            None if !fine => (point.0.floor(), point.1.floor()),
            _ => point,
        };
        let local = if let Some(n) = target {
            crate::layout::wait_for(vm, crate::layout::What::Boxes)?;
            crate::geometry::ask(vm, |b, p| b.event_offset(p, n, point)).flatten()
        } else {
            None
        };
        // Until there is a target box, offsets are page coordinates.
        let (x, y) = local.unwrap_or_else(|| {
            let scroll = crate::ui::scrolled(page(vm));
            (point.0 + scroll.0, point.1 + scroll.1)
        });
        let v = if c.data == 4 { x } else { y };
        return Ok(Value::num(if fine { v } else { v.round() + 0.0 }));
    }
    let v = client(
        vm,
        if c.data % 2 == 0 {
            "clientX"
        } else {
            "clientY"
        },
    )?;
    let v = if fine { v } else { v.floor() };
    if matches!(c.data, 2 | 3) {
        return Ok(Value::num(v));
    }
    let scrolled = crate::ui::scrolled(page(vm));
    let by = if c.data % 2 == 0 {
        scrolled.0
    } else {
        scrolled.1
    };
    Ok(Value::num(v + by))
}
/// How far a wheel was turned as browsers said it before there was a standard:
/// the other way round, and 120 for one notch of 100 dots. Pages that move
/// themselves still ask for it, and stand still without an answer.
fn turned(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = c.this.as_object();
    let o = o.filter(|_| vm.host_data::<Event>(c.this).is_some());
    let Some(o) = o else {
        return crate::idl::illegal_this(vm);
    };
    let mut by = |name| match field_of(vm, o, name) {
        Some(v) => vm.to_number(v),
        None => Ok(0.0),
    };
    let (x, y) = (by("deltaX")?, by("deltaY")?);
    let by = match c.data {
        1 => x,
        0 if y == 0.0 => x,
        _ => y,
    };
    // Without a sign when there is nothing, as `-0` is not what pages expect.
    Ok(Value::num((by * -1.2).round() + 0.0))
}
fn hidden_list(vm: &mut Vm, c: &Call) -> Res<Value> {
    let name = ["coalescedEvents", "predictedEvents", "targetRanges"][c.data as usize];
    if vm.host_data::<Event>(c.this).is_none() {
        return crate::idl::illegal_this(vm);
    }
    let list = match c.this.as_object() {
        Some(o) if c.data == 0 => crate::event::moves_of(vm, o),
        Some(o) => field_of(vm, o, name),
        None => None,
    };
    // Nodes of a shadow tree stay hidden from who is outside of it.
    let here = c
        .this
        .as_object()
        .map(|o| crate::event::data(vm, o).current);
    let here = here.filter(|v| v.is_object());
    if name == "targetRanges" && here.is_none() {
        // What a key was about to touch is of no meaning once it has.
        let o = c.this.as_object();
        if o.is_some_and(|o| crate::event::data(vm, o).trusted) {
            return Ok(vm.new_array(Vec::new()).into());
        }
    }
    let here = here.map(|v| crate::conv::as_node(vm, v).unwrap_or_else(|| page(vm).doc()));
    let seen = |vm: &mut Vm, v: Value| {
        let (Some(h), Some(r)) = (here, crate::range::any_ends(vm, v)) else {
            return true;
        };
        let dom = &page(vm).dom;
        let ((a, _), (b, _)) = r;
        let mut root = Some(h);
        let mut roots = Vec::new();
        while let Some(n) = root {
            let top = dom.root(n);
            roots.push(top);
            root = dom.shadow(top).map(|s| s.host);
        }
        roots.contains(&dom.root(a)) && roots.contains(&dom.root(b))
    };
    // A new list each time, so that a script that changes it changes only its own.
    let mut items = match list {
        Some(l) => vm.list_from(l)?,
        None => Vec::new(),
    };
    items.retain(|&v| seen(vm, v));
    Ok(vm.new_array(items).into())
}
fn unload_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Event>(c.this) {
        Some(e) => {
            let v = e.text;
            Ok(if v.is_undefined() { vm.new_str("") } else { v })
        }
        None => crate::idl::illegal_this(vm),
    }
}
fn set_unload_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let v = Value::string(vm.to_string(v)?);
    match vm.host_data_mut::<Event>(c.this) {
        Some(e) => {
            e.text = v;
            Ok(Value::UNDEFINED)
        }
        None => crate::idl::illegal_this(vm),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pen_that_leans_one_way_is_described_the_same_by_tilt_and_by_angles() {
        for (x, y) in [(30.0, 0.0), (0.0, -40.0), (20.0, 50.0), (-35.0, 10.0)] {
            let (altitude, azimuth) = tilt_to_angles(x, y);
            assert_eq!(angles_to_tilt(altitude, azimuth), (x, y));
        }
    }
}

#[cfg(test)]
mod mouse_tests {
    use crate::{LivePage, Options};

    fn page_with(html: &str) -> LivePage {
        let options = Options {
            fonts: Some(std::rc::Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let mut p = LivePage::new(
            "https://a.test/",
            options,
            Box::new(crate::net::Offline::new()),
        );
        p.read(html);
        p.end();
        p
    }

    #[test]
    fn offsets_follow_page_scroll_before_dispatch() {
        let mut p = page_with("<div style='width:4000px;height:10000px'></div>");
        let script = "
            const mouse = new MouseEvent('mousedown', {clientX:10, clientY:20});
            const point = () => [mouse.pageX, mouse.pageY, mouse.offsetX, mouse.offsetY];
            const first = point();
            scrollBy(100, 5000);
            first.concat(point()).join()
        ";
        let result = p.eval(script).unwrap();
        assert_eq!(result, "10,20,10,20,110,5020,110,5020");
    }

    #[test]
    fn clicking_an_image_without_a_pointer_sends_zero_coordinates() {
        for method in ["get", "post"] {
            let mut p = page_with(&format!(
                "<form method={method} action=/send>
                 <input type=image name=other>
                 <input type=image name=pic id=photo value=ignored
                        style='position:absolute;left:80px;top:60px;border:none'>
                 </form>"
            ));
            let script = "
                const seen = [];
                photo.onclick = e => seen.push(e.offsetX, e.offsetY);
                photo.click();
                seen.join()
            ";
            let result = p.eval(script).unwrap();
            assert_eq!(result, "0,0");
            let asks = p.asks();
            let sent = asks
                .iter()
                .find_map(|ask| match ask {
                    crate::ask::Ask::Go(to) => Some(to),
                    _ => None,
                })
                .expect("the image submitted the form");
            if method == "get" {
                assert_eq!(sent.url, "https://a.test/send?pic.x=0&pic.y=0");
            } else {
                assert_eq!(sent.body.as_slice(), b"pic.x=0&pic.y=0");
            }
        }

        // A script can supply the same pointerId with an actual position.
        let mut p = page_with(
            "<input id=photo type=image style='position:absolute;left:80px;top:60px;border:none'>",
        );
        let script = "
            const click = new PointerEvent('click', {pointerId:-1,clientX:82,clientY:66});
            photo.dispatchEvent(click);
            [click.offsetX, click.offsetY].join()
        ";
        let result = p.eval(script).unwrap();
        assert_eq!(result, "2,6");
    }

    #[test]
    fn offsets_use_the_targets_padding_edge_even_after_dispatch() {
        let mut p = page_with("<body><canvas id=plot style='position:absolute;left:8px;top:46.5px;border:3px solid;padding:5px'></canvas>");
        let result = p.eval("
            const seen = [];
            const event = new MouseEvent('mousemove', {clientX:142.875, clientY:138.125, bubbles:true});
            document.body.addEventListener('mousemove', e => seen.push(e.offsetX, e.offsetY));
            seen.push(event.clientX, event.y, event.offsetX, event.offsetY);
            plot.dispatchEvent(event);
            seen.push(event.offsetX, event.offsetY);
            const pen = new PointerEvent('pointermove', {clientX:142.875, clientY:138.125});
            plot.dispatchEvent(pen);
            seen.push(pen.offsetX, pen.offsetY);
            event.initMouseEvent('mousemove', true, false, window, 0, 0, 0, 5, 7);
            seen.push(event.offsetX, event.offsetY);
            plot.style.transformOrigin = '0 0';
            plot.style.transform = 'scale(2)';
            const scaled = new MouseEvent('mousemove', {clientX:40, clientY:86.5});
            plot.dispatchEvent(scaled);
            seen.push(scaled.offsetX, scaled.offsetY);
            seen.join()
        ").unwrap();
        assert_eq!(
            result,
            "142,138,142,138,132,89,132,89,131.875,88.625,5,7,13,17"
        );
    }
}
