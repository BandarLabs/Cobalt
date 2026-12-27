//! The page as it stands, as HTML that needs no scripts.
//!
//! Browse lays pages out from HTML and knows nothing of scripts, so a live
//! page is handed to it as a document that already looks the way the scripts
//! left it: shadow trees in place, controls with what was typed in them, and no
//! scripts. A tap has to find its way back to the element it landed on, so
//! everything that can be tapped is written as a link whose fragment carries
//! the element's number. Links are the one thing that both of Browse's views
//! already follow from the page to the glass.

use crate::css::{self, cascade};
use crate::fill::marked_name;
use crate::forms;
use crate::page::{page, Page};
use kobo_dom::local_name;
use kobo_dom::text::Text;
use kobo_dom::tree::{written, Data, NodeId};
use kobo_dom::write::{escape_attr, escape_text, is_void};
use kobo_dom::{LocalName, QualName};
use kobo_js::Vm;
use std::borrow::Cow;

/// What the fragment of a link that carries an element's number begins with.
/// The fragment the page gave it, if any, follows after another dash.
pub const MARK: &str = "kobo-tap-";

/// Says that a button does something, as the layout looks for it.
const LIVE: &str = "data-kobo-live";

/// Takes a link apart into the element it stands for and the address the page
/// gave it, which is `None` for an element that was no link.
pub fn unmark(address: &str) -> Option<(u32, Option<String>)> {
    let (start, fragment) = address.split_once('#')?;
    let rest = fragment.strip_prefix(MARK)?;
    let (number, rest) = rest.split_once('-')?;
    let number = number.parse().ok()?;
    let own = match rest.split_at_checked(1)? {
        ("n", _) => None,
        ("l", _) => Some(start.to_string()),
        ("f", fragment) => Some(format!("{start}#{fragment}")),
        _ => return None,
    };
    Some((number, own))
}

fn marked(href: Option<&str>, n: NodeId) -> String {
    let Some(href) = href else {
        return format!("#{MARK}{}-n", n.raw());
    };
    match href.split_once('#') {
        None => format!("{}#{MARK}{}-l", href.trim(), n.raw()),
        Some((start, fragment)) => format!("{}#{MARK}{}-f{fragment}", start.trim(), n.raw()),
    }
}

/// Elements that say nothing. What is written for browsers that run no
/// scripts counts only when none are run.
fn left_out(local: &str, scripting: bool) -> bool {
    matches!(local, "script" | "template") || (scripting && local == "noscript")
}

/// Whether a tap on this element would mean something to the page's scripts,
/// as far as can be told without asking them. A page that listens at its root
/// for everything gives no sign, so what an element says of itself counts too.
fn can_be_tapped(vm: &mut Vm, n: NodeId, local: &str) -> bool {
    if matches!(local, "button" | "summary") {
        return true;
    }
    if matches!(
        local,
        "html" | "body" | "main" | "a" | "input" | "select" | "textarea" | "option" | "form"
    ) {
        return false;
    }
    let p = page(vm);
    if let Some(role) = p.dom.attr(n, &local_name!("role")) {
        if matches!(
            role.to_str().trim(),
            "button"
                | "link"
                | "tab"
                | "menuitem"
                | "menuitemradio"
                | "menuitemcheckbox"
                | "option"
                | "switch"
                | "checkbox"
                | "radio"
                | "treeitem"
        ) {
            return true;
        }
    }
    if p.dom.has_attr(n, &local_name!("onclick")) {
        return true;
    }
    crate::event::listens(vm, n, "click")
}

/// Whether there is a link or a control inside, which a link around it all
/// would tear apart when the HTML is read again.
fn holds_links(vm: &mut Vm, n: NodeId) -> bool {
    let p = page(vm);
    p.dom.descendants(n).any(|d| {
        d != n
            && p.dom.local(d).is_some_and(|l| {
                matches!(
                    &**l,
                    "a" | "button" | "input" | "select" | "textarea" | "form"
                )
            })
    })
}

/// What an element without any text of its own is called.
fn spoken(vm: &mut Vm, n: NodeId) -> Option<Text> {
    let p = page(vm);
    let blank = |t: &Text| t.to_str().trim().is_empty();
    if !blank(&p.dom.text_of(n)) {
        return None;
    }
    ["aria-label", "title"].iter().find_map(|name| {
        let label = p.dom.attr(n, &LocalName::from(*name))?;
        (!blank(label)).then(|| label.clone())
    })
}

