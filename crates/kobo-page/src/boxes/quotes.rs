//! The quotation marks that a language is usually written with.

use crate::css::cascade;
use crate::page::page;
use kobo_dom::{local_name, ns, NodeId};
use kobo_js::Vm;

/// Outside and within others, for all languages that are not named below.
const USUAL: &str = "“”‘’";
/// By language, or by language and country. Those with a country come first.
const ALL: &[(&str, &str)] = &[
    ("de-ch de-li fr-ch it-ch rm gsw am az-cyrl fa ti", "«»‹›"),
    ("fr-ca", "«»”“"),
    ("pt-pt ast br ca el es it sq", "«»“”"),
    ("es-419 es-us es-mx", "“”‘’"),
    ("sr-latn", "„“‚‘"),
    ("zh-hant zh-tw zh-hk zh-mo", "「」『』"),
    ("ar ur", "”“’‘"),
    ("be ru uk", "«»„“"),
    ("bg lt", "„“„“"),
    ("cy fur ia", "‘’“”"),
    ("nl", "‘’‘’"),
    ("cs de dsb et hsb is ka ksh lb sk sl", "„“‚‘"),
    ("sr mk", "„“’‘"),
    ("bs", "„”‘’"),
    ("hr", "„”‚’"),
    ("fi sv sn he iw", "””’’"),
    ("fr hy", "«»«»"),
    ("hu", "„”»«"),
    ("ja", "「」『』"),
    ("no nb nn", "«»‘’"),
    ("pl ro", "„”«»"),
    ("tk", "“”“”"),
    ("ug", "»«›‹"),
    ("uz", "“”’‘"),
];

/// The four signs of a language: before and after what is said, and the same
/// for what is said within that.
fn signs(language: &str) -> &'static str {
    // `de-latn-ch` goes by `de-ch` too, as only the first and any one of the
    // others are looked at.
    let language = language.trim().to_ascii_lowercase();
    let mut parts = language.split(['-', '_']);
    let first = parts.next().unwrap_or("");
    let find = |name: &str| {
        let has = |a: &&(&str, &str)| a.0.split(' ').any(|n| n == name);
        ALL.iter().find(has).map(|a| a.1)
    };
    parts
        .take(4)
        .find_map(|p| find(&format!("{first}-{p}")))
        .or_else(|| find(first))
        .unwrap_or(USUAL)
}
/// The marks for what stands in an element. What is said is said in the
/// language around it, whatever it is itself in.
pub fn usual(vm: &mut Vm, n: NodeId) -> Vec<[String; 2]> {
    let mut at = cascade::above(vm, (n, 0)).map(|k| k.0);
    let p = page(vm);
    let mut language = None;
    while let Some(k) = at {
        let own = p.dom.attr_ns(k, &ns!(xml), &local_name!("lang"));
        if let Some(l) = own.or_else(|| p.dom.attr(k, &local_name!("lang"))) {
            language = Some(l.to_str().to_string());
            break;
        }
        at = p.dom.parent(k).or_else(|| p.dom.shadow(k).map(|s| s.host));
    }
    let language = language.or_else(|| {
        use kobo_dom::select::States;
        p.language(&p.dom, n).map(|l| l.to_str().to_string())
    });
    let all: Vec<char> = signs(&language.unwrap_or_default()).chars().collect();
    let pair = |c: &[char]| [0, 1].map(|i| c.get(i).map_or(String::new(), |c| c.to_string()));
    all.chunks(2).map(pair).collect()
}

#[cfg(test)]
mod tests {
    use super::signs;
    #[test]
    fn a_country_may_have_other_marks_than_its_language() {
        assert_eq!(signs("fr"), "«»«»");
        assert_eq!(signs("fr-CH"), "«»‹›");
        assert_eq!(signs("DE-LATN-DE"), "„“‚‘");
        assert_eq!(signs("en-GB"), "“”‘’");
        assert_eq!(signs(""), "“”‘’");
    }
}
