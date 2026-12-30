//! Attributes of HTML elements that show as properties.
//!
//! The standard has a handful of ways an attribute and a property may stand
//! for each other, and several hundred attributes that use them. The ways are
//! [`As`], and [`MEMBERS`] is the list.

use crate::conv;
use crate::error::dom_error;
use crate::html::*;
use crate::idl::{illegal_this, Attr, Interface};
use crate::number;
use crate::page::{page, Page, Part};
use kobo_dom::{ns, Dom, LocalName, NodeId, Text};
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;
use std::sync::LazyLock;

type Getter = fn(&mut Vm, NodeId) -> Res<Value>;

/// How a property stands for its attribute.
#[derive(Clone, Copy)]
pub enum As {
    Text,
    /// Text for which null means the empty string.
    NullEmpty,
    /// Text without half pairs.
    Usv,
    /// Text, or null for an attribute that is missing.
    OrNull,
    /// An address, given in full.
    Url,
    Flag,
    OneOf(&'static Words),
    /// A whole number, and what it is when missing.
    Long(i32),
    /// The same from zero up; -1 when missing.
    Length,
    Unsigned(u32),
    /// The same for a canvas, which throws once another one draws on it.
    Side(u32),
    /// From one up, and setting zero throws.
    Positive(u32),
    /// From one up, and setting zero sets what it is when missing.
    PositiveOr(u32),
    /// Kept between two ends.
    Within(u32, u32, u32),
    /// A number above zero.
    Above(f64),
    Tokens,
    Element,
    Elements,
    /// These are set like the plain kinds, but have a way of their own to be
    /// read.
    TextBy(Getter),
    LongBy(Getter),
    UnsignedBy(Getter),
    DoubleBy(Getter),
}

/// An attribute that takes one of a few words.
pub struct Words {
    /// What may be written, and what the property then says.
    pub known: &'static [(&'static str, &'static str)],
    /// What the property says without the attribute, `None` being null.
    pub missing: Option<&'static str>,
    pub invalid: &'static str,
}
macro_rules! words {
    ($($word:literal),*; $missing:expr, $invalid:literal) => {
        Words { known: &[$(($word, $word)),*], missing: $missing, invalid: $invalid }
    };
}

static DIR: Words = words!("ltr", "rtl", "auto"; Some(""), "");
static INPUT_MODE: Words = words!("none", "text", "tel", "url", "email", "numeric", "decimal",
    "search"; Some(""), "");
static ENTER_KEY: Words = words!("enter", "done", "go", "next", "previous", "search", "send";
    Some(""), "");
pub static CROSS_ORIGIN: Words = Words {
    known: &[
        ("anonymous", "anonymous"),
        ("", "anonymous"),
        ("use-credentials", "use-credentials"),
    ],
    missing: None,
    invalid: "anonymous",
};
pub static REFERRER: Words = words!("no-referrer", "no-referrer-when-downgrade", "same-origin",
    "origin", "strict-origin", "origin-when-cross-origin", "strict-origin-when-cross-origin",
    "unsafe-url"; Some(""), "");
static LOADING: Words = words!("lazy", "eager"; Some("eager"), "eager");
static PRIORITY: Words = words!("high", "low", "auto"; Some("auto"), "auto");
static DECODING: Words = words!("async", "sync", "auto"; Some("auto"), "auto");
static LINK_AS: Words = words!("fetch", "audio", "document", "embed", "font", "image", "manifest",
    "object", "report", "script", "sharedworker", "style", "track", "video", "worker", "xslt",
    "json", "text"; Some(""), "");
static ON_OFF: Words = words!("on", "off"; Some("on"), "on");
pub static ENCODING: Words = words!("application/x-www-form-urlencoded", "multipart/form-data",
    "text/plain"; Some("application/x-www-form-urlencoded"), "application/x-www-form-urlencoded");
pub static FORM_ENCODING: Words = words!("application/x-www-form-urlencoded",
    "multipart/form-data", "text/plain"; Some(""), "application/x-www-form-urlencoded");
pub static METHOD: Words = words!("get", "post", "dialog"; Some("get"), "get");
pub static FORM_METHOD: Words = words!("get", "post", "dialog"; Some(""), "get");
pub static INPUT_TYPE: Words = words!("hidden", "text", "search", "tel", "url", "email",
    "password", "date", "month", "week", "time", "datetime-local", "number", "range", "color",
    "checkbox", "radio", "file", "submit", "image", "reset", "button"; Some("text"), "text");
pub static COLOR_SPACE: Words = words!("limited-srgb", "display-p3"; Some("limited-srgb"),
    "limited-srgb");
static PRELOAD: Words = Words {
    known: &[
        ("none", "none"),
        ("metadata", "metadata"),
        ("auto", "auto"),
        ("", "auto"),
    ],
    missing: Some("metadata"),
    invalid: "metadata",
};
static TRACK_KIND: Words = words!("subtitles", "captions", "descriptions", "chapters",
    "metadata"; Some("subtitles"), "metadata");
pub fn track_kind(dom: &kobo_dom::Dom, n: NodeId) -> &'static str {
    let kind = dom.attr(n, &kobo_dom::local_name!("kind"));
    TRACK_KIND.say(kind).unwrap_or("subtitles")
}
pub fn is_track_kind(s: &str) -> bool {
    TRACK_KIND.known.iter().any(|w| w.0 == s)
}
static SCOPE: Words = words!("row", "col", "rowgroup", "colgroup"; Some(""), "");
static BEHAVIOR: Words = words!("scroll", "slide", "alternate"; Some("scroll"), "scroll");
static DIRECTION: Words = words!("up", "right", "down", "left"; Some("left"), "left");
pub static POPOVER: Words = Words {
    known: &[
        ("auto", "auto"),
        ("", "auto"),
        ("manual", "manual"),
        ("hint", "hint"),
    ],
    missing: None,
    invalid: "manual",
};
pub static POPOVER_ACTION: Words = words!("toggle", "show", "hide"; Some("toggle"), "toggle");
static SHADOW_MODE: Words = words!("open", "closed"; Some(""), "");
static SHADOW_SLOTS: Words = words!("named", "manual"; Some("named"), "named");