enum Work {
    Node(NodeId),
    Text(String),
}

/// The document as HTML for the layout.
pub fn html(vm: &mut Vm) -> String {
    let (html, words) = written_out(vm, true);
    // A page may hide itself until a script says it is ready. If that never
    // happened, what is hidden is better than nothing.
    if !words {
        return written_out(vm, false).0;
    }
    html
}

/// The HTML and whether there are words in it.
fn written_out(vm: &mut Vm, hide: bool) -> (String, bool) {
    let mut out = String::from("<!DOCTYPE html>");
    let mut words = false;
    let doc = page(vm).doc();
    let mut work = vec![Work::Node(doc)];
    while let Some(w) = work.pop() {
        let n = match w {
            Work::Node(n) => n,
            Work::Text(s) => {
                out.push_str(&s);
                continue;
            }
        };
        if matches!(page(vm).dom.node(n).data, Data::Text(_)) && is_said_by_box(vm, n) {
            continue;
        }
        let p = page(vm);
        match &p.dom.node(n).data {
            Data::Document(_) | Data::Fragment(_) => children(vm, n, &mut work),
            Data::Text(t) | Data::CData(t) => {
                let parent = p.dom.parent(n).and_then(|e| p.dom.local(e));
                match parent.map(|l| &**l) {
                    Some("style") => t.write_part(0, t.len(), &mut out),
                    Some("title") => escape_text(t, &mut out),
                    _ => {
                        words = words || !t.is_blank();
                        escape_text(t, &mut out);
                    }
                }
            }
            Data::Element(_) => {
                if !(hide && hides(vm, n) && is_hidden(vm, n)) {
                    element(vm, n, &mut work, &mut out);
                }
            }
            _ => {}
        }
    }
    (out, words)
}

/// Whether an element that is come to by way of those around it needs a look at
/// its styles.
fn hides(vm: &mut Vm, n: NodeId) -> bool {
    let mut at = n;
    loop {
        if cascade::may_be_hidden(vm, at) {
            return true;
        }
        // What is around it was asked before, but for elements that count as
        // shown whatever they say, and what they say is passed on.
        match cascade::above(vm, (at, 0)) {
            Some((up, _)) if is_always_shown(page(vm), up) => at = up,
            _ => return false,
        }
    }
}
/// What the layout needs to know but nobody sees.
fn is_always_shown(p: &Page, n: NodeId) -> bool {
    let head = p.dom.local(n).is_some_and(|l| {
        matches!(
            &**l,
            "html" | "head" | "title" | "meta" | "link" | "style" | "base" | "slot"
        )
    });
    head || p.dom.is_html(n, &local_name!("option"))
}

/// Whether a page with its styles would show nothing of this element, going by
/// the element itself: whatever is around it has been asked before.
fn is_hidden(vm: &mut Vm, n: NodeId) -> bool {
    if is_always_shown(page(vm), n) {
        return false;
    }
    let mut says = |name: &str| cascade::named(vm, (n, 0), name);
    if &*says("display") == "none" || &*says("visibility") == "hidden" {
        return true;
    }
    // Words that are only there to be read aloud, which pages push into a
    // corner one dot wide.
    if !matches!(&*says("position"), "absolute" | "fixed") {
        return false;
    }
    let cut = says("clip");
    let cut = cut.starts_with("rect(")
        && !cut.contains("auto")
        && {
            let sides: Vec<f32> = cut["rect(".len()..]
                .trim_end_matches(')')
                .split([',', ' '])
                .filter_map(|side| side.trim().trim_end_matches("px").parse().ok())
                .collect();
            matches!(sides[..], [top, right, bottom, left] if bottom - top <= 1.0 && right - left <= 1.0)
        };
    cut || &*says("clip-path") == "inset(50%)"
        || &*says("clip-path") == "inset(100%)"
        || (&*says("width") == "1px" && &*says("height") == "1px")
}

fn children(vm: &mut Vm, n: NodeId, work: &mut Vec<Work>) {
    let p = page(vm);
    let at = work.len();
    work.extend(p.dom.children(n).map(Work::Node));
    work[at..].reverse();
}

