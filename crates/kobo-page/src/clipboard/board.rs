//! What is on the clipboard, as far as it came from here, and how a page gets it
//! back where the program lets it.

use super::{not_allowed, read_type, Item, Shape, CLIPBOARD_ITEM};
use crate::ask::{ask, Ask};
use crate::blob::{contents, Blob, Bytes, BLOB};
use crate::conv;
use crate::error::dom_error;
use crate::fetch::mime::Mime;
use crate::idl::new_object;
use crate::page::{page, Part};
use crate::picture_size::{look, Look};
use crate::shell::shell;
use crate::streams::{react_then, resolved};
use crate::ui::{activation, Ui};
use kobo_dom::Text;
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;
use std::sync::Arc;

/// Something with its type, which has "web " in front of it when only pages
/// know it.
type Thing = (String, Arc<Vec<u8>>);

/// So many types of its own a page can put there at once.
const MOST_OWN: usize = 100;

/// What is there beside the text and the HTML, which the paste key needs too.
#[derive(Default)]
struct Board {
    /// Counts what was put there.
    times: u64,
    more: Vec<Thing>,
}
impl Part for Board {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
pub(super) fn times(vm: &mut Vm) -> u64 {
    page(vm).part::<Board>().times
}
/// Puts all this there in the place of what was there. The program hears of the
/// text.
pub(crate) fn put(vm: &mut Vm, text: Option<Text>, html: Option<Text>, more: Vec<Thing>) {
    let told = text.as_ref().map(Text::to_str);
    let b = page(vm).part::<Board>();
    b.times += 1;
    b.more = more;
    page(vm).part::<Ui>().clipboard = (text.unwrap_or_default(), html);
    if let Some(t) = told {
        ask(vm, Ask::Copy(t));
    }
}
/// Another program may have put something there since.
fn look_outside(vm: &mut Vm) {
    let Some(t) = shell(vm).clipboard() else {
        return;
    };
    let t: Text = t.into();
    let own = &mut page(vm).part::<Ui>().clipboard;
    if own.0 != t {
        *own = (t, None);
        let b = page(vm).part::<Board>();
        b.times += 1;
        b.more.clear();
    }
}

pub(super) fn may_write(vm: &mut Vm) -> bool {
    let ever = activation(page(vm)).0;
    shell(vm).may_write_clipboard().holds(ever) && is_lent(vm, "clipboard-write")
}
/// What a person has there is nobody's business but theirs, so a page of
/// another site in a frame gets none of it.
fn may_read(vm: &mut Vm) -> bool {
    let r = vm.realm();
    let now = activation(page(vm)).1;
    let is_own = !crate::asker::is_stranger(page(vm), r);
    let is_let = is_own && shell(vm).may_read_clipboard().holds(now);
    is_let && is_lent(vm, "clipboard-read")
}
/// Whether the site of the page and the pages around it let it do that.
fn is_lent(vm: &mut Vm, what: &str) -> bool {
    let doc = page(vm).document;
    doc.is_none_or(|doc| crate::allow::may(vm, doc, what))
}
pub(super) fn read_text(vm: &mut Vm) -> Res<Value> {
    if !may_read(vm) {
        return not_allowed(vm);
    }
    look_outside(vm);
    let t = page(vm).part::<Ui>().clipboard.0.clone();
    Ok(conv::value(vm, &t))
}
pub(super) fn read(vm: &mut Vm, c: &Call) -> Res<Value> {
    let options = c.arg(vm, 0);
    let mut as_it_is = false;
    if let Some(v) = conv::member(vm, options, "unsanitized")? {
        for v in conv::sequence(vm, v)? {
            if !conv::text(vm, v)?.eq_str("text/html") {
                let why = "Only HTML can be had as it is.";
                return Err(dom_error(vm, "NotAllowedError", why));
            }
            as_it_is = true;
        }
    }
    if !may_read(vm) {
        return not_allowed(vm);
    }
    look_outside(vm);
    let (text, html) = page(vm).part::<Ui>().clipboard.clone();
    let b = page(vm).part::<Board>();
    let (of, more) = (Some(b.times), b.more.clone());
    let mut there: Vec<Thing> = Vec::new();
    if !text.is_empty() {
        let text = text.to_str().into_bytes();
        there.push(("text/plain".into(), Arc::new(text)));
    }
    let html = html.map(|h| ("text/html".to_string(), Arc::new(h.to_str().into_bytes())));
    for (kind, data) in html.into_iter().chain(more) {
        let is_markup = match &*kind {
            "text/html" => !as_it_is,
            "image/svg+xml" => true,
            _ => false,
        };
        let data = match is_markup {
            true => {
                let markup = String::from_utf8_lossy(&data);
                Arc::new(crate::parsing::without_scripts(vm, &markup)?.into_bytes())
            }
            false => data,
        };
        there.push((kind, data));
    }
    let mut all = Vec::new();
    for (name, data) in there {
        let (kind, web) = read_type(vm, &name)?;
        let blob = Blob {
            data: Bytes::shared(data),
            kind: name,
            file: None,
        };
        let blob = new_object(vm, &BLOB, blob);
        let data = resolved(vm, blob.into());
        all.push(Shape { kind, web, data });
    }
    if all.is_empty() {
        return Ok(vm.new_array(Vec::new()).into());
    }
    let style = "unspecified";
    let item = new_object(vm, &CLIPBOARD_ITEM, Item { all, style, of });
    Ok(vm.new_array(vec![item.into()]).into())
}

// ---- Writing ----

/// Puts all there that is in one `ClipboardItem`, once it has come.
pub(super) fn write(vm: &mut Vm, all: &[Value]) -> Res<Value> {
    let &[one] = all else {
        return not_allowed(vm);
    };
    let own = vm.host_data::<Item>(one);
    let own = own.map_or(0, |i| i.all.iter().filter(|s| s.web).count());
    if own > MOST_OWN || !may_write(vm) {
        return not_allowed(vm);
    }
    gather(vm, one, Vec::new())
}
/// Waits for one thing after the other. `got` is what has come so far.
fn gather(vm: &mut Vm, item: Value, got: Vec<Value>) -> Res<Value> {
    let next = vm
        .host_data::<Item>(item)
        .and_then(|i| i.all.get(got.len()));
    let Some(data) = next.map(|s| s.data) else {
        return put_all(vm, item, got);
    };
    let got = vm.new_array(got);
    vm.root(got.into());
    let state = vm.new_array(vec![item, got.into()]);
    vm.root(state.into());
    let came = |vm: &mut Vm, c: &Call| {
        let state = vm.captured(c, 0);
        let state = vm.list_from(state)?;
        let &[item, got] = &state[..] else {
            return Ok(Value::UNDEFINED);
        };
        let mut got = vm.list_from(got)?;
        got.push(c.arg(vm, 0));
        gather(vm, item, got)
    };
    let failed = |vm: &mut Vm, _: &Call| not_allowed(vm);
    Ok(react_then(vm, data, Some(came), Some(failed), state.into()).into())
}
/// Whether something of one type may stand for another. Pages need not say of
/// their own types that they are that.
fn fits(kind: &str, name: &str) -> bool {
    let of = |s: &str| {
        let own = s.strip_prefix("web ");
        let m = Mime::parse(own.unwrap_or(s));
        (own.is_some(), m.map(|m| m.essence()))
    };
    let (kind, name) = (of(kind), of(name));
    kind.1 == name.1 && (name.0 || !kind.0)
}
fn put_all(vm: &mut Vm, item: Value, got: Vec<Value>) -> Res<Value> {
    let Some(i) = vm.host_data::<Item>(item) else {
        return Ok(Value::UNDEFINED);
    };
    let names = i.all.iter().map(|s| match s.web {
        true => s.name(),
        false => s.kind.essence(),
    });
    let names: Vec<String> = names.collect();
    let (mut text, mut html, mut more) = (None, None, Vec::new());
    for (name, v) in names.into_iter().zip(got) {
        let data = match contents(vm, v) {
            Some(b) if b.kind.is_empty() || fits(&b.kind, &name) => b.data.share(),
            Some(_) => return not_allowed(vm),
            None if name == "image/png" => {
                return Err(vm.type_error("A picture has to be in a Blob."));
            }
            None => Arc::new(conv::text(vm, v)?.to_str().into_bytes()),
        };
        let as_text = || Text::from(String::from_utf8_lossy(&data).into_owned());
        match &*name {
            "text/plain" => text = Some(as_text()),
            "text/html" => html = Some(as_text()),
            "image/png" => {
                let is_png = data.starts_with(b"\x89PNG\r\n\x1a\n");
                if !is_png || !matches!(look(&data), Look::Size(..)) {
                    return Err(dom_error(vm, "DataError", "That is not a picture."));
                }
                more.push((name, data));
            }
            "image/svg+xml" => more.push((name, data)),
            own if own.starts_with("web ") => more.push((name, data)),
            _ => return not_allowed(vm),
        }
    }
    put(vm, text, html, more);
    Ok(Value::UNDEFINED)
}

#[cfg(test)]
mod tests {
    use crate::net::Offline;
    use crate::shell::{set_shell, Leave, Shell};
    use crate::{LivePage, Options};
    use std::time::Duration;

