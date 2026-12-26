//! The first letter of a block, which a style may set apart from the rest.

use super::*;
use kobo_flow::style::{Display, Look};

/// The box of a first letter, and the text it was taken from.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Initial {
    pub wanted: bool,
    made: Option<[Id; 2]>,
}
/// How many bytes at the start of a text belong to its first letter: the
/// marks around it as well, and white space before it. The second number is
/// where that white space ends.
fn first_letter(t: &str) -> Option<(usize, usize)> {
    let from = t.len() - t.trim_start().len();
    let is_mark = |c: char| {
        !c.is_alphanumeric()
            && (c.is_ascii_punctuation()
                || matches!(
                    c,
                    '\u{a1}' | '\u{a7}' | '\u{ab}' | '\u{b6}' | '\u{b7}' | '\u{bb}' | '\u{bf}'
                )
                || matches!(c, '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205e}')
                || matches!(c, '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}' | '\u{3014}'..='\u{301f}')
                || matches!(c, '\u{ff01}'..='\u{ff0f}' | '\u{ff1a}'..='\u{ff20}' | '\u{ff3b}'..='\u{ff65}'))
            && !matches!(c, '$' | '+' | '<' | '=' | '>' | '^' | '`' | '|' | '~')
    };
    let joins = |c: char| matches!(c, '\u{300}'..='\u{36f}' | '\u{fe00}'..='\u{fe0f}' | '\u{200d}');
    let mut to = from;
    let mut has_letter = false;
    for c in t[from..].chars() {
        let goes_on = match has_letter {
            false => {
                has_letter = !is_mark(c);
                !c.is_whitespace()
            }
            true => is_mark(c) || joins(c),
        };
        if !goes_on {
            break;
        }
        to += c.len_utf8();
    }
    (to > from).then_some((to, from))
}
fn holds_lines(look: &Look) -> bool {
    use Display::*;
    matches!(
        look.display,
        Block | InlineBlock | FlowRoot | ListItem | Cell | Caption
    )
}

