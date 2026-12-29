//! Module scripts: fetching all that a module needs before it runs.
//!
//! The page cannot stand still while the network answers, so a module and
//! everything below it is put together piece by piece. Each address is asked
//! for once, whoever needs it. A graph is one wish for a module with all it
//! needs, of a script element or an `import()`; when nothing is missing any
//! more the wish is answered.

use crate::import_map::ImportMap;
use crate::net::{Head, Rank, Request};
use crate::page::{page, Part};
use kobo_js::{Import, Marker, ModuleId, Obj, Phase, Res, Script, Throw, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet};

mod how;
#[cfg(test)]
mod tests;
pub use how::{How, Known};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Type {
    JavaScript,
    Json,
    Css,
    Text,
}
impl Type {
    /// What the `type` of an import asks for. `None` when there is no such
    /// thing. A worker has no style sheets.
    fn of(vm: &mut Vm, attributes: &[(String, String)]) -> Option<Type> {
        match attributes.iter().find(|a| a.0 == "type") {
            None => Some(Type::JavaScript),
            Some((_, t)) => match t.as_str() {
                "json" => Some(Type::Json),
                "css" if !crate::workers::is_worker(vm) => Some(Type::Css),
                "text" => Some(Type::Text),
                _ => None,
            },
        }
    }
    fn accepts(self, mime: &str) -> bool {
        match self {
            Type::JavaScript => crate::script::is_js_mime(mime),
            Type::Json => {
                let token = |t: &str| {
                    let mark = |b: u8| b"!#$%&'*+-.^_`|~".contains(&b);
                    !t.is_empty() && t.bytes().all(|b| b.is_ascii_alphanumeric() || mark(b))
                };
                mime == "application/json"
                    || mime == "text/json"
                    || (mime.ends_with("+json")
                        && mime
                            .split_once('/')
                            .is_some_and(|(a, b)| token(a) && token(b)))
            }
            Type::Css => mime == "text/css",
            Type::Text => true,
        }
    }
    /// What the server is told that would be welcome.
    fn wanted(self) -> &'static str {
        match self {
            Type::JavaScript => "*/*",
            Type::Json => "application/json,*/*;q=0.5",
            Type::Css => "text/css,*/*;q=0.1",
            Type::Text => "text/plain,*/*;q=0.5",
        }
    }
}
/// The address asked for, and what it should be.
type Key = (String, Type);

enum Entry {
    Fetching,
    /// There is one that cannot be read, and this is what to throw.
    Wrong(Value),
    Ready(ModuleId),
}

/// What a module asks for.
#[derive(Clone)]
struct Needs {
    /// In the order the engine knows it.
    keys: Vec<Key>,
    by: Asker,
}
/// The script that wants a module, as far as servers hear of it.
#[derive(Clone, Default)]
pub struct Asker {
    pub how: How,
    /// Its address, or empty when it is the page that wants the module.
    pub from: String,
}
/// Whose wish a graph is.
#[derive(Clone, Copy)]
pub enum For {
    /// A script element's, by the number of its job.
    Script(u64),
    /// The promise of an `import()`.
    Import(Obj, Phase),
    /// A worker's: it runs this and nothing before it.
    Worker,
    /// That of a shadow tree for a style sheet, by the number of its place.
    Sheet(u32),
    /// That of a scope which makes sound, by the number of its job.
    #[cfg(feature = "sound")]
    Worklet(u32),
}
/// `None` when something could not be fetched, `Err` when something could not
/// be read.
pub type Found = Option<Result<ModuleId, Value>>;

struct Graph {
    id: u32,
    whose: For,
    root: Option<ModuleId>,
    root_key: Option<Key>,
    seen: HashSet<ModuleId>,
    order: Vec<ModuleId>,
    waiting: HashSet<Key>,
    /// Something could not be fetched, which makes the rest unimportant.
    failed: bool,
    /// Something could not be read.
    wrong: bool,
}

