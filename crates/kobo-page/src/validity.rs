//! Whether controls hold what the page asks of them.

use crate::conv;
use crate::event::{Target, CANCELABLE};
use crate::forms::{self, input_type, is_disabled, is_input, Limits, Mode, Type};
use crate::html::OBJECT;
use crate::idl::{illegal_this, op, ro, same, Attr, Interface, Method, INTERFACE};
use crate::number;
use crate::page::{page, Page};
use kobo_dom::select::State;
use kobo_dom::{local_name, Dom, LocalName, Near, NodeId, Text};
use kobo_js::atom::View;
use kobo_js::data::{HostData, Kind};

use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;

pub const MISSING: u32 = 1;
pub const TYPE: u32 = 2;
pub const PATTERN: u32 = 4;
pub const LONG: u32 = 8;
pub const SHORT: u32 = 16;
pub const UNDER: u32 = 32;
pub const OVER: u32 = 64;
pub const STEP: u32 = 128;
pub const BAD: u32 = 256;
pub const CUSTOM: u32 = 512;

struct Verdict(NodeId);
impl HostData for Verdict {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
pub static VALIDITY_STATE: Interface = Interface {
    name: "ValidityState",
    attrs: &[
        ro("valueMissing", flag).with(MISSING),
        ro("typeMismatch", flag).with(TYPE),
        ro("patternMismatch", flag).with(PATTERN),
        ro("tooLong", flag).with(LONG),
        ro("tooShort", flag).with(SHORT),
        ro("rangeUnderflow", flag).with(UNDER),
        ro("rangeOverflow", flag).with(OVER),
        ro("stepMismatch", flag).with(STEP),
        ro("badInput", flag).with(BAD),
        ro("customError", flag).with(CUSTOM),
        ro("valid", flag),
    ],
    ..INTERFACE
};
fn flag(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(&Verdict(n)) = vm.host_data::<Verdict>(c.this) else {
        return illegal_this(vm);
    };
    let wrong = problems(page(vm), n);
    Ok(Value::bool(if c.data == 0 {
        wrong == 0
    } else {
        wrong & c.data != 0
    }))
}
pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &VALIDITY_STATE);
}

pub static ATTRS: &[Attr] = &[
    ro("willValidate", |vm, c| {
        let n = this(vm, c)?;
        Ok(Value::bool(is_candidate(page(vm), n)))
    }),
    ro("validity", |vm, c| {
        let n = this(vm, c)?;
        let (Some(o), slot) = (c.this.as_object(), page(vm).slots.validity) else {
            return illegal_this(vm);
        };
        same(vm, o, slot, |vm| {
            let proto = crate::idl::install(vm, &VALIDITY_STATE);
            let v = vm.new_with(proto, Kind::host(Verdict(n)));
            vm.root(v.into());
            crate::element::keep(vm, v, c.this);
            Ok(v.into())
        })
    }),
    ro("validationMessage", |vm, c| {
        let n = this(vm, c)?;
        let t = message(vm, n);
        Ok(conv::value(vm, &t))
    }),
];
pub static METHODS: &[Method] = &[
    op("checkValidity", 0, |vm, c| {
        let n = this(vm, c)?;
        Ok(Value::bool(check(vm, n)?))
    }),
    op("reportValidity", 0, |vm, c| {
        let n = this(vm, c)?;
        Ok(Value::bool(report(vm, n)?))
    }),
    op("setCustomValidity", 1, |vm, c| {
        let n = this(vm, c)?;
        crate::idl::need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        let t = conv::text(vm, v)?;
        let t = forms::plain_newlines(&t);
        let p = page(vm);
        forms::control(p, n).error = t;
        p.dom.version += 1;
        Ok(Value::UNDEFINED)
    }),
];
fn this(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    let n = conv::this_element(vm, c)?;
    if forms::is_listed(&page(vm).dom, n) {
        return Ok(n);
    }
    illegal_this(vm)
}