impl Words {
    /// What the property says for this attribute.
    pub fn say(&self, value: Option<&Text>) -> Option<&'static str> {
        match value {
            None => self.missing,
            Some(t) => Some(
                self.known
                    .iter()
                    .find(|w| t.eq_ignore_case(w.0))
                    .map_or(self.invalid, |w| w.1),
            ),
        }
    }
}

/// A property, its attribute (empty when that is the same in lower case), and
/// how the one stands for the other.
type Member = (&'static str, &'static str, As);

const T: As = As::Text;
const F: As = As::Flag;

/// The members the standard gives every element.
#[rustfmt::skip]
static ARIA: &[Member] = &[
    ("role", "", As::OrNull),
    ("ariaActiveDescendantElement", "aria-activedescendant", As::Element),
    ("ariaAtomic", "aria-atomic", As::OrNull),
    ("ariaAutoComplete", "aria-autocomplete", As::OrNull),
    ("ariaBrailleLabel", "aria-braillelabel", As::OrNull),
    ("ariaBrailleRoleDescription", "aria-brailleroledescription", As::OrNull),
    ("ariaBusy", "aria-busy", As::OrNull),
    ("ariaChecked", "aria-checked", As::OrNull),
    ("ariaColCount", "aria-colcount", As::OrNull),
    ("ariaColIndex", "aria-colindex", As::OrNull),
    ("ariaColIndexText", "aria-colindextext", As::OrNull),
    ("ariaColSpan", "aria-colspan", As::OrNull),
    ("ariaControlsElements", "aria-controls", As::Elements),
    ("ariaCurrent", "aria-current", As::OrNull),
    ("ariaDescribedByElements", "aria-describedby", As::Elements),
    ("ariaDescription", "aria-description", As::OrNull),
    ("ariaDetailsElements", "aria-details", As::Elements),
    ("ariaDisabled", "aria-disabled", As::OrNull),
    ("ariaErrorMessageElements", "aria-errormessage", As::Elements),
    ("ariaExpanded", "aria-expanded", As::OrNull),
    ("ariaFlowToElements", "aria-flowto", As::Elements),
    ("ariaHasPopup", "aria-haspopup", As::OrNull),
    ("ariaHidden", "aria-hidden", As::OrNull),
    ("ariaInvalid", "aria-invalid", As::OrNull),
    ("ariaKeyShortcuts", "aria-keyshortcuts", As::OrNull),
    ("ariaLabel", "aria-label", As::OrNull),
    ("ariaLabelledByElements", "aria-labelledby", As::Elements),
    ("ariaLevel", "aria-level", As::OrNull),
    ("ariaLive", "aria-live", As::OrNull),
    ("ariaModal", "aria-modal", As::OrNull),
    ("ariaMultiLine", "aria-multiline", As::OrNull),
    ("ariaMultiSelectable", "aria-multiselectable", As::OrNull),
    ("ariaOrientation", "aria-orientation", As::OrNull),
    ("ariaOwnsElements", "aria-owns", As::Elements),
    ("ariaPlaceholder", "aria-placeholder", As::OrNull),
    ("ariaPosInSet", "aria-posinset", As::OrNull),
    ("ariaPressed", "aria-pressed", As::OrNull),
    ("ariaReadOnly", "aria-readonly", As::OrNull),
    ("ariaRelevant", "aria-relevant", As::OrNull),
    ("ariaRequired", "aria-required", As::OrNull),
    ("ariaRoleDescription", "aria-roledescription", As::OrNull),
    ("ariaRowCount", "aria-rowcount", As::OrNull),
    ("ariaRowIndex", "aria-rowindex", As::OrNull),
    ("ariaRowIndexText", "aria-rowindextext", As::OrNull),
    ("ariaRowSpan", "aria-rowspan", As::OrNull),
    ("ariaSelected", "aria-selected", As::OrNull),
    ("ariaSetSize", "aria-setsize", As::OrNull),
    ("ariaSort", "aria-sort", As::OrNull),
    ("ariaValueMax", "aria-valuemax", As::OrNull),
    ("ariaValueMin", "aria-valuemin", As::OrNull),
    ("ariaValueNow", "aria-valuenow", As::OrNull),
    ("ariaValueText", "aria-valuetext", As::OrNull),
];