#[derive(Default)]
pub struct Modules {
    map: HashMap<Key, Entry>,
    needs: HashMap<ModuleId, Needs>,
    /// Modules whose imports the engine has been told of, all the way down.
    complete: HashSet<ModuleId>,
    graphs: Vec<Graph>,
    /// Graphs with an answer that is yet to be given.
    done: Vec<(u32, For, Found)>,
    last: u32,
    /// What linking a module threw, so that it is the same every time.
    unlinked: HashMap<ModuleId, Value>,
    /// The style sheets that modules of that kind are.
    sheets: HashMap<ModuleId, Value>,
    pub import_map: ImportMap,
    /// What the files under way should be, for those where somebody said so.
    sums: HashMap<Key, String>,
    /// How those under way were asked for.
    asked: HashMap<Key, How>,
    /// Said just before a module is asked for that a worklet wishes for.
    #[cfg(feature = "sound")]
    for_worklet: bool,
}
impl Part for Modules {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for e in self.map.values() {
            if let Entry::Wrong(v) = e {
                m.value(*v);
            }
        }
        self.unlinked.values().for_each(|v| m.value(*v));
        self.sheets.values().for_each(|v| m.value(*v));
        let mut promises: Vec<For> = self.graphs.iter().map(|g| g.whose).collect();
        for (_, w, f) in &self.done {
            if let Some(Err(v)) = f {
                m.value(*v);
            }
            promises.push(*w);
        }
        for w in promises {
            if let For::Import(p, _) = w {
                m.object(p);
            }
        }
    }
}
fn modules(vm: &mut Vm) -> &mut Modules {
    page(vm).part::<Modules>()
}

/// The page's answer to where a specifier leads.
pub fn resolve(vm: &mut Vm, base: &str, specifier: &str) -> Res<String> {
    let found = modules(vm).import_map.resolve(base, specifier);
    found.map_err(|why| vm.type_error(&why))
}

/// Reads the text of a module and finds out what it imports.
fn read(vm: &mut Vm, script: Script) -> Result<ModuleId, Throw> {
    let base = script.base.unwrap_or(script.name).to_string();
    let how = How::numbered(script.by);
    let m = vm.parse_module(script)?;
    let mut keys = Vec::new();
    for (specifier, attributes) in vm.module_requests(m) {
        if let Some((key, _)) = attributes.iter().find(|a| a.0 != "type") {
            return Err(vm.syntax_error(&format!("Import attribute '{key}' is not supported")));
        }
        let url = resolve(vm, &base, &specifier)?;
        let Some(kind) = Type::of(vm, &attributes) else {
            return Err(vm.type_error("There are no modules of this type"));
        };
        keys.push((url, kind));
    }
    let by = Asker { how, from: base };
    modules(vm).needs.insert(m, Needs { keys, by });
    Ok(m)
}

/// Gets a module that stands in the HTML, with all it imports.
pub fn inline(vm: &mut Vm, script: Script, whose: For) -> Res<()> {
    let found = match read(vm, script) {
        Ok(m) => Ok(m),
        Err(t) if t.is_stopped() => return Err(t),
        Err(t) => Err(t.value()),
    };
    let m = match found {
        Ok(m) => m,
        Err(v) => {
            give(vm, whose, 0, Some(Err(v)));
            return Ok(());
        }
    };
    let g = new_graph(vm, whose);
    graph(vm, g).root = Some(m);
    look(vm, g, vec![m]);
    finish(vm, &[g]);
    Ok(())
}
/// Gets the module at an address, with all it imports. With an `integrity` it
/// has to be the very file that describes.
pub fn fetch(vm: &mut Vm, (url, kind): (&str, Type), integrity: &str, by: &Asker, whose: For) {
    let g = new_graph(vm, whose);
    let key = (url.to_string(), kind);
    if !integrity.is_empty() && !modules(vm).map.contains_key(&key) {
        modules(vm).sums.insert(key.clone(), integrity.into());
    }
    graph(vm, g).root_key = Some(key.clone());
    want(vm, g, key, by, &mut Vec::new());
    let next = root_of(vm, g);
    look(vm, g, next);
    finish(vm, &[g]);
}

/// The same for a module that is there already, as if it had just come. It was
/// asked for like this, and so is what it imports.
pub fn given(
    vm: &mut Vm,
    url: &str,
    got: Result<(Head, Vec<u8>), String>,
    how: How,
    whose: For,
) -> Res<()> {
    let g = new_graph(vm, whose);
    let key = (url.to_string(), Type::JavaScript);
    let of = graph(vm, g);
    of.root_key = Some(key.clone());
    of.waiting.insert(key.clone());
    modules(vm).map.insert(key.clone(), Entry::Fetching);
    modules(vm).asked.insert(key.clone(), how);
    arrived(vm, key, got)
}