/// Cannot be typed in, though it can be read and is sent.
pub fn is_read_only(dom: &Dom, n: NodeId) -> bool {
    dom.has_attr(n, &local_name!("readonly"))
        && (dom.is_html(n, &local_name!("textarea"))
            || (is_input(dom, n) && input_type(dom, n).can_be_read_only()))
}
/// Whether an element is checked at all.
pub fn is_candidate(p: &Page, n: NodeId) -> bool {
    let dom = &p.dom;
    let takes = match dom.local(n).map(|l| &**l) {
        Some("input") => !matches!(
            input_type(dom, n),
            Type::Hidden | Type::Reset | Type::Button
        ),
        Some("button") => forms::button_type(p, n) == forms::ButtonType::Submit,
        Some("select" | "textarea") => true,
        Some("object" | "output" | "fieldset") => false,
        _ => crate::forms::is_form_associated(dom, n),
    };
    let is_kept = || {
        // Elements of a page's own are left alone for the attribute as well.
        let is_known = matches!(
            dom.local(n).map(|l| &**l),
            Some("button" | "select" | "textarea")
        );
        is_read_only(dom, n) || !is_known && dom.has_attr(n, &local_name!("readonly"))
    };
    takes && !is_disabled(dom, n) && !is_kept() && dom.nearest(Near::DataList, n).is_none()
}