#[rustfmt::skip]
static MEMBERS: &[(&Interface, &[Member])] = &[
    (&crate::element::ELEMENT, ARIA),
    (&HTML_ELEMENT, &[
        ("title", "", T),
        ("lang", "", T),
        ("dir", "", As::OneOf(&DIR)),
        ("inert", "", F),
        ("autofocus", "", F),
        ("accessKey", "", T),
        ("inputMode", "", As::OneOf(&INPUT_MODE)),
        ("enterKeyHint", "", As::OneOf(&ENTER_KEY)),
        ("writingSuggestions", "", As::TextBy(crate::global::writing_suggestions)),
        ("autocapitalize", "", As::TextBy(crate::global::autocapitalize)),
        ("headingOffset", "", As::Within(0, 0, 8)),
        ("headingReset", "", F),
        ("popover", "", As::OneOf(&POPOVER)),
    ]),
    (&SVG_ELEMENT, &[
        ("autofocus", "", F),
    ]),
    (&crate::svg::ANCHOR.interface, &[
        ("download", "", T), ("ping", "", As::Usv), ("rel", "", T),
        ("relList", "rel", As::Tokens), ("hreflang", "", T), ("type", "", T),
        ("referrerPolicy", "", As::OneOf(&REFERRER)),
    ]),
    (&crate::svg::SCRIPT.interface, &[
        ("type", "", T), ("crossOrigin", "", As::OneOf(&CROSS_ORIGIN)),
    ]),
    (&crate::svg::STYLE.interface, &[("type", "", T), ("media", "", T), ("title", "", T)]),
    (&MATHML_ELEMENT, &[
        ("autofocus", "", F),
    ]),
    (&MATHML_ANCHOR, &[
        ("target", "", T), ("hreflang", "", T), ("type", "", T), ("download", "", T),
        ("rel", "", T), ("relList", "rel", As::Tokens),
        ("referrerPolicy", "", As::OneOf(&REFERRER)),
    ]),
    (&ANCHOR, &[
        ("target", "", T), ("download", "", T), ("ping", "", As::Usv), ("rel", "", T),
        ("relList", "rel", As::Tokens), ("hreflang", "", T), ("type", "", T),
        ("referrerPolicy", "", As::OneOf(&REFERRER)),
        ("coords", "", T), ("charset", "", T), ("name", "", T), ("rev", "", T), ("shape", "", T),
    ]),
    (&AREA, &[
        ("alt", "", T), ("coords", "", T), ("shape", "", T), ("target", "", T),
        ("download", "", T), ("ping", "", As::Usv), ("rel", "", T), ("relList", "rel", As::Tokens),
        ("referrerPolicy", "", As::OneOf(&REFERRER)), ("hreflang", "", T), ("type", "", T),
        ("noHref", "", F),
    ]),
    (&BASE, &[("target", "", T), ("href", "", As::TextBy(crate::document::base_href))]),
    (&BODY, &[
        ("text", "", As::NullEmpty), ("link", "", As::NullEmpty), ("vLink", "", As::NullEmpty),
        ("aLink", "", As::NullEmpty), ("bgColor", "", As::NullEmpty), ("background", "", T),
    ]),
    (&BR, &[("clear", "", T)]),
    (&BUTTON, &[
        ("disabled", "", F), ("formAction", "", As::TextBy(crate::submit::form_action)),
        ("formEnctype", "", As::OneOf(&FORM_ENCODING)),
        ("formMethod", "", As::OneOf(&FORM_METHOD)), ("formNoValidate", "", F),
        ("formTarget", "", T), ("name", "", T),
        ("type", "", As::TextBy(crate::forms::button_type_value)), ("value", "", T),
        ("commandForElement", "commandfor", As::Element),
        ("command", "", As::TextBy(crate::popover::command)),
        ("popoverTargetElement", "popovertarget", As::Element),
        ("popoverTargetAction", "", As::OneOf(&POPOVER_ACTION)),
    ]),
    (&CANVAS, &[("width", "", As::Side(300)), ("height", "", As::Side(150))]),
    (&CAPTION, &[("align", "", T)]),
    (&CELL, &[
        ("colSpan", "", As::Within(1, 1, 1000)), ("rowSpan", "", As::Within(1, 0, 65534)),
        ("headers", "", T), ("scope", "", As::OneOf(&SCOPE)), ("abbr", "", T), ("align", "", T),
        ("axis", "", T), ("height", "", T), ("width", "", T), ("ch", "char", T),
        ("chOff", "charoff", T), ("noWrap", "", F), ("vAlign", "", T),
        ("bgColor", "", As::NullEmpty),
    ]),
    (&COL, &[
        ("span", "", As::Within(1, 1, 1000)), ("align", "", T), ("ch", "char", T),
        ("chOff", "charoff", T), ("vAlign", "", T), ("width", "", T),
    ]),
    (&DATA, &[("value", "", T)]),
    (&DETAILS, &[("name", "", T), ("open", "", F)]),
    (&DIALOG, &[("open", "", F), ("closedBy", "", As::TextBy(crate::dialog::closed_by))]),
    (&DIRECTORY, &[("compact", "", F)]),
    (&DIV, &[("align", "", T)]),
    (&DLIST, &[("compact", "", F)]),
    (&EMBED, &[
        ("src", "", As::Url), ("type", "", T), ("width", "", T), ("height", "", T),
        ("align", "", T), ("name", "", T), ("hspace", "", As::Unsigned(0)),
        ("vspace", "", As::Unsigned(0)),
    ]),
    (&FIELD_SET, &[("disabled", "", F), ("name", "", T)]),
    (&FONT, &[("color", "", As::NullEmpty), ("face", "", T), ("size", "", T)]),
    (&FORM, &[
        ("acceptCharset", "accept-charset", T),
        ("action", "", As::TextBy(crate::submit::form_action)),
        ("autocomplete", "", As::OneOf(&ON_OFF)), ("enctype", "", As::OneOf(&ENCODING)),
        ("encoding", "enctype", As::OneOf(&ENCODING)), ("method", "", As::OneOf(&METHOD)),
        ("name", "", T), ("noValidate", "", F), ("target", "", T), ("rel", "", T),
        ("relList", "rel", As::Tokens),
    ]),
    (&FRAME, &[
        ("name", "", T), ("scrolling", "", T), ("src", "", As::Url), ("frameBorder", "", T),
        ("longDesc", "", As::Url), ("noResize", "", F), ("marginHeight", "", As::NullEmpty),
        ("marginWidth", "", As::NullEmpty),
    ]),
    (&FRAME_SET, &[("cols", "", T), ("rows", "", T)]),
    (&HEADING, &[("align", "", T)]),
    (&HR, &[
        ("align", "", T), ("color", "", T), ("noShade", "", F), ("size", "", T), ("width", "", T),
    ]),
    (&HTML, &[("version", "", T)]),
    (&IFRAME, &[
        ("src", "", As::Url), ("srcdoc", "", T), ("name", "", T), ("sandbox", "", As::Tokens),
        ("allow", "", T), ("allowFullscreen", "", F), ("width", "", T), ("height", "", T),
        ("referrerPolicy", "", As::OneOf(&REFERRER)), ("loading", "", As::OneOf(&LOADING)),
        ("align", "", T), ("scrolling", "", T), ("frameBorder", "", T), ("longDesc", "", As::Url),
        ("marginHeight", "", As::NullEmpty), ("marginWidth", "", As::NullEmpty),
    ]),
    (&IMAGE, &[
        ("alt", "", T), ("src", "", As::Url), ("srcset", "", As::Usv), ("sizes", "", T),
        ("crossOrigin", "", As::OneOf(&CROSS_ORIGIN)), ("useMap", "", T), ("isMap", "", F),
        ("width", "", As::UnsignedBy(crate::image::width)),
        ("height", "", As::UnsignedBy(crate::image::height)),
        ("referrerPolicy", "", As::OneOf(&REFERRER)), ("decoding", "", As::OneOf(&DECODING)),
        ("loading", "", As::OneOf(&LOADING)), ("fetchPriority", "", As::OneOf(&PRIORITY)),
        ("name", "", T), ("lowsrc", "", As::Url), ("align", "", T), ("hspace", "", As::Unsigned(0)),
        ("vspace", "", As::Unsigned(0)), ("longDesc", "", As::Url), ("border", "", As::NullEmpty),
    ]),
    (&INPUT, &[
        ("accept", "", T), ("alpha", "", F), ("alt", "", T),
        ("autocomplete", "", As::TextBy(crate::forms::autocomplete)),
        ("defaultChecked", "checked", F), ("colorSpace", "", As::OneOf(&COLOR_SPACE)),
        ("dirName", "", T), ("disabled", "", F),
        ("formAction", "", As::TextBy(crate::submit::form_action)),
        ("formEnctype", "", As::OneOf(&FORM_ENCODING)),
        ("formMethod", "", As::OneOf(&FORM_METHOD)), ("formNoValidate", "", F),
        ("formTarget", "", T), ("height", "", As::UnsignedBy(crate::image::height)),
        ("max", "", T), ("maxLength", "", As::Length), ("min", "", T), ("minLength", "", As::Length),
        ("multiple", "", F), ("name", "", T), ("pattern", "", T), ("placeholder", "", T),
        ("readOnly", "", F), ("required", "", F), ("size", "", As::Positive(20)),
        ("src", "", As::Url), ("step", "", T), ("switch", "", F),
        ("type", "", As::OneOf(&INPUT_TYPE)),
        ("width", "", As::UnsignedBy(crate::image::width)), ("defaultValue", "value", T),
        ("align", "", T), ("useMap", "", T), ("popoverTargetElement", "popovertarget", As::Element),
        ("popoverTargetAction", "", As::OneOf(&POPOVER_ACTION)),
    ]),
    (&LABEL, &[("htmlFor", "for", T)]),
    (&LEGEND, &[("align", "", T)]),
    (&LI, &[("value", "", As::Long(0)), ("type", "", T)]),
    (&LINK, &[
        ("href", "", As::Url), ("crossOrigin", "", As::OneOf(&CROSS_ORIGIN)), ("rel", "", T),
        ("as", "", As::OneOf(&LINK_AS)), ("relList", "rel", As::Tokens), ("media", "", T),
        ("integrity", "", T), ("hreflang", "", T), ("type", "", T), ("sizes", "", As::Tokens),
        ("imageSrcset", "", As::Usv), ("imageSizes", "", T),
        ("referrerPolicy", "", As::OneOf(&REFERRER)), ("blocking", "", As::Tokens),
        ("disabled", "", F), ("fetchPriority", "", As::OneOf(&PRIORITY)), ("charset", "", T),
        ("rev", "", T), ("target", "", T),
    ]),
    (&MAP, &[("name", "", T)]),
    (&MARQUEE, &[
        ("behavior", "", As::OneOf(&BEHAVIOR)), ("bgColor", "", T),
        ("direction", "", As::OneOf(&DIRECTION)), ("height", "", T), ("hspace", "", As::Unsigned(0)),
        ("scrollAmount", "", As::Unsigned(6)), ("scrollDelay", "", As::Unsigned(85)),
        ("trueSpeed", "", F), ("vspace", "", As::Unsigned(0)), ("width", "", T),
    ]),
    (&MEDIA, &[
        ("src", "", As::Url), ("crossOrigin", "", As::OneOf(&CROSS_ORIGIN)),
        ("preload", "", As::OneOf(&PRELOAD)), ("autoplay", "", F), ("loop", "", F),
        ("controls", "", F), ("controlsList", "", As::Tokens), ("defaultMuted", "muted", F),
        ("loading", "", As::OneOf(&LOADING)),
    ]),
    (&MENU, &[("compact", "", F)]),
    (&META, &[
        ("name", "", T), ("httpEquiv", "http-equiv", T), ("content", "", T), ("media", "", T),
        ("scheme", "", T),
    ]),
    (&METER, &[
        ("value", "", As::DoubleBy(crate::forms::meter_value)),
        ("min", "", As::DoubleBy(crate::forms::meter_min)),
        ("max", "", As::DoubleBy(crate::forms::meter_max)),
        ("low", "", As::DoubleBy(crate::forms::meter_low)),
        ("high", "", As::DoubleBy(crate::forms::meter_high)),
        ("optimum", "", As::DoubleBy(crate::forms::meter_optimum)),
    ]),
    (&MOD, &[("cite", "", As::Url), ("dateTime", "", T)]),
    (&OBJECT, &[
        ("data", "", As::Url), ("type", "", T), ("name", "", T), ("useMap", "", T),
        ("width", "", T), ("height", "", T), ("align", "", T), ("archive", "", T), ("code", "", T),
        ("declare", "", F), ("hspace", "", As::Unsigned(0)), ("standby", "", T),
        ("vspace", "", As::Unsigned(0)), ("codeBase", "", As::Url), ("codeType", "", T),
        ("border", "", As::NullEmpty),
    ]),
    (&OLIST, &[
        ("reversed", "", F), ("start", "", As::Long(1)), ("type", "", T), ("compact", "", F),
    ]),
    (&OPT_GROUP, &[("disabled", "", F), ("label", "", T)]),
    (&OPTION, &[
        ("disabled", "", F), ("label", "", As::TextBy(crate::choice::option_label)),
        ("defaultSelected", "selected", F), ("value", "", As::TextBy(crate::choice::option_value)),
    ]),
    (&OUTPUT, &[("htmlFor", "for", As::Tokens), ("name", "", T)]),
    (&PARAGRAPH, &[("align", "", T)]),
    (&PARAM, &[("name", "", T), ("value", "", T), ("type", "", T), ("valueType", "", T)]),
    (&PRE, &[("width", "", As::Long(0))]),
    (&PROGRESS, &[
        ("value", "", As::DoubleBy(crate::forms::progress_value)), ("max", "", As::Above(1.0)),
    ]),
    (&QUOTE, &[("cite", "", As::Url)]),
    (&ROW, &[
        ("align", "", T), ("ch", "char", T), ("chOff", "charoff", T), ("vAlign", "", T),
        ("bgColor", "", As::NullEmpty),
    ]),
    (&SCRIPT, &[
        ("src", "", As::Url), ("type", "", T), ("noModule", "", F), ("charset", "", T),
        ("defer", "", F), ("crossOrigin", "", As::OneOf(&CROSS_ORIGIN)), ("integrity", "", T),
        ("referrerPolicy", "", As::OneOf(&REFERRER)), ("blocking", "", As::Tokens),
        ("fetchPriority", "", As::OneOf(&PRIORITY)), ("event", "", T), ("htmlFor", "for", T),
    ]),
    (&SECTION, &[("align", "", T), ("ch", "char", T), ("chOff", "charoff", T), ("vAlign", "", T)]),
    (&SELECT, &[
        ("autocomplete", "", As::TextBy(crate::forms::autocomplete)), ("disabled", "", F),
        ("multiple", "", F), ("name", "", T), ("required", "", F), ("size", "", As::Unsigned(0)),
    ]),
    (&SLOT, &[("name", "", T)]),
    (&SOURCE, &[
        ("src", "", As::Url), ("type", "", T), ("srcset", "", As::Usv), ("sizes", "", T),
        ("media", "", T), ("width", "", As::Unsigned(0)), ("height", "", As::Unsigned(0)),
    ]),
    (&STYLE, &[("media", "", T), ("blocking", "", As::Tokens), ("type", "", T)]),
    (&TABLE, &[
        ("align", "", T), ("border", "", T), ("frame", "", T), ("rules", "", T), ("summary", "", T),
        ("width", "", T), ("bgColor", "", As::NullEmpty), ("cellPadding", "", As::NullEmpty),
        ("cellSpacing", "", As::NullEmpty),
    ]),
    (&TEMPLATE, &[
        ("htmlFor", "for", T), ("shadowRootMode", "", As::OneOf(&SHADOW_MODE)),
        ("shadowRootDelegatesFocus", "", F), ("shadowRootSerializable", "", F),
        ("shadowRootSlotAssignment", "", As::OneOf(&SHADOW_SLOTS)), ("shadowRootClonable", "", F),
    ]),
    (&TEXT_AREA, &[
        ("autocomplete", "", As::TextBy(crate::forms::autocomplete)),
        ("cols", "", As::PositiveOr(20)), ("dirName", "", T), ("disabled", "", F),
        ("maxLength", "", As::Length), ("minLength", "", As::Length), ("name", "", T),
        ("placeholder", "", T), ("readOnly", "", F), ("required", "", F),
        ("rows", "", As::PositiveOr(2)), ("wrap", "", T),
    ]),
    (&TIME, &[("dateTime", "", T)]),
    (&TRACK, &[
        ("kind", "", As::OneOf(&TRACK_KIND)), ("src", "", As::Url), ("srclang", "", T),
        ("label", "", T), ("default", "", F),
    ]),
    (&ULIST, &[("compact", "", F), ("type", "", T)]),
    (&VIDEO, &[
        ("width", "", As::Unsigned(0)), ("height", "", As::Unsigned(0)), ("poster", "", As::Url),
        ("playsInline", "", F),
    ]),
];

