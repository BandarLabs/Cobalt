//! What a page has for signing in, and what somebody has typed into it.
//!
//! Forms come in three shapes: a name and a password together, only the name
//! with the password on the next step, and only the password. Many have no
//! `form` around them, or one that scripts send, so none of that is asked for.
//! What is asked for is that a person has typed the password, that the page is
//! the one in the tab and not one inside it, and that nothing says that the
//! password goes to another site or is a new one.
//!
//! Nothing is filled in without being chosen in the window, and nothing here
//! runs scripts, sends keys or reads what is sent to a server.
//!
//! What is said to the window, with what it is about:
//!
//! - `offer`, name field, password field, name that the page shows: these may
//!   be filled in. A field that is not there is 0.
//! - `who`, name: typed in a first step, for the password that comes next.
//! - `save`, name, password: somebody has pressed the button. Whether that was
//!   the right password shows only later, so it waits.
//! - `gone`: the page asks for no password any more, so it was.
//! - `again`: this page asks for one too, so what was sent before was not.
use crate::wire::Msg;
use kobo_dom::{LocalName, NodeId, Text};
use kobo_js::{Res, Vm};
use kobo_page::cookies::Owner;
use kobo_page::forms::{self, Type};
use kobo_page::page::{page, Page};
use kobo_page::url::Url;
use kobo_page::{control, focus, geometry, html, validity};

/// What the window and a page say about logins is told by this from all else.
pub const KIND: u8 = b'$';