/// Everything that is wrong with a control, as bits.
pub fn problems(p: &Page, n: NodeId) -> u32 {
    let mut wrong = 0;
    if forms::state(p, n).is_some_and(|c| !c.error.is_empty()) {
        wrong |= CUSTOM;
    }
    let dom = &p.dom;
    if crate::reflect::is_a(dom, n, &OBJECT) {
        return wrong;
    }
    let has = |name| dom.has_attr(n, &name);
    if dom.is_html(n, &local_name!("select")) {
        if has(local_name!("required")) && crate::choice::is_missing(p, n) {
            wrong |= MISSING;
        }
        return wrong;
    }
    if dom.is_html(n, &local_name!("textarea")) {
        let v = forms::value_of(p, n);
        if has(local_name!("required"))
            && v.is_empty()
            && !is_disabled(dom, n)
            && !is_read_only(dom, n)
        {
            wrong |= MISSING;
        }
        return wrong | length(p, n, &v);
    }
    if !is_input(dom, n) {
        return wrong | forms::own_problems(p, n);
    }
    let ty = input_type(dom, n);
    match ty {
        Type::Checkbox => {
            if has(local_name!("required")) && !forms::is_checked(p, n) {
                wrong |= MISSING;
            }
            return wrong;
        }
        Type::Radio => {
            let named = dom
                .attr(n, &local_name!("name"))
                .is_some_and(|t| !t.is_empty());
            if named && !forms::is_checked(p, n) {
                let group = forms::group(p, n);
                let asked = has(local_name!("required"))
                    || group
                        .iter()
                        .any(|&x| dom.has_attr(x, &local_name!("required")));
                if asked && !group.iter().any(|&x| forms::is_checked(p, x)) {
                    wrong |= MISSING;
                }
            }
            return wrong;
        }
        Type::File => {
            if has(local_name!("required")) && !forms::has_files(p, n) {
                wrong |= MISSING;
            }
            return wrong;
        }
        _ if ty.mode() != Mode::Value => return wrong,
        _ => {}
    }
    let v = forms::value_of(p, n);
    if v.is_empty() {
        if crate::field::is_unread(p, n) {
            wrong |= BAD;
        }
        let can = ty.can_be_required() && !is_read_only(dom, n) && !is_disabled(dom, n);
        if can && has(local_name!("required")) {
            wrong |= MISSING;
        }
        return wrong;
    }
    if ty.is_text() {
        wrong |= length(p, n, &v);
        let many = ty == Type::Email && has(local_name!("multiple"));
        let bad = match ty {
            Type::Url => crate::url::Url::parse(&v.to_str(), None).is_none(),
            Type::Email if many => v.to_str().split(',').any(|s| !is_email(s)),
            Type::Email => !is_email(&v.to_str()),
            _ => false,
        };
        if bad {
            wrong |= TYPE;
        }
        if let Some(pattern) = dom.attr(n, &local_name!("pattern")) {
            let fits = if many {
                v.to_str().split(',').all(|s| fits(pattern, &Text::from(s)))
            } else {
                fits(pattern, &v)
            };
            if !fits {
                wrong |= PATTERN;
            }
        }
    }
    if ty.is_numeric() {
        if let Some(x) = forms::to_number(ty, &v) {
            wrong |= range(&Limits::of(dom, n, ty), ty, x);
        }
    }
    wrong
}
fn range(l: &Limits, ty: Type, x: f64) -> u32 {
    let mut wrong = 0;
    let (under, over) = (l.min.is_some_and(|m| x < m), l.max.is_some_and(|m| x > m));
    // A time may be asked for that goes over midnight.
    let around = ty == Type::Time && l.min.zip(l.max).is_some_and(|(a, b)| a > b);
    if around {
        if under && over {
            wrong |= UNDER | OVER;
        }
    } else {
        if under {
            wrong |= UNDER;
        }
        if over {
            wrong |= OVER;
        }
    }
    if l.is_off(x) {
        wrong |= STEP;
    }
    wrong
}
/// What selectors ask about controls and what lies over the page.
pub fn knows(p: &Page, n: NodeId, s: State) -> Option<bool> {
    let dom = &p.dom;
    if !crate::select::can_be(dom, n, s) {
        return Some(false);
    }
    // The sheet that all pages have asks these of every element, so they come
    // before all that only controls need.
    match s {
        State::Open if crate::choice::is_select(dom, n) => {
            return Some(crate::picker::is_open(p, n));
        }
        State::PopoverOpen => return Some(crate::popover::is_open(p, n)),
        // What fills the screen keeps the rest of the page out of reach too.
        State::Modal => {
            let is_whole = crate::whole::is_shown_whole(p, n);
            return Some(is_whole || crate::dialog::is_modal(p, n));
        }
        State::Muted => return Some(crate::media::is_silent(p, n)),
        State::Paused => return Some(crate::media::is_paused(p, n) == Some(true)),
        State::Playing => return Some(crate::media::is_paused(p, n) == Some(false)),
        State::Fullscreen => return Some(crate::whole::is_shown_whole(p, n)),
        _ => {}
    }
    let input = is_input(dom, n);
    let ty = if input {
        input_type(dom, n)
    } else {
        Type::Text
    };
    let mine = || is_candidate(p, n);
    Some(match s {
        State::Checked if input => {
            matches!(ty, Type::Checkbox | Type::Radio) && forms::is_checked(p, n)
        }
        State::Checked if dom.is_html(n, &local_name!("option")) => {
            crate::choice::is_selected(p, n)
        }
        State::Default if forms::is_submit_button(p, n) => {
            let form = forms::owner(p, n)?;
            let work = || {
                let all = forms::controls_of(p, form);
                all.into_iter().find(|&x| forms::is_submit_button(p, x))
            };
            crate::memo::ask(p, |m| &mut m.sends, form, work) == Some(n)
        }
        State::Indeterminate if input && ty == Type::Checkbox => {
            forms::state(p, n).is_some_and(|c| c.indeterminate)
        }
        State::Indeterminate if input && ty == Type::Radio => {
            let is_one_on = || {
                let others = forms::group(p, n);
                others.into_iter().any(|x| forms::is_checked(p, x))
            };
            let name = dom.attr(n, &local_name!("name")).cloned();
            !forms::is_checked(p, n)
                && !name.filter(|t| !t.is_empty()).is_some_and(|name| {
                    let key = (name, forms::owner(p, n), dom.root(n));
                    crate::memo::ask(p, |m| &mut m.is_on, key, is_one_on)
                })
        }
        State::PlaceholderShown if input || dom.is_html(n, &local_name!("textarea")) => {
            let takes = !input || ty.is_text() || ty == Type::Number;
            takes
                && dom.has_attr(n, &local_name!("placeholder"))
                && forms::value_of(p, n).is_empty()
        }
        State::InRange | State::OutOfRange if input && ty.is_numeric() => {
            let l = Limits::of(dom, n, ty);
            let limited = (l.min.is_some() || l.max.is_some()) && mine();
            limited && (problems(p, n) & (UNDER | OVER) != 0) == (s == State::OutOfRange)
        }
        State::Valid | State::Invalid => {
            let good = if dom.is_html(n, &local_name!("form")) {
                let all = forms::controls_of(p, n);
                all.into_iter().all(|x| is_good(p, x))
            } else if dom.is_html(n, &local_name!("fieldset")) {
                let mut all = dom.descendants(n);
                all.all(|x| !forms::is_listed(dom, x) || is_good(p, x))
            } else if mine() {
                problems(p, n) == 0
            } else {
                return Some(false);
            };
            good == (s == State::Valid)
        }
        State::UserValid | State::UserInvalid => {
            forms::state(p, n).is_some_and(|c| c.touched)
                && mine()
                && (problems(p, n) == 0) == (s == State::UserValid)
        }
        _ => return None,
    })
}
/// Whether nothing is wrong with a control, or nobody checks it.
fn is_good(p: &Page, n: NodeId) -> bool {
    !is_candidate(p, n) || problems(p, n) == 0
}
/// Too long or too short, which only counts for what a person typed.
fn length(p: &Page, n: NodeId, v: &Text) -> u32 {
    if !forms::state(p, n).is_some_and(|c| c.by_user) || v.is_empty() {
        return 0;
    }
    let read = |name: &str| {
        p.dom
            .attr(n, &LocalName::from(name))
            .and_then(number::integer)
            .filter(|&x| x >= 0.0)
    };
    let len = v.len() as f64;
    let mut wrong = 0;
    if read("maxlength").is_some_and(|m| len > m) {
        wrong |= LONG;
    }
    if read("minlength").is_some_and(|m| len < m) {
        wrong |= SHORT;
    }
    wrong
}
/// The standard's idea of an address, which is narrower than that of mail.
fn is_email(s: &str) -> bool {
    let Some((name, host)) = s.split_once('@') else {
        return false;
    };
    let atom = |b: u8| b.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&b);
    !name.is_empty()
        && name.bytes().all(atom)
        && host.split('.').all(|part| {
            (1..=63).contains(&part.len())
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !part.starts_with('-')
                && !part.ends_with('-')
        })
}
fn view(t: &Text) -> View<'_> {
    match t {
        Text::Latin1(b) => View::Latin1(b),
        Text::Wide(u) => View::Wide(u),
    }
}
/// Whether a pattern matches all of a value. One that is no pattern allows
/// everything.
fn fits(pattern: &Text, v: &Text) -> bool {
    use kobo_js::regexp::{check, compile, exec, Flags, Scratch};
    let flags = Flags {
        unicode_sets: true,
        ..Flags::default()
    };
    // Checked by itself first, or `a)(b` would pass once inside the group.
    if check(view(pattern), View::Latin1(b"v")).is_err() {
        return true;
    }
    let mut whole = Text::from("^(?:");
    whole.push(pattern);
    whole.push_str(")$");
    let Ok(program) = compile(view(&whole), flags) else {
        return true;
    };
    // A pattern can be written that takes for ever, so it gets a limit.
    let mut left = 2000;
    let mut tick = || {
        left -= 1;
        left == 0
    };
    exec(
        &program,
        view(v),
        0,
        false,
        &mut Scratch::default(),
        &mut tick,
    )
    .unwrap_or(true)
}