fn new_graph(vm: &mut Vm, whose: For) -> u32 {
    let m = modules(vm);
    m.last += 1;
    m.graphs.push(Graph {
        id: m.last,
        whose,
        root: None,
        root_key: None,
        seen: HashSet::new(),
        order: Vec::new(),
        waiting: HashSet::new(),
        failed: false,
        wrong: false,
    });
    m.last
}
fn graph(vm: &mut Vm, id: u32) -> &mut Graph {
    modules(vm)
        .graphs
        .iter_mut()
        .find(|g| g.id == id)
        .expect("taken out only when it is finished")
}
/// The module a graph began with, once it is there.
fn root_of(vm: &mut Vm, g: u32) -> Vec<ModuleId> {
    if graph(vm, g).root.is_some() {
        return Vec::new();
    }
    let Some(key) = graph(vm, g).root_key.clone() else {
        return Vec::new();
    };
    match modules(vm).map.get(&key) {
        Some(&Entry::Ready(m)) => {
            graph(vm, g).root = Some(m);
            vec![m]
        }
        _ => Vec::new(),
    }
}

/// The digest that the import map has for the file at an address.
pub fn mapped_sums(vm: &mut Vm, url: &str) -> Option<String> {
    modules(vm).import_map.integrity.get(url).cloned()
}
/// Whether something that is imported has a digest, where the page wants one for
/// everything. What a script element or a worker begins with has been asked about
/// by then.
fn is_described(vm: &mut Vm, g: u32, key: &Key) -> bool {
    let of = graph(vm, g);
    let is_begin = matches!(of.whose, For::Script(_) | For::Worker);
    let dest = match key.1 {
        _ if is_begin && of.root_key.as_ref() == Some(key) => return true,
        Type::JavaScript => "script",
        Type::Css => "style",
        Type::Json | Type::Text => return true,
    };
    let Some(doc) = page(vm).document else {
        return true;
    };
    let given = modules(vm).sums.get(key).cloned();
    let sums = given.or_else(|| mapped_sums(vm, &key.0));
    let sums = (&*sums.unwrap_or_default(), true);
    crate::fetch::required::may_bring(vm, doc, dest, &key.0, sums)
}
/// Notes that a graph needs what is behind `key`, and asks for it if nobody
/// has.
fn want(vm: &mut Vm, g: u32, key: Key, by: &Asker, next: &mut Vec<ModuleId>) {
    let is_there = modules(vm).map.contains_key(&key);
    let of_worker = matches!(graph(vm, g).whose, For::Worker);
    #[cfg(feature = "sound")]
    let for_worklet = matches!(graph(vm, g).whose, For::Worklet(_));
    let allowed = is_there || may_import(vm, (&key.0, None), key.1, of_worker);
    let is_bare = !is_there && allowed && !is_described(vm, g, &key);
    match modules(vm).map.get(&key) {
        Some(&Entry::Ready(m)) => next.push(m),
        Some(Entry::Wrong(_)) => graph(vm, g).wrong = true,
        Some(Entry::Fetching) => {
            graph(vm, g).waiting.insert(key);
        }
        // To a worklet it is one that did not come.
        #[cfg(feature = "sound")]
        None if !allowed && for_worklet => graph(vm, g).failed = true,
        None if !allowed => {
            let e = vm.type_error("The page's own rules do not allow this module");
            modules(vm).map.insert(key, Entry::Wrong(e.value()));
            graph(vm, g).wrong = true;
        }
        None if is_bare => graph(vm, g).failed = true,
        None => {
            #[cfg(feature = "sound")]
            {
                modules(vm).for_worklet = for_worklet;
            }
            ask_for(vm, &key, by, of_worker);
            graph(vm, g).waiting.insert(key);
        }
    }
}
/// A module that a service worker was installed with, as if it had just come.
#[cfg(feature = "offline")]
fn from_kept(vm: &mut Vm, job: Value) -> Res<()> {
    let job = vm.collect(job)?;
    let url = vm.to_text(job[0])?.to_string();
    let kinds = [Type::JavaScript, Type::Json, Type::Css, Type::Text];
    let kind = vm.to_uint32(job[1])? as usize;
    let kind = *kinds.get(kind).unwrap_or(&Type::JavaScript);
    let got = crate::workers::kept_module(vm, &url).ok_or_else(|| "it is gone".to_string());
    arrived(vm, (url, kind), got)
}
fn ask_for(vm: &mut Vm, key: &Key, by: &Asker, of_worker: bool) {
    let mut request = Request::get(&key.0);
    request.initiator = "script";
    request.rank = Rank::Later;
    request
        .headers
        .push(("Accept".into(), key.1.wanted().into()));
    by.how.say_in(&mut request, &by.from);
    #[cfg(feature = "sound")]
    let for_worklet = std::mem::take(&mut modules(vm).for_worklet);
    #[cfg(feature = "offline")]
    if crate::workers::is_service(vm) {
        // What it has had before is there without the network.
        if crate::workers::has_module(vm, &key.0) {
            let job = vec![vm.new_str(&key.0), Value::from_u32(key.1 as u32)];
            let job = vm.new_array(job);
            crate::task::queue(vm, from_kept, job.into());
            modules(vm).map.insert(key.clone(), Entry::Fetching);
            return;
        }
        request.credentials = false;
    }
    request.dest = match key.1 {
        #[cfg(feature = "sound")]
        Type::JavaScript if for_worklet => "audioworklet",
        #[cfg(feature = "offline")]
        Type::JavaScript if crate::workers::is_service(vm) => "serviceworker",
        Type::JavaScript => "script",
        Type::Css => "style",
        Type::Json => "json",
        Type::Text => "text",
    };
    if let Some(maker) = crate::workers::maker_doc(vm).filter(|_| of_worker) {
        request.ways = crate::csp::Ways::of(page(vm), maker, crate::csp::What::Worker);
        // What a worker needs before it runs goes by the rules of its maker.
        if request.policy.is_empty() {
            request.policy = crate::fetch::policy::of_doc(page(vm), maker);
        }
    }
    let maker = crate::workers::speaks_for(vm).filter(|_| of_worker);
    let p = page(vm);
    let request = match maker {
        Some(maker) => p.sign_for(maker, request),
        None => p.sign(request),
    };
    let id = page(vm).wire.borrow_mut().start(request);
    page(vm)
        .scripts
        .expect(id, crate::script::Coming::Module(key.0.clone(), key.1));
    modules(vm).map.insert(key.clone(), Entry::Fetching);
    modules(vm).asked.insert(key.clone(), by.how);
}
/// Fetches one module and nothing that it imports, for whoever is going to want
/// it. Tells whether it is there, or `None` when that is yet to be seen, for
/// which see [`crate::preload::module_came`].
pub fn early(vm: &mut Vm, url: &str, kind: Type, integrity: &str, how: How) -> Option<bool> {
    let key = (url.to_string(), kind);
    match modules(vm).map.get(&key) {
        // One that cannot be read has come all the same.
        Some(Entry::Ready(_) | Entry::Wrong(_)) => Some(true),
        Some(Entry::Fetching) => None,
        None => {
            if !integrity.is_empty() {
                modules(vm).sums.insert(key.clone(), integrity.into());
            }
            let by = Asker {
                how,
                ..Asker::default()
            };
            ask_for(vm, &key, &by, false);
            None
        }
    }
}
/// Whether the page's rules let a module be imported. `of_worker` says that it
/// is the script of a worker that wants to have it before it runs.
fn may_import(vm: &mut Vm, url: (&str, Option<&str>), kind: Type, of_worker: bool) -> bool {
    match of_worker {
        true => crate::csp::may_bring_worker(vm, url, kind),
        false => crate::csp::may_import(vm, url, kind),
    }
}
/// Follows the imports of these modules.
fn look(vm: &mut Vm, g: u32, mut next: Vec<ModuleId>) {
    while let Some(m) = next.pop() {
        if graph(vm, g).failed {
            return;
        }
        if modules(vm).complete.contains(&m) || !graph(vm, g).seen.insert(m) {
            continue;
        }
        graph(vm, g).order.push(m);
        let Some(needs) = modules(vm).needs.get(&m).cloned() else {
            continue;
        };
        for key in needs.keys {
            want(vm, g, key, &needs.by, &mut next);
        }
    }
}