pub fn secure(url: &Url) -> bool {
    url.scheme == "https"
        && url.host.is_some()
        && url.username.is_empty()
        && url.password.is_empty()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Fields {
    user: Option<NodeId>,
    password: Option<NodeId>,
    /// A step that asks only for the password often says whose.
    shown: String,
}

fn attr(p: &Page, n: NodeId, name: &str) -> String {
    p.dom
        .attr(n, &LocalName::from(name))
        .map(|s| s.to_str())
        .unwrap_or_default()
}
/// Whether `autocomplete` has one of these words. That it says `off` counts for
/// nothing: it keeps a browser from bringing back what was typed, and a login
/// is only filled in by whom it belongs to.
fn says(p: &Page, n: NodeId, words: &[&str]) -> bool {
    { attr(p, n, "autocomplete").split_ascii_whitespace() }
        .any(|part| words.iter().any(|w| part.eq_ignore_ascii_case(w)))
}
fn accepts(p: &Page, n: NodeId) -> bool {
    !forms::is_disabled(&p.dom, n) && !validity::is_read_only(&p.dom, n)
}
/// Whether a field is for the name of an account, by what it says of itself.
fn is_named(p: &Page, n: NodeId) -> bool {
    if says(p, n, &["username", "webauthn"]) {
        return true;
    }
    ["name", "id"].iter().any(|a| {
        let name = attr(p, n, a).to_ascii_lowercase();
        let name: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
        matches!(
            &*name,
            "user"
                | "username"
                | "userid"
                | "useremail"
                | "usernameoremail"
                | "login"
                | "loginid"
                | "loginname"
                | "loginemail"
                | "loginfmt"
                | "signinemail"
                | "identifier"
                | "identifierid"
                | "accountname"
        )
    })
}
/// Whether somebody who looks at the page sees the field. Many pages have
/// others besides: for the next step, for another width of the window, or only
/// to have a browser fill them in.
fn is_seen(vm: &mut Vm, n: NodeId) -> bool {
    let p = page(vm);
    focus::is_shown(p, n)
        && !focus::is_inert(p, n)
        && geometry::box_of(vm, n).is_some_and(|r| r.width >= 20.0 && r.height >= 8.0)
        && !geometry::is_see_through(vm, n)
}
/// All the inputs of the page, in their order. Many sites have theirs within
/// elements of their own making.
fn inputs(p: &Page) -> Vec<NodeId> {
    fn add(p: &Page, top: NodeId, all: &mut Vec<NodeId>) {
        for n in p.dom.descendants(top) {
            if forms::is_input(&p.dom, n) {
                all.push(n);
            } else if let Some(shadow) = p.dom.element(n).and_then(|e| e.shadow) {
                add(p, shadow, all);
            }
        }
    }
    let mut all = Vec::new();
    add(p, p.main_doc(), &mut all);
    all
}
/// Whether an address that a form is sent to belongs to the same site.
fn stays(vm: &mut Vm, at: NodeId, action: &str, url: &Url) -> bool {
    let Some(to) = html::address(vm, at, &Text::from(action)).and_then(|a| Url::parse(&a, None))
    else {
        return false;
    };
    secure(&to) && to.port == url.port && Owner::of(&to) == Owner::of(url)
}

/// What there is to sign in with, near a field or a button. `None` where that
/// cannot be told, or where it is a new password that is asked for.
fn fields(vm: &mut Vm, at: NodeId) -> Option<Fields> {
    let p = page(vm);
    if p.doc() != p.main_doc() || p.dom.node(at).doc != p.main_doc() {
        return None;
    }
    let url = Url::parse(&p.dom.document(p.doc())?.url, None)?;
    if !secure(&url) {
        return None;
    }
    let form = forms::owner(p, at);
    let mut goes = Vec::new();
    if let Some(form) = form {
        // It would put the password into the address, and that into the history.
        if attr(p, form, "method").eq_ignore_ascii_case("get") {
            return None;
        }
        goes.push((form, attr(p, form, "action")));
        for n in forms::controls_of(p, form) {
            if forms::is_submit_button(p, n) {
                goes.push((n, attr(p, n, "formaction")));
            }
        }
    }
    let everything = inputs(p);
    let mut all: Vec<NodeId> = { everything.iter().copied() }
        .filter(|&n| forms::owner(p, n) == form)
        .collect();
    if form.is_none() && !all.contains(&at) && !all.iter().any(|&n| control::is_secret(p, n)) {
        // A button that stands outside the form that it is for.
        all = everything;
    }
    let mut found = Fields::default();
    let mut users = Vec::new();
    for n in all {
        let is_seen = is_seen(vm, n);
        let p = page(vm);
        let kind = forms::input_type(&p.dom, n);
        if kind == Type::Password || control::is_secret(p, n) {
            if !is_seen {
                continue;
            }
            // Two of them are for a new one. One that cannot be typed in is
            // no first step either.
            if found.password.is_some()
                || !accepts(p, n)
                || says(p, n, &["new-password", "one-time-code"])
            {
                return None;
            }
            found.password = Some(n);
        } else if matches!(kind, Type::Email | Type::Text | Type::Tel) && found.password.is_none() {
            if is_seen && accepts(p, n) && !says(p, n, &["one-time-code"]) {
                users.push(n);
            } else if is_named(p, n) || says(p, n, &["email"]) {
                found.shown = forms::value_of(p, n).to_str();
            }
        } else if kind == Type::Hidden && found.shown.is_empty() && is_named(p, n) {
            found.shown = forms::value_of(p, n).to_str();
        }
    }
    let p = page(vm);
    let named: Vec<NodeId> = { users.iter().copied() }
        .filter(|&n| is_named(p, n))
        .collect();
    found.user = match (&*named, &*users) {
        ([one], _) => Some(*one),
        // Of several it is not known which one it is. By itself, a field that
        // does not say so may be for anything.
        (_, [one]) if found.password.is_some() => Some(*one),
        ([], []) if found.password.is_some() => None,
        _ => return None,
    };
    if found.user.is_some() {
        found.shown.clear();
    }
    if found.shown.len() > 512 || found.shown.chars().any(char::is_control) {
        found.shown.clear();
    }
    for (n, action) in goes {
        if !action.is_empty() && !stays(vm, n, &action, &url) {
            return None;
        }
    }
    Some(found)
}

/// What the field with the focus is one of.
fn current(vm: &mut Vm) -> Option<Fields> {
    let at = focus::focused(page(vm))?;
    if !forms::is_input(&page(vm).dom, at) {
        return None;
    }
    let f = fields(vm, at)?;
    (f.user == Some(at) || f.password == Some(at)).then_some(f)
}
fn is_empty(p: &Page, n: Option<NodeId>) -> bool {
    n.is_none_or(|n| forms::value_of(p, n).is_empty())
}

/// Which element has the focus, to tell when that is another one.
pub fn focused(vm: &mut Vm) -> u32 {
    focus::focused(page(vm)).map_or(0, |n| n.raw())
}
/// Only the numbers of fields leave the page, and the name that it shows.
pub fn offer(vm: &mut Vm) -> Option<Msg> {
    let f = current(vm)?;
    let p = page(vm);
    if !is_empty(p, f.password) || f.password.is_none() && !is_empty(p, f.user) {
        return None;
    }
    let number = |n: Option<NodeId>| n.map_or(0, |n| n.raw());
    let m = Msg::new(KIND, 0).with("offer").num(number(f.user));
    Some(m.num(number(f.password)).with(&*f.shown))
}

/// The button that a click is meant for. One that a script listens to is told
/// from others in the same place, which show the password or bring it back, by
/// its words and its size.
fn button_at(vm: &mut Vm, n: NodeId) -> Option<NodeId> {
    let p = page(vm);
    let way: Vec<NodeId> = std::iter::successors(Some(n), |&a| p.dom.composed_parent(a)).collect();
    if let Some(&b) = way.iter().find(|&&a| forms::is_submit_button(p, a)) {
        return (!forms::is_disabled(&p.dom, b)).then_some(b);
    }
    let b = *way.iter().find(|&&a| {
        p.dom.is_html(a, &LocalName::from("button"))
            || attr(p, a, "role").eq_ignore_ascii_case("button")
            || forms::is_input(&p.dom, a) && forms::input_type(&p.dom, a) == Type::Button
    })?;
    if forms::is_disabled(&p.dom, b) || attr(p, b, "aria-disabled") == "true" {
        return None;
    }
    let r = geometry::box_of(vm, b)?;
    let f = fields(vm, b)?;
    let field = geometry::box_of(vm, f.password.or(f.user)?)?;
    let is_input = forms::is_input(&page(vm).dom, b);
    let has_words = is_input || !page(vm).dom.text_of(b).to_str().trim().is_empty();
    (has_words && r.width >= field.width * 0.4 && r.height >= field.height * 0.5).then_some(b)
}
/// Called right before Return or a click reaches the page, as its scripts may
/// empty the fields.
pub fn attempt(vm: &mut Vm, click: Option<NodeId>) -> Option<Msg> {
    let at = match click {
        Some(n) => button_at(vm, n)?,
        None => focus::focused(page(vm))?,
    };
    let f = fields(vm, at)?;
    if click.is_none() && f.user != Some(at) && f.password != Some(at) {
        return None;
    }
    let p = page(vm);
    let account = { f.user.map(|n| forms::value_of(p, n).to_str()) }.unwrap_or(f.shown);
    let account = account.trim();
    if account.len() > 512 || account.chars().any(char::is_control) {
        return None;
    }
    let Some(password) = f.password else {
        let is_said = !account.is_empty();
        return is_said.then(|| Msg::new(KIND, 0).with("who").with(account).with(""));
    };
    let secret = forms::value_of(p, password);
    if !forms::state(p, password)?.by_user || secret.is_empty() || secret.len() > 4096 {
        return None;
    }
    let m = Msg::new(KIND, 0).with("save").with(account);
    Some(m.with(secret.to_str()))
}
/// Whether the page asks for a password anywhere in sight.
pub fn asks(vm: &mut Vm) -> bool {
    let p = page(vm);
    let all: Vec<NodeId> = { inputs(p).into_iter() }
        .filter(|&n| control::is_secret(p, n) && accepts(p, n))
        .collect();
    all.into_iter().any(|n| is_seen(vm, n))
}

/// Something that listens to the name may replace the form. The fields are
/// looked up again before the password goes in, and no keys are made up.
pub fn fill(vm: &mut Vm, m: &Msg) -> Res<bool> {
    let Some(f) = current(vm) else {
        return Ok(false);
    };
    let number = |n: Option<NodeId>| n.map_or(0, |n| n.raw());
    if m.fields.len() != 6
        || m.get::<u32>(2) != number(f.user)
        || m.get::<u32>(3) != number(f.password)
        || m.bytes(4).is_empty()
        || m.bytes(5).is_empty() != f.password.is_none()
        || !is_empty(page(vm), f.password)
    {
        return Ok(false);
    }
    if let Some(user) = f.user {
        let account = Text::from(m.text(4).as_str());
        if forms::value_of(page(vm), user) != account {
            forms::write_by_user(vm, user, &account, "insertReplacementText")?;
        }
        if current(vm).as_ref() != Some(&f)
            || forms::value_of(page(vm), user) != account
            || !is_empty(page(vm), f.password)
        {
            return Ok(false);
        }
    }
    if let Some(password) = f.password {
        // Shown in clear, it is not for something that nobody has typed.
        if forms::input_type(&page(vm).dom, password) != Type::Password {
            return Ok(false);
        }
        let mut secret = m.text(5);
        let value = Text::from(secret.as_str());
        control::wipe(&mut secret);
        kobo_page::fill::password(vm, password, &value)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_page::live::{LivePage, Options};
    use kobo_page::net::Offline;
    use std::rc::Rc;
    use std::time::Duration;

    const FORM: &str = "<form method=post action=/login><input id=u type=email autocomplete=username><input id=p type=password autocomplete=current-password><button id=b>Go</button></form>";
    fn open(html: &str) -> LivePage {
        let options = Options {
            desk: true,
            width: 800,
            height: 600,
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let mut p = LivePage::new(
            "https://front.example/account",
            options,
            Box::new(Offline::new()),
        );
        p.read("<!doctype html>");
        p.read(html);
        p.end();
        p.run(Duration::from_secs(1));
        p.eval("document.getElementById('u').focus()").unwrap();
        p
    }
    fn picked(p: &mut LivePage) -> Msg {
        let Some(choice) = offer(&mut p.vm) else {
            panic!("no login offered")
        };
        Msg::new(KIND, 1)
            .num(1)
            .with("https://front.example")
            .num(choice.get::<u32>(1))
            .num(choice.get::<u32>(2))
            .with("reader@example.org")
            .with("dummy")
    }

    #[test]
    fn only_the_current_form_is_filled_and_it_is_not_submitted() {
        let mut p = open(FORM);
        let mut m = picked(&mut p);
        p.eval("var sent=0; document.forms[0].onsubmit=e=>{e.preventDefault();sent++}")
            .unwrap();
        m.fields[3] = b"123456".to_vec();
        assert!(!fill(&mut p.vm, &m).unwrap());
        let m = picked(&mut p);
        assert!(fill(&mut p.vm, &m).unwrap());
        assert_eq!(
            p.eval("u.value==='reader@example.org' && p.value==='dummy' && !sent")
                .unwrap(),
            "true"
        );
        assert!(attempt(&mut p.vm, None).is_none());
        assert!(!fill(&mut p.vm, &m).unwrap());
        p.eval("p.type='text'").unwrap();
        let page = p.page();
        let was = page
            .dom
            .descendants(page.doc())
            .find(|&n| n.raw() == m.get::<u32>(3))
            .unwrap();
        assert!(control::is_secret(page, was));
    }

    #[test]
    fn an_input_listener_can_invalidate_the_choice() {
        let mut p = open(FORM);
        let m = picked(&mut p);
        p.eval("u.oninput = () => p.type='text'").unwrap();
        assert!(!fill(&mut p.vm, &m).unwrap());
        assert_eq!(p.eval("p.value.length").unwrap(), "0");
    }

    #[test]
    fn do_not_offer_unsafe_or_ambiguous_forms() {
        for changed in [
            FORM.replace("method=post", "method=get"),
            FORM.replace("/login", "https://other.example/login"),
            FORM.replace("/login", "https://front.example:8888/login"),
            FORM.replace("current-password", "new-password"),
            FORM.replace("current-password", "one-time-code"),
            FORM.replace("id=p", "id=p readonly"),
            FORM.replace("id=p", "id=p disabled"),
            FORM.replace("id=b", "id=b formaction='https://other.example/login'"),
            FORM.replace("id=p", "type=password><input id=x type=password"),
            // For something else, or nobody knows which is the name.
            "<input id=u name=q>".into(),
            FORM.replace("autocomplete=username>", "><input name=company>"),
        ] {
            let mut p = open(&changed);
            assert!(offer(&mut p.vm).is_none(), "{changed}");
        }
        assert!(!secure(&Url::parse("http://front.example/", None).unwrap()));
    }
    #[test]
    fn only_a_user_edited_password_can_be_saved() {
        let mut p = open(FORM);
        let m = picked(&mut p);
        p.eval("u.value='reader@example.org';p.value='script';p.focus()")
            .unwrap();
        assert!(attempt(&mut p.vm, None).is_none());
        p.fill(m.get(3), &kobo_page::fill::Entry::Text("dummy".into()));
        let Some(saved) = attempt(&mut p.vm, None) else {
            panic!("no offer to save")
        };
        assert!(saved.bytes(0) == b"save" && saved.bytes(2) == b"dummy");
        let page = p.page();
        let button = page
            .dom
            .descendants(page.doc())
            .find(|&n| forms::is_submit_button(page, n));
        assert!(button.is_some() && attempt(&mut p.vm, button).is_some());
    }

    fn found(p: &mut LivePage, id: &str) -> NodeId {
        let page = p.page();
        page.dom
            .by_id(page.main_doc(), &id.into())
            .expect("it is there")
    }
    fn types(p: &mut LivePage, id: &str, text: &str) {
        let n = found(p, id).raw();
        p.fill(n, &kobo_page::fill::Entry::Text(text.into()));
        p.eval(&format!("document.getElementById('{id}').focus()"))
            .unwrap();
    }
    #[test]
    fn a_form_that_scripts_send_is_one_as_well() {
        // No form at all, two buttons that are only listened to, and a page
        // that would rather have nothing remembered.
        let mut p = open(
            "<style>input,b{display:block;width:300px;height:40px}</style>
             <div><input id=u name=text autocomplete='username webauthn'>
             <input id=p type=password autocomplete=off>
             <button id=eye type=button style='width:24px'><svg></svg></button>
             <button id=forgot type=button style='height:40px'>Show</button>
             <b id=b role=button><i id=in>Log in</i></b></div><input type=search name=q>",
        );
        assert!(offer(&mut p.vm).is_some());
        types(&mut p, "u", "reader");
        types(&mut p, "p", "dummy");
        for not in ["eye", "forgot"] {
            let n = found(&mut p, not);
            assert!(attempt(&mut p.vm, Some(n)).is_none(), "{not}");
        }
        for click in [Some(found(&mut p, "in")), None] {
            let m = attempt(&mut p.vm, click).expect("it may be kept");
            assert_eq!(
                [m.text(0), m.text(1), m.text(2)],
                ["save", "reader", "dummy"]
            );
        }
        assert!(asks(&mut p.vm));
        // Shown in clear it is still a password, and still asked for.
        p.eval("p.type='text'").unwrap();
        assert!(asks(&mut p.vm));
        p.eval("p.remove()").unwrap();
        assert!(!asks(&mut p.vm));
    }
    #[test]
    fn a_name_and_a_password_may_come_one_after_the_other() {
        let mut p = open(
            "<form action=/next><input id=u type=email name=identifier><input type=password
             name=hidden style='display:none'><button id=b>Next</button></form>",
        );
        let said = offer(&mut p.vm).expect("the name may be filled in");
        assert_eq!(said.text(2), "0");
        let m = Msg::new(KIND, 1).num(1).with("https://front.example");
        let m = m.with(said.bytes(1)).with(said.bytes(2)).with("reader");
        assert!(!fill(&mut p.vm, &m.clone().with("dummy")).unwrap());
        assert!(fill(&mut p.vm, &m.with("")).unwrap());
        let m = attempt(&mut p.vm, None).expect("whose the password will be");
        assert_eq!([m.text(0), m.text(1), m.text(2)], ["who", "reader", ""]);

        let mut p = open(
            "<form method=post><input name=username value=reader readonly>
             <input id=u type=password><button>Sign in</button></form>",
        );
        let said = offer(&mut p.vm).expect("the password may be filled in");
        assert_eq!([said.text(1), said.text(3)], ["0", "reader"]);
        types(&mut p, "u", "dummy");
        let m = attempt(&mut p.vm, None).expect("it may be kept");
        assert_eq!([m.text(1), m.text(2)], ["reader", "dummy"]);
    }
    #[test]
    fn what_nobody_sees_is_not_asked_for() {
        // As steps that come later and forms for another width do it.
        for how in [
            "inert style='opacity:0'",
            "style='opacity:0'",
            "style='position:absolute;width:1px;height:1px'",
        ] {
            let mut p = open(&format!(
                "<div hidden><input type=email autocomplete=username><input type=password></div>
                 <div><input id=u type=email autocomplete='username webauthn'>
                 <input type=password {how}><button>Next</button></div>"
            ));
            let said = offer(&mut p.vm).expect(how);
            assert_eq!(said.text(2), "0", "{how}");
            assert!(!asks(&mut p.vm), "{how}");
        }
    }
    #[test]
    fn what_stands_within_an_element_of_a_site_is_found() {
        let mut p = open(
            "<a id=u href=/>a</a><div id=h></div><script>const r = h.attachShadow({mode: 'open'});
             r.innerHTML = '<input name=username><input type=password id=x>';
             r.getElementById('x').focus()</script>",
        );
        p.eval("h.shadowRoot.getElementById('x').focus()").unwrap();
        assert!(asks(&mut p.vm) && offer(&mut p.vm).is_some());
    }
    #[test]
    fn it_may_be_sent_to_another_part_of_the_site() {
        let mut p = open(&FORM.replace("/login", "https://login.front.example/in"));
        assert!(offer(&mut p.vm).is_some());
        let mut p = open(&FORM.replace("method=post", ""));
        assert!(offer(&mut p.vm).is_some());
    }
}
