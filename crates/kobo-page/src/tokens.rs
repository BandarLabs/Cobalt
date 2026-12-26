//! The words of a token list, such as the classes of an element.
//!
//! A list with thousands of names is asked for one after the other by some
//! scripts, and to read the whole attribute each time would take as many steps
//! as there are pairs of names. So the last long list is kept.

use crate::page::{page, Page, Part};
use kobo_dom::{LocalName, NodeId, Text};
use kobo_js::{Res, Vm};
use std::any::Any;
use std::collections::HashSet;

/// Lists written with fewer letters are read anew each time.
const LONG: usize = 1024;
/// Up to so many words are looked through one by one.
const FEW: usize = 32;

#[derive(Default)]
pub struct Words {
    all: Vec<Text>,
    /// The same words, once there are many.
    known: Option<HashSet<Text>>,
    /// The attribute as it was when these were read from it, for a long list.
    text: Text,
    /// It has nothing but the words, with one space between them.
    tidy: bool,
    /// The tree it was read from.
    version: u64,
}
impl Words {
    fn read(text: &Text) -> Words {
        let mut out = Words::default();
        for w in text.words() {
            out.add(w);
        }
        out.tidy = false;
        if text.len() >= LONG {
            out.text = text.clone();
        }
        out
    }
    pub fn all(&self) -> &[Text] {
        &self.all
    }
    pub fn has(&mut self, word: &Text) -> bool {
        if self.known.is_none() && self.all.len() > FEW {
            self.known = Some(self.all.iter().cloned().collect());
        }
        match &self.known {
            Some(known) => known.contains(word),
            None => self.all.contains(word),
        }
    }
    /// Adds a word unless it is there.
    pub fn add(&mut self, word: Text) {
        if self.has(&word) {
            return;
        }
        if let Some(known) = &mut self.known {
            known.insert(word.clone());
        }
        if self.tidy {
            self.text.push_str(" ");
            self.text.push(&word);
        }
        self.all.push(word);
    }
    pub fn remove(&mut self, words: &[Text]) {
        if self.tidy && words.len() <= 4 {
            return words.iter().for_each(|w| self.cut(w));
        }
        let gone: HashSet<&Text> = words.iter().collect();
        self.retain(|w| !gone.contains(w));
    }
    /// Takes a word out of the list and of the text.
    fn cut(&mut self, word: &Text) {
        let Some(i) = self.all.iter().position(|w| w == word) else {
            return;
        };
        let before: usize = self.all[..i].iter().map(|w| w.len() + 1).sum();
        // The space before it goes too, or the one behind the first.
        let count = (word.len() + 1).min(self.text.len());
        self.text
            .splice(before.saturating_sub(1), count, &Text::new());
        self.all.remove(i);
        if let Some(known) = &mut self.known {
            known.remove(word);
        }
        self.tidy = !self.all.is_empty();
    }
    fn retain(&mut self, stays: impl FnMut(&Text) -> bool) {
        self.all.retain(stays);
        self.known = None;
        self.tidy = false;
    }
    /// Puts `new` where the first of the two is, and says whether `old` was
    /// there.
    pub fn replace(&mut self, old: &Text, new: &Text) -> bool {
        let Some(i) = self.all.iter().position(|w| w == old) else {
            return false;
        };
        let j = self.all.iter().position(|w| w == new).unwrap_or(i);
        let at = i.min(j);
        self.all[at] = new.clone();
        let mut k = 0;
        self.retain(|w| {
            k += 1;
            k - 1 == at || (w != old && w != new)
        });
        true
    }
    /// The words as an attribute has them.
    fn written(&mut self) -> Text {
        if !self.tidy {
            let mut text = Text::new();
            for (i, w) in self.all.iter().enumerate() {
                if i > 0 {
                    text.push_str(" ");
                }
                text.push(w);
            }
            self.text = text;
            self.tidy = !self.all.is_empty();
        }
        self.text.clone()
    }
}

/// The last long list, and where it is.
#[derive(Default)]
struct Kept(Option<((NodeId, LocalName), Words)>);
impl Part for Kept {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        if self.0.as_ref().is_some_and(|k| gone(k.0 .0)) {
            self.0 = None;
        }
    }
    fn weigh(&self) -> usize {
        let words = self.0.as_ref().map(|k| &k.1);
        words.map_or(0, |w| 3 * w.text.bytes() + w.all.len() * 60)
    }
}

/// The words of a list, by its number. Whoever is done with them gives them
/// back by [`keep`], or writes them.
pub fn words(vm: &mut Vm, id: u32) -> Words {
    let p = page(vm);
    let of = p.token_lists[id as usize].clone();
    if p.dom.attr(of.0, &of.1).is_none_or(|t| t.len() < LONG) {
        return p.dom.attr(of.0, &of.1).map(Words::read).unwrap_or_default();
    }
    let kept = p.part::<Kept>().0.take().filter(|k| k.0 == of);
    let version = p.dom.version;
    let Some(text) = p.dom.attr(of.0, &of.1) else {
        return Words::default();
    };
    let kept = kept.filter(|k| k.1.version == version || k.1.text == *text);
    let mut words = kept.map_or_else(|| Words::read(text), |k| k.1);
    words.version = version;
    words
}
/// Keeps the words of a list for the next time, if they are worth it.
pub fn keep(vm: &mut Vm, id: u32, words: Words) {
    if words.text.len() >= LONG {
        let p: &mut Page = page(vm);
        let of = p.token_lists[id as usize].clone();
        p.part::<Kept>().0 = Some((of, words));
    }
}
/// Gives the attribute these words.
pub fn write(vm: &mut Vm, id: u32, mut words: Words) -> Res<()> {
    let p = page(vm);
    let (n, name) = p.token_lists[id as usize].clone();
    if words.all.is_empty() && !p.dom.has_attr(n, &name) {
        return Ok(());
    }
    p.dom.set_attr(n, name, words.written());
    words.version = p.dom.version;
    keep(vm, id, words);
    crate::changes::settle(vm)
}
