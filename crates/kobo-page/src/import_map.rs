//! Import maps: what the names in `import` stand for on this page.

use kobo_js::{Obj, Res, Value, Vm};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};

/// Names and what they lead to; `None` for a name that leads nowhere. The
/// longest match has to be found first, which is what walking it backwards
/// gives.
type Names = BTreeMap<Reverse<String>, Option<String>>;

#[derive(Default)]
pub struct ImportMap {
    imports: Names,
    scopes: BTreeMap<Reverse<String>, Names>,
    /// What the files at these addresses should be, see `fetch/sha.rs`.
    pub integrity: BTreeMap<String, String>,
    /// Every name looked up so far, by whom, and whether it may be the start
    /// of an address: a map that comes later cannot change these any more.
    used: HashSet<(String, String, bool)>,
}

fn starts_like_path(s: &str) -> bool {
    s.starts_with('/') || s.starts_with("./") || s.starts_with("../")
}
/// The address a specifier is by itself, without any map.
fn as_url(base: &str, specifier: &str) -> Option<String> {
    let base = if starts_like_path(specifier) {
        base
    } else {
        "about:blank"
    };
    crate::url::resolve(base, specifier)
}
fn is_special(url: &str) -> bool {
    let scheme = url.split(':').next().unwrap_or("");
    matches!(scheme, "http" | "https" | "ftp" | "file" | "ws" | "wss")
}
/// Whether a key of a map speaks for a name.
fn covers(key: &str, name: &str, may_be_prefix: bool) -> bool {
    key == name || (key.ends_with('/') && may_be_prefix && name.starts_with(key))
}

fn find(names: &Names, name: &str, may_be_prefix: bool) -> Result<Option<String>, String> {
    let found = names
        .iter()
        .find(|(k, _)| covers(&k.0, name, may_be_prefix));
    let Some((Reverse(key), to)) = found else {
        return Ok(None);
    };
    let Some(to) = to else {
        return Err(format!("The import map blocks \"{name}\""));
    };
    if key == name {
        return Ok(Some(to.clone()));
    }
    let rest = &name[key.len()..];
    match crate::url::resolve(to, rest) {
        Some(url) if url.starts_with(to.as_str()) => Ok(Some(url)),
        _ => Err(format!(
            "\"{name}\" leads out of where the import map puts \"{key}\""
        )),
    }
}

impl ImportMap {
    /// The standard's "resolve a module specifier".
    pub fn resolve(&mut self, base: &str, specifier: &str) -> Result<String, String> {
        let url = as_url(base, specifier);
        let name = url.clone().unwrap_or_else(|| specifier.to_string());
        let may_be_prefix = url.as_deref().is_none_or(is_special);
        let mut found = None;
        for (Reverse(prefix), names) in &self.scopes {
            if covers(prefix, base, true) {
                found = find(names, &name, may_be_prefix)?;
                if found.is_some() {
                    break;
                }
            }
        }
        if found.is_none() {
            found = find(&self.imports, &name, may_be_prefix)?;
        }
        let Some(found) = found.or(url) else {
            return Err(format!("\"{specifier}\" is a bare specifier"));
        };
        self.used.insert((base.to_string(), name, may_be_prefix));
        Ok(found)
    }

    /// Adds what a later map says, except where it would change what a name
    /// means that is already in use.
    pub fn merge(&mut self, new: ImportMap) {
        let free = |names: &mut Names, scope: Option<&str>| {
            names.retain(|key, _| {
                !self.used.iter().any(|(base, name, prefix)| {
                    scope.is_none_or(|s| covers(s, base, true)) && covers(&key.0, name, *prefix)
                })
            });
        };
        let mut imports = new.imports;
        free(&mut imports, None);
        for (scope, mut names) in new.scopes {
            free(&mut names, Some(&scope.0));
            let old = self.scopes.entry(scope).or_default();
            for (k, v) in names {
                old.entry(k).or_insert(v);
            }
        }
        for (k, v) in new.integrity {
            self.integrity.entry(k).or_insert(v);
        }
        for (k, v) in imports {
            self.imports.entry(k).or_insert(v);
        }
    }
}

