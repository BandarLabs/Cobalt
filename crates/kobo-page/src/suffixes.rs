//! Which names on the net belong to one owner. `example.co.uk` does and `co.uk`
//! does not, which no rule could tell: there is a public list of such ends, and
//! `data/suffixes.txt` is what we need of it.
//!
//! That text is made from `data/public_suffix_list.dat`, whose first lines say
//! where it comes from and that it is under the Mozilla Public License 2.0. The
//! tests below make it and compare it, so nobody has to edit it by hand.

/// One rule in each line, in the order of its bytes, after a line that says
/// what this is.
static RULES: &str = include_str!("../data/suffixes.txt");

/// Whether a rule is there, looked for by halves in the text as it is.
fn has(sign: &str, name: &str) -> bool {
    contains(RULES, sign, name)
}

fn contains(rules: &str, sign: &str, name: &str) -> bool {
    let start = rules.find('\n').map_or(rules.len(), |i| i + 1);
    let all = &rules.as_bytes()[start..];
    let wanted = || sign.bytes().chain(name.bytes());
    let (mut low, mut high) = (0, all.len());
    while low < high {
        let middle = (low + high) / 2;
        let begin = all[low..middle].iter().rposition(|&b| b == b'\n');
        let begin = begin.map_or(low, |i| low + i + 1);
        let end = all[begin..].iter().position(|&b| b == b'\n');
        let end = end.map_or(all.len(), |i| begin + i);
        let line = &all[begin..end];
        let rule = line.strip_suffix(b"\r").unwrap_or(line);
        match rule.iter().copied().cmp(wanted()) {
            std::cmp::Ordering::Equal => return true,
            std::cmp::Ordering::Less => low = end + 1,
            std::cmp::Ordering::Greater => high = begin,
        }
    }
    false
}

/// The part of a host's name that belongs to one owner: `example.co.uk` for
/// `www.example.co.uk`. `None` when the name is itself such an end, when it has
/// one part only, and for an address in numbers.
pub fn owned(host: &str) -> Option<&str> {
    let whole = host.strip_suffix('.').unwrap_or(host);
    let numbers = host.starts_with('[') || whole.parse::<std::net::Ipv4Addr>().is_ok();
    if numbers || whole.split('.').any(str::is_empty) {
        return None;
    }
    let lower = whole.to_ascii_lowercase();
    // Where each part begins, the last one first.
    let mut parts = vec![0];
    parts.extend(lower.match_indices('.').map(|(i, _)| i + 1));
    parts.reverse();
    // An end that nobody has heard of is one part long.
    let mut long = 1;
    for (n, &at) in parts.iter().enumerate() {
        let name = &lower[at..];
        if has("!", name) {
            long = n;
            break;
        }
        if has("", name) {
            long = long.max(n + 1);
        }
        if parts.len() > n + 1 && has("*.", name) {
            long = long.max(n + 2);
        }
    }
    parts.get(long).map(|&at| &host[at..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::idna::to_ascii;

    const LIST: &str = include_str!("../data/public_suffix_list.dat");
    const HEAD: &str = "# Made from public_suffix_list.dat (Mozilla Public License 2.0) by the tests of suffixes.rs. Not to be edited.";

    fn made() -> String {
        let rules = LIST.lines().filter_map(|l| l.split_whitespace().next());
        let rules = rules.filter(|l| !l.starts_with("//"));
        let mut all: Vec<String> = rules
            .map(|l| {
                let (sign, name) = match l.strip_prefix('!') {
                    Some(name) => ("!", name),
                    None => match l.strip_prefix("*.") {
                        Some(name) => ("*.", name),
                        None => ("", l),
                    },
                };
                let name = to_ascii(name).expect("the list has names of hosts");
                format!("{sign}{name}")
            })
            .collect();
        all.sort();
        all.dedup();
        format!("{HEAD}\n{}\n", all.join("\n"))
    }

    /// To be run by name after the list has been replaced by a newer one.
    #[test]
    #[ignore]
    fn write_the_rules() {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/data/suffixes.txt");
        std::fs::write(file, made()).expect("the folder is there");
    }
    #[test]
    fn the_rules_are_what_the_list_says() {
        assert!(
            RULES.replace("\r\n", "\n") == made(),
            "run the test write_the_rules"
        );
    }
    #[test]
    fn a_windows_checkout_recognises_the_same_owners() {
        let rules = "# rules\r\n!city.example\r\n*.example\r\ngithub.io\r\n";
        assert!(contains(rules, "!", "city.example"));
        assert!(contains(rules, "*.", "example"));
        assert!(contains(rules, "", "github.io"));
        assert!(!contains(rules, "", "github.i"));
    }

    #[test]
    fn every_rule_is_found_and_nothing_else() {
        for rule in RULES.lines().skip(1) {
            assert!(has("", rule), "{rule}");
        }
        for no in ["", "a", "co.u", "co.ukk", "zzzz", "!", "uk\n"] {
            assert!(!has("", no), "{no}");
        }
    }
    #[test]
    fn a_name_has_one_owner_below_the_end_that_the_list_knows() {
        let cases = [
            ("a.b.co.uk", Some("b.co.uk")),
            ("co.uk", None),
            ("uk", None),
            ("example.com", Some("example.com")),
            ("a.b.example.com", Some("example.com")),
            // Whatever is directly below this end is an end too, but for one.
            ("ck", None),
            ("b.ck", None),
            ("a.b.ck", Some("a.b.ck")),
            ("x.a.b.ck", Some("a.b.ck")),
            ("www.ck", Some("www.ck")),
            ("a.www.ck", Some("www.ck")),
            ("example.de", Some("example.de")),
            ("a.example.de", Some("example.de")),
            // Everybody below it is somebody else.
            ("github.io", None),
            ("one.github.io", Some("one.github.io")),
            ("a.one.github.io", Some("one.github.io")),
            // Names that are not in Latin letters come as hosts have them.
            ("xn--85x722f.com.cn", Some("xn--85x722f.com.cn")),
            (
                "www.xn--85x722f.xn--55qx5d.cn",
                Some("xn--85x722f.xn--55qx5d.cn"),
            ),
            ("xn--55qx5d.cn", None),
            // Ends that nobody has heard of.
            ("a.b.nowhere-such", Some("b.nowhere-such")),
            ("nowhere-such", None),
            // Names that are none.
            ("localhost", None),
            ("127.0.0.1", None),
            ("[::1]", None),
            ("", None),
            (".com", None),
            ("a..com", None),
            // The same name written otherwise.
            ("WWW.Example.COM", Some("Example.COM")),
            ("a.example.com.", Some("example.com.")),
        ];
        for (host, owner) in cases {
            assert_eq!(owned(host), owner, "{host}");
        }
    }
}