/// The attributes' names, in the places of [`MEMBERS`].
static NAMES: LazyLock<Vec<Vec<LocalName>>> = LazyLock::new(|| {
    let name = |m: &Member| {
        if m.1.is_empty() {
            LocalName::from(m.0.to_ascii_lowercase())
        } else {
            LocalName::from(m.1)
        }
    };
    MEMBERS
        .iter()
        .map(|t| t.1.iter().map(name).collect())
        .collect()
});

pub fn install(vm: &mut Vm) {
    for (i, (interface, members)) in MEMBERS.iter().enumerate() {
        let proto = crate::idl::install(vm, interface);
        for (j, m) in members.iter().enumerate() {
            let a = Attr {
                name: m.0,
                get,
                set: Some(set),
                data: (i << 8 | j) as u32,
                unscopable: false,
            };
            crate::idl::members(vm, proto, &[a], &[]);
        }
    }
}

/// The element, the entry, and the attribute's name.
fn entry(vm: &mut Vm, c: &Call) -> Res<(NodeId, &'static Member, &'static LocalName)> {
    let (i, j) = (c.data as usize >> 8, c.data as usize & 255);
    let n = conv::this_element(vm, c)?;
    if !is_a(&page(vm).dom, n, MEMBERS[i].0) {
        return illegal_this(vm);
    }
    Ok((n, &MEMBERS[i].1[j], &NAMES[i][j]))
}

