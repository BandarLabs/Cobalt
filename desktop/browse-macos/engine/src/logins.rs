//! A login is offered only on a hand gesture in a simple, top-level form.
//! No JavaScript evaluation, pasteboard, HTTP body parsing or automatic fill.
use crate::wire::Msg;
use kobo_dom::{LocalName, NodeId, Text};
use kobo_js::{Res, Vm};
use kobo_page::forms::{self, Type};
use kobo_page::page::{page, Page};
use kobo_page::url::Url;
use kobo_page::{control, focus, geometry, html, validity};

pub fn secure(url: &Url) -> bool {
    url.scheme == "https"
        && url.host.is_some()
        && url.username.is_empty()
        && url.password.is_empty()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Fields {
    user: NodeId,
    password: NodeId,
}

fn attr(p: &Page, n: NodeId, name: &str) -> String {
    p.dom
        .attr(n, &LocalName::from(name))
        .map(|s| s.to_str())
        .unwrap_or_default()
}

fn accepts(p: &Page, n: NodeId) -> bool {
    !forms::is_disabled(&p.dom, n)
        && !validity::is_read_only(&p.dom, n)
        && focus::is_shown(p, n)
        && !p.dom.has_attr(n, &LocalName::from("hidden"))
        && !attr(p, n, "autocomplete")
            .split_ascii_whitespace()
            .any(|part| {
                matches!(
                    part.to_ascii_lowercase().as_str(),
                    "off" | "new-password" | "one-time-code"
                )
            })
}

/// Refuse ambiguous forms, third-party actions, submitter overrides and GET
/// requests (which could put the password in history).
fn fields(vm: &mut Vm, at: NodeId) -> Option<Fields> {
    let p = page(vm);
    if p.doc() != p.main_doc() || p.dom.root(at) != p.main_doc() {
        return None;
    }
    let url = Url::parse(&p.dom.document(p.doc())?.url, None)?;
    if !secure(&url) {
        return None;
    }
    let form = forms::owner(p, at)?;
    if !attr(p, form, "method").eq_ignore_ascii_case("post")
        || attr(p, form, "autocomplete").eq_ignore_ascii_case("off")
    {
        return None;
    }
    let mut user = None;
    let mut password = None;
    for n in forms::controls_of(p, form) {
        if forms::is_submit_button(p, n)
            && ["formaction", "formmethod"]
                .iter()
                .any(|a| p.dom.has_attr(n, &LocalName::from(*a)))
        {
            return None;
        }
        if !forms::is_input(&p.dom, n) {
            continue;
        }
        match forms::input_type(&p.dom, n) {
            Type::Password if password.is_none() && accepts(p, n) => password = Some(n),
            Type::Password => return None,
            Type::Email | Type::Text | Type::Tel if accepts(p, n) => {
                if user.is_some() || control::is_secret(p, n) {
                    return None;
                }
                user = Some(n);
            }
            _ => {}
        }
    }
    let fields = Fields {
        user: user?,
        password: password?,
    };
    if at != fields.user && at != fields.password && !forms::is_submit_button(p, at) {
        return None;
    }
    let action = attr(p, form, "action");
    if !action.is_empty() {
        let dest = Url::parse(
            &html::address(vm, form, &Text::from(action.as_str()))?,
            None,
        )?;
        if !secure(&dest) || dest.origin() != url.origin() {
            return None;
        }
    }
    for n in [fields.user, fields.password] {
        let rect = geometry::box_of(vm, n)?;
        if rect.width < 1.0 || rect.height < 1.0 {
            return None;
        }
    }
    Some(fields)
}

fn current(vm: &mut Vm) -> Option<Fields> {
    let at = focus::focused(page(vm))?;
    if !forms::is_input(&page(vm).dom, at) {
        return None;
    }
    fields(vm, at)
}

/// Only field numbers leave the page when the user focuses a login.
pub fn offer(vm: &mut Vm) -> Option<Msg> {
    let f = current(vm)?;
    if !forms::value_of(page(vm), f.password).is_empty() {
        return None;
    }
    Some(
        Msg::new(b'@', 0)
            .with("offer")
            .num(f.user.raw())
            .num(f.password.raw()),
    )
}

/// Called immediately before a real Return key or a click on a submit button.
/// The window must ask before saving. The website may still reject the login.
pub fn submit(vm: &mut Vm, click: Option<NodeId>) -> Option<Msg> {
    let p = page(vm);
    let at = match click {
        Some(n) => std::iter::once(n)
            .chain(p.dom.ancestors(n))
            .find(|&a| forms::is_submit_button(p, a))?,
        None => focus::focused(p)?,
    };
    if forms::is_disabled(&p.dom, at) {
        return None;
    }
    let f = fields(vm, at)?;
    let p = page(vm);
    if !forms::state(p, f.password)?.by_user {
        return None;
    }
    let account = forms::value_of(p, f.user).to_str();
    let secret = forms::value_of(p, f.password);
    if account.trim().is_empty()
        || account.len() > 512
        || account.chars().any(char::is_control)
        || secret.is_empty()
        || secret.len() > 4096
    {
        return None;
    }
    Some(
        Msg::new(b'@', 0)
            .with("save")
            .with(account)
            .with(secret.to_str()),
    )
}

/// A username input handler can replace the form. Check the live controls
/// again before committing the password, without sending synthetic keys.
pub fn fill(vm: &mut Vm, m: &Msg) -> Res<bool> {
    let Some(f) = current(vm) else {
        return Ok(false);
    };
    if m.fields.len() != 6
        || m.get::<u32>(2) != f.user.raw()
        || m.get::<u32>(3) != f.password.raw()
        || m.bytes(4).is_empty()
        || m.bytes(5).is_empty()
        || !forms::value_of(page(vm), f.password).is_empty()
    {
        return Ok(false);
    }
    let account = Text::from(m.text(4).as_str());
    forms::write_by_user(vm, f.user, &account, "insertReplacementText")?;
    if current(vm) != Some(f)
        || forms::value_of(page(vm), f.user) != account
        || !forms::value_of(page(vm), f.password).is_empty()
    {
        return Ok(false);
    }
    let mut secret = m.text(5);
    let value = Text::from(secret.as_str());
    control::wipe(&mut secret);
    kobo_page::fill::password(vm, f.password, &value)?;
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
        Msg::new(b'@', 1)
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
        assert!(submit(&mut p.vm, None).is_none());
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
            FORM.replace("id=p", "id=p hidden"),
            FORM.replace("id=b", "id=b formaction='https://other.example/login'"),
            FORM.replace("id=p", "type=password><input id=p"),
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
        assert!(submit(&mut p.vm, None).is_none());
        p.fill(m.get(3), &kobo_page::fill::Entry::Text("dummy".into()));
        let Some(saved) = submit(&mut p.vm, None) else {
            panic!("no offer to save")
        };
        assert!(saved.bytes(0) == b"save" && saved.bytes(2) == b"dummy");
        let page = p.page();
        let button = page
            .dom
            .descendants(page.doc())
            .find(|&n| forms::is_submit_button(page, n));
        assert!(button.is_some() && submit(&mut p.vm, button).is_some());
    }
}