/// The text of a module came, or did not.
pub fn arrived(vm: &mut Vm, key: Key, mut got: Result<(Head, Vec<u8>), String>) -> Res<()> {
    let moved = got.as_ref().ok().map(|g| g.0.url.clone());
    if let Some(moved) = moved.filter(|to| crate::csp::went_on(&key.0, to)) {
        let all = &modules(vm).graphs;
        let mut of = all.iter().filter(|g| g.waiting.contains(&key));
        let of_worker = of.any(|g| matches!(g.whose, For::Worker));
        if !may_import(vm, (&moved, Some(&key.0)), key.1, of_worker) {
            got = Err("the page's own rules do not allow it".into());
        }
    }
    let all = modules(vm);
    let how = all.asked.remove(&key).unwrap_or_default();
    let given = all.sums.remove(&key);
    let sums = given.or_else(|| all.import_map.integrity.get(&key.0).cloned());
    #[cfg(feature = "offline")]
    let kept = match crate::workers::is_service(vm) {
        true => got.as_ref().ok().cloned(),
        false => None,
    };
    let mut cut = Ok(());
    let entry = match got {
        Ok((head, body)) => {
            let mime = crate::script::essence(&head.kind().unwrap_or_default());
            if (200..300).contains(&head.status)
                && key.1.accepts(&mime)
                && sums.is_none_or(|s| crate::fetch::sha::matches(&body, &s))
                && crate::fetch::sha::is_as_sent(&head.headers, &body)
            {
                let url = if head.url.is_empty() {
                    key.0.clone()
                } else {
                    head.url.clone()
                };
                let (text, _) = encoding_rs::UTF_8.decode_with_bom_removal(&body);
                let how = how.after(&head.headers);
                match made(vm, text.into_owned(), &url, key.1, how) {
                    Ok(m) => Some(Entry::Ready(m)),
                    Err(t) if t.is_stopped() => {
                        // Those who wait for it are told that it is broken.
                        cut = Err(t);
                        Some(Entry::Wrong(
                            vm.type_error("The module could not be read").value(),
                        ))
                    }
                    Err(t) => Some(Entry::Wrong(t.value())),
                }
            } else {
                None
            }
        }
        Err(_) => None,
    };
    #[cfg(feature = "offline")]
    if let (Some(Entry::Ready(_)), Some((head, text))) = (&entry, kept) {
        crate::workers::keep_module(vm, &key.0, &head, &text);
    }
    let failed = entry.is_none();
    crate::preload::module_came(vm, &key.0, key.1, !failed);
    let wrong = matches!(entry, Some(Entry::Wrong(_)));
    let all = modules(vm);
    match entry {
        Some(entry) => all.map.insert(key.clone(), entry),
        // Whoever asks later gets another try.
        None => all.map.remove(&key),
    };
    let mut touched = Vec::new();
    for g in &mut all.graphs {
        if g.waiting.remove(&key) {
            touched.push(g.id);
            g.failed |= failed;
            g.wrong |= wrong;
        }
    }
    for &g in &touched {
        let mut next = root_of(vm, g);
        if let Some(&Entry::Ready(m)) = modules(vm).map.get(&key) {
            next.push(m);
        }
        look(vm, g, next);
    }
    finish(vm, &touched);
    cut
}
fn made(vm: &mut Vm, text: String, url: &str, kind: Type, how: How) -> Res<ModuleId> {
    let v = match kind {
        Type::JavaScript => {
            let script = Script {
                by: how.number(),
                ..Script::new(text, url)
            };
            return read(vm, script);
        }
        Type::Json => vm.parse_json(&text)?,
        Type::Text => vm.new_str(&text),
        Type::Css => new_sheet(vm, &text, url)?,
    };
    let m = vm.value_module(url, v);
    if kind == Type::Css {
        modules(vm).sheets.insert(m, v);
    }
    Ok(m)
}
/// The style sheet at an address, when it is there or need not be fetched as
/// the address is all there is to it.
pub fn sheet_at(vm: &mut Vm, url: &str) -> Res<Option<Value>> {
    let key = (url.to_string(), Type::Css);
    let is_new = !modules(vm).map.contains_key(&key);
    if is_new && url.starts_with("data:") && may_import(vm, (url, None), Type::Css, false) {
        let read = crate::url::Url::parse(url, None);
        if let Some((mime, body)) = read.and_then(|u| crate::fetch::data::read(&u)) {
            let head = Head {
                status: 200,
                reason: "OK".into(),
                url: url.into(),
                headers: vec![("Content-Type".into(), mime.write())],
            };
            arrived(vm, key.clone(), Ok((head, body)))?;
        }
    }
    let all = modules(vm);
    Ok(match all.map.get(&key) {
        Some(Entry::Ready(m)) => all.sheets.get(m).copied(),
        _ => None,
    })
}
/// A style sheet made the way a script would make one, whose addresses go by
/// that of its file.
pub fn new_sheet(vm: &mut Vm, text: &str, url: &str) -> Res<Value> {
    let name = vm.intern("CSSStyleSheet");
    let ctor = vm.get(vm.global, name)?;
    let Some(c) = ctor.as_object() else {
        return Err(vm.type_error("There are no style sheets here"));
    };
    let init = vm.new_object();
    vm.root(init.into());
    let (name, url) = (vm.intern("baseURL"), vm.new_str(url));
    vm.put_new(init, name, url, kobo_js::shape::attr::ALL);
    let sheet = vm.construct(c, &[init.into()], c)?;
    vm.root(sheet);
    let replace = vm.intern("replaceSync");
    let text = vm.new_str(text);
    vm.root(text);
    vm.invoke(sheet, replace, &[text])?;
    Ok(sheet)
}