impl Work<'_> {
    /// Sets the first letters apart in a document where that is asked for.
    pub(super) fn initials(&mut self, doc: NodeId) {
        let Some(d) = self.b.docs.get(&doc) else {
            return;
        };
        // An outer block may share its first letter with one in it, whose it
        // is then.
        let mut all: Vec<NodeId> = d.initials.keys().copied().collect();
        all.sort_unstable_by_key(|n| std::cmp::Reverse(n.raw()));
        let mut given: Vec<Id> = Vec::new();
        for n in all {
            let id = self.b.rec(n).and_then(|r| r.id);
            let Some(mut d) = self.b.docs.remove(&doc) else {
                return;
            };
            let Some(old) = d.initials.get(&n).copied() else {
                self.b.docs.insert(doc, d);
                continue;
            };
            let id = id.filter(|&i| old.wanted && holds_lines(d.flow.look(i)));
            let found = id.and_then(|i| d.first_text(i));
            let found = found.filter(|f| !given.contains(&f.1));
            given.extend(found.map(|f| f.1));
            if let Some([letter, text]) = old.made {
                if found.is_none_or(|f| f.1 != text) {
                    d.give_back(letter, text);
                }
            }
            let made = match found {
                Some((up, text)) => self.set_apart(&mut d, n, up, text, old),
                None => None,
            };
            match old.wanted && id.is_some() {
                true => _ = d.initials.insert(n, Initial { made, ..old }),
                false => _ = d.initials.remove(&n),
            }
            self.b.docs.insert(doc, d);
        }
    }
    fn set_apart(
        &mut self,
        d: &mut Doc,
        n: NodeId,
        up: Id,
        text: Id,
        old: Initial,
    ) -> Option<[Id; 2]> {
        let Kind::Text(t) = d.flow.kind(text) else {
            return None;
        };
        let (to, from) = first_letter(t)?;
        let letters = t[from..to].to_string();
        let which = kobo_dom::select::PseudoElement {
            name: "first-letter".into(),
            arg: None,
        };
        let which = cascade::pseudo(self.vm, &Rc::new(which));
        let rules = cascade::moving(self.vm, (n, which));
        let outer = self.b.rec(n)?.dress.clone()?;
        let dress = look::dress(
            self.vm,
            &mut d.wardrobe,
            &mut d.flow,
            (n, which),
            Trade::Pseudo,
            &rules,
            Some(&outer),
            None,
        );
        let had = old.made.filter(|m| m[1] == text).map(|m| m[0]);
        let letter = match had {
            Some(i) => {
                d.flow.set_look(i, dress.look.clone());
                i
            }
            None => d.add(Kind::Box, dress.look.clone(), (n, 4)),
        };
        let letters = dress.case.of(&letters).into_owned();
        match d.flow.kids(letter).first().copied() {
            Some(k) => {
                d.flow.set_kind(k, Kind::Text(letters.into()));
                d.flow.set_look(k, dress.text.clone());
            }
            None => {
                let k = d.add(Kind::Text(letters.into()), dress.text.clone(), (n, 9));
                d.flow.set_kids(letter, vec![k]);
            }
        }
        d.flow.take_from(text, to as u32);
        let mut kids: Vec<Id> = d.flow.kids(up).to_vec();
        kids.retain(|&k| k != letter);
        let at = kids.iter().position(|&k| k == text)?;
        kids.insert(at, letter);
        d.flow.set_kids(up, kids);
        Some([letter, text])
    }
}
impl Doc {
    /// The text on the first line of a block that has a letter in it, with the
    /// box it is in.
    fn first_text(&self, block: Id) -> Option<(Id, Id)> {
        let mut work: Vec<(Id, Id)> = Vec::new();
        let add = |work: &mut Vec<(Id, Id)>, up: Id| {
            work.extend(self.flow.kids(up).iter().rev().map(|&k| (up, k)));
        };
        add(&mut work, block);
        while let Some((up, k)) = work.pop() {
            let look = self.flow.look(k);
            if matches!(self.of(k), Some((_, 3 | 4))) || look.is_out() || look.floats() {
                continue;
            }
            match self.flow.kind(k) {
                Kind::Text(t) => {
                    if !t.trim().is_empty() {
                        return Some((up, k));
                    }
                }
                Kind::MayBreak => {}
                Kind::Box => match look.display {
                    Display::Inline | Display::Block | Display::ListItem => add(&mut work, k),
                    _ => return None,
                },
                _ => return None,
            }
        }
        None
    }
    /// A text goes, and with it the box of its first letter.
    pub(super) fn take_letter_from(&mut self, text: Id) {
        let mut all = self.initials.values_mut().filter_map(|i| {
            let is_it = i.made.is_some_and(|m| m[1] == text);
            is_it.then(|| i.made.take()).flatten()
        });
        if let Some([letter, _]) = all.next() {
            self.give_back(letter, text);
        }
    }
    /// Puts a letter back into its text.
    fn give_back(&mut self, letter: Id, text: Id) {
        if self.of(letter).is_some_and(|o| o.1 == 4) {
            let up = self.flow.parent(letter);
            if up != PAGE {
                let mut kids = self.flow.kids(up).to_vec();
                kids.retain(|&k| k != letter);
                self.flow.set_kids(up, kids);
            }
            self.remove(letter);
        }
        self.flow.take_from(text, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::first_letter;

    #[test]
    fn a_first_letter_takes_the_marks_beside_it_along() {
        assert_eq!(first_letter("Once upon"), Some((1, 0)));
        assert_eq!(first_letter(" \n\u{201c}Once\u{201d}"), Some((6, 2)));
        assert_eq!(first_letter("a). b"), Some((3, 0)));
        assert_eq!(first_letter("e\u{301}t"), Some((3, 0)));
        assert_eq!(first_letter("$5"), Some((1, 0)));
        assert_eq!(first_letter("  "), None);
    }
}
