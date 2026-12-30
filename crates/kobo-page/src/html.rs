//! The interfaces of HTML elements, and what each kind of element does.

use crate::element::ELEMENT;
use crate::idl::{Interface, INTERFACE};
use crate::page::{page, Page};
use kobo_dom::{local_name, ns, Data, Dom, LocalName, NodeId, Text};
use kobo_js::{Obj, Res, Value, Vm};
use std::collections::HashMap;
use std::sync::LazyLock;

pub static HTML_ELEMENT: Interface = Interface {
    name: "HTMLElement",
    parent: Some(&ELEMENT),
    make: Some((0, crate::custom::html_constructor)),
    later: Some(|vm, _, proto| crate::handler::install(vm, proto, crate::handler::GLOBAL)),
    ..INTERFACE
};
pub static HTML_UNKNOWN_ELEMENT: Interface = Interface {
    name: "HTMLUnknownElement",
    parent: Some(&HTML_ELEMENT),
    ..INTERFACE
};
pub static SVG_ELEMENT: Interface = Interface {
    name: "SVGElement",
    parent: Some(&ELEMENT),
    later: Some(|vm, _, proto| crate::handler::install(vm, proto, crate::handler::GLOBAL)),
    ..INTERFACE
};
pub static MATHML_ELEMENT: Interface = Interface {
    name: "MathMLElement",
    parent: Some(&ELEMENT),
    later: Some(|vm, _, proto| crate::handler::install(vm, proto, crate::handler::GLOBAL)),
    ..INTERFACE
};
/// A link within a formula.
pub static MATHML_ANCHOR: Interface = Interface {
    name: "MathMLAnchorElement",
    parent: Some(&MATHML_ELEMENT),
    ..INTERFACE
};