/// What to tell the reader, empty when there is nothing to tell.
pub fn message(vm: &mut Vm, n: NodeId) -> Text {
    if !is_candidate(page(vm), n) {
        return Text::new();
    }
    let wrong = problems(page(vm), n);
    let p = page(vm);
    if wrong & CUSTOM != 0 {
        if let Some(c) = forms::state(p, n) {
            return c.error.clone();
        }
    }
    let dom = &p.dom;
    let ty = is_input(dom, n).then(|| input_type(dom, n));
    let attr = |name: &str| {
        dom.attr(n, &LocalName::from(name))
            .map(Text::to_str)
            .unwrap_or_default()
    };
    let s: String = match () {
        () if wrong == 0 => String::new(),
        () if wrong & MISSING != 0 => match ty {
            Some(Type::Checkbox) => "Please check this box to go on.".into(),
            Some(Type::Radio) => "Please choose one of these.".into(),
            Some(Type::File) => "Please choose a file.".into(),
            None if dom.is_html(n, &local_name!("select")) => "Please choose one of these.".into(),
            _ => "Please fill in this field.".into(),
        },
        () if wrong & TYPE != 0 => match ty {
            Some(Type::Email) => "Please enter an email address.".into(),
            _ => "Please enter an address of a page.".into(),
        },
        () if wrong & BAD != 0 => "Please enter a number.".into(),
        () if wrong & PATTERN != 0 => match attr("title") {
            t if t.is_empty() => "This is not in the form that is asked for.".into(),
            t => format!("This is not in the form that is asked for: {t}"),
        },
        () if wrong & LONG != 0 => format!("Please use {} characters or fewer.", attr("maxlength")),
        () if wrong & SHORT != 0 => format!("Please use {} characters or more.", attr("minlength")),
        () if wrong & UNDER != 0 => format!("This cannot be less than {}.", attr("min")),
        () if wrong & OVER != 0 => format!("This cannot be more than {}.", attr("max")),
        () => "This value is between two that are allowed.".into(),
    };
    Text::from(s)
}