/// Reads the text of an import map. What it does not understand it says in
/// `complaints`; what makes no sense at all is thrown.
pub fn parse(vm: &mut Vm, text: &str, base: &str, complaints: &mut Vec<String>) -> Res<ImportMap> {
    let v = vm.parse_json(text)?;
    vm.root(v);
    let top = object(vm, v, "An import map")?;
    let mut map = ImportMap::default();
    for (key, v) in members(vm, top)? {
        match key.as_str() {
            "imports" => {
                let o = object(vm, v, "\"imports\" in an import map")?;
                map.imports = names(vm, o, base, complaints)?;
            }
            "scopes" => {
                let scopes = object(vm, v, "\"scopes\" in an import map")?;
                for (prefix, v) in members(vm, scopes)? {
                    let o = object(vm, v, "A scope in an import map")?;
                    match crate::url::resolve(base, &prefix) {
                        Some(url) => {
                            let names = names(vm, o, base, complaints)?;
                            map.scopes.insert(Reverse(url), names);
                        }
                        None => complaints.push(format!("The scope \"{prefix}\" is no address")),
                    }
                }
            }
            "integrity" => {
                let o = object(vm, v, "\"integrity\" in an import map")?;
                for (key, v) in members(vm, o)? {
                    match as_url(base, &key) {
                        Some(url) if v.is_string() => {
                            let sums = vm.to_text(v)?;
                            map.integrity.insert(url, sums);
                        }
                        _ => complaints.push(format!("The integrity of \"{key}\" is of no use")),
                    }
                }
            }
            _ => complaints.push(format!("An import map has no \"{key}\"")),
        }
    }
    Ok(map)
}
fn object(vm: &mut Vm, v: Value, what: &str) -> Res<Obj> {
    match v.as_object() {
        Some(o) if !vm.is_array(v)? => Ok(o),
        _ => Err(vm.type_error(&format!("{what} has to be an object"))),
    }
}
fn members(vm: &mut Vm, o: Obj) -> Res<Vec<(String, Value)>> {
    let mut all = Vec::new();
    for key in vm.own_enumerable_keys(o)? {
        let v = vm.get(o, key)?;
        let name = vm.atom_str(key);
        all.push((vm.to_text(name)?, v));
    }
    Ok(all)
}
fn names(vm: &mut Vm, o: Obj, base: &str, complaints: &mut Vec<String>) -> Res<Names> {
    let mut all = Names::new();
    for (key, v) in members(vm, o)? {
        if key.is_empty() {
            complaints.push("An import map has an empty name".into());
            continue;
        }
        let name = as_url(base, &key).unwrap_or_else(|| key.clone());
        let to = match v.is_string() {
            true => as_url(base, &vm.to_text(v)?),
            false => None,
        };
        let to = to.filter(|to| !key.ends_with('/') || to.ends_with('/'));
        if to.is_none() {
            complaints.push(format!("The import map leads \"{key}\" nowhere"));
        }
        all.insert(Reverse(name), to);
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "http://example.com/app/index.html";

    fn map(text: &str) -> ImportMap {
        let mut vm = Vm::new(kobo_js::Limits {
            heap: 16 << 20,
            deadline: None,
        });
        match parse(&mut vm, text, PAGE, &mut Vec::new()) {
            Ok(m) => m,
            Err(t) => panic!("{}", vm.describe(t.value())),
        }
    }

    #[test]
    fn the_longest_name_that_fits_is_taken() {
        let mut m = map(
            r#"{"imports": {"a": "/a.js", "lib/": "/lib/", "lib/x/": "/other/", "gone": null}}"#,
        );
        let mut at = |s| m.resolve(PAGE, s);
        assert_eq!(at("a").unwrap(), "http://example.com/a.js");
        assert_eq!(at("lib/b.js").unwrap(), "http://example.com/lib/b.js");
        assert_eq!(at("lib/x/b.js").unwrap(), "http://example.com/other/b.js");
        assert_eq!(at("./c.js").unwrap(), "http://example.com/app/c.js");
        assert!(at("gone").is_err());
        assert!(at("b").is_err());
        assert!(at("lib/../../secret.js").is_err());
    }
    #[test]
    fn a_scope_speaks_only_for_what_is_below_it() {
        let mut m = map(r#"{"imports": {"a": "/1.js"}, "scopes": {"/old/": {"a": "/2.js"}}}"#);
        let old = m.resolve("http://example.com/old/main.js", "a").unwrap();
        assert_eq!(old, "http://example.com/2.js");
        let new = m.resolve("http://example.com/new/main.js", "a").unwrap();
        assert_eq!(new, "http://example.com/1.js");
    }
    #[test]
    fn a_later_map_cannot_change_a_name_that_was_used() {
        let mut m = map(r#"{"imports": {"a": "/1.js"}}"#);
        m.resolve(PAGE, "a").unwrap();
        m.resolve(PAGE, "/x/y.js").unwrap();
        m.merge(map(
            r#"{"imports": {"a": "/2.js", "b": "/b.js", "/x/": "/z/"}}"#,
        ));
        assert_eq!(m.resolve(PAGE, "a").unwrap(), "http://example.com/1.js");
        assert_eq!(m.resolve(PAGE, "b").unwrap(), "http://example.com/b.js");
        let y = m.resolve(PAGE, "/x/y.js").unwrap();
        assert_eq!(y, "http://example.com/x/y.js");
    }
}