/// What shows inside an element: its shadow tree if it has one, and in a slot
/// what was put there.
fn shown_children(vm: &mut Vm, n: NodeId, work: &mut Vec<Work>) {
    let p = page(vm);
    if let Some(root) = p.dom.element(n).and_then(|e| e.shadow) {
        return children(vm, root, work);
    }
    if p.dom.local(n).is_some_and(|l| &**l == "slot") {
        let given = p.dom.assigned_nodes(n);
        if !given.is_empty() {
            work.extend(given.into_iter().rev().map(Work::Node));
            return;
        }
    }
    children(vm, n, work);
}

/// A sheet that scripts have changed since it was read, as it is now. The
/// sheets that they gave the document itself come after all others.
fn sheet_of_scripts(vm: &mut Vm, n: NodeId) -> Option<String> {
    let p = page(vm);
    if p.dom.is_html(n, &local_name!("style")) || p.dom.is_html(n, &local_name!("link")) {
        return css::changed_sheet_text(vm, n);
    }
    None
}

/// The nearest form around an element in the page as it is written.
fn form_around(vm: &mut Vm, n: NodeId) -> Option<NodeId> {
    let p = page(vm);
    let mut at = n;
    while let Some(up) = p.dom.composed_parent(at) {
        if p.dom.is_html(up, &local_name!("form")) {
            return Some(up);
        }
        at = up;
    }
    None
}

/// Whether Browse makes a form of its own out of this one. It does when there
/// is something to fill in.
fn is_filled_in(p: &Page, form: NodeId) -> bool {
    let work = || p.dom.descendants(form).any(|n| takes_entries(p, n));
    crate::memo::ask(p, |m| &mut m.is_filled_in, form, work)
}
fn takes_entries(p: &Page, n: NodeId) -> bool {
    let dom = &p.dom;
    if dom.is_html(n, &local_name!("input")) {
        let kind = dom
            .attr(n, &local_name!("type"))
            .map(|t| t.to_str().to_ascii_lowercase());
        return !matches!(
            kind.as_deref(),
            Some("hidden" | "submit" | "button" | "reset" | "image" | "file" | "password")
        );
    }
    dom.is_html(n, &local_name!("textarea")) || dom.is_html(n, &local_name!("select"))
}

/// The field a label names, if it is one that gets a form of its own. The form
/// says the label's words, so they are not written a second time.
fn named_alone(vm: &mut Vm, label: NodeId) -> Option<NodeId> {
    let p = page(vm);
    let dom = &p.dom;
    let n = match dom.attr(label, &local_name!("for")) {
        Some(id) => dom.by_id(dom.root(label), id),
        None => dom.descendants(label).find(|&n| takes_entries(p, n)),
    }?;
    (takes_entries(p, n) && form_around(vm, n).is_none()).then_some(n)
}