/// Gives an element an attribute, or takes it away, and tells everybody.
pub fn put(vm: &mut Vm, n: NodeId, name: &LocalName, value: Option<Text>) -> Res<()> {
    let dom = &mut page(vm).dom;
    match value {
        Some(t) => dom.set_attr(n, name.clone(), t),
        None => {
            dom.remove_attr(n, name);
        }
    }
    crate::changes::settle(vm)
}

fn whole(t: &Text) -> Option<f64> {
    number::integer(t)
}
const TOP: f64 = 2_147_483_647.0;

/// What `size` and its like say.
pub fn unsigned(t: Option<&Text>, low: f64, missing: u32) -> u32 {
    t.and_then(whole)
        .filter(|&x| x >= low && x <= TOP)
        .map_or(missing, |x| x as u32)
}

fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, m, name) = entry(vm, c)?;
    let t = page(vm).dom.attr(n, name);
    Ok(match m.2 {
        As::Text | As::NullEmpty => match t.cloned() {
            Some(t) => conv::value(vm, &t),
            None => vm.new_str(""),
        },
        As::Usv => {
            let t = t.map(Text::well_formed).unwrap_or_default();
            conv::value(vm, &t)
        }
        As::OrNull => {
            let t = t.cloned();
            conv::value_or_null(vm, t.as_ref())
        }
        As::Url => match t.cloned() {
            Some(t) => {
                let full = address(vm, n, &t);
                match full {
                    Some(s) => vm.new_str(&s),
                    None => conv::value(vm, &t.well_formed()),
                }
            }
            None => vm.new_str(""),
        },
        As::Flag => Value::bool(t.is_some()),
        As::OneOf(w) => match w.say(t) {
            Some(s) => vm.new_str(s),
            None => Value::NULL,
        },
        As::Long(missing) => {
            let x = t
                .and_then(whole)
                .filter(|&x| (-TOP - 1.0..=TOP).contains(&x))
                .map_or(missing, |x| x as i32);
            Value::int(x)
        }
        As::Length => {
            let x = t.and_then(whole).filter(|&x| (0.0..=TOP).contains(&x));
            Value::int(x.map_or(-1, |x| x as i32))
        }
        As::Unsigned(missing) | As::Side(missing) => Value::from_u32(unsigned(t, 0.0, missing)),
        As::Positive(missing) | As::PositiveOr(missing) => {
            Value::from_u32(unsigned(t, 1.0, missing))
        }
        As::Within(missing, low, high) => {
            let x = t.and_then(whole).filter(|&x| x >= 0.0);
            let x = x.map_or(missing, |x| x.clamp(low.into(), high.into()) as u32);
            Value::from_u32(x)
        }
        As::Above(missing) => {
            let x = t.and_then(number::real).filter(|&x| x > 0.0);
            Value::num(x.unwrap_or(missing))
        }
        As::Tokens => return token_list(vm, c, name),
        As::Element => {
            let e = element(vm, n, name);
            crate::page::wrap_or_null(vm, e)
        }
        As::Elements => return elements(vm, n, name),
        As::TextBy(f) | As::LongBy(f) | As::UnsignedBy(f) | As::DoubleBy(f) => return f(vm, n),
    })
}

