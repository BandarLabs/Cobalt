//! Acting on a page the way the tests' own driver asks for it, through the
//! functions a program uses.

use kobo_dom::{NodeId, Text};
use kobo_js::{Call, Res, Value, Vm};
use kobo_page::conv;
use kobo_page::cookies::{Jar, SameSite};
use kobo_page::page::{page, Part};
use kobo_page::pan;
use kobo_page::shell::{set_shell, Change, Kept, Leave, Memory, Shell};
use kobo_page::typing;
use kobo_page::ui::{self, Key, PointerKind};
use std::sync::{Arc, Mutex};

/// Served in the place of `/resources/testdriver-vendor.js`.
pub const SCRIPT: &str = include_str!("driver.js");

/// The cookies of a test, which its requests and its scripts share, what it
/// keeps in databases, and what it says of reading and writing the clipboard.
struct Around(Arc<Mutex<Jar>>, Memory, Arc<Mutex<[Leave; 2]>>);
impl Shell for Around {
    fn databases(&mut self, origin: &str) -> Vec<(Text, Vec<u8>)> {
        self.1.databases(origin)
    }
    fn records(&mut self, origin: &str, database: &Text) -> Vec<(u32, Vec<u8>)> {
        self.1.records(origin, database)
    }
    fn record(&mut self, o: &str, database: &Text, store: u32, key: &[u8]) -> Option<Vec<u8>> {
        self.1.record(o, database, store, key)
    }
    fn keep(&mut self, origin: &str, database: &Text, changes: &[Change]) -> Kept {
        self.1.keep(origin, database, changes)
    }
    fn cookies(&mut self, url: &str) -> String {
        self.0.lock().expect("no thread panics").get(url, true)
    }
    fn set_cookie(&mut self, url: &str, line: &str) {
        self.0
            .lock()
            .expect("no thread panics")
            .set(url, line, true);
    }
    fn sockets(&mut self) -> bool {
        true
    }
    fn may_fill(&mut self) -> bool {
        true
    }
    fn may_read_clipboard(&mut self) -> Leave {
        self.2.lock().expect("no thread panics")[0]
    }
    fn may_write_clipboard(&mut self) -> Leave {
        self.2.lock().expect("no thread panics")[1]
    }
    // What a test says of the mouse is how far it went.
    fn may_lock(&mut self, _unadjusted: bool) -> bool {
        true
    }
}
/// The same, for the driver itself.
struct Cookies(Arc<Mutex<Jar>>);
impl Default for Cookies {
    fn default() -> Cookies {
        Cookies(Arc::new(Mutex::new(Jar::new())))
    }
}
impl Part for Cookies {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
/// What a person would have said to a page that asks for the clipboard.
#[derive(Default)]
struct Leaves(Arc<Mutex<[Leave; 2]>>);
impl Part for Leaves {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
/// All cookies as a program outside sees them.
fn all_cookies(vm: &mut Vm) -> Value {
    let jar = page(vm).part::<Cookies>().0.clone();
    let all = jar.lock().expect("no thread panics").all().to_vec();
    let mut list = Vec::new();
    for c in all {
        let site = match c.same_site {
            SameSite::Default | SameSite::Lax => "Lax",
            SameSite::None => "None",
            SameSite::Strict => "Strict",
        };
        let texts = [&c.name, &c.value, &c.path, &c.domain, site].map(|t| {
            let t = vm.new_str(t);
            vm.root(t);
            t
        });
        let [name, value, path, domain, site] = texts;
        let expiry = c.expires.map_or(Value::UNDEFINED, |t| Value::num(t as f64));
        let fields = [
            ("name", name),
            ("value", value),
            ("path", path),
            ("domain", domain),
            ("sameSite", site),
            ("secure", Value::bool(c.secure)),
            ("httpOnly", Value::bool(c.http_only)),
            ("expiry", expiry),
        ];
        let one = conv::dict(vm, &fields);
        vm.root(one.into());
        list.push(one.into());
    }
    vm.new_array(list).into()
}
pub fn share_cookies(vm: &mut Vm, jar: Arc<Mutex<Jar>>) {
    page(vm).part::<Cookies>().0 = jar.clone();
    let leaves = page(vm).part::<Leaves>().0.clone();
    set_shell(vm, Box::new(Around(jar, Memory::default(), leaves)));
}

/// Lets the scripts of the running window act as a person would. The driver takes
/// it away again when it comes.
pub fn join(vm: &mut Vm) {
    let global = vm.global;
    vm.def_fn(global, "__act", 1, act);
}
/// `__act(what, ...)`: does something once the script is done, as a person can
/// only act between scripts. Gives a promise.
pub fn act(vm: &mut Vm, c: &Call) -> Res<Value> {
    let promise = vm.new_promise();
    vm.root(promise.into());
    let mut job = vec![promise.into()];
    job.extend(c.args(vm));
    let job = vm.new_array(job);
    kobo_page::task::queue(
        vm,
        |vm, job| {
            let job = vm.list_from(job)?;
            let Some(promise) = job[0].as_object() else {
                return Ok(());
            };
            // A person sees the whole window, whichever page in it is meant. A
            // report is of the page that asks for one.
            let what = job.get(1).copied().unwrap_or(Value::UNDEFINED);
            let done = match &*vm.to_text(what)? {
                "report" => perform(vm, &job[1..]),
                _ => vm.in_realm(kobo_page::windows::MAIN, |vm| perform(vm, &job[1..])),
            };
            match done {
                Ok(v) => vm.resolve_promise(promise, v),
                Err(t) if t.is_stopped() => return Err(t),
                Err(t) => vm.reject_promise(promise, t.value()),
            }
            Ok(())
        },
        job.into(),
    );
    Ok(promise.into())
}

/// What a script says of a place in a frame, as a place in the whole window.
fn place(vm: &mut Vm, named: Option<NodeId>, mut at: (f64, f64)) -> (f64, f64) {
    let p = page(vm);
    let mut doc = named.map(|n| p.dom.node(n).doc);
    while let Some(f) = doc.and_then(|d| kobo_page::frame::around(p, d)) {
        let shows = kobo_page::intersection::root_rect(p, Some(f));
        at = (at.0 + shows.x, at.1 + shows.y);
        doc = Some(p.dom.node(f).doc);
    }
    at
}
/// What is at a place. Something without a box or a size is never found by its
/// place, and stays what the test named.
fn hit(vm: &mut Vm, named: Option<NodeId>, at: (f64, f64)) -> Option<NodeId> {
    let own = kobo_page::layout::element(page(vm), named?);
    let p = page(vm);
    let is_all = named.is_some_and(|n| p.dom.document_element(p.dom.node(n).doc) == named);
    // A host stands for what is in its tree, which can be anywhere.
    let e = named.and_then(|n| p.dom.element(n));
    let is_host = e.is_some_and(|e| e.shadow.is_some());
    if !is_all && !is_host && own.is_none_or(|b| b.border.width * b.border.height == 0.0) {
        return named;
    }
    kobo_page::geometry::hit(vm, named, at).or(named)
}

fn perform(vm: &mut Vm, job: &[Value]) -> Res<Value> {
    let arg = |i: usize| job.get(i).copied().unwrap_or(Value::UNDEFINED);
    let what = vm.to_text(arg(0))?;
    let number = |vm: &mut Vm, i: usize| vm.to_number(arg(i));
    match &*what {
        "pointer" => {
            let kind = match &*vm.to_text(arg(1))? {
                "touch" => PointerKind::Touch,
                "pen" => PointerKind::Pen,
                _ => PointerKind::Mouse,
            };
            return Ok(Value::int(ui::new_pointer(vm, kind)));
        }
        "move" => {
            let id = vm.to_int32(arg(1))?;
            let at = (number(vm, 3)?, number(vm, 4)?);
            // What a test names may be covered by something, or stand for
            // something in its own tree. Without a layout there is only the
            // name.
            let named = conv::as_node(vm, arg(2));
            let at = place(vm, named, at);
            let under = hit(vm, named, at);
            pan::pointer_move(vm, id, under, at)?;
        }
        "down" | "up" => {
            let (id, button) = (vm.to_int32(arg(1))?, vm.to_int32(arg(2))?);
            if what == "down" {
                pan::pointer_down(vm, id, button)?;
            } else {
                pan::pointer_up(vm, id, button)?;
            }
        }
        "cancel" => {
            let id = vm.to_int32(arg(1))?;
            pan::pointer_cancel(vm, id)?;
        }
        "drop" => {
            let id = vm.to_int32(arg(1))?;
            ui::drop_pointer(vm, id)?;
        }
        "click" => {
            let n = conv::element(vm, arg(1))?;
            let at = (number(vm, 2)?, number(vm, 3)?);
            let at = place(vm, Some(n), at);
            let n = hit(vm, Some(n), at).unwrap_or(n);
            ui::click(vm, n, at)?;
        }
        "report" => {
            let message = vm.to_text(arg(1))?;
            kobo_page::reporting::make_one(vm, &message);
        }
        "label" | "role" => {
            let n = conv::element(vm, arg(1))?;
            let text = match &*what {
                "role" => kobo_page::aloud::role(vm, n).to_string(),
                _ => kobo_page::aloud::name(vm, n),
            };
            return Ok(vm.new_str(&text));
        }
        "focus" => {
            let n = conv::element(vm, arg(1))?;
            kobo_page::focus::focus(vm, n, true)?;
            if kobo_page::focus::focused(page(vm)).is_none() {
                kobo_page::focus::go_on_from(page(vm), n);
            }
            // Keys sent to an element go behind what is in it.
            if kobo_page::field::is_field(page(vm), n) {
                kobo_page::field::to_end(vm, n);
            } else if kobo_page::focus::editing_host(page(vm), n) == Some(n) {
                kobo_page::editing::put_caret(vm, n, None);
            }
        }
        "keydown" | "keyup" => {
            let name = vm.to_text(arg(1))?;
            let mut key = Key::named(&name);
            if let Some(c) = key.text().and_then(|t| t.chars().next()) {
                key = Key::letter(c);
            }
            if !arg(2).is_null() {
                key.code = vm.to_text(arg(2))?;
            }
            key.location = vm.to_uint32(arg(3))?;
            if what == "keydown" {
                if typing::press(vm, &key, false)? {
                    typing::scroll_by(vm, &key)?;
                }
            } else {
                ui::key_up(vm, &key)?;
            }
        }
        "cookies" => {
            return Ok(all_cookies(vm));
        }
        "permission" => {
            let which = match &*vm.to_text(arg(1))? {
                "clipboard-read" => 0,
                "clipboard-write" => 1,
                _ => return Err(vm.type_error("Nobody is asked for this permission.")),
            };
            let leave = match &*vm.to_text(arg(2))? {
                "granted" => Leave::Always,
                "denied" => Leave::Never,
                _ => Leave::AfterTouch,
            };
            let leaves = page(vm).part::<Leaves>().0.clone();
            leaves.lock().expect("no thread panics")[which] = leave;
        }
        "wheel" => {
            let n = conv::element(vm, arg(1))?;
            let at = (number(vm, 2)?, number(vm, 3)?);
            let by = (number(vm, 4)?, number(vm, 5)?);
            let at = place(vm, Some(n), at);
            let n = hit(vm, Some(n), at).unwrap_or(n);
            if ui::wheel(vm, n, at, by)? {
                kobo_page::boxes::scroll::by_wheel(vm, n, by);
            }
        }
        _ => {}
    }
    Ok(Value::UNDEFINED)
}