/// Takes out the graphs that want for nothing, and sees to their answers.
fn finish(vm: &mut Vm, touched: &[u32]) {
    for &id in touched {
        let g = graph(vm, id);
        if !g.failed && !g.waiting.is_empty() {
            continue;
        }
        let all = modules(vm);
        let at = all.graphs.iter().position(|g| g.id == id);
        let g = all.graphs.remove(at.expect("just seen"));
        let found = match g.root {
            _ if g.failed => None,
            _ if g.wrong => first_wrong(vm, &g).map(Err),
            Some(root) => {
                tie(vm, &g.order);
                Some(Ok(root))
            }
            None => None,
        };
        give(vm, g.whose, id, found);
    }
}
/// Hands somebody what they wished for. `id` tells the wishes of imports apart.
fn give(vm: &mut Vm, whose: For, id: u32, found: Found) {
    match whose {
        #[cfg(feature = "sound")]
        For::Worklet(job) => {
            let found = found.map(|f| f.and_then(|m| link(vm, m)));
            crate::audio::module_ready(vm, job, found);
        }
        For::Script(_) | For::Worker => {
            let found = match found {
                Some(Ok(m)) => Some(link(vm, m)),
                f => f,
            };
            match whose {
                For::Script(job) => crate::script::module_ready(vm, job, found),
                _ => crate::workers::module_ready(vm, found),
            }
        }
        For::Sheet(job) => {
            let sheet = match found {
                Some(Ok(m)) => modules(vm).sheets.get(&m).copied(),
                _ => None,
            };
            crate::shadow::sheets::came(vm, job, sheet);
        }
        For::Import(..) => {
            modules(vm).done.push((id, whose, found));
            vm.enqueue_host(answer, vec![Value::num(id.into())], false);
        }
    }
}
/// What is wrong with the first module, in the order they would run, that
/// could not be read.
fn first_wrong(vm: &mut Vm, g: &Graph) -> Option<Value> {
    enum At {
        Key(Key),
        Module(ModuleId),
    }
    let all = modules(vm);
    let mut seen = HashSet::new();
    let root = g.root.map(At::Module);
    let mut work = vec![root.or_else(|| g.root_key.clone().map(At::Key))?];
    while let Some(at) = work.pop() {
        let m = match at {
            At::Module(m) => m,
            At::Key(key) => match all.map.get(&key) {
                Some(&Entry::Wrong(v)) => return Some(v),
                Some(&Entry::Ready(m)) => m,
                _ => continue,
            },
        };
        if seen.insert(m) {
            let needs = all.needs.get(&m).into_iter().flat_map(|n| &n.keys);
            work.extend(needs.rev().cloned().map(At::Key));
        }
    }
    None
}
/// Tells the engine which module each import stands for.
fn tie(vm: &mut Vm, order: &[ModuleId]) {
    for &m in order {
        let needs = modules(vm).needs.remove(&m).map(|n| n.keys);
        for (i, key) in needs.iter().flatten().enumerate() {
            if let Some(&Entry::Ready(to)) = modules(vm).map.get(key) {
                vm.set_request(m, i, to);
            }
        }
    }
    modules(vm).complete.extend(order);
}
fn link(vm: &mut Vm, m: ModuleId) -> Result<ModuleId, Value> {
    if let Some(&v) = modules(vm).unlinked.get(&m) {
        return Err(v);
    }
    match vm.link_module(m) {
        Ok(()) => Ok(m),
        Err(t) => {
            modules(vm).unlinked.insert(m, t.value());
            Err(t.value())
        }
    }
}