fn set(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, m, name) = entry(vm, c)?;
    let mut v = c.arg(vm, 0);
    if matches!(&**name, "src" | "srcdoc") {
        // Scripts and pages come from there.
        let text = crate::trusted::comply_attribute(vm, n, (&ns!(), name), v)?;
        v = conv::value(vm, &text);
        vm.root(v);
    }
    let int = |x: f64| Text::from(number::to_text(x));
    let new = match m.2 {
        As::Text | As::TextBy(_) => Some(conv::text(vm, v)?),
        As::NullEmpty => Some(conv::text_null_empty(vm, v)?),
        As::Usv | As::Url => Some(conv::usv(vm, v)?),
        As::OrNull => conv::text_or_null(vm, v)?,
        As::Flag => vm.truthy(v).then(Text::new),
        As::OneOf(w) if w.missing.is_none() => conv::text_or_null(vm, v)?,
        As::OneOf(_) => Some(conv::text(vm, v)?),
        As::Long(_) | As::LongBy(_) => Some(int(conv::long(vm, v)?.into())),
        As::Length => {
            let x = conv::long(vm, v)?;
            if x < 0 {
                return Err(dom_error(
                    vm,
                    "IndexSizeError",
                    "The length cannot be less than zero.",
                ));
            }
            Some(int(x.into()))
        }
        As::Unsigned(missing) | As::Within(missing, ..) => {
            Some(int(up_to(conv::unsigned_long(vm, v)?, missing)))
        }
        As::Side(missing) => {
            let x = conv::unsigned_long(vm, v)?;
            crate::canvas::known_context(vm, c)?;
            Some(int(up_to(x, missing)))
        }
        As::UnsignedBy(_) => Some(int(up_to(conv::unsigned_long(vm, v)?, 0))),
        As::Positive(missing) => {
            let x = conv::unsigned_long(vm, v)?;
            if x == 0 {
                return Err(dom_error(
                    vm,
                    "IndexSizeError",
                    "The number cannot be zero.",
                ));
            }
            Some(int(up_to(x, missing)))
        }
        As::PositiveOr(missing) => {
            let x = conv::unsigned_long(vm, v)?;
            Some(int(up_to(if x == 0 { missing } else { x }, missing)))
        }
        As::Above(_) => {
            let x = conv::double(vm, v)?;
            if x <= 0.0 {
                return Ok(Value::UNDEFINED);
            }
            Some(int(x))
        }
        As::DoubleBy(_) => Some(int(conv::double(vm, v)?)),
        As::Tokens => Some(conv::text(vm, v)?),
        As::Element => {
            let e = if v.is_nullish() {
                None
            } else {
                Some(vec![conv::element(vm, v)?])
            };
            return refer(vm, n, name, e);
        }
        As::Elements => {
            let e = if v.is_nullish() {
                None
            } else {
                let mut all = Vec::new();
                for v in conv::sequence(vm, v)? {
                    all.push(conv::element(vm, v)?);
                }
                Some(all)
            };
            return refer(vm, n, name, e);
        }
    };
    put(vm, n, name, new)?;
    Ok(Value::UNDEFINED)
}
fn up_to(x: u32, missing: u32) -> f64 {
    let x = f64::from(x);
    if x > TOP {
        missing.into()
    } else {
        x
    }
}