    struct Open;
    impl Shell for Open {
        fn may_read_clipboard(&mut self) -> Leave {
            Leave::AfterTouch
        }
    }
    /// What a script says after a tap, in a program that lets pages read.
    fn after_a_tap(script: &str) -> String {
        let options = Options::default();
        let mut p = LivePage::new("https://example.org/", options, Box::new(Offline::new()));
        set_shell(&mut p.vm, Box::new(Open));
        p.read(&format!(
            "<!doctype html><p id=p>x</p><script>const said = []; \
             const say = (...a) => said.push(...a); const no = e => say(e.name); \
             const all = i => Promise.all(i.types.map(async t => \
               t + '=' + await (await i.getType(t)).text())); \
             p.onclick = async () => {{ {script} }}</script>"
        ));
        p.end();
        let doc = p.page().doc();
        let n = p.page().dom.by_id(doc, &"p".into()).expect("a paragraph");
        p.act(|vm| crate::ui::tap(vm, n, (1.0, 1.0)));
        p.run(Duration::from_millis(100));
        p.eval("said.join(' ')").expect("what was said")
    }

    #[test]
    fn a_page_is_told_whether_it_may_read_by_what_the_program_says() {
        let script = "for (const name of ['clipboard-read', 'clipboard-write']) { \
             say((await navigator.permissions.query({ name })).state) }";
        assert_eq!(after_a_tap(script), "prompt granted");
    }