/// The interfaces that add nothing yet, and the tags each is for.
macro_rules! plain {
    ($($id:ident $name:literal [$($tag:literal),*])*) => {
        $(pub static $id: Interface = Interface {
            name: $name,
            parent: Some(&HTML_ELEMENT),
            make: Some((0, crate::custom::html_constructor)),
            ..INTERFACE
        };)*
        static PLAIN: &[(&Interface, &[&'static str])] = &[$((&$id, &[$($tag),*])),*];
    };
}
plain! {
    ANCHOR "HTMLAnchorElement" ["a"]
    AREA "HTMLAreaElement" ["area"]
    BASE "HTMLBaseElement" ["base"]
    BODY "HTMLBodyElement" ["body"]
    BR "HTMLBRElement" ["br"]
    BUTTON "HTMLButtonElement" ["button"]
    CANVAS "HTMLCanvasElement" ["canvas"]
    DATA "HTMLDataElement" ["data"]
    DATA_LIST "HTMLDataListElement" ["datalist"]
    DETAILS "HTMLDetailsElement" ["details"]
    DIALOG "HTMLDialogElement" ["dialog"]
    DIRECTORY "HTMLDirectoryElement" ["dir"]
    DIV "HTMLDivElement" ["div"]
    DLIST "HTMLDListElement" ["dl"]
    EMBED "HTMLEmbedElement" ["embed"]
    FIELD_SET "HTMLFieldSetElement" ["fieldset"]
    FONT "HTMLFontElement" ["font"]
    FORM "HTMLFormElement" ["form"]
    FRAME "HTMLFrameElement" ["frame"]
    FRAME_SET "HTMLFrameSetElement" ["frameset"]
    HEAD "HTMLHeadElement" ["head"]
    HEADING "HTMLHeadingElement" ["h1", "h2", "h3", "h4", "h5", "h6"]
    HR "HTMLHRElement" ["hr"]
    HTML "HTMLHtmlElement" ["html"]
    IFRAME "HTMLIFrameElement" ["iframe"]
    IMAGE "HTMLImageElement" ["img"]
    INPUT "HTMLInputElement" ["input"]
    LABEL "HTMLLabelElement" ["label"]
    LEGEND "HTMLLegendElement" ["legend"]
    LI "HTMLLIElement" ["li"]
    LINK "HTMLLinkElement" ["link"]
    MAP "HTMLMapElement" ["map"]
    MARQUEE "HTMLMarqueeElement" ["marquee"]
    MENU "HTMLMenuElement" ["menu"]
    META "HTMLMetaElement" ["meta"]
    METER "HTMLMeterElement" ["meter"]
    MOD "HTMLModElement" ["ins", "del"]
    OBJECT "HTMLObjectElement" ["object"]
    OLIST "HTMLOListElement" ["ol"]
    OPT_GROUP "HTMLOptGroupElement" ["optgroup"]
    OPTION "HTMLOptionElement" ["option"]
    OUTPUT "HTMLOutputElement" ["output"]
    PARAGRAPH "HTMLParagraphElement" ["p"]
    PARAM "HTMLParamElement" ["param"]
    PICTURE "HTMLPictureElement" ["picture"]
    PRE "HTMLPreElement" ["pre", "listing", "xmp"]
    PROGRESS "HTMLProgressElement" ["progress"]
    QUOTE "HTMLQuoteElement" ["blockquote", "q"]
    SCRIPT "HTMLScriptElement" ["script"]
    SELECT "HTMLSelectElement" ["select"]
    SLOT "HTMLSlotElement" ["slot"]
    SOURCE "HTMLSourceElement" ["source"]
    SPAN "HTMLSpanElement" ["span"]
    STYLE "HTMLStyleElement" ["style"]
    TABLE "HTMLTableElement" ["table"]
    CAPTION "HTMLTableCaptionElement" ["caption"]
    CELL "HTMLTableCellElement" ["td", "th"]
    COL "HTMLTableColElement" ["col", "colgroup"]
    ROW "HTMLTableRowElement" ["tr"]
    SECTION "HTMLTableSectionElement" ["tbody", "thead", "tfoot"]
    TEMPLATE "HTMLTemplateElement" ["template"]
    TEXT_AREA "HTMLTextAreaElement" ["textarea"]
    TIME "HTMLTimeElement" ["time"]
    TITLE "HTMLTitleElement" ["title"]
    ULIST "HTMLUListElement" ["ul"]
}
pub static TRACK: Interface = Interface {
    name: "HTMLTrackElement",
    parent: Some(&HTML_ELEMENT),
    make: Some((0, crate::custom::html_constructor)),
    consts: crate::tracks::STATES,
    ..INTERFACE
};
pub static MEDIA: Interface = Interface {
    name: "HTMLMediaElement",
    parent: Some(&HTML_ELEMENT),
    consts: crate::media::CONSTANTS,
    ..INTERFACE
};
pub static AUDIO: Interface = Interface {
    name: "HTMLAudioElement",
    parent: Some(&MEDIA),
    make: Some((0, crate::custom::html_constructor)),
    ..INTERFACE
};
pub static VIDEO: Interface = Interface {
    name: "HTMLVideoElement",
    parent: Some(&MEDIA),
    make: Some((0, crate::custom::html_constructor)),
    ..INTERFACE
};
/// Tags of plain `HTMLElement`s.
const BARE: &[&str] = &[
    "abbr",
    "acronym",
    "address",
    "article",
    "aside",
    "b",
    "basefont",
    "bdi",
    "bdo",
    "big",
    "center",
    "cite",
    "code",
    "dd",
    "dfn",
    "dt",
    "em",
    "figcaption",
    "figure",
    "footer",
    "header",
    "hgroup",
    "i",
    "kbd",
    "main",
    "mark",
    "nav",
    "nobr",
    "noembed",
    "noframes",
    "noscript",
    "plaintext",
    "rb",
    "rp",
    "rt",
    "rtc",
    "ruby",
    "s",
    "samp",
    "search",
    "section",
    "small",
    "strike",
    "strong",
    "sub",
    "summary",
    "sup",
    "tt",
    "u",
    "var",
    "wbr",
];

pub fn install(vm: &mut Vm) {
    for i in [
        &HTML_ELEMENT,
        &HTML_UNKNOWN_ELEMENT,
        &SVG_ELEMENT,
        &MATHML_ELEMENT,
        &MATHML_ANCHOR,
    ] {
        crate::idl::install(vm, i);
    }
    for (i, _) in PLAIN {
        crate::idl::install(vm, i);
    }
    for i in [&AUDIO, &VIDEO, &TRACK] {
        crate::idl::install(vm, i);
    }
    for i in [&BODY, &FRAME_SET] {
        let proto = crate::idl::install(vm, i);
        crate::handler::install(vm, proto, crate::handler::WINDOW);
    }
    crate::global::install(vm);
    crate::links::install(vm);
    crate::tables::install(vm);
    crate::popover::install(vm);
    crate::dialog::install(vm);
    crate::image::install(vm);
    crate::frame::install(vm);
    crate::legacy::install(vm);
    crate::named::install(vm);
    crate::media::install(vm);
    crate::media_session::install(vm);
    crate::tracks::install(vm);
    crate::matrix::install(vm);
    crate::svg::install(vm);
    crate::canvas::install(vm);
    crate::fonts::install(vm);
    crate::animation::install(vm);
}

/// The interface a node's object has.
pub fn interface_of(dom: &Dom, n: NodeId) -> &'static Interface {
    match &dom.node(n).data {
        Data::Document(d) if d.html => &crate::document::HTML_DOCUMENT,
        Data::Document(d) if d.has_window => &crate::document::DOCUMENT,
        Data::Document(_) => &crate::document::XML_DOCUMENT,
        Data::Doctype(_) => &crate::node::DOCTYPE,
        Data::Fragment(None) => &crate::document::FRAGMENT,
        Data::Fragment(Some(_)) => &crate::document::SHADOW_ROOT,
        Data::Text(_) => &crate::node::TEXT,
        Data::CData(_) => &crate::node::CDATA,
        Data::Comment(_) => &crate::node::COMMENT,
        Data::Instruction(_) => &crate::node::INSTRUCTION,
        Data::Attr { .. } => &crate::element::ATTR,
        Data::Element(e) if e.name.ns == ns!(html) => for_tag(&e.name.local),
        Data::Element(e) if e.name.ns == ns!(svg) => crate::svg::for_tag(&e.name.local),
        Data::Element(e) if e.name.ns == ns!(mathml) => match &*e.name.local {
            "a" => &MATHML_ANCHOR,
            _ => &MATHML_ELEMENT,
        },
        Data::Element(_) | Data::Free(_) => &ELEMENT,
    }
}
/// The interfaces by tag. Every use of a member asks, so it has to be quick.
static BY_TAG: LazyLock<HashMap<&'static str, &'static Interface>> = LazyLock::new(|| {
    let mut map: HashMap<&'static str, &'static Interface> = HashMap::new();
    for (i, tags) in PLAIN {
        map.extend(tags.iter().map(|&t| (t, *i)));
    }
    map.extend(BARE.iter().map(|&t| (t, &HTML_ELEMENT)));
    map.insert("audio", &AUDIO);
    map.insert("track", &TRACK);
    map.insert("video", &VIDEO);
    map
});
pub fn for_tag(local: &str) -> &'static Interface {
    if let Some(i) = BY_TAG.get(local) {
        return i;
    }
    if kobo_dom::tree::valid_custom_name(local) {
        return &HTML_ELEMENT;
    }
    &HTML_UNKNOWN_ELEMENT
}
/// The tokens a list such as `link.relList` knows, for `supports()`.
pub fn supported_tokens(tag: &str, attr: &LocalName) -> Option<&'static [&'static str]> {
    match (tag, &**attr) {
        ("a" | "area" | "form", "rel") => Some(&["noopener", "noreferrer", "opener"]),
        ("link", "rel") => Some(&[
            "alternate",
            "expect",
            "stylesheet",
            "icon",
            "preload",
            "modulepreload",
            "prefetch",
        ]),
        ("link" | "script" | "style", "blocking") => Some(&["render"]),
        ("iframe", "sandbox") => Some(&[
            "allow-downloads",
            "allow-forms",
            "allow-pointer-lock",
            "allow-popups",
            "allow-popups-to-escape-sandbox",
            "allow-same-origin",
            "allow-scripts",
            "allow-storage-access-by-user-activation",
            "allow-top-navigation",
            "allow-top-navigation-by-user-activation",
        ]),
        (_, "focusgroup") => Some(&crate::focus::group::WORDS),
        _ => None,
    }
}