// ---- Token lists ----

/// One list object for an element and attribute, kept on the element.
fn token_list(vm: &mut Vm, c: &Call, name: &LocalName) -> Res<Value> {
    let s = page(vm).slots;
    // No element has two of the attributes that share a slot here.
    let slot = match &**name {
        "rel" => s.rel_list,
        "blocking" => s.slot_b,
        _ => s.tokens,
    };
    crate::element::token_list(vm, c, name, slot)
}

// ---- References to other elements ----

/// Elements a script set directly instead of by their identifiers. The
/// attribute is then empty, and forgets them when it is written.
#[derive(Default)]
struct References {
    set: HashMap<(NodeId, LocalName), Vec<NodeId>>,
    /// The array last given out, so that asking twice gives the same one.
    given: HashMap<(NodeId, LocalName), (Vec<NodeId>, Value)>,
    /// The attribute being emptied on behalf of [`refer`].
    writing: bool,
}
impl Part for References {
    fn weigh(&self) -> usize {
        let set = self.set.values().map(|v| 100 + v.len() * 4);
        let given = self.given.values().map(|v| 100 + v.0.len() * 4);
        set.chain(given).sum()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut kobo_js::Marker) {
        for g in self.given.values() {
            m.value(g.1);
        }
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        // A reference does not keep its element, as the standard has it weak.
        self.set.retain(|k, v| {
            v.retain(|&n| !gone(n));
            !gone(k.0)
        });
        self.given.retain(|k, _| !gone(k.0));
    }
}