/// What a piece of text or an element says, on one line. What can be chosen or
/// is written in a control inside it is not part of that.
fn words_of(p: &Page, n: NodeId) -> String {
    let dom = &p.dom;
    let mut said = String::new();
    let mut at = Some(n);
    while let Some(now) = at {
        if let Data::Text(text) = &dom.node(now).data {
            said.push_str(&text.to_str());
        }
        let is_control = dom.is_html(now, &local_name!("select"))
            || dom.is_html(now, &local_name!("textarea"))
            || dom.is_html(now, &local_name!("style"))
            || dom.is_html(now, &local_name!("script"));
        at = if is_control {
            dom.after(now, n)
        } else {
            dom.following(now, n)
        };
    }
    said.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The words beside a box to tick that has no name of its own. Pages often
/// leave it at that, since everyone who sees the two together understands.
fn words_beside(p: &Page, field: NodeId) -> Option<NodeId> {
    let dom = &p.dom;
    let ticks = dom.is_html(field, &local_name!("input"))
        && dom.attr(field, &local_name!("type")).is_some_and(|kind| {
            let kind = kind.to_str();
            kind.eq_ignore_ascii_case("checkbox") || kind.eq_ignore_ascii_case("radio")
        });
    if !ticks || label_of(p, field).is_some() || dom.has_attr(field, &LocalName::from("aria-label"))
    {
        return None;
    }
    let mut at = dom.next(field);
    while let Some(n) = at {
        if !words_of(p, n).is_empty() {
            break;
        }
        // Something without words that is not just space, such as a picture
        // or another field, stands between them.
        if dom.element(n).is_some() {
            return None;
        }
        at = dom.next(n);
    }
    let n = at?;
    let plain = match dom.local(n) {
        None => matches!(dom.node(n).data, Data::Text(_)),
        Some(local) => {
            (&**local == "span"
                || (&**local == "label" && !dom.has_attr(n, &LocalName::from("for"))))
                && !dom.descendants(n).any(|d| {
                    takes_entries(p, d)
                        || dom.is_html(d, &local_name!("a"))
                        || dom.is_html(d, &local_name!("button"))
                })
        }
    };
    plain.then_some(n)
}

/// Whether these words are written beside the box they name, as its name.
fn is_said_by_box(vm: &mut Vm, n: NodeId) -> bool {
    let p = page(vm);
    // Only space may stand between them, or there would be a long way back
    // from each of very many pieces of text.
    let has_words = |n: NodeId| match &p.dom.node(n).data {
        Data::Text(t) => !t.is_blank() && !t.to_str().trim().is_empty(),
        _ => false,
    };
    let mut before = p.dom.prev(n);
    if p.dom.element(n).is_none() && before.is_some() && !has_words(n) {
        return false;
    }
    while let Some(b) = before {
        if p.dom.element(b).is_some() {
            break;
        }
        if has_words(b) {
            return false;
        }
        before = p.dom.prev(b);
    }
    let Some(field) = before.filter(|&f| takes_entries(p, f) && words_beside(p, f) == Some(n))
    else {
        return false;
    };
    form_around(vm, field).is_none() && !is_hidden(vm, field)
}

/// What a control outside any form is called, which the layout looks for
/// inside the form.
fn label_of(p: &Page, n: NodeId) -> Option<String> {
    let dom = &p.dom;
    if dom.has_attr(n, &local_name!("aria-label")) {
        return None;
    }
    let id = dom.attr(n, &local_name!("id"));
    let label = dom
        .ancestors(n)
        .find(|&a| dom.is_html(a, &local_name!("label")))
        .or_else(|| crate::memo::label_for(p, n, id?))?;
    let text = words_of(p, label);
    (!text.is_empty()).then_some(text)
}

/// A name as it is written, which is nearly always one that is there already.
fn shown_name(name: &QualName) -> Cow<'_, str> {
    match name.prefix {
        Some(_) => written(name).into(),
        None => (&*name.local).into(),
    }
}
fn attribute(out: &mut String, name: &str, value: &Text) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    escape_attr(value, out);
    out.push('"');
}

