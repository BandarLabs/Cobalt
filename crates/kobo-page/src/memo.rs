//! Answers about controls that very many elements ask for one after the other,
//! as styles, the layout and the page as the reader shows it do for every
//! option and every radio button. Each needs a look at all of a list or of the
//! page, so they are kept until something changes.

use crate::page::Page;
use kobo_dom::{local_name, NodeId, Text};
use kobo_js::shape::QuickMap;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash};

#[derive(Default)]
pub struct Memo {
    /// The version of the tree and of what controls are like these are for.
    seen: (u64, u64),
    /// The option a `select` stands at.
    pub chosen: QuickMap<NodeId, Option<NodeId>>,
    /// The button that sends a form when a field in it is left with Enter.
    pub sends: QuickMap<NodeId, Option<NodeId>>,
    /// Whether there is something to fill in in a form.
    pub is_filled_in: QuickMap<NodeId, bool>,
    /// Whether one of these radio buttons is on, by name, form and tree.
    pub is_on: HashMap<(Text, Option<NodeId>, NodeId), bool>,
    /// The trees whose labels are all known.
    whole: QuickMap<NodeId, ()>,
    /// The first label for each `id` in a tree.
    pub labels: QuickMap<NodeId, HashMap<Text, NodeId>>,
}
impl Memo {
    pub fn forget(&mut self) {
        *self = Memo::default();
    }
}

/// What is known, or else what `work` finds out.
pub fn ask<K: Eq + Hash, V: Copy, H: BuildHasher>(
    p: &Page,
    of: fn(&mut Memo) -> &mut HashMap<K, V, H>,
    key: K,
    work: impl FnOnce() -> V,
) -> V {
    let now = (p.dom.version, p.states);
    {
        let mut m = p.memo.borrow_mut();
        if m.seen != now {
            m.forget();
            m.seen = now;
        }
        if let Some(v) = of(&mut m).get(&key) {
            return *v;
        }
    }
    // It may ask for something else that is kept here.
    let v = work();
    of(&mut p.memo.borrow_mut()).insert(key, v);
    v
}
/// The first label in the tree of `n` that is for this `id`.
pub fn label_for(p: &Page, n: NodeId, id: &Text) -> Option<NodeId> {
    let root = p.dom.root(n);
    // All of them are looked for at once.
    ask(
        p,
        |m| &mut m.whole,
        root,
        || {
            let mut all = HashMap::new();
            for l in p.dom.descendants(root) {
                if p.dom.is_html(l, &local_name!("label")) {
                    if let Some(id) = p.dom.attr(l, &local_name!("for")) {
                        all.entry(id.clone()).or_insert(l);
                    }
                }
            }
            p.memo.borrow_mut().labels.insert(root, all);
        },
    );
    p.memo.borrow().labels.get(&root)?.get(id).copied()
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::Offline;

    fn page_of(html: &str) -> LivePage {
        let options = Options {
            book: Some(Default::default()),
            ..Options::default()
        };
        let mut p = LivePage::new("https://a.test/", options, Box::new(Offline::new()));
        p.read("<!DOCTYPE html><style>:checked, :default, :indeterminate { color: red }</style>");
        p.read(html);
        p.end();
        p
    }

    #[test]
    fn very_many_controls_of_one_kind_do_not_each_look_at_all_the_others() {
        const COUNT: usize = 5000;
        let labels: String = (0..COUNT)
            .map(|i| format!("<label for=a{i}>b</label><input id=a{i}>"))
            .collect();
        let pages = [
            "<select>".to_string() + &"<option>a".repeat(COUNT),
            "<select><option selected>b".to_string() + &"<option selected>a".repeat(COUNT),
            "<select size=9>".to_string() + &"<option>a".repeat(COUNT),
            "<form>".to_string() + &"<button>a</button>".repeat(COUNT),
            "<form>".to_string() + &"<input type=radio name=a>".repeat(COUNT),
            labels,
        ];
        for html in pages {
            crate::flow::tests::at_length(|| {
                let mut p = page_of(&html);
                p.scene();
                p.snapshot();
            });
        }
    }

    #[test]
    fn what_was_found_out_about_controls_holds_until_one_of_them_changes() {
        let mut p = page_of(
            "<form><select><option id=a>a<option id=b>b</select><button id=c>c</button>
             <input type=radio name=r id=d><input type=radio name=r id=e></form>",
        );
        let mut red = |code: &str| {
            let list = "[...document.querySelectorAll('[id]')].filter(x =>
                getComputedStyle(x).color == 'rgb(255, 0, 0)').map(x => x.id).join('')";
            p.eval(&format!("{code};{list}")).unwrap()
        };
        assert_eq!(red(""), "acde");
        assert_eq!(red("b.selected = true"), "bcde");
        assert_eq!(red("d.checked = true"), "bcd");
        assert_eq!(red("a.before(b)"), "bcd");
        assert_eq!(red("b.remove(); c.type = 'button'"), "ad");
        assert_eq!(red("d.remove()"), "ae");
    }
}
