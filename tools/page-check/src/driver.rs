//! Acting on a page the way the tests' own driver asks for it, through the
//! functions a program uses.

use kobo_js::{Call, Res, Value, Vm};
use kobo_page::conv;
use kobo_page::cookies::Jar;
use kobo_page::page::{page, Part};
use kobo_page::shell::{set_shell, Shell};
use kobo_page::ui::{self, Key, PointerKind};
use std::any::Any;
use std::sync::{Arc, Mutex};

/// Served in the place of `/resources/testdriver-vendor.js`.
pub const SCRIPT: &str = include_str!("driver.js");

/// The cookies of a test, which its requests and its scripts share.
#[derive(Default)]
struct Cookies(Arc<Mutex<Jar>>);
impl Part for Cookies {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
impl Shell for Cookies {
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
}
pub fn share_cookies(vm: &mut Vm, jar: Arc<Mutex<Jar>>) {
    *page(vm).part::<Cookies>() = Cookies(jar.clone());
    set_shell(vm, Box::new(Cookies(jar)));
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
            match perform(vm, &job[1..]) {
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
            let under = conv::as_node(vm, arg(2));
            let at = (number(vm, 3)?, number(vm, 4)?);
            ui::pointer_move(vm, id, under, at)?;
        }
        "down" | "up" => {
            let (id, button) = (vm.to_int32(arg(1))?, vm.to_int32(arg(2))?);
            if what == "down" {
                ui::pointer_down(vm, id, button)?;
            } else {
                ui::pointer_up(vm, id, button)?;
            }
        }
        "cancel" => {
            let id = vm.to_int32(arg(1))?;
            ui::pointer_cancel(vm, id)?;
        }
        "drop" => {
            let id = vm.to_int32(arg(1))?;
            ui::drop_pointer(vm, id)?;
        }
        "click" => {
            let n = conv::element(vm, arg(1))?;
            let at = (number(vm, 2)?, number(vm, 3)?);
            ui::click(vm, n, at)?;
        }
        "focus" => {
            let n = conv::element(vm, arg(1))?;
            kobo_page::focus::focus(vm, n, true)?;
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
                ui::key_down(vm, &key, false)?;
            } else {
                ui::key_up(vm, &key)?;
            }
        }
        "wheel" => {
            let n = conv::element(vm, arg(1))?;
            let at = (number(vm, 2)?, number(vm, 3)?);
            let by = (number(vm, 4)?, number(vm, 5)?);
            ui::wheel(vm, n, at, by)?;
        }
        "forget cookies" => {
            let jar = page(vm).part::<Cookies>().0.clone();
            jar.lock().expect("no thread panics").clear();
        }
        _ => {}
    }
    Ok(Value::UNDEFINED)
}