fn element(vm: &mut Vm, n: NodeId, work: &mut Vec<Work>, out: &mut String) {
    if let Some(text) = sheet_of_scripts(vm, n) {
        out.push_str("<style>");
        out.push_str(&text.replace("</", "<\\/"));
        out.push_str("</style>");
        return;
    }
    let p = page(vm);
    let Some(e) = p.dom.element(n) else { return };
    let qualified = e.name.clone();
    let name = shown_name(&qualified);
    let local = &*qualified.local;
    let html = p.dom.is_html(n, &qualified.local);
    if html && left_out(local, p.options.scripting) {
        return;
    }
    if html && matches!(local, "label" | "span") && is_said_by_box(vm, n) {
        return;
    }
    if html && local == "label" {
        if let Some(field) = named_alone(vm, n) {
            // Pages that draw their own checkbox hide the real one, which then
            // stands where its label does.
            if page(vm).dom.contains(n, field) || is_hidden(vm, field) {
                element(vm, field, work, out);
            }
            return;
        }
    }
    let is_link = html && matches!(local, "a" | "area");
    let is_control = html && matches!(local, "input" | "select" | "textarea" | "button");
    let is_secret = is_control && crate::control::is_secret(page(vm), n);
    let button = html && local == "button";
    let form = is_control.then(|| form_around(vm, n)).flatten();
    let p = page(vm);
    // What the reader can fill in belongs to a form, as Browse has it.
    let alone = is_control && form.is_none() && takes_entries(p, n);
    let label = alone
        .then(|| label_of(p, n).or_else(|| Some(words_of(p, words_beside(p, n)?))))
        .flatten();
    // A button that sends a form is part of that form's screen.
    let sends = button && forms::is_submit_button(p, n) && form.is_some_and(|f| is_filled_in(p, f));
    let shown = if is_control || (html && matches!(local, "option" | "dialog")) {
        forms::shown(vm, n)
    } else {
        forms::Shown::default()
    };
    if alone {
        out.push_str("<form style=\"display:contents\">");
        work.push(Work::Text("</form>".into()));
    }
    let p = page(vm);
    let Some(e) = p.dom.element(n) else { return };
    let mut href = None;
    let mut own_name = None;
    out.push('<');
    out.push_str(&name);
    for a in &e.attrs {
        let key = &*shown_name(&a.name);
        // Handlers are scripts, and the rest is written below as it is now.
        let below = match key {
            "href" if is_link => {
                href = Some(a.value.to_str());
                true
            }
            "name" if is_control => {
                own_name = Some(a.value.to_str());
                true
            }
            "value" => is_secret || (local == "input" && shown.value.is_some()),
            "checked" => shown.checked.is_some(),
            "selected" => shown.selected.is_some(),
            "disabled" => is_control,
            _ => key.starts_with("on"),
        };
        if !below {
            attribute(out, key, &a.value);
        }
    }
    if is_control {
        let own = own_name.as_deref().filter(|n| !n.is_empty());
        attribute(out, "name", &Text::from(marked_name(n, own).as_str()));
    }
    if let Some(label) = label {
        attribute(out, "aria-label", &Text::from(label.as_str()));
    }
    if let Some(value) = shown
        .value
        .as_ref()
        .filter(|_| local == "input" && !is_secret)
    {
        attribute(out, "value", value);
    }
    for (on, name) in [
        (shown.checked == Some(true), "checked"),
        (shown.selected == Some(true), "selected"),
        (is_control && shown.disabled, "disabled"),
        (
            (button && !sends) || (local == "dialog" && shown.open_top_layer),
            LIVE,
        ),
    ] {
        if on {
            attribute(out, name, &Text::new());
        }
    }
    let tap = is_link || (html && !sends && can_be_tapped(vm, n, local) && !holds_links(vm, n));
    if is_link {
        // An address of `javascript:` does nothing but run the page's code.
        let own = href.as_deref().filter(|h| {
            !h.trim_start()
                .to_ascii_lowercase()
                .starts_with("javascript:")
        });
        if own.is_some() || href.is_some() || crate::event::listens(vm, n, "click") {
            attribute(out, "href", &Text::from(marked(own, n).as_str()));
        }
    }
    out.push('>');
    if html && is_void(&LocalName::from(local)) {
        return;
    }
    if html && local == "body" {
        let doc = page(vm).doc();
        let given = css::adopted_sheet_texts(vm, doc).join("\n");
        if !given.trim().is_empty() {
            work.push(Work::Text(format!(
                "<style>{}</style>",
                given.replace("</", "<\\/")
            )));
        }
    }
    // Buttons stand apart from one another even where the HTML leaves no space.
    let after = if button { " " } else { "" };
    work.push(Work::Text(format!("</{name}>{after}")));
    if local == "textarea" && html {
        if let Some(value) = &shown.value {
            escape_text(value, out);
        }
        return;
    }
    if tap && !is_link && !shown.disabled {
        out.push_str(&format!(
            "<a href=\"{}\" style=\"color:inherit;text-decoration:inherit\">",
            marked(None, n)
        ));
        work.push(Work::Text("</a>".into()));
        // A button that is only an icon says in words what it does for those
        // who cannot see it, and the reader does not draw most icons either.
        if let Some(label) = spoken(vm, n) {
            escape_text(&label, out);
            return;
        }
    }
    shown_children(vm, n, work);
}

#[cfg(test)]
mod tests {
    use super::unmark;
    use crate::live::{LivePage, Options};
    use crate::net::Offline;

    fn shown(html: &str) -> String {
        shown_with(true, html)
    }
    fn shown_with(scripting: bool, html: &str) -> String {
        let options = Options {
            scripting,
            ..Options::default()
        };
        let mut page = LivePage::new("https://example.com/", options, Box::new(Offline::new()));
        page.read(html);
        page.end();
        page.run(std::time::Duration::from_secs(1));
        page.snapshot()
    }