/// The form a control belongs to.
pub fn form_owner(p: &Page, n: NodeId) -> Option<NodeId> {
    crate::forms::owner(p, n)
}
/// An address in an attribute, in full. `None` when it is not one.
pub fn address(vm: &mut Vm, n: NodeId, t: &Text) -> Option<String> {
    let doc = page(vm).dom.node(n).doc;
    let base = crate::document::base_url(vm, doc);
    let t = t.to_str();
    if t.is_ascii() && !t.contains(crate::url::SHIFTS) {
        return crate::url::resolve(&base, &t);
    }
    let dom = &page(vm).dom;
    let encoding = dom
        .document(doc)
        .and_then(|d| encoding_rs::Encoding::for_label(d.charset.as_bytes()));
    let encoding = encoding.unwrap_or(encoding_rs::UTF_8).output_encoding();
    crate::url::resolve_in(&base, &t, encoding)
}

// ---- What elements do of their own accord ----

/// A node came into a document.
pub fn connected(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    // Most of a page is text and elements that do nothing of their own.
    let Some(e) = p.dom.element(n) else {
        return match crate::css::sheets::is_instruction(&p.dom, n) {
            true => crate::css::sheets::link(vm, n),
            false => Ok(()),
        };
    };
    let asks = |a: &kobo_dom::Attribute| {
        a.name.local == local_name!("nonce") || a.name.local == local_name!("style")
    };
    if e.attrs.iter().any(asks) {
        crate::global::hide_nonce(vm, n);
        crate::css::style::ask_about_inline(vm, n);
    }
    let p = page(vm);
    let Some(name) = p.dom.element(n).map(|e| &e.name) else {
        return Ok(());
    };
    if name.ns == ns!(html)
        && matches!(
            name.local,
            local_name!("div")
                | local_name!("span")
                | local_name!("p")
                | local_name!("a")
                | local_name!("li")
                | local_name!("ul")
                | local_name!("tr")
                | local_name!("td")
                | local_name!("b")
                | local_name!("i")
                | local_name!("br")
                | local_name!("label")
                | local_name!("button")
        )
    {
        return Ok(());
    }
    if crate::script::is_script(p, n) {
        let done = crate::script::prepare(vm, n);
        crate::held::look(vm, n);
        return done;
    }
    if p.dom.is_style(n) {
        let done = crate::css::sheets::style(vm, n);
        crate::held::look(vm, n);
        return done;
    }
    if p.dom.is_html(n, &local_name!("link")) {
        let done = crate::css::sheets::link(vm, n);
        crate::held::look(vm, n);
        return done;
    }
    if p.dom.is_html(n, &local_name!("meta")) {
        crate::csp::meta(vm, n);
        crate::fetch::policy::meta(vm, n);
        crate::css::scheme::meta(vm, n);
        crate::frame::sizing::meta(vm, n);
        crate::css::sheets::meta(vm, n);
        return crate::refresh::meta(vm, n);
    }
    if name.ns == ns!(svg) {
        crate::svg::moves::connected(vm, n);
    }
    let p = page(vm);
    crate::forms::placed(p, n);
    let picture = crate::image::connected(vm, n);
    crate::media::connected(vm, n);
    let frame = crate::frame::connected(vm, n);
    crate::dialog::open_changed(vm, n);
    picture.and(frame)
}
/// The parser made an element that fetches something.
pub fn read(vm: &mut Vm, n: NodeId) -> Res<()> {
    crate::media::cloned(vm, n);
    crate::image::cloned(vm, n)
}
pub fn disconnected(vm: &mut Vm, top: NodeId) -> Res<()> {
    // appendChild and insertBefore can reconnect the subtree before
    // disconnection is observed. Its sheets survived but changed order.
    if page(vm).dom.node(top).connected {
        crate::css::sheets::moved(vm, top);
    }
    crate::css::sheets::removed(vm);
    crate::css::scheme::removed(vm, top);
    crate::forms::taken(page(vm), top);
    crate::frame::disconnected(vm, top);
    crate::dialog::removed(vm, top);
    crate::media::disconnected(vm, top);
    crate::image::disconnected(vm);
    crate::whole::removed(vm, top);
    crate::pointer_lock::removed(vm, top);
    crate::popover::removed(vm, top)
}
pub fn attribute_changed(
    vm: &mut Vm,
    n: NodeId,
    name: &LocalName,
    old: Option<&Text>,
    new: Option<&Text>,
) -> Res<()> {
    if *name == local_name!("style") {
        crate::css::style::ask_about_inline(vm, n);
    }
    let p = page(vm);
    if !p.dom.element(n).is_some_and(|e| e.name.ns == ns!(html)) {
        crate::global::attribute_changed(vm, n, name);
        crate::reflect::attribute_changed(vm, n, name);
        crate::image::attribute_changed(vm, n, name, [old, new])?;
        let says_more = matches!(&**name, "media" | "type") && old != new;
        if says_more && page(vm).dom.is_style(n) {
            crate::css::sheets::attribute_changed(vm, n, name)?;
        }
        crate::svg::moves::attribute_changed(vm, n);
        return Ok(());
    }
    crate::global::attribute_changed(vm, n, name);
    crate::reflect::attribute_changed(vm, n, name);
    crate::forms::attribute_changed(vm, n, name, old, new)?;
    crate::image::attribute_changed(vm, n, name, [old, new])?;
    crate::frame::attribute_changed(vm, n, name)?;
    crate::media::attribute_changed(vm, n, name, new);
    if matches!(&**name, "width" | "height") && crate::reflect::is_a(&page(vm).dom, n, &CANVAS) {
        crate::canvas::resized(vm, n);
    }
    let p = page(vm);
    match &**name {
        "selected"
            if p.dom.is_html(n, &local_name!("option")) && old.is_some() != new.is_some() =>
        {
            crate::choice::selected_changed(p, n, new.is_some());
            crate::selected::option_chosen(vm, n)?;
        }
        "multiple" | "size" if crate::choice::is_select(&p.dom, n) => {
            let one_now = **name == *"multiple" && new.is_none();
            crate::choice::kind_changed(p, n, one_now);
            crate::selected::kind_changed(vm, n, one_now)?;
            if crate::css::based::is_any() {
                // Whether it is a list or opens one decides which rules it has.
                page(vm).dom.looks_otherwise(n);
            }
        }
        "id" if p.dom.is_html(n, &local_name!("form")) => {
            crate::forms::renamed(p, [old, new]);
        }
        "popover" => crate::popover::attribute_changed(vm, n)?,
        // What has the focus may have to give it up, which a frame sees to.
        "inert" => page(vm).tasks.draw(),
        "open" => crate::dialog::open_changed(vm, n),
        "href" | "rel" | "disabled" | "media" | "type" | "title" | "as" | "crossorigin"
        | "imagesrcset" | "imagesizes" => {
            if &**name == "disabled" && new.is_none() {
                crate::choice::enabled(p, n);
                crate::selected::enabled(vm, n)?;
            }
            // Many pages say what a link is each time it has loaded, and would
            // load it for ever.
            if old != new {
                crate::css::sheets::attribute_changed(vm, n, name)?;
                crate::held::look(vm, n);
            }
        }
        "blocking" => crate::held::look(vm, n),
        "name" | "content" if p.dom.is_html(n, &local_name!("meta")) => {
            // The one that was changed last counts, wherever it stands.
            crate::fetch::policy::meta(vm, n);
            crate::css::scheme::meta(vm, n);
            crate::frame::sizing::meta(vm, n);
        }
        _ => {}
    }
    Ok(())
}
/// A copy was made: what is not in the tree has to be copied along.
pub fn cloned(vm: &mut Vm, from: NodeId, to: NodeId, deep: bool) -> Res<()> {
    copied(vm, from, to)?;
    if !deep || page(vm).dom.first(from).is_none() {
        return Ok(());
    }
    let dom = &page(vm).dom;
    let pairs = dom.descendants(from).zip(dom.descendants(to));
    let pairs: Vec<_> = pairs.filter(|p| dom.is_element(p.0)).collect();
    for (from, to) in pairs {
        copied(vm, from, to)?;
    }
    Ok(())
}
fn copied(vm: &mut Vm, from: NodeId, to: NodeId) -> Res<()> {
    let p = page(vm);
    crate::global::cloned(p, from, to);
    crate::forms::cloned(p, from, to);
    crate::choice::cloned(p, from, to);
    crate::media::cloned(vm, to);
    crate::image::cloned(vm, to)
}

/// Whether a click on this does something.
pub fn can_activate(p: &Page, n: NodeId) -> bool {
    crate::ui::can_activate(p, n)
        || crate::forms::is_input(&p.dom, n) && crate::forms::is_labelable(&p.dom, n)
        || p.dom.is_html(n, &local_name!("button"))
}
/// What has to be put back when the click is canceled.
pub type Before = Option<Value>;
pub fn before_activation(vm: &mut Vm, n: NodeId) -> Before {
    crate::forms::before_tap(page(vm), n)
}
pub fn undo_activation(vm: &mut Vm, _: NodeId, before: Before) {
    crate::forms::undo_tap(page(vm), before);
}
pub fn activate(vm: &mut Vm, n: NodeId, e: Obj) -> Res<()> {
    if crate::ui::can_activate(page(vm), n) {
        return crate::ui::activate(vm, n, e);
    }
    crate::forms::tapped(vm, n, e)
}