    #[test]
    fn a_site_that_forbids_itself_the_clipboard_neither_reads_nor_writes_there() {
        let mut options = Options::default();
        let rules = "clipboard-read=(), clipboard-write=()".to_string();
        options.headers.push(("Permissions-Policy".into(), rules));
        let mut p = LivePage::new("https://example.org/", options, Box::new(Offline::new()));
        set_shell(&mut p.vm, Box::new(Open));
        p.read(
            "<!doctype html><p id=p>x</p><script>const said = []; \
             const no = e => said.push(e.name); const c = navigator.clipboard; \
             p.onclick = async () => { await c.readText().catch(no); \
             await c.writeText('x').catch(no); \
             const s = await navigator.permissions.query({ name: 'clipboard-read' }); \
             said.push(s.state) }</script>",
        );
        p.end();
        let doc = p.page().doc();
        let n = p.page().dom.by_id(doc, &"p".into()).expect("a paragraph");
        p.act(|vm| crate::ui::tap(vm, n, (1.0, 1.0)));
        p.run(Duration::from_millis(100));
        assert_eq!(
            p.eval("said.join(' ')").expect("what was said"),
            "NotAllowedError NotAllowedError denied"
        );
    }

    #[test]
    fn a_page_reads_all_that_it_has_put_there_where_it_may() {
        let said = after_a_tap(
            "const c = navigator.clipboard; await c.write([new ClipboardItem({ \
               'text/html': '<b onclick=x()>b</b><script>1<\\/script>', \
               'text/plain': Promise.resolve('a'), 'web a/b': new Blob(['c']) })]); \
             const [i] = await c.read(); say(...await all(i), await c.readText()); \
             await c.writeText('a'); await i.getType('text/plain').catch(no); \
             say(...await all((await c.read())[0]))",
        );
        assert_eq!(
            said,
            "text/plain=a text/html=<b>b</b> web a/b=c a InvalidStateError text/plain=a"
        );
    }
    #[test]
    fn what_is_not_what_it_says_does_not_get_there() {
        let said = after_a_tap(
            "const put = o => navigator.clipboard.write([new ClipboardItem(o)]).catch(no); \
             await put({ 'image/png': new Blob(['x'], { type: 'image/png' }) }); \
             await put({ 'image/png': 'x' }); await put({ 'a/b': 'x' }); \
             await put({ 'text/plain': new Blob(['x'], { type: 'text/html' }) }); \
             await navigator.clipboard.read({ unsanitized: null }).catch(no); \
             say((await navigator.clipboard.read()).length)",
        );
        assert_eq!(
            said,
            "DataError TypeError NotAllowedError NotAllowedError TypeError 0"
        );
    }
    #[test]
    fn markup_that_turns_into_a_script_when_it_is_read_again_is_cleaned_again() {
        let said = after_a_tap(
            "const bad = '<form><math><mtext></form><form><mglyph><xmp></math>' + \
               '<img src=x onerror=say(1)></xmp>'; \
             await navigator.clipboard.write([new ClipboardItem({ 'text/html': bad })]); \
             const [i] = await navigator.clipboard.read(); const d = document.createElement('div'); \
             d.innerHTML = await (await i.getType('text/html')).text(); \
             say(d.querySelectorAll('[onerror]').length)",
        );
        assert_eq!(said, "0");
    }
}