    #[test]
    fn very_many_pieces_of_text_are_written_out_with_one_look_at_each() {
        for (piece, count) in [("a<!---->", 30_000), ("&nbsp;<!---->", 0)] {
            crate::flow::tests::at_length(|| {
                let html = "<!DOCTYPE html><input type=checkbox><p>".to_string();
                let html = shown(&(html + &piece.repeat(30_000)));
                assert_eq!(html.matches('a').count() / 1000 * 1000, count);
            });
        }
    }
    #[test]
    fn a_link_keeps_its_address_and_gains_the_number_of_its_element() {
        let html = shown("<p><a href='/a?b=1#c'>One</a> <a href='/d'>Two</a>");
        let marks: Vec<&str> = html
            .split("href=\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap())
            .collect();
        assert_eq!(unmark(marks[0]).unwrap().1.as_deref(), Some("/a?b=1#c"));
        assert_eq!(unmark(marks[1]).unwrap().1.as_deref(), Some("/d"));
        assert_ne!(unmark(marks[0]).unwrap().0, unmark(marks[1]).unwrap().0);
    }

    #[test]
    fn what_a_script_wrote_is_shown_and_the_script_is_not() {
        let html = shown(
            "<div id=a></div><noscript>Turn it on</noscript>\
             <script>document.getElementById('a').textContent = '1 < 2'</script>",
        );
        assert!(html.contains("1 &lt; 2"));
        assert!(!html.contains("script"));
        assert!(!html.contains("Turn it on"));
    }

    #[test]
    fn without_scripts_a_page_is_what_it_is_for_browsers_that_run_none() {
        let html = shown_with(
            false,
            "<div id=a onload='this.textContent = 1'>As it came</div>\
             <noscript><p>Turn it on</p></noscript><img src=x onerror='a.remove()'>\
             <script>document.getElementById('a').textContent = 'changed'</script>",
        );
        assert!(html.contains("As it came") && html.contains("<p>Turn it on</p>"));
        assert!(!html.contains("changed"));
    }

    #[test]
    fn a_button_and_an_element_that_listens_can_both_be_tapped() {
        let html = shown(
            "<button>Go</button><div id=d>More</div><div>Not this</div>\
             <script>document.getElementById('d').addEventListener('click', () => {})</script>",
        );
        assert_eq!(html.matches("kobo-tap-").count(), 2);
    }

    #[test]
    fn a_field_outside_any_form_gets_one_and_says_what_is_in_it() {
        let html = shown(
            "<label for=q>Search</label><input id=q value=old>\
             <script>document.getElementById('q').value = 'new'</script>",
        );
        assert!(html.contains("<form"), "{html}");
        assert!(!html.contains("<label"), "{html}");
        assert!(html.contains("aria-label=\"Search\""), "{html}");
        assert!(html.contains("value=\"new\""), "{html}");
        assert!(!html.contains("old"), "{html}");
    }

    #[test]
    fn the_words_beside_a_box_without_a_name_become_its_name() {
        let html = shown(
            "<p><input type=checkbox> Send a copy</p>\
             <li><input type=checkbox><label>buy milk</label></li>\
             <p><input type=checkbox> <a href=/t>The terms</a></p>\
             <p><input type=text> Not a box</p>",
        );
        for name in ["Send a copy", "buy milk"] {
            assert!(html.contains(&format!("aria-label=\"{name}\"")), "{html}");
            assert_eq!(html.matches(name).count(), 1, "{html}");
        }
        // A link has to stay one, and only boxes are named from beside.
        assert!(html.contains("The terms</a>"), "{html}");
        assert!(!html.contains("aria-label=\"Not a box\""), "{html}");
    }

    #[test]
    fn what_the_styles_hide_is_left_out_unless_that_is_everything() {
        let html = shown(
            "<style>.menu, .aloud {position: absolute} .menu {display: none}
             .aloud {width: 1px; height: 1px} .off {visibility: hidden}</style>
             <ul class=menu><li>Menu</ul><a class=aloud href=#x>Skip</a>
             <p class=off>Off</p><p>Text</p>",
        );
        for gone in ["Menu", "Skip", "Off"] {
            assert!(!html.contains(gone), "{gone}: {html}");
        }
        assert!(html.contains("Text"), "{html}");
        let html = shown("<style>body {visibility: hidden}</style><p>Late</p>");
        assert!(html.contains("Late"), "{html}");
    }

    #[test]
    fn a_button_that_is_only_an_icon_is_shown_by_its_spoken_name() {
        let html = shown("<button aria-label='Next page'><svg></svg></button>");
        assert!(html.contains(">Next page</a></button>"), "{html}");
    }
}