/// Checks one control and tells its listeners when it is wrong.
pub fn check(vm: &mut Vm, n: NodeId) -> Res<bool> {
    Ok(look(vm, n)?.0)
}
/// Whether it is right, and whether a listener deals with it if it is not.
fn look(vm: &mut Vm, n: NodeId) -> Res<(bool, bool)> {
    if !is_candidate(page(vm), n) || problems(page(vm), n) == 0 {
        return Ok((true, true));
    }
    let go_on = crate::event::fire(vm, Target::Node(n), "invalid", CANCELABLE)?;
    Ok((false, !go_on))
}
/// The same, showing the reader what is wrong unless the page does.
pub fn report(vm: &mut Vm, n: NodeId) -> Res<bool> {
    let (good, dealt_with) = look(vm, n)?;
    if !good && !dealt_with {
        bring_up(vm, n)?;
    }
    Ok(good)
}
/// Puts the reader into a field that has to be put right.
fn bring_up(vm: &mut Vm, n: NodeId) -> Res<()> {
    crate::focus::focus(vm, n, false)?;
    crate::ask::ask(vm, crate::ask::Ask::Correct(n));
    Ok(())
}
/// Checks all controls of a form. With `show` the first that is wrong, and
/// that no listener deals with, is brought before the reader.
pub fn check_form(vm: &mut Vm, form: NodeId, show: bool) -> Res<bool> {
    let all = forms::controls_of(page(vm), form);
    let held = page(vm).held.len();
    page(vm).held.extend(&all);
    let mut good = true;
    let mut first = None;
    if show {
        // From now on the controls may be shown as wrong.
        let p = page(vm);
        for &n in &all {
            forms::control(p, n).touched = true;
        }
        p.dom.version += 1;
    }
    for n in all {
        let r = look(vm, n);
        let Ok((fine, dealt_with)) = r else {
            page(vm).held.truncate(held);
            return r.map(|_| false);
        };
        good &= fine;
        if !fine && !dealt_with && first.is_none() {
            first = Some(n);
        }
    }
    page(vm).held.truncate(held);
    if let Some(n) = first.filter(|_| show) {
        bring_up(vm, n)?;
    }
    Ok(good)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_has_to_match_the_whole_value() {
        let t = |s: &str| Text::from(s);
        assert!(fits(&t("[a-c]+"), &t("abc")));
        assert!(!fits(&t("[a-c]+"), &t("abcd")));
        assert!(!fits(&t("a|b"), &t("ab")));
        assert!(fits(&t("a)(b"), &t("anything")));
    }

    #[test]
    fn a_pattern_that_never_ends_is_given_up() {
        // Every way to split the letters is tried, as the first one has to come
        // again at the end and never does.
        let value = format!("b{}", "a".repeat(64));
        assert!(fits(
            &Text::from("(a|b)(?:a|aa)*\\1"),
            &Text::from(value.as_str())
        ));
    }

    #[test]
    fn an_email_address_has_a_name_and_a_host() {
        for good in ["a@b", "a.b+c@d.example"] {
            assert!(is_email(good), "{good}");
        }
        for bad in ["a", "@b", "a@", "a@-b", "a@b..c", "a b@c"] {
            assert!(!is_email(bad), "{bad}");
        }
    }
}