// ---- `import()` and `import.meta` ----

/// Set as the engine's `on_import`.
pub fn on_import(vm: &mut Vm, import: Import) -> Res<()> {
    let wish = |vm: &mut Vm| {
        // All that it consists of has to be known when it is installed.
        #[cfg(feature = "offline")]
        if crate::workers::is_service(vm) {
            return Err(vm.type_error("A service worker cannot import anything while it runs"));
        }
        if let Some((key, _)) = import.attributes.iter().find(|a| a.0 != "type") {
            return Err(vm.type_error(&format!("Import attribute '{key}' is not supported")));
        }
        let base = if import.referrer.contains(':') {
            import.referrer.clone()
        } else {
            let doc = page(vm).doc();
            crate::document::base_url(vm, doc)
        };
        let url = resolve(vm, &base, &import.specifier)?;
        let by = Asker {
            how: How::numbered(import.by),
            from: base,
        };
        match Type::of(vm, &import.attributes) {
            Some(kind) => Ok((url, kind, by)),
            None => Err(vm.type_error("There are no modules of this type")),
        }
    };
    match wish(vm) {
        Ok((url, kind, by)) => {
            let whose = For::Import(import.promise, import.phase);
            fetch(vm, (&url, kind), "", &by, whose);
        }
        Err(t) if t.is_stopped() => return Err(t),
        Err(t) => vm.reject_promise(import.promise, t.value()),
    }
    Ok(())
}
fn answer(vm: &mut Vm, args: &[Value]) -> Res<()> {
    let ours = vm.lets_park();
    let id = args[0].as_num().unwrap_or(-1.0);
    let done = &mut modules(vm).done;
    let Some(at) = done.iter().position(|d| f64::from(d.0) == id) else {
        return Ok(());
    };
    let (_, For::Import(promise, phase), found) = done.remove(at) else {
        return Ok(());
    };
    let found = match found {
        Some(Ok(m)) => Ok(m),
        Some(Err(v)) => Err(Throw(v)),
        None => Err(vm.type_error("Failed to fetch a module this import needs")),
    };
    let run = |vm: &mut Vm| vm.finish_import(promise, phase, found);
    crate::rest::module(vm, ours, |vm| crate::rest::nothing(run(vm))).map(|_| ())
}
/// Set as the engine's `on_meta`: adds `import.meta.resolve`.
pub fn on_meta(vm: &mut Vm, meta: Obj, base: &str) -> Res<()> {
    let name = vm.intern("resolve");
    let run = vm.register(name, 1, |vm, c| {
        let base = vm.captured(c, 0);
        let base = vm.to_text(base)?;
        let v = c.arg(vm, 0);
        let specifier = vm.to_text(v)?;
        let url = resolve(vm, &base, &specifier)?;
        Ok(vm.new_str(&url))
    });
    let base = vm.new_str(base);
    let f = vm.new_closure(run, vec![base]);
    vm.put_new(meta, name, f.into(), kobo_js::shape::attr::ALL);
    Ok(())
}