/// Whether `other` is in the tree of `n` or in one around it, which are the
/// trees `n` may point into.
fn in_scope(dom: &Dom, n: NodeId, other: NodeId) -> bool {
    let root = dom.root(other);
    let mut at = n;
    loop {
        let r = dom.root(at);
        if r == root {
            return true;
        }
        match dom.shadow(r) {
            Some(s) => at = s.host,
            None => return false,
        }
    }
}
/// The element an attribute points to.
pub fn element(vm: &mut Vm, n: NodeId, name: &LocalName) -> Option<NodeId> {
    let key = (n, name.clone());
    if let Some(e) = page(vm).part::<References>().set.get(&key) {
        let e = e.first().copied();
        return e.filter(|&e| in_scope(&page(vm).dom, n, e));
    }
    let dom = &page(vm).dom;
    let id = dom.attr(n, name)?;
    dom.by_id(dom.root(n), id)
}
/// The elements that an attribute leads to, by their ids or as a script has set
/// them. `None` when there is no such attribute.
pub fn referred(p: &Page, n: NodeId, name: &LocalName) -> Option<Vec<NodeId>> {
    let dom = &p.dom;
    let set = p.part_ref::<References>();
    if let Some(all) = set.and_then(|r| r.set.get(&(n, name.clone()))) {
        let all = all.iter().copied();
        return Some(all.filter(|&e| in_scope(dom, n, e)).collect());
    }
    let root = dom.root(n);
    let ids = dom.attr(n, name)?.words();
    Some(ids.iter().filter_map(|id| dom.by_id(root, id)).collect())
}
fn elements(vm: &mut Vm, n: NodeId, name: &LocalName) -> Res<Value> {
    let key = (n, name.clone());
    let Some(found) = referred(page(vm), n, name) else {
        return Ok(Value::NULL);
    };
    if let Some((old, v)) = page(vm).part::<References>().given.get(&key) {
        if *old == found {
            return Ok(*v);
        }
    }
    let values = found.iter().map(|&e| crate::page::wrap(vm, e)).collect();
    let v = conv::frozen(vm, values)?;
    page(vm).part::<References>().given.insert(key, (found, v));
    Ok(v)
}
fn refer(vm: &mut Vm, n: NodeId, name: &LocalName, to: Option<Vec<NodeId>>) -> Res<Value> {
    let key = (n, name.clone());
    let refs = page(vm).part::<References>();
    let Some(to) = to else {
        refs.set.remove(&key);
        put(vm, n, name, None)?;
        return Ok(Value::UNDEFINED);
    };
    refs.writing = true;
    let r = put(vm, n, name, Some(Text::new()));
    let refs = page(vm).part::<References>();
    refs.writing = false;
    refs.set.insert(key, to);
    r?;
    Ok(Value::UNDEFINED)
}
/// The attribute was written, so what a script had set in its place is gone.
pub fn attribute_changed(vm: &mut Vm, n: NodeId, name: &LocalName) {
    if !(name.starts_with("aria-") || matches!(&**name, "popovertarget" | "commandfor")) {
        return;
    }
    let refs = page(vm).part::<References>();
    if !refs.writing && !refs.set.is_empty() {
        refs.set.remove(&(n, name.clone()));
    }
}

/// Whether an element is of this interface or one below it.
pub fn is_a(dom: &kobo_dom::Dom, n: NodeId, i: &'static Interface) -> bool {
    let Some(e) = dom.element(n) else {
        return false;
    };
    let own = if e.name.ns == ns!(html) {
        for_tag(&e.name.local)
    } else {
        interface_of(dom, n)
    };
    std::iter::successors(Some(own), |i| i.parent).any(|x| std::ptr::eq(x, i))
}
