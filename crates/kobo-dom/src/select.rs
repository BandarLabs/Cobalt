//! Selectors: read once, kept, and matched from right to left.
//!
//! A selector is a flat row of parts, the compound that picks the element
//! first and the ones further out after it, so that most elements are turned
//! down by the first part looked at. What depends on more than the tree (what
//! is checked, has the focus, reads from right to left) is asked of [`States`].

use crate::text::is_space;
use crate::token::{write_ident, write_name, write_string, Num, Tok, Token};
use crate::tree::{Counted, CustomState, Data, Dom, NodeId, Places, Quirks};
use crate::{local_name, ns, LocalName, Namespace, Text};
use std::cell::{Cell, RefCell, RefMut};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::rc::Rc;

/// What is not written in the tree but in the state of the page.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum State {
    Active,
    Autofill,
    Buffering,
    Checked,
    Default,
    Disabled,
    Enabled,
    Focus,
    FocusVisible,
    FocusWithin,
    Fullscreen,
    HasSlotted,
    Hover,
    Indeterminate,
    InRange,
    Invalid,
    Modal,
    Muted,
    Open,
    Optional,
    OutOfRange,
    Paused,
    PictureInPicture,
    PlaceholderShown,
    Playing,
    PopoverOpen,
    ReadOnly,
    ReadWrite,
    Required,
    Seeking,
    Stalled,
    Target,
    /// The marker or the link that stands for what is seen of what it leads
    /// into, and those before and after that one.
    TargetAfter,
    TargetBefore,
    TargetCurrent,
    UserInvalid,
    UserValid,
    Valid,
    VolumeLocked,
}
pub trait States {
    /// Can a currently false state ever become true for this node?
    /// Unknown element types and pending custom elements must stay live.
    fn can_enter(&self, _dom: &Dom, _n: NodeId, _s: State) -> bool {
        true
    }
    fn state(&self, _dom: &Dom, _n: NodeId, _s: State) -> bool {
        false
    }
    fn right_to_left(&self, _dom: &Dom, _n: NodeId) -> bool {
        false
    }
    /// The language of what no `lang` attribute covers.
    fn language(&self, _dom: &Dom, _n: NodeId) -> Option<Text> {
        None
    }
    /// `:state(name)`
    fn custom(&self, _n: NodeId, _name: &str) -> bool {
        false
    }
}
/// Nothing is in any state.
pub struct NoStates;
impl States for NoStates {}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Comb {
    Descendant,
    Child,
    Next,
    Later,
    /// From a slotted node to its slot; written as `::slotted()`.
    Slotted,
    /// From a part to the host of its tree; written as `::part()`.
    Part,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AttrOp {
    Exists,
    Equals,
    Word,
    Dash,
    Prefix,
    Suffix,
    Within,
}
#[derive(Clone, PartialEq, Debug)]
pub enum NameSpace {
    /// None was written, and there is no default one.
    Unsaid,
    Any,
    None,
    Named(Rc<str>, Namespace),
}
#[derive(Clone, PartialEq, Debug)]
pub struct AttrTest {
    ns: NameSpace,
    name: LocalName,
    lower: LocalName,
    op: AttrOp,
    value: Text,
    /// Written with `i` (true) or `s` (false).
    any_case: Option<bool>,
    /// HTML compares this attribute without regard to case.
    html_any_case: bool,
}
impl AttrTest {
    /// The name of the attribute in small letters.
    pub fn lower(&self) -> &LocalName {
        &self.lower
    }
    /// Whether the answer may be another one once the attribute has another
    /// value. Whether large letters count goes by the element, so both ways
    /// are looked at.
    pub fn turns(&self, old: Option<&Text>, new: Option<&Text>) -> bool {
        let fits = |t: Option<&Text>, any_case| {
            t.is_some_and(|t| value_fits(self.op, t, &self.value, any_case))
        };
        match self.any_case {
            Some(any) => fits(old, any) != fits(new, any),
            None => [false, true]
                .iter()
                .any(|&any| fits(old, any) != fits(new, any)),
        }
    }
}
#[derive(Clone, PartialEq, Debug)]
pub struct Nth {
    pub a: i32,
    pub b: i32,
    pub last: bool,
    pub of_type: bool,
    pub of: Option<Rc<SelectorList>>,
}
impl Nth {
    fn takes(&self, i: i32) -> bool {
        let d = i64::from(i) - i64::from(self.b);
        match i64::from(self.a) {
            _ if i < 1 => false,
            0 => d == 0,
            a => d % a == 0 && d / a >= 0,
        }
    }
}
/// A pseudo-element, by its name in lower case and what is in its parentheses.
/// `::highlight(*)`, which is for all names, has nothing there. A part of a
/// passing between two views that has to be the only one of its kind has
/// [`ALONE`] after that, which no name can hold.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct PseudoElement {
    pub name: Rc<str>,
    pub arg: Option<Rc<str>>,
}
impl PseudoElement {
    /// Whether it is one of the buttons and marks that scroll something. Each
    /// has states of its own, which nobody can tell from its element.
    pub fn steers(&self) -> bool {
        matches!(
            &*self.name,
            "scroll-button" | "scroll-marker" | "scroll-marker-group"
        )
    }
}
/// What the argument of a pseudo-element begins with that is in a picker, so
/// that it is told apart from the one of the control itself. No argument that
/// is written by a page can begin like this.
const IN_PICKER: char = '\u{1}';
impl PseudoElement {
    /// For the `::before` of `::picker(select)::before` and its like: which one
    /// it is for the picker.
    pub fn in_picker(&self) -> Option<PseudoElement> {
        let arg = self.arg.as_ref()?.strip_prefix(IN_PICKER)?;
        Some(PseudoElement {
            name: self.name.clone(),
            arg: (!arg.is_empty()).then(|| arg.into()),
        })
    }
}
impl std::fmt::Display for PseudoElement {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if &*self.name == "scroll-marker" && self.arg.is_some() {
            return f.write_str("::column::scroll-marker");
        }
        write!(f, "::{}", crate::token::ident(&self.name))?;
        if let Some(inner) = self.in_picker() {
            return match &inner.arg {
                Some(a) => write!(f, "({a})"),
                None => Ok(()),
            };
        }
        match &self.arg {
            Some(a) => match a.strip_suffix(ALONE) {
                Some(a) => write!(f, "({a}):only-child"),
                None => write!(f, "({a})"),
            },
            None if &*self.name == "highlight" => f.write_str("(*)"),
            None => Ok(()),
        }
    }
}
/// Stands for the `:only-child` that follows a pseudo-element, which then
/// matches only where nothing else is beside it.
pub const ALONE: char = '\0';
impl PseudoElement {
    /// Whether it is made while one view of the page passes into another.
    pub fn is_of_views(&self) -> bool {
        self.name.starts_with("view-transition")
    }
    /// How much it counts in a selector: as much as the name of an element, but
    /// nothing where it stands for all names.
    fn specificity(&self) -> u32 {
        let Some(arg) = self.arg.as_deref().filter(|_| self.is_of_views()) else {
            return TYPE;
        };
        let (arg, alone) = match arg.strip_suffix(ALONE) {
            Some(arg) => (arg, CLASS),
            None => (arg, 0),
        };
        add(if arg == "*" { 0 } else { TYPE }, alone)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Part {
    Comb(Comb),
    /// `*`, with a namespace in front if one was written.
    Any(NameSpace),
    Type {
        ns: NameSpace,
        name: LocalName,
        lower: LocalName,
    },
    Id(Text),
    Class(Text),
    /// `.name-*`: a class that begins like this.
    ClassPrefix(Text),
    Attr(Box<AttrTest>),
    /// `&`, standing for the selector of the rule around this one.
    Nest,
    Is(Rc<SelectorList>),
    Where(Rc<SelectorList>),
    Not(Rc<SelectorList>),
    Has(Rc<SelectorList>),
    /// The element that `:has()` was asked of. Never written out.
    Anchor,
    Nth(Box<Nth>),
    FirstChild,
    LastChild,
    OnlyChild,
    FirstOfType,
    LastOfType,
    OnlyOfType,
    Empty,
    Root,
    Scope,
    Host(Option<Rc<SelectorList>>),
    HostContext(Rc<SelectorList>),
    HasSlotted(Rc<SelectorList>),
    Defined,
    Link(&'static str),
    Visited,
    Lang(Rc<[Rc<str>]>),
    /// True for right to left.
    Dir(bool),
    /// A direction nobody knows, which matches nothing.
    OddDir(Rc<str>),
    Heading(Rc<[i32]>),
    State(State, &'static str),
    Custom(Rc<str>),
    /// Known, but never true here.
    Never(&'static str),
    Slotted(Rc<SelectorList>),
    PartNames(Rc<[Rc<str>]>),
    Element(Rc<PseudoElement>),
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Selector {
    /// Compounds from right to left, with a combinator between two; within a
    /// compound the parts are as written.
    pub parts: Vec<Part>,
    specificity: u32,
    /// How many parts there are, those of lists within it counted as often as
    /// somebody comes by them.
    size: u32,
    /// In a list that forgives, one that made no sense, as it was written.
    invalid: Option<Rc<str>>,
}
#[derive(Clone, PartialEq, Debug, Default)]
pub struct SelectorList {
    pub all: Vec<Selector>,
}
/// Whether nobody has a pseudo-element of this name. Those with the prefix that
/// one browser gave its own are never wrong, so that a list with one of them
/// still counts.
fn is_let_pass(name: &str) -> bool {
    const KNOWN: [&str; 15] = [
        "scrollbar",
        "resizer",
        "input-placeholder",
        "search-",
        "slider-",
        "inner-spin-button",
        "outer-spin-button",
        "file-upload-button",
        "meter-",
        "progress-",
        "details-marker",
        "calendar-picker-indicator",
        "date-and-time-value",
        "datetime-edit",
        "color-swatch",
    ];
    let own = name.strip_prefix("-webkit-");
    own.is_some_and(|own| !KNOWN.iter().any(|k| own.starts_with(k)))
}
impl SelectorList {
    /// Roughly how many bytes it takes.
    pub fn weigh(&self) -> usize {
        self.all.len() * 150
    }
}

/// A selector with more parts than this finds nothing. Rules in one another that
/// name the one around them twice have twice as many with each level, so a few
/// lines would keep a page busy forever.
const MOST_PARTS: u32 = 1 << 16;
const ID: u32 = 1 << 20;
const CLASS: u32 = 1 << 10;
const TYPE: u32 = 1;
fn add(a: u32, b: u32) -> u32 {
    let part = |shift: u32, width: u32| {
        let mask = (1 << width) - 1;
        (((a >> shift) & mask) + ((b >> shift) & mask)).min(mask) << shift
    };
    part(20, 12) | part(10, 10) | part(0, 10)
}

impl Selector {
    /// Identifiers, classes and types packed into one number that compares.
    pub fn specificity(&self) -> u32 {
        self.specificity
    }
    pub fn is_invalid(&self) -> bool {
        self.invalid.is_some()
    }
    /// Whether it picks pseudo-elements or what stands in slots, and not
    /// elements by themselves.
    fn is_beside(&self) -> bool {
        let beside =
            |p: &Part| matches!(p, Part::Element(_) | Part::Slotted(_) | Part::PartNames(_));
        self.subject().iter().any(beside)
    }
    /// The parts of the compound that picks the element.
    pub fn subject(&self) -> &[Part] {
        let end = self.parts.iter().position(|p| matches!(p, Part::Comb(_)));
        &self.parts[..end.unwrap_or(self.parts.len())]
    }
    /// The pseudo-element it is for, if any: the last one that was written.
    pub fn element(&self) -> Option<&Rc<PseudoElement>> {
        self.subject().iter().rev().find_map(|p| match p {
            Part::Element(e) => Some(e),
            _ => None,
        })
    }
    /// Whether it is for a box within a pseudo-element, which nothing here has.
    pub fn is_deeper(&self) -> bool {
        // What is in a picker is named by itself, and the picker does not count.
        let is_one = |p: &&Part| matches!(p, Part::Element(e) if &*e.name != "picker");
        self.subject().iter().filter(is_one).nth(1).is_some()
    }
    /// Whether what is written after a [button or mark that
    /// scrolls](PseudoElement::steers) is so. The matcher leaves that open, as
    /// it knows of the element only.
    pub fn fits_part(&self, is: &dyn Fn(State) -> bool) -> bool {
        let all = self.subject();
        let at = all.iter().position(Part::steers);
        let rest = at.and_then(|i| all.get(i + 1..)).unwrap_or(&[]);
        rest.iter().all(|p| p.is_so(is))
    }
    fn weigh(&mut self) {
        self.size = self.parts.iter().fold(0, |sum, p| {
            let within = p.lists().map_or(0, SelectorList::size);
            sum.saturating_add(within).saturating_add(1)
        });
        self.specificity = self.parts.iter().fold(0, |sum, p| {
            let more = match p {
                Part::Id(_) => ID,
                Part::Type { .. } => TYPE,
                Part::Element(e) => e.specificity(),
                Part::PartNames(_) => TYPE,
                Part::Slotted(l) => add(TYPE, l.specificity()),
                Part::Is(l) | Part::Not(l) | Part::Has(l) => l.specificity(),
                Part::Nth(n) => add(CLASS, n.of.as_ref().map_or(0, |l| l.specificity())),
                Part::Host(Some(l)) | Part::HostContext(l) | Part::HasSlotted(l) => {
                    add(CLASS, l.specificity())
                }
                Part::Comb(_) | Part::Any(_) | Part::Where(_) | Part::Anchor | Part::Nest => 0,
                _ => CLASS,
            };
            add(sum, more)
        });
    }
    pub fn uses(&self, what: &dyn Fn(&Part) -> bool) -> bool {
        self.parts
            .iter()
            .any(|p| what(p) || p.lists().is_some_and(|l| l.uses(what)))
    }
}
impl Part {
    /// See [`PseudoElement::steers`].
    fn steers(&self) -> bool {
        matches!(self, Part::Element(e) if e.steers())
    }
    /// Whether one of the parts after a [button or mark that
    /// scrolls](PseudoElement::steers) is so, where `is` knows its states.
    fn is_so(&self, is: &dyn Fn(State) -> bool) -> bool {
        let any = |l: &SelectorList| {
            let mut all = l.all.iter().filter(|s| !s.is_invalid());
            all.any(|s| s.parts.iter().all(|p| p.is_so(is)))
        };
        match self {
            Part::State(s, _) => is(*s),
            Part::Is(l) | Part::Where(l) => any(l),
            Part::Not(l) => !any(l),
            Part::Any(_) => true,
            _ => false,
        }
    }
    fn lists(&self) -> Option<&SelectorList> {
        match self {
            Part::Is(l)
            | Part::Where(l)
            | Part::Not(l)
            | Part::Has(l)
            | Part::Host(Some(l))
            | Part::HostContext(l)
            | Part::HasSlotted(l)
            | Part::Slotted(l) => Some(l),
            Part::Nth(n) => n.of.as_deref(),
            _ => None,
        }
    }
}
impl SelectorList {
    fn size(&self) -> u32 {
        let all = self.all.iter().map(|s| s.size);
        all.fold(0, u32::saturating_add)
    }
    pub fn specificity(&self) -> u32 {
        self.all.iter().map(|s| s.specificity).max().unwrap_or(0)
    }
    /// Whether anything in it, however deep, is of this kind.
    pub fn uses(&self, what: &dyn Fn(&Part) -> bool) -> bool {
        self.all.iter().any(|s| s.uses(what))
    }
    /// Whether the elements that `:has()` finds with this go by their own
    /// names and those of the elements around them alone. More elements in the
    /// tree take none of these away then, and only one that is new can be found
    /// where there was none.
    pub fn goes_by_names(&self) -> bool {
        fn own(parts: &[Part]) -> bool {
            parts.iter().all(|p| match p {
                Part::Any(_)
                | Part::Type { .. }
                | Part::Id(_)
                | Part::Class(_)
                | Part::ClassPrefix(_)
                | Part::Attr(_) => true,
                Part::Is(l) | Part::Where(l) | Part::Not(l) => l.all.iter().all(|s| own(&s.parts)),
                _ => false,
            })
        }
        let each = |s: &Selector| {
            let mut all = s.parts.iter();
            all.all(|p| match p {
                Part::Comb(Comb::Descendant | Comb::Child) | Part::Anchor => true,
                p => own(std::slice::from_ref(p)),
            })
        };
        self.all.iter().all(each)
    }
    /// Part of it made no sense and was let pass.
    pub fn forgave(&self) -> bool {
        self.all.iter().any(|s| {
            s.is_invalid()
                || s.parts.iter().any(|p| match p {
                    Part::Element(e) => is_let_pass(&e.name),
                    p => p.lists().is_some_and(|l| l.all.is_empty() || l.forgave()),
                })
        })
    }
    pub fn has_nest(&self) -> bool {
        self.uses(&|p| matches!(p, Part::Nest))
    }
    /// Whether one of them begins with a combinator, as in `@scope`.
    pub fn is_relative(&self) -> bool {
        let begins = |s: &Selector| matches!(s.parts.last(), Some(Part::Anchor));
        self.all.iter().any(begins)
    }
    /// The list for elements below the root of a scope. Those that speak of it
    /// themselves say where they are.
    #[must_use]
    pub fn below_scope(&self) -> SelectorList {
        let mut out = self.clone();
        for s in &mut out.all {
            if !s.is_invalid() && !s.uses(&|p| matches!(p, Part::Scope)) {
                s.parts.push(Part::Comb(Comb::Descendant));
                s.parts.push(root_of_scope());
            }
        }
        out
    }
    /// The list with every `&` standing for what is given: the selector of the
    /// rule around it, or `None` at the top, where it is `:scope`.
    #[must_use]
    pub fn nested_in(&self, outer: Option<&Rc<SelectorList>>) -> SelectorList {
        // A pseudo-element is nothing that `&` could stand for. Such a selector
        // neither picks anything nor counts.
        let whole = outer.filter(|l| l.all.iter().any(Selector::is_beside));
        let elements = whole.map(|l| {
            let all = l.all.iter().filter(|s| !s.is_beside()).cloned();
            Rc::new(SelectorList { all: all.collect() })
        });
        self.placed(elements.as_ref().or(outer), false)
    }
    /// `is_asked` in `:has()`, where a selector starts from who is asked.
    fn placed(&self, outer: Option<&Rc<SelectorList>>, is_asked: bool) -> SelectorList {
        let deeper = |l: &Rc<SelectorList>| Rc::new(l.placed(outer, is_asked));
        let twice = |l: &SelectorList| {
            l.has_nest() && outer.is_some_and(|o| o.uses(&|p| matches!(p, Part::Has(_))))
        };
        let all = self.all.iter().map(|s| {
            if s.is_invalid() {
                // What it was about is only known to see that there was an `&`.
                return Selector {
                    parts: Vec::new(),
                    ..s.clone()
                };
            }
            let parts = s.parts.iter().map(|p| match p {
                Part::Nest => outer.map_or_else(root_of_scope, |l| Part::Is(l.clone())),
                Part::Anchor if !is_asked => root_of_scope(),
                Part::Is(l) => Part::Is(deeper(l)),
                Part::Where(l) => Part::Where(deeper(l)),
                Part::Not(l) => Part::Not(deeper(l)),
                // One `:has()` may not stand in another, not even this way.
                Part::Has(l) if twice(l) => Part::Never(""),
                Part::Has(l) => Part::Has(Rc::new(l.placed(outer, true))),
                Part::Host(Some(l)) => Part::Host(Some(deeper(l))),
                Part::HostContext(l) => Part::HostContext(deeper(l)),
                Part::Slotted(l) => Part::Slotted(deeper(l)),
                Part::Nth(n) => Part::Nth(Box::new(Nth {
                    of: n.of.as_ref().map(deeper),
                    ..(**n).clone()
                })),
                p => p.clone(),
            });
            let mut out = Selector {
                parts: parts.collect(),
                invalid: s.invalid.clone(),
                ..Selector::default()
            };
            out.weigh();
            if out.size > MOST_PARTS {
                out.parts = vec![Part::Never("")];
                out.weigh();
            }
            out
        });
        SelectorList { all: all.collect() }
    }
}

/// `:where(:scope)`
fn root_of_scope() -> Part {
    Part::Where(Rc::new(SelectorList {
        all: vec![Selector {
            parts: vec![Part::Scope],
            ..Selector::default()
        }],
    }))
}

// ---- Reading ----

/// What a text of selectors may refer to and may contain.
#[derive(Clone, Default)]
pub struct Names {
    /// The namespace of a type without one.
    pub default: Option<Namespace>,
    pub prefixes: Vec<(String, Namespace)>,
}

/// The mistake is always the same one, so there is nothing to say about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invalid;
type Parsed<T> = Result<T, Invalid>;

#[derive(Clone, Copy, Default)]
struct Rules {
    /// A combinator may come first: in `:has()` and in nested rules.
    relative: bool,
    forgiving: bool,
    /// One compound only.
    compound: bool,
    in_has: bool,
    no_elements: bool,
    /// What may follow `::part()`: nothing about the place in the tree.
    after_part: bool,
    /// What may follow other pseudo-elements: only what the reader does to it.
    after_element: bool,
    /// What may follow the buttons and marks that scroll something: their own
    /// states too.
    steers: bool,
    /// Right in `:is()`, `:where()` or `:not()`, where the default namespace
    /// says nothing of the element itself, unless its type is given: it holds
    /// for the compound around.
    logical: bool,
    depth: u8,
}

/// Reads a list of selectors, as `querySelector` and a style rule do.
pub fn parse(text: &str, names: &Names) -> Parsed<SelectorList> {
    let text = crate::token::preprocess(text);
    let toks = crate::token::all(&text);
    parse_tokens(&text, &toks, names, false)
}
/// Reads the selectors of a rule inside another one, which may begin with a
/// combinator and always stand below `&`.
pub fn parse_nested(text: &str, names: &Names) -> Parsed<SelectorList> {
    let text = crate::token::preprocess(text);
    let toks = crate::token::all(&text);
    parse_tokens(&text, &toks, names, true)
}
/// Reads the selectors of a rule in `@scope`, which may begin with a combinator
/// as well. They then stand below the root of the scope.
pub fn parse_scoped(text: &str, names: &Names) -> Parsed<SelectorList> {
    let text = crate::token::preprocess(text);
    let toks = crate::token::all(&text);
    scoped_tokens(&text, &toks, names)
}
pub fn scoped_tokens(text: &str, toks: &[Tok], names: &Names) -> Parsed<SelectorList> {
    let mut list = tokens_as(text, toks, names, true)?;
    for s in &mut list.all {
        if let Some(Part::Comb(_)) = s.parts.last() {
            s.parts.push(Part::Anchor);
        }
    }
    Ok(list)
}
pub fn parse_tokens(text: &str, toks: &[Tok], names: &Names, nested: bool) -> Parsed<SelectorList> {
    let mut list = tokens_as(text, toks, names, nested)?;
    if nested {
        for s in &mut list.all {
            let bare = matches!(s.parts.last(), Some(Part::Comb(_)));
            if bare {
                s.parts.push(Part::Nest);
            } else if !s.uses(&|p| matches!(p, Part::Nest)) {
                s.parts.push(Part::Comb(Comb::Descendant));
                s.parts.push(Part::Nest);
            }
        }
    }
    Ok(list)
}
fn tokens_as(text: &str, toks: &[Tok], names: &Names, relative: bool) -> Parsed<SelectorList> {
    let rules = Rules {
        relative,
        ..Rules::default()
    };
    let mut p = Parser {
        text,
        toks,
        at: 0,
        names,
    };
    p.list(rules)
}

struct Parser<'a, 'b> {
    text: &'a str,
    toks: &'b [Tok<'a>],
    at: usize,
    names: &'b Names,
}
impl<'a, 'b> Parser<'a, 'b> {
    fn peek(&self) -> Option<&'b Token<'a>> {
        self.toks.get(self.at).map(|t| &t.t)
    }
    fn peek_at(&self, ahead: usize) -> Option<&'b Token<'a>> {
        self.toks.get(self.at + ahead).map(|t| &t.t)
    }
    fn white(&mut self) -> bool {
        let from = self.at;
        while self.peek() == Some(&Token::White) {
            self.at += 1;
        }
        self.at > from
    }
    /// The tokens up to the bracket that closes what was just opened, which is
    /// skipped as well. The end of the text closes everything.
    fn inside(&mut self) -> Parsed<Parser<'a, 'b>> {
        let from = self.at;
        let end = matching(self.toks, self.at).ok_or(Invalid)?;
        self.at = (end + 1).min(self.toks.len());
        Ok(Parser {
            text: self.text,
            toks: &self.toks[from..end],
            at: 0,
            names: self.names,
        })
    }
    fn done(&mut self) -> Parsed<()> {
        self.white();
        if self.at == self.toks.len() {
            return Ok(());
        }
        Err(Invalid)
    }

    fn list(&mut self, rules: Rules) -> Parsed<SelectorList> {
        let mut all = Vec::new();
        if rules.depth > 40 {
            return Err(Invalid);
        }
        if rules.forgiving {
            // Read one by one, so that one that is wrong spoils no other.
            let mut from = 0;
            let ends = commas(self.toks);
            if ends.is_empty() && self.toks.iter().all(|t| t.t == Token::White) {
                return Ok(SelectorList::default());
            }
            for end in ends.into_iter().chain([self.toks.len()]) {
                let toks = &self.toks[from..end];
                from = end + 1;
                let mut one = Parser {
                    text: self.text,
                    toks,
                    at: 0,
                    names: self.names,
                };
                let read = one.complex(rules).and_then(|s| one.done().map(|()| s));
                all.push(read.unwrap_or_else(|_| {
                    let mut toks = toks;
                    while let [Tok {
                        t: Token::White, ..
                    }, rest @ ..] = toks
                    {
                        toks = rest;
                    }
                    while let [rest @ .., Tok {
                        t: Token::White, ..
                    }] = toks
                    {
                        toks = rest;
                    }
                    let text = match toks {
                        [] => "",
                        [a, ..] => &self.text[a.from..toks[toks.len() - 1].to],
                    };
                    // An `&` in it still says where the selector is to stand.
                    let is_nest = |t: &Tok| t.t == Token::Delim('&');
                    let nest = toks.iter().any(is_nest).then_some(Part::Nest);
                    Selector {
                        parts: nest.into_iter().collect(),
                        invalid: Some(text.into()),
                        ..Selector::default()
                    }
                }));
            }
            self.at = self.toks.len();
            all.shrink_to_fit();
            return Ok(SelectorList { all });
        }
        loop {
            all.push(self.complex(rules)?);
            self.white();
            match self.peek() {
                None => {
                    all.shrink_to_fit();
                    return Ok(SelectorList { all });
                }
                Some(Token::Comma) => self.at += 1,
                Some(_) => return Err(Invalid),
            }
        }
    }

    fn combinator(&mut self) -> Option<Comb> {
        let c = match self.peek()? {
            Token::Delim('>') => Comb::Child,
            Token::Delim('+') => Comb::Next,
            Token::Delim('~') => Comb::Later,
            _ => return None,
        };
        self.at += 1;
        self.white();
        Some(c)
    }
    fn complex(&mut self, rules: Rules) -> Parsed<Selector> {
        self.white();
        // Compounds in the order they are written, each with what is before it.
        let mut compounds: Vec<(Option<Comb>, Vec<Part>)> = Vec::new();
        let mut before = None;
        if rules.relative {
            before = self.combinator();
        }
        loop {
            let mut split = Vec::new();
            let parts = self.compound(rules, &mut split)?;
            let ended = matches!(
                parts.last(),
                Some(Part::Element(_) | Part::Slotted(_) | Part::PartNames(_))
            ) || !split.is_empty()
                || parts.iter().any(|p| matches!(p, Part::Element(_)));
            let mut from = 0;
            for (at, comb) in split {
                compounds.push((before.take(), parts[from..at].to_vec()));
                before = Some(comb);
                from = at;
            }
            compounds.push((before.take(), parts[from..].to_vec()));
            let white = self.white();
            before = self.combinator();
            if before.is_none() {
                match self.peek() {
                    None | Some(Token::Comma) => break,
                    Some(_) if white => before = Some(Comb::Descendant),
                    Some(_) => return Err(Invalid),
                }
            }
            if ended || rules.compound {
                return Err(Invalid);
            }
        }
        let mut s = Selector::default();
        // Pages have tens of thousands of these, most of them of one part.
        let len = compounds
            .iter()
            .map(|c| c.1.len() + usize::from(c.0.is_some()));
        s.parts.reserve_exact(len.sum());
        for (comb, parts) in compounds.into_iter().rev() {
            s.parts.extend(parts);
            s.parts.extend(comb.map(Part::Comb));
        }
        s.weigh();
        Ok(s)
    }

    /// The part before `|`, if there is one here.
    fn prefix(&mut self) -> Parsed<Option<NameSpace>> {
        let bar = |t: Option<&Token>| t == Some(&Token::Delim('|'));
        // `a|=b` in an attribute test is no namespace.
        let name = |t: Option<&Token>| matches!(t, Some(Token::Ident(_) | Token::Delim('*')));
        match self.peek() {
            Some(Token::Delim('|')) if name(self.peek_at(1)) => {
                self.at += 1;
                Ok(Some(NameSpace::None))
            }
            Some(Token::Delim('*')) if bar(self.peek_at(1)) && name(self.peek_at(2)) => {
                self.at += 2;
                Ok(Some(NameSpace::Any))
            }
            Some(Token::Ident(p)) if bar(self.peek_at(1)) && name(self.peek_at(2)) => {
                self.at += 2;
                let found = self.names.prefixes.iter().find(|x| x.0 == **p);
                let ns = found.ok_or(Invalid)?.1.clone();
                Ok(Some(NameSpace::Named((&**p).into(), ns)))
            }
            _ => Ok(None),
        }
    }
    /// One compound. Where a pseudo-element leads to another tree, `split`
    /// gets the place and the way there.
    fn compound(&mut self, mut rules: Rules, split: &mut Vec<(usize, Comb)>) -> Parsed<Vec<Part>> {
        let mut parts = Vec::new();
        let prefix = self.prefix()?;
        let ns = match &prefix {
            Some(ns) => ns.clone(),
            None => match &self.names.default {
                Some(ns) => NameSpace::Named("".into(), ns.clone()),
                None => NameSpace::Unsaid,
            },
        };
        match self.peek() {
            Some(Token::Ident(name)) => {
                self.at += 1;
                parts.push(Part::Type {
                    ns: ns.clone(),
                    name: LocalName::from(&**name),
                    lower: LocalName::from(name.to_ascii_lowercase()),
                });
            }
            Some(Token::Delim('*')) => {
                self.at += 1;
                parts.push(Part::Any(ns.clone()));
            }
            _ if prefix.is_some() => return Err(Invalid),
            _ => {}
        }
        if rules.after_part && !parts.is_empty() {
            return Err(Invalid);
        }
        // A default namespace holds for a compound without a type too.
        let implied = parts.is_empty();
        loop {
            let from = parts.len();
            let restricted = rules.after_part || rules.after_element;
            match self.peek() {
                Some(Token::Hash(id, true)) if !restricted => {
                    self.at += 1;
                    parts.push(Part::Id(Text::from(&**id)));
                }
                Some(Token::Delim('.')) if !restricted => {
                    let Some(Token::Ident(name)) = self.peek_at(1) else {
                        return Err(Invalid);
                    };
                    self.at += 2;
                    let name_text = Text::from(&**name);
                    if name.ends_with('-') && self.peek() == Some(&Token::Delim('*')) {
                        self.at += 1;
                        parts.push(Part::ClassPrefix(name_text));
                    } else {
                        parts.push(Part::Class(name_text));
                    }
                }
                Some(Token::Open('[')) if !restricted => {
                    self.at += 1;
                    let mut inner = self.inside()?;
                    parts.push(Part::Attr(Box::new(inner.attribute()?)));
                }
                Some(Token::Delim('&')) if !restricted => {
                    self.at += 1;
                    parts.push(Part::Nest);
                }
                Some(Token::Colon) if self.peek_at(1) == Some(&Token::Colon) => {
                    self.at += 2;
                    self.element(&mut rules, &mut parts, split)?;
                }
                Some(Token::Colon) => {
                    self.at += 1;
                    if let Some(Token::Ident(n)) = self.peek() {
                        let n = n.to_ascii_lowercase();
                        if matches!(&*n, "before" | "after" | "first-line" | "first-letter") {
                            self.element(&mut rules, &mut parts, split)?;
                            continue;
                        }
                    }
                    // A highlight is no box, so nobody can point at it.
                    let is_highlight = |p: &Part| {
                        let Part::Element(e) = p else {
                            return false;
                        };
                        matches!(
                            &*e.name,
                            "highlight"
                                | "selection"
                                | "target-text"
                                | "spelling-error"
                                | "grammar-error"
                                // Nor at a column, which is only a place.
                                | "column"
                        )
                    };
                    if parts.last().is_some_and(is_highlight) {
                        return Err(Invalid);
                    }
                    // Nor is what passes between two views, but it may be asked
                    // whether it is alone.
                    if let Some(Part::Element(e)) = parts.last_mut() {
                        if e.is_of_views() {
                            let is_alone = matches!(self.peek(), Some(Token::Ident(n))
                                if n.eq_ignore_ascii_case("only-child"));
                            match &e.arg {
                                Some(arg) if is_alone && !arg.ends_with(ALONE) => {
                                    let arg = format!("{arg}{ALONE}").into();
                                    let name = e.name.clone();
                                    *e = Rc::new(PseudoElement {
                                        name,
                                        arg: Some(arg),
                                    });
                                    self.at += 1;
                                    continue;
                                }
                                _ => return Err(Invalid),
                            }
                        }
                    }
                    parts.push(self.pseudo_class(rules)?);
                }
                _ if from == 0 => return Err(Invalid),
                _ => break,
            }
        }
        let mut rest = self.toks.iter().skip(self.at).map(|t| &t.t);
        let next = rest.find(|t| **t != Token::White);
        let is_said_around = rules.logical && matches!(next, None | Some(Token::Comma));
        if implied && !is_said_around && self.names.default.is_some() {
            // Host and slot selectors are about elements of any namespace. A
            // host that is found in another way is no element of this tree,
            // and nothing of a namespace holds for it.
            let free = parts.iter().any(|p| {
                matches!(
                    p,
                    Part::Host(_) | Part::HostContext(_) | Part::Nest | Part::Slotted(_)
                )
            });
            if !free {
                parts.insert(0, Part::Any(ns));
                split.iter_mut().for_each(|s| s.0 += 1);
            }
        }
        Ok(parts)
    }
    fn attribute(&mut self) -> Parsed<AttrTest> {
        self.white();
        let ns = self.prefix()?.unwrap_or(NameSpace::None);
        let Some(Token::Ident(name)) = self.peek() else {
            return Err(Invalid);
        };
        self.at += 1;
        self.white();
        let mut test = AttrTest {
            ns,
            name: LocalName::from(&**name),
            lower: LocalName::from(name.to_ascii_lowercase()),
            op: AttrOp::Exists,
            value: Text::new(),
            any_case: None,
            html_any_case: any_case_in_html(&name.to_ascii_lowercase()),
        };
        let Some(t) = self.peek() else {
            return Ok(test);
        };
        test.op = match t {
            Token::Delim('=') => AttrOp::Equals,
            Token::Delim('~') => AttrOp::Word,
            Token::Delim('|') => AttrOp::Dash,
            Token::Delim('^') => AttrOp::Prefix,
            Token::Delim('$') => AttrOp::Suffix,
            Token::Delim('*') => AttrOp::Within,
            _ => return Err(Invalid),
        };
        self.at += 1;
        if test.op != AttrOp::Equals {
            if self.peek() != Some(&Token::Delim('=')) {
                return Err(Invalid);
            }
            self.at += 1;
        }
        self.white();
        test.value = match self.peek() {
            Some(Token::Ident(s) | Token::Str(s)) => Text::from(&**s),
            _ => return Err(Invalid),
        };
        self.at += 1;
        self.white();
        if let Some(Token::Ident(s)) = self.peek() {
            test.any_case = match &**s {
                "i" | "I" => Some(true),
                "s" | "S" => Some(false),
                _ => return Err(Invalid),
            };
            self.at += 1;
        }
        self.done()?;
        Ok(test)
    }

    fn element(
        &mut self,
        rules: &mut Rules,
        parts: &mut Vec<Part>,
        split: &mut Vec<(usize, Comb)>,
    ) -> Parsed<()> {
        if rules.no_elements {
            return Err(Invalid);
        }
        let after_element = rules.after_element;
        let (name, function) = match self.peek() {
            Some(Token::Ident(n)) => (n.to_ascii_lowercase(), false),
            Some(Token::Function(n)) => (n.to_ascii_lowercase(), true),
            _ => return Err(Invalid),
        };
        self.at += 1;
        if function && matches!(&*name, "slotted" | "part") {
            if rules.after_element || rules.after_part {
                return Err(Invalid);
            }
            let mut inner = self.inside()?;
            if name == "slotted" {
                let list = inner.list(Rules {
                    compound: true,
                    no_elements: true,
                    depth: rules.depth + 1,
                    ..Rules::default()
                })?;
                if list.all.len() != 1 {
                    return Err(Invalid);
                }
                split.push((parts.len(), Comb::Slotted));
                parts.push(Part::Slotted(Rc::new(list)));
                // Only `::before` and its like may follow, but no state other
                // than among choices, which are passed over if they are wrong.
                rules.after_element = true;
                if self.peek() == Some(&Token::Colon) && self.peek_at(1) != Some(&Token::Colon) {
                    let legacy = matches!(self.peek_at(1), Some(Token::Ident(n))
                        if matches!(&*n.to_ascii_lowercase(), "before" | "after" | "first-line" | "first-letter"));
                    let logical = matches!(self.peek_at(1), Some(Token::Function(n))
                        if matches!(&*n.to_ascii_lowercase(), "is" | "where"));
                    if !legacy && !logical {
                        return Err(Invalid);
                    }
                }
            } else {
                let mut names: Vec<Rc<str>> = Vec::new();
                inner.white();
                while let Some(Token::Ident(n)) = inner.peek() {
                    names.push((&**n).into());
                    inner.at += 1;
                    inner.white();
                }
                inner.done()?;
                if names.is_empty() {
                    return Err(Invalid);
                }
                split.push((parts.len(), Comb::Part));
                parts.push(Part::PartNames(names.into()));
                rules.after_part = true;
            }
            return Ok(());
        }
        let arg = if function {
            let mut inner = self.inside()?;
            inner.element_arg(&name)?
        } else {
            let known = matches!(
                &*name,
                "before"
                    | "after"
                    | "first-line"
                    | "first-letter"
                    | "marker"
                    | "placeholder"
                    | "selection"
                    | "backdrop"
                    | "file-selector-button"
                    | "cue"
                    | "cue-region"
                    | "target-text"
                    | "search-text"
                    | "spelling-error"
                    | "grammar-error"
                    | "details-content"
                    | "checkmark"
                    | "picker-icon"
                    | "view-transition"
                    | "scroll-marker"
                    | "scroll-marker-group"
                    | "column"
            ) || name.starts_with("-webkit-");
            if !known {
                return Err(Invalid);
            }
            None
        };
        // Each column of an element may have a mark that leads to it.
        if name == "scroll-marker" && !function {
            let is_column = |p: &Part| matches!(p, Part::Element(e) if &*e.name == "column");
            if parts.last().is_some_and(is_column) {
                parts.pop();
                parts.push(Part::Element(Rc::new(PseudoElement {
                    name: name.into(),
                    arg: Some("column".into()),
                })));
                rules.steers = true;
                return Ok(());
            }
        }
        // Only a marker can be in another generated box, and only in these. A
        // picker is a box like that of an element.
        let mut arg = arg;
        if after_element {
            let inside = parts.iter().rev().find_map(|p| match p {
                Part::Element(e) => Some(e.name.clone()),
                _ => None,
            });
            let good = match inside {
                Some(e) if &*e == "picker" => {
                    let inner = arg.as_deref().unwrap_or_default();
                    arg = Some(format!("{IN_PICKER}{inner}").into());
                    matches!(
                        &*name,
                        "before"
                            | "after"
                            | "first-line"
                            | "first-letter"
                            | "marker"
                            | "backdrop"
                            | "selection"
                            | "highlight"
                            | "target-text"
                            | "search-text"
                            | "spelling-error"
                            | "grammar-error"
                    )
                }
                Some(e) => matches!(&*e, "before" | "after") && name == "marker",
                None => true,
            };
            if !good {
                return Err(Invalid);
            }
        }
        // This one is an element like any other, only that no page made it.
        let is_whole = name == "details-content";
        parts.push(Part::Element(Rc::new(PseudoElement {
            name: name.into(),
            arg,
        })));
        rules.after_part = is_whole;
        rules.after_element = !is_whole;
        rules.steers = parts.last().is_some_and(Part::steers);
        Ok(())
    }
    /// What is in the parentheses of a pseudo-element.
    fn element_arg(&mut self, name: &str) -> Parsed<Option<Rc<str>>> {
        self.white();
        let out: Rc<str> = match name {
            "highlight" => match self.peek() {
                Some(Token::Ident(s)) => crate::token::ident(s).into(),
                Some(Token::Delim('*')) => {
                    self.at += 1;
                    self.done()?;
                    return Ok(None);
                }
                _ => return Err(Invalid),
            },
            "scroll-button" => match self.peek() {
                Some(Token::Delim('*')) => "*".into(),
                Some(Token::Ident(s)) => {
                    let side = s.to_ascii_lowercase();
                    let known = [
                        "up",
                        "down",
                        "left",
                        "right",
                        "block-start",
                        "block-end",
                        "inline-start",
                        "inline-end",
                    ];
                    match known.iter().find(|k| **k == side) {
                        Some(k) => (*k).into(),
                        None => return Err(Invalid),
                    }
                }
                _ => return Err(Invalid),
            },
            "picker" => match self.peek() {
                Some(t) if t.is_ident("select") => "select".into(),
                _ => return Err(Invalid),
            },
            "cue" | "cue-region" => {
                let list = self.list(Rules::default())?;
                return Ok(Some(list.to_string().into()));
            }
            "view-transition-group"
            | "view-transition-image-pair"
            | "view-transition-old"
            | "view-transition-new" => {
                let mut out = String::new();
                match self.peek() {
                    Some(Token::Delim('*')) => out.push('*'),
                    Some(Token::Ident(s)) => {
                        // These words mean something else in every property.
                        let kept = [
                            "default",
                            "inherit",
                            "initial",
                            "revert",
                            "revert-layer",
                            "unset",
                        ];
                        if kept.iter().any(|k| s.eq_ignore_ascii_case(k)) {
                            return Err(Invalid);
                        }
                        write_ident(&mut out, s);
                    }
                    Some(Token::Delim('.')) => {}
                    _ => return Err(Invalid),
                }
                if !out.is_empty() {
                    self.at += 1;
                }
                while self.peek() == Some(&Token::Delim('.')) {
                    let Some(Token::Ident(s)) = self.peek_at(1) else {
                        return Err(Invalid);
                    };
                    out.push('.');
                    write_ident(&mut out, s);
                    self.at += 2;
                }
                self.done()?;
                return Ok(Some(out.into()));
            }
            _ => return Err(Invalid),
        };
        self.at += 1;
        self.done()?;
        Ok(Some(out))
    }

    fn pseudo_class(&mut self, rules: Rules) -> Parsed<Part> {
        let steers = rules.steers;
        let t = self.peek().ok_or(Invalid)?;
        self.at += 1;
        match t {
            Token::Ident(n) => {
                let part = plain_pseudo(&n.to_ascii_lowercase()).ok_or(Invalid)?;
                let by_reader = matches!(
                    part,
                    Part::State(
                        State::Hover
                            | State::Active
                            | State::Focus
                            | State::FocusVisible
                            | State::FocusWithin,
                        _
                    )
                );
                let by_place = matches!(
                    part,
                    Part::FirstChild
                        | Part::LastChild
                        | Part::OnlyChild
                        | Part::FirstOfType
                        | Part::LastOfType
                        | Part::OnlyOfType
                        | Part::Empty
                        | Part::Root
                        | Part::Scope
                        | Part::Host(_)
                );
                // A button that scrolls can be off, and a mark that does can be
                // the one for what is seen.
                let of_its_own = matches!(
                    part,
                    Part::State(
                        State::Disabled
                            | State::Enabled
                            | State::TargetCurrent
                            | State::TargetBefore
                            | State::TargetAfter,
                        _
                    )
                );
                let fits = by_reader || (steers && of_its_own);
                if (rules.after_element && !fits) || (rules.after_part && by_place) {
                    return Err(Invalid);
                }
                Ok(part)
            }
            Token::Function(n) => {
                let name = n.to_ascii_lowercase();
                let mut inner = self.inside()?;
                inner.function(&name, rules)
            }
            _ => Err(Invalid),
        }
    }
    fn function(&mut self, name: &str, rules: Rules) -> Parsed<Part> {
        let deeper = Rules {
            relative: false,
            forgiving: false,
            no_elements: true,
            logical: matches!(name, "is" | "where" | "not" | "-webkit-any"),
            depth: rules.depth + 1,
            ..rules
        };
        // `:is()` and its like only pass on what may stand in this place.
        let logical = matches!(name, "is" | "where" | "not" | "-webkit-any");
        let anywhere = logical || (rules.after_part && matches!(name, "lang" | "dir" | "state"));
        if (rules.after_part || rules.after_element) && !anywhere {
            return Err(Invalid);
        }
        match name {
            "is" | "-webkit-any" => Ok(Part::Is(Rc::new(self.list(Rules {
                forgiving: true,
                ..deeper
            })?))),
            "where" => Ok(Part::Where(Rc::new(self.list(Rules {
                forgiving: true,
                ..deeper
            })?))),
            "not" => Ok(Part::Not(Rc::new(self.list(deeper)?))),
            "has" => {
                if rules.in_has {
                    return Err(Invalid);
                }
                let mut list = self.list(Rules {
                    relative: true,
                    in_has: true,
                    compound: false,
                    ..deeper
                })?;
                for s in &mut list.all {
                    if !matches!(s.parts.last(), Some(Part::Comb(_))) {
                        s.parts.push(Part::Comb(Comb::Descendant));
                    }
                    s.parts.push(Part::Anchor);
                }
                Ok(Part::Has(Rc::new(list)))
            }
            "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                let (a, b) = self.anplusb()?;
                let of_type = name.ends_with("type");
                let white = self.white();
                let mut of = None;
                if let Some(t) = self.peek() {
                    if of_type || !white || !t.is_ident("of") {
                        return Err(Invalid);
                    }
                    self.at += 1;
                    of = Some(Rc::new(self.list(Rules {
                        compound: false,
                        ..deeper
                    })?));
                }
                Ok(Part::Nth(Box::new(Nth {
                    a,
                    b,
                    last: name.contains("last"),
                    of_type,
                    of,
                })))
            }
            "host" | "host-context" | "has-slotted" => {
                let list = self.list(Rules {
                    compound: true,
                    ..deeper
                })?;
                if list.all.len() != 1 && name != "has-slotted" {
                    return Err(Invalid);
                }
                let list = Rc::new(list);
                Ok(match name {
                    "host" => Part::Host(Some(list)),
                    "host-context" => Part::HostContext(list),
                    _ => Part::HasSlotted(list),
                })
            }
            "lang" => {
                let mut all: Vec<Rc<str>> = Vec::new();
                loop {
                    self.white();
                    match self.peek() {
                        Some(Token::Ident(s) | Token::Str(s)) => all.push((&**s).into()),
                        _ => return Err(Invalid),
                    }
                    self.at += 1;
                    self.white();
                    match self.peek() {
                        Some(Token::Comma) => self.at += 1,
                        None => return Ok(Part::Lang(all.into())),
                        _ => return Err(Invalid),
                    }
                }
            }
            "dir" | "state" => {
                self.white();
                let Some(Token::Ident(s)) = self.peek() else {
                    return Err(Invalid);
                };
                self.at += 1;
                self.done()?;
                if name == "state" {
                    return Ok(Part::Custom((&**s).into()));
                }
                Ok(match &*s.to_ascii_lowercase() {
                    "ltr" => Part::Dir(false),
                    "rtl" => Part::Dir(true),
                    _ => Part::OddDir((&**s).into()),
                })
            }
            "heading" => {
                let mut all = Vec::new();
                loop {
                    self.white();
                    match self.peek() {
                        Some(Token::Number(n)) if n.int => all.push(n.value as i32),
                        _ => return Err(Invalid),
                    }
                    self.at += 1;
                    self.white();
                    match self.peek() {
                        Some(Token::Comma) => self.at += 1,
                        None => return Ok(Part::Heading(all.into())),
                        _ => return Err(Invalid),
                    }
                }
            }
            _ => Err(Invalid),
        }
    }

    /// The `an+b` of `:nth-child()`.
    fn anplusb(&mut self) -> Parsed<(i32, i32)> {
        self.white();
        let mut t = self.peek().ok_or(Invalid)?;
        self.at += 1;
        if *t == Token::Delim('+') {
            // Only before a name, as a number has its sign within.
            t = self.peek().ok_or(Invalid)?;
            self.at += 1;
            if !matches!(t, Token::Ident(s) if s.starts_with(['n', 'N'])) {
                return Err(Invalid);
            }
        }
        let (a, rest) = match t {
            Token::Number(n) if n.int => return Ok((0, n.value as i32)),
            Token::Ident(s) if s.eq_ignore_ascii_case("odd") => return Ok((2, 1)),
            Token::Ident(s) if s.eq_ignore_ascii_case("even") => return Ok((2, 0)),
            Token::Ident(s) => match s.strip_prefix('-') {
                Some(rest) => (-1, rest.to_ascii_lowercase()),
                None => (1, s.to_ascii_lowercase()),
            },
            Token::Dimension(n, unit) if n.int => (n.value as i32, unit.to_ascii_lowercase()),
            _ => return Err(Invalid),
        };
        let rest = rest.strip_prefix('n').ok_or(Invalid)?;
        if let Some(digits) = rest.strip_prefix('-').filter(|d| !d.is_empty()) {
            if !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(Invalid);
            }
            let n: f64 = digits.parse().unwrap_or(0.0);
            return Ok((a, -n as i32));
        }
        let unsigned = |n: &Num| n.int && !n.signed;
        if rest == "-" {
            self.white();
            let Some(Token::Number(n)) = self.peek() else {
                return Err(Invalid);
            };
            if !unsigned(n) {
                return Err(Invalid);
            }
            self.at += 1;
            return Ok((a, -n.value as i32));
        }
        if !rest.is_empty() {
            return Err(Invalid);
        }
        let back = self.at;
        self.white();
        match self.peek() {
            Some(Token::Number(n)) if n.int && n.signed => {
                self.at += 1;
                Ok((a, n.value as i32))
            }
            Some(Token::Delim(c @ ('+' | '-'))) => {
                self.at += 1;
                self.white();
                let Some(Token::Number(n)) = self.peek() else {
                    return Err(Invalid);
                };
                if !unsigned(n) {
                    return Err(Invalid);
                }
                self.at += 1;
                let b = if *c == '-' { -n.value } else { n.value };
                Ok((a, b as i32))
            }
            _ => {
                self.at = back;
                Ok((a, 0))
            }
        }
    }
}

/// Where the bracket opened before `from` is closed: its place, or the end. A
/// closing bracket of another kind, or a token that is broken, is a mistake.
fn matching(toks: &[Tok], from: usize) -> Option<usize> {
    let mut open = Vec::new();
    for (i, t) in toks.iter().enumerate().skip(from) {
        if let Some(c) = t.t.closer() {
            open.push(c);
            continue;
        }
        match t.t {
            Token::Close(c) => match open.pop() {
                Some(o) if o == c => {}
                Some(_) => return None,
                None => return Some(i),
            },
            Token::BadStr | Token::BadUrl => return None,
            _ => {}
        }
    }
    Some(toks.len())
}
/// Commas outside every bracket.
fn commas(toks: &[Tok]) -> Vec<usize> {
    let mut depth = 0;
    let mut out = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        match &t.t {
            Token::Comma if depth == 0 => out.push(i),
            Token::Close(_) => depth -= 1,
            t if t.closer().is_some() => depth += 1,
            _ => {}
        }
    }
    out
}

/// The attributes whose values HTML compares without regard to case.
fn any_case_in_html(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "accept",
        "accept-charset",
        "align",
        "alink",
        "axis",
        "bgcolor",
        "charset",
        "checked",
        "clear",
        "codetype",
        "color",
        "compact",
        "declare",
        "defer",
        "dir",
        "direction",
        "disabled",
        "enctype",
        "face",
        "frame",
        "hreflang",
        "http-equiv",
        "lang",
        "language",
        "link",
        "media",
        "method",
        "multiple",
        "nohref",
        "noresize",
        "noshade",
        "nowrap",
        "readonly",
        "rel",
        "rev",
        "rules",
        "scope",
        "scrolling",
        "selected",
        "shape",
        "target",
        "text",
        "type",
        "valign",
        "valuetype",
        "vlink",
    ];
    NAMES.binary_search(&name).is_ok()
}

fn plain_pseudo(name: &str) -> Option<Part> {
    const STATES: &[(&str, State)] = &[
        ("active", State::Active),
        ("autofill", State::Autofill),
        ("-webkit-autofill", State::Autofill),
        ("buffering", State::Buffering),
        ("checked", State::Checked),
        ("default", State::Default),
        ("disabled", State::Disabled),
        ("enabled", State::Enabled),
        ("focus", State::Focus),
        ("focus-visible", State::FocusVisible),
        ("focus-within", State::FocusWithin),
        ("fullscreen", State::Fullscreen),
        ("-webkit-full-screen", State::Fullscreen),
        ("has-slotted", State::HasSlotted),
        ("hover", State::Hover),
        ("indeterminate", State::Indeterminate),
        ("in-range", State::InRange),
        ("invalid", State::Invalid),
        ("modal", State::Modal),
        ("muted", State::Muted),
        ("open", State::Open),
        ("optional", State::Optional),
        ("out-of-range", State::OutOfRange),
        ("paused", State::Paused),
        ("picture-in-picture", State::PictureInPicture),
        ("placeholder-shown", State::PlaceholderShown),
        ("playing", State::Playing),
        ("popover-open", State::PopoverOpen),
        ("read-only", State::ReadOnly),
        ("read-write", State::ReadWrite),
        ("required", State::Required),
        ("seeking", State::Seeking),
        ("stalled", State::Stalled),
        ("target", State::Target),
        ("target-after", State::TargetAfter),
        ("target-before", State::TargetBefore),
        ("target-current", State::TargetCurrent),
        ("user-invalid", State::UserInvalid),
        ("user-valid", State::UserValid),
        ("valid", State::Valid),
        ("volume-locked", State::VolumeLocked),
    ];
    const NEVER: &[&str] = &[
        "active-view-transition",
        "blank",
        "current",
        "future",
        "local-link",
        "past",
        "target-within",
        "xr-overlay",
    ];
    Some(match name {
        "first-child" => Part::FirstChild,
        "last-child" => Part::LastChild,
        "only-child" => Part::OnlyChild,
        "first-of-type" => Part::FirstOfType,
        "last-of-type" => Part::LastOfType,
        "only-of-type" => Part::OnlyOfType,
        "empty" => Part::Empty,
        "root" => Part::Root,
        "scope" => Part::Scope,
        "host" => Part::Host(None),
        "defined" => Part::Defined,
        "link" => Part::Link("link"),
        "any-link" => Part::Link("any-link"),
        "-webkit-any-link" => Part::Link("-webkit-any-link"),
        "visited" => Part::Visited,
        "heading" => Part::Heading(Rc::new([])),
        _ => {
            if let Some((name, s)) = STATES.iter().find(|s| s.0 == name) {
                return Some(Part::State(*s, name));
            }
            return NEVER.iter().find(|n| **n == name).map(|n| Part::Never(n));
        }
    })
}

// ---- Writing ----

fn write_ns(out: &mut String, ns: &NameSpace, default: Option<&Namespace>) {
    match ns {
        // The one that goes without saying is not said.
        NameSpace::Named(prefix, ns) if !prefix.is_empty() && default != Some(ns) => {
            write_ident(out, prefix);
            out.push('|');
        }
        NameSpace::Any if default.is_some() => out.push_str("*|"),
        NameSpace::None => out.push('|'),
        _ => {}
    }
}
impl std::fmt::Display for SelectorList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.write(None))
    }
}
impl SelectorList {
    /// As the CSS object model writes it. With a default namespace, `*|` says
    /// something and is kept.
    pub fn write(&self, default: Option<&Namespace>) -> String {
        let mut out = String::new();
        for (i, s) in self.all.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            s.write(&mut out, default);
        }
        out
    }
}
impl Selector {
    fn write(&self, out: &mut String, default: Option<&Namespace>) {
        if let Some(s) = &self.invalid {
            out.push_str(s);
            return;
        }
        let mut compounds = self.parts.split(|p| matches!(p, Part::Comb(_))).rev();
        let combs = self.parts.iter().rev().filter_map(|p| match p {
            Part::Comb(c) => Some(*c),
            _ => None,
        });
        let relative = matches!(self.parts.last(), Some(Part::Anchor));
        if let Some(first) = compounds.next() {
            write_compound(out, first, default);
        }
        for (i, (c, parts)) in combs.zip(compounds).enumerate() {
            out.push_str(match c {
                Comb::Descendant if relative && i == 0 => "",
                Comb::Child if relative && i == 0 => "> ",
                Comb::Next if relative && i == 0 => "+ ",
                Comb::Later if relative && i == 0 => "~ ",
                Comb::Descendant => " ",
                Comb::Child => " > ",
                Comb::Next => " + ",
                Comb::Later => " ~ ",
                Comb::Slotted | Comb::Part => "",
            });
            write_compound(out, parts, default);
        }
    }
}
fn write_compound(out: &mut String, parts: &[Part], default: Option<&Namespace>) {
    // `*` in front of something else goes without saying, unless it names a
    // namespace.
    let hidden = |p: &Part| match p {
        Part::Any(NameSpace::Unsaid) => true,
        Part::Any(NameSpace::Any) => default.is_none(),
        Part::Any(NameSpace::Named(p, ns)) => p.is_empty() || default == Some(ns),
        _ => false,
    };
    let parts = match parts {
        [first, second, ..] if hidden(first) && !matches!(second, Part::Element(_)) => &parts[1..],
        [first, _, ..] if hidden(first) => &parts[1..],
        _ => parts,
    };
    for p in parts {
        write_part(out, p, default);
    }
}
fn write_part(out: &mut String, p: &Part, default: Option<&Namespace>) {
    let mut call = |name: &str, l: &SelectorList| {
        let _ = write!(out, "{name}({})", l.write(default));
    };
    match p {
        Part::Is(l) => return call(":is", l),
        Part::Where(l) => return call(":where", l),
        Part::Not(l) => return call(":not", l),
        Part::Has(l) => return call(":has", l),
        Part::Host(Some(l)) => return call(":host", l),
        Part::HostContext(l) => return call(":host-context", l),
        Part::HasSlotted(l) => return call(":has-slotted", l),
        Part::Slotted(l) => return call("::slotted", l),
        _ => {}
    }
    match p {
        Part::Any(ns) => {
            write_ns(out, ns, default);
            out.push('*');
        }
        Part::Type { ns, name, .. } => {
            write_ns(out, ns, default);
            write_ident(out, name);
        }
        Part::Id(s) => {
            out.push('#');
            write_ident(out, &s.to_str());
        }
        Part::Class(s) => {
            out.push('.');
            write_ident(out, &s.to_str());
        }
        Part::ClassPrefix(s) => {
            out.push('.');
            write_name(out, &s.to_str());
            out.push('*');
        }
        Part::Attr(a) => {
            out.push('[');
            if a.ns != NameSpace::None {
                write_ns(out, &a.ns, Some(&ns!()));
            }
            write_ident(out, &a.name);
            out.push_str(match a.op {
                AttrOp::Exists => "",
                AttrOp::Equals => "=",
                AttrOp::Word => "~=",
                AttrOp::Dash => "|=",
                AttrOp::Prefix => "^=",
                AttrOp::Suffix => "$=",
                AttrOp::Within => "*=",
            });
            if a.op != AttrOp::Exists {
                write_string(out, &a.value.to_str());
            }
            out.push_str(match a.any_case {
                Some(true) => " i]",
                Some(false) => " s]",
                None => "]",
            });
        }
        Part::Nest => out.push('&'),
        Part::Nth(n) => {
            out.push_str(match (n.last, n.of_type) {
                (false, false) => ":nth-child(",
                (true, false) => ":nth-last-child(",
                (false, true) => ":nth-of-type(",
                (true, true) => ":nth-last-of-type(",
            });
            let _ = match (n.a, n.b) {
                (0, b) => write!(out, "{b}"),
                (a, b) => {
                    let _ = match a {
                        1 => write!(out, "n"),
                        -1 => write!(out, "-n"),
                        a => write!(out, "{a}n"),
                    };
                    match b {
                        0 => Ok(()),
                        b => write!(out, "{b:+}"),
                    }
                }
            };
            if let Some(l) = &n.of {
                let _ = write!(out, " of {}", l.write(default));
            }
            out.push(')');
        }
        Part::FirstChild => out.push_str(":first-child"),
        Part::LastChild => out.push_str(":last-child"),
        Part::OnlyChild => out.push_str(":only-child"),
        Part::FirstOfType => out.push_str(":first-of-type"),
        Part::LastOfType => out.push_str(":last-of-type"),
        Part::OnlyOfType => out.push_str(":only-of-type"),
        Part::Empty => out.push_str(":empty"),
        Part::Root => out.push_str(":root"),
        Part::Scope => out.push_str(":scope"),
        Part::Host(None) => out.push_str(":host"),
        Part::Defined => out.push_str(":defined"),
        Part::Visited => out.push_str(":visited"),
        Part::Link(n) | Part::State(_, n) | Part::Never(n) => {
            out.push(':');
            out.push_str(n);
        }
        Part::Lang(all) => {
            out.push_str(":lang(");
            for (i, s) in all.iter().enumerate() {
                out.push_str(if i > 0 { ", " } else { "" });
                if s.is_empty() || s.starts_with('*') {
                    write_string(out, s);
                } else {
                    write_ident(out, s);
                }
            }
            out.push(')');
        }
        Part::Dir(rtl) => out.push_str(if *rtl { ":dir(rtl)" } else { ":dir(ltr)" }),
        Part::OddDir(s) => {
            out.push_str(":dir(");
            write_ident(out, s);
            out.push(')');
        }
        Part::Heading(all) => {
            out.push_str(":heading");
            if !all.is_empty() {
                let all: Vec<String> = all.iter().map(i32::to_string).collect();
                let _ = write!(out, "({})", all.join(", "));
            }
        }
        Part::Custom(s) => {
            out.push_str(":state(");
            write_ident(out, s);
            out.push(')');
        }
        Part::PartNames(all) => {
            out.push_str("::part(");
            for (i, s) in all.iter().enumerate() {
                out.push_str(if i > 0 { " " } else { "" });
                write_ident(out, s);
            }
            out.push(')');
        }
        Part::Element(e) => {
            let _ = write!(out, "{e}");
        }
        _ => {}
    }
}

// ---- Matching ----

/// What asking whether a shadow host matches can give, seen from inside its
/// tree: there it has no name, class or place, and a selector about those is
/// neither true of it nor false.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Host {
    Yes,
    No,
    Never,
}

/// Keeps answers about elements that hang on more than their names, so that
/// after a change they can be asked for again and compared. A question is a
/// number, see [`Part::question`]; the lowest bit is set for one that was
/// asked of a host from within its tree.
pub trait Memory {
    fn known(&self, n: NodeId, question: usize) -> Option<bool>;
    fn keep(&self, n: NodeId, question: usize, yes: bool);
}
/// Numbers of the questions that are the same wherever they are written. All
/// others go by where the part is in memory.
pub const FIXED: usize = 256;
impl Part {
    /// The number of a question whose answer names, classes and other
    /// attributes alone do not give.
    pub fn question(&self) -> Option<usize> {
        fn at<T: ?Sized>(p: *const T) -> usize {
            p.cast::<u8>() as usize
        }
        Some(match self {
            Part::FirstChild => 2,
            Part::LastChild => 4,
            Part::OnlyChild => 6,
            Part::FirstOfType => 8,
            Part::LastOfType => 10,
            Part::OnlyOfType => 12,
            Part::Empty => 14,
            Part::Defined => 16,
            Part::Dir(rtl) => 18 + 2 * usize::from(*rtl),
            Part::State(s, _) => 64 + 2 * *s as usize,
            Part::Nth(n) => at(&**n),
            Part::Has(l) | Part::HasSlotted(l) => at(Rc::as_ptr(l)),
            Part::Lang(l) => at(Rc::as_ptr(l)),
            Part::Heading(l) => at(Rc::as_ptr(l)),
            Part::Custom(name) => at(Rc::as_ptr(name)),
            _ => return None,
        })
    }
}

/// Whether the same tree may answer this otherwise the next time, or to
/// somebody else.
fn is_unsteady(p: &Part) -> bool {
    !matches!(
        p,
        Part::Comb(_)
            | Part::Any(_)
            | Part::Type { .. }
            | Part::Id(_)
            | Part::Class(_)
            | Part::ClassPrefix(_)
            | Part::Attr(_)
            | Part::Is(_)
            | Part::Where(_)
            | Part::Not(_)
    )
}

/// Matches selectors against a tree that does not change meanwhile.
pub struct Matcher<'a> {
    pub dom: &'a Dom,
    states: &'a dyn States,
    /// What `:scope` is.
    pub scope: Option<NodeId>,
    /// The host of the shadow tree the selector was written in.
    pub host: Option<NodeId>,
    /// Pseudo-elements and what is in other trees are out of the question.
    query: bool,
    html: bool,
    quirks: bool,
    anchor: Option<NodeId>,
    pub memory: Option<&'a dyn Memory>,
    /// Places among siblings, by what is counted and the element. Only long
    /// rows get here.
    places: RefCell<Places>,
    has: RefCell<HashMap<(usize, NodeId), bool>>,
    /// The elements last asked for a class, each with the marks of its words.
    words: Words,
}
/// An element with the marks of its words, or none where it has too many.
type Marked = (NodeId, Option<u128>);
/// What is known of the classes of the last few elements.
#[derive(Default)]
struct Words {
    marks: [Cell<Option<Marked>>; 4],
    /// All classes of one that has a great many, in small letters if their
    /// size does not count.
    long: RefCell<Option<(NodeId, HashSet<Text>)>>,
}
/// Of a class attribute with more letters than this, the words are kept.
const LONG: usize = 2048;
/// One bit for a word, by how long it is and how it begins and ends.
fn mark(w: &[u8]) -> u128 {
    let (first, last) = (w[0], w[w.len() - 1]);
    let sum = usize::from(first) * 37 + usize::from(last) * 11 + w.len() * 5;
    1 << (sum & 127)
}

/// Rows of siblings up to this length are counted afresh each time.
const SHORT: usize = 8;

impl<'a> Matcher<'a> {
    /// For `querySelector` and its like, asked of `scope`.
    pub fn query(dom: &'a Dom, states: &'a dyn States, scope: NodeId) -> Matcher<'a> {
        let mut m = Matcher::styles(dom, states, scope);
        m.query = true;
        m.scope = Some(scope);
        if dom.shadows {
            m.host = dom.shadow(dom.root(scope)).map(|s| s.host);
        }
        m
    }
    /// For the rules of a style sheet, in the document of `n`.
    pub fn styles(dom: &'a Dom, states: &'a dyn States, n: NodeId) -> Matcher<'a> {
        let doc = dom.document(dom.node(n).doc);
        Matcher {
            dom,
            states,
            scope: None,
            host: None,
            query: false,
            html: doc.is_some_and(|d| d.html),
            quirks: doc.is_some_and(|d| d.quirks == Quirks::Quirks),
            anchor: None,
            memory: None,
            places: RefCell::default(),
            words: Words::default(),
            has: RefCell::default(),
        }
    }
    fn has_class(&self, n: NodeId, class: &Text, word: &Text) -> bool {
        if class.len() < LONG {
            return self.may_have(n, class, word) && has_word(class, word, self.quirks);
        }
        let plain = |w: Text| if self.quirks { w.to_ascii_lower() } else { w };
        let mut long = self.words.long.borrow_mut();
        if long.as_ref().is_none_or(|l| l.0 != n) {
            *long = Some((n, class.words().into_iter().map(plain).collect()));
        }
        long.as_ref().is_some_and(|(_, words)| {
            if self.quirks {
                words.contains(&word.to_ascii_lower())
            } else {
                words.contains(word)
            }
        })
    }
    /// Whether a word may be in the class of an element. Pages with hundreds of
    /// rules for each element ask the same long list again and again, and most
    /// words are not in it. A search through the tree asks each element once,
    /// so marks are made only for one that is asked again.
    fn may_have(&self, n: NodeId, class: &Text, word: &Text) -> bool {
        let (Text::Latin1(all), Text::Latin1(w), false) = (class, word, self.quirks) else {
            return true;
        };
        if w.is_empty() || all.len() < 2 * w.len() {
            return true;
        }
        let at = &self.words.marks[n.raw() as usize % self.words.marks.len()];
        let marks = match at.get() {
            Some((of, Some(marks))) if of == n => marks,
            Some((of, None)) if of == n => {
                let words = all.split(|&b| is_space(b.into()));
                let marks = words.filter(|w| !w.is_empty()).fold(0, |m, w| m | mark(w));
                at.set(Some((n, Some(marks))));
                marks
            }
            _ => {
                at.set(Some((n, None)));
                return true;
            }
        };
        marks & mark(w) != 0
    }
    fn with_anchor(&self, n: NodeId) -> Matcher<'a> {
        Matcher {
            anchor: Some(n),
            // What is asked in here is part of a greater question.
            memory: None,
            places: RefCell::default(),
            words: Words::default(),
            has: RefCell::default(),
            ..*self
        }
    }
    /// Answers a part that has a question again, as it was asked then: of a
    /// host from within its tree or not.
    pub fn ask(&self, p: &Part, n: NodeId, as_host: bool) -> bool {
        match p {
            Part::Has(l) if as_host => {
                let within = Matcher {
                    host: Some(n),
                    memory: None,
                    places: RefCell::default(),
                    words: Words::default(),
                    has: RefCell::default(),
                    ..*self
                };
                within.has(l, n)
            }
            _ => self.look(p, n),
        }
    }
    fn remembered(&self, question: usize, n: NodeId, look: impl FnOnce() -> bool) -> bool {
        let Some(m) = self.memory else { return look() };
        m.known(n, question).unwrap_or_else(|| {
            let yes = look();
            m.keep(n, question, yes);
            yes
        })
    }

    pub fn matches(&self, list: &SelectorList, n: NodeId) -> bool {
        list.all.iter().any(|s| self.matches_one(s, n))
    }
    pub fn matches_one(&self, s: &Selector, n: NodeId) -> bool {
        self.matches_indexed(s, n, None)
    }

    /// Like `matches_one`, with the exact Latin-1 class word of `n` used to
    /// find this selector. The index key alone is not proof of a match.
    /// Skip only that first test, preserving the rest of the compound and
    /// all combinators. A host needs the whole compound.
    pub fn matches_indexed(&self, s: &Selector, n: NodeId, word: Option<&[u8]>) -> bool {
        if s.is_invalid() || (self.query && s.element().is_some()) {
            return false;
        }
        if let (Some(w), [Part::Class(Text::Latin1(name)), rest @ ..]) = (word, &s.parts[..]) {
            if self.host != Some(n) && w == name.as_slice() {
                return rest.is_empty() || self.run(rest, n);
            }
        }
        self.run(&s.parts, n)
    }
    /// The element further out, stepping from a shadow tree to its host when
    /// the rule was written in there.
    fn up(&self, n: NodeId) -> Option<NodeId> {
        // Nothing outside the host is to be seen from within its tree.
        if self.host == Some(n) {
            return None;
        }
        let p = self.dom.parent(n)?;
        if self.dom.is_element(p) {
            return Some(p);
        }
        if let (Some(h), Some(s)) = (self.host, self.dom.shadow(p)) {
            if s.host == h {
                return Some(h);
            }
        }
        None
    }
    fn before(&self, n: NodeId) -> Option<NodeId> {
        if self.host == Some(n) {
            return None;
        }
        std::iter::successors(self.dom.prev(n), |&p| self.dom.prev(p))
            .find(|&p| self.dom.is_element(p))
    }
    fn after(&self, n: NodeId) -> Option<NodeId> {
        if self.host == Some(n) {
            return None;
        }
        std::iter::successors(self.dom.next(n), |&p| self.dom.next(p))
            .find(|&p| self.dom.is_element(p))
    }

    /// Two places to go back to are enough. Going further out for an ancestor
    /// or a sibling only ever leaves less to choose from for what is left of
    /// it, so when that finds nothing the search is over.
    fn run(&self, parts: &[Part], start: NodeId) -> bool {
        let mut n = start;
        let mut at = 0;
        let mut outer: Option<(NodeId, usize)> = None;
        let mut sibling: Option<(NodeId, usize)> = None;
        loop {
            let mut end = at;
            let fits = if self.host == Some(n) || !self.dom.is_element(n) {
                let len = parts[at..].iter().position(|p| matches!(p, Part::Comb(_)));
                end = len.map_or(parts.len(), |i| at + i);
                self.compound(&parts[at..end], n)
            } else {
                // Most end at the first part, so where the compound ends is
                // found on the way and not beforehand.
                loop {
                    match parts.get(end) {
                        None | Some(Part::Comb(_)) => break true,
                        // What follows is for whoever knows of that one.
                        Some(p) if p.steers() && !self.query => {
                            let rest = parts[end..].iter();
                            let len = rest.take_while(|p| !matches!(p, Part::Comb(_)));
                            end += len.count();
                            break true;
                        }
                        Some(p) if !self.part(p, n) => break false,
                        Some(_) => end += 1,
                    }
                }
            };
            let mut next = None;
            if fits {
                let Some(Part::Comb(c)) = parts.get(end) else {
                    return true;
                };
                next = match c {
                    Comb::Descendant | Comb::Child => self.up(n),
                    Comb::Next | Comb::Later => self.before(n),
                    Comb::Slotted if self.query => None,
                    Comb::Slotted => self.slot_of(n),
                    Comb::Part if self.query => None,
                    Comb::Part => self.as_part(n).map(|p| p.0),
                };
                at = end + 1;
                match c {
                    Comb::Descendant => {
                        outer = next.map(|n| (n, at));
                        sibling = None;
                    }
                    Comb::Later => sibling = next.map(|n| (n, at)),
                    Comb::Next => {}
                    _ => sibling = None,
                }
            }
            n = match next {
                Some(n) => n,
                None => {
                    if let Some((s, i)) = sibling {
                        at = i;
                        match self.before(s) {
                            Some(p) => {
                                sibling = Some((p, i));
                                n = p;
                                continue;
                            }
                            None => sibling = None,
                        }
                    }
                    let Some((o, i)) = outer else { return false };
                    let Some(p) = self.up(o) else { return false };
                    outer = Some((p, i));
                    at = i;
                    p
                }
            };
        }
    }
    /// The host in the tree the rule was written in that an element is a part
    /// of, or the host of that tree, and what the part is called there. Hosts
    /// in between pass on those that they name in `exportparts`.
    fn as_part(&self, n: NodeId) -> Option<(NodeId, Vec<Text>)> {
        let mut names = self.dom.attr(n, &LocalName::from("part"))?.words();
        let host_of = |n: NodeId| self.dom.shadow(self.dom.root(n)).map(|s| s.host);
        let mut at = host_of(n)?;
        for _ in 0..64 {
            let outer = host_of(at);
            if self.host == Some(at) || self.host == outer {
                return Some((at, names));
            }
            let passed = self.dom.attr(at, &LocalName::from("exportparts"))?.to_str();
            let mut there = Vec::new();
            for one in passed.split(',') {
                let mut sides = one.split(':').map(str::trim);
                let (Some(inner), outer, None) = (sides.next(), sides.next(), sides.next()) else {
                    continue;
                };
                if !inner.is_empty() && names.iter().any(|w| w.eq_str(inner)) {
                    there.push(Text::from(outer.unwrap_or(inner)));
                }
            }
            if there.is_empty() {
                return None;
            }
            names = there;
            at = outer?;
        }
        None
    }
    /// The slot of the tree the rule was written in that this lands in,
    /// through slots of trees further in.
    fn slot_of(&self, n: NodeId) -> Option<NodeId> {
        let host = self.host?;
        let mut at = n;
        for _ in 0..64 {
            at = self.dom.assigned_slot(at)?;
            if self
                .dom
                .shadow(self.dom.root(at))
                .is_some_and(|s| s.host == host)
            {
                return Some(at);
            }
        }
        None
    }

    fn compound(&self, parts: &[Part], n: NodeId) -> bool {
        if self.host == Some(n) {
            return self.host_compound(parts, n) == Host::Yes;
        }
        let own = parts.iter().position(Part::steers).filter(|_| !self.query);
        let parts = &parts[..own.unwrap_or(parts.len())];
        self.dom.is_element(n) && parts.iter().all(|p| self.part(p, n))
    }
    fn host_compound(&self, parts: &[Part], n: NodeId) -> Host {
        let mut out = Host::Never;
        let mut has = Vec::new();
        let mut element = false;
        for p in parts {
            let r = match p {
                Part::Host(None) => Host::Yes,
                Part::Host(Some(l)) => {
                    let outside = Matcher {
                        host: None,
                        places: RefCell::default(),
                        words: Words::default(),
                        has: RefCell::default(),
                        ..*self
                    };
                    if outside.matches(l, n) {
                        Host::Yes
                    } else {
                        Host::No
                    }
                }
                Part::HostContext(l) => {
                    let outside = Matcher {
                        host: None,
                        places: RefCell::default(),
                        words: Words::default(),
                        has: RefCell::default(),
                        ..*self
                    };
                    let mut at = Some(n);
                    let mut found = Host::No;
                    while let Some(a) = at {
                        if self.dom.is_element(a) && outside.matches(l, a) {
                            found = Host::Yes;
                            break;
                        }
                        at = self.dom.composed_parent(a);
                    }
                    found
                }
                Part::Is(l) | Part::Where(l) => self.host_list(l, n),
                Part::Not(l) => match self.host_list(l, n) {
                    Host::Yes => Host::No,
                    Host::No => Host::Yes,
                    Host::Never => Host::Never,
                },
                Part::Has(l) => {
                    has.push(l);
                    continue;
                }
                // What follows is for whoever knows of that one.
                p if p.steers() => break,
                Part::Element(_) => {
                    element = true;
                    continue;
                }
                Part::Scope if self.scope == Some(n) => Host::Yes,
                Part::Anchor if self.anchor == Some(n) => Host::Yes,
                // After a pseudo-element it is about that one.
                Part::State(..) if element => Host::No,
                _ => Host::Never,
            };
            match (r, out) {
                (Host::Never, _) => return Host::Never,
                (Host::No, _) | (_, Host::No) => out = Host::No,
                _ => out = Host::Yes,
            }
        }
        let mut has = has.into_iter();
        let question = |l: &Rc<SelectorList>| Rc::as_ptr(l) as usize | 1;
        if out == Host::Yes && !has.all(|l| self.remembered(question(l), n, || self.has(l, n))) {
            return Host::No;
        }
        out
    }
    fn host_list(&self, l: &SelectorList, n: NodeId) -> Host {
        let mut out = Host::Never;
        for s in &l.all {
            if s.is_invalid() {
                continue;
            }
            match self.host_compound(s.subject(), n) {
                // Nothing in this tree is outside the host.
                Host::Yes if s.subject().len() == s.parts.len() => return Host::Yes,
                Host::Never => {}
                _ => out = Host::No,
            }
        }
        out
    }

    fn in_ns(&self, ns: &NameSpace, n: NodeId) -> bool {
        match ns {
            NameSpace::Unsaid | NameSpace::Any => true,
            NameSpace::None => self.dom.element(n).is_some_and(|e| e.name.ns.is_empty()),
            NameSpace::Named(_, ns) => self.dom.element(n).is_some_and(|e| e.name.ns == *ns),
        }
    }
    fn part(&self, p: &Part, n: NodeId) -> bool {
        if let Some(memory) = self.memory {
            if let Some(q) = p.question() {
                if let Part::State(state, _) = p {
                    // Never put impossible states into the list revisited on
                    // each change to the document. Always ask once, since a
                    // host may supply the initial state itself.
                    return memory.known(n, q).unwrap_or_else(|| {
                        let yes = self.look(p, n);
                        if yes || self.states.can_enter(self.dom, n, *state) {
                            memory.keep(n, q, yes);
                        }
                        yes
                    });
                }
                return self.remembered(q, n, || self.look(p, n));
            }
        }
        self.look(p, n)
    }
    fn look(&self, p: &Part, n: NodeId) -> bool {
        let dom = self.dom;
        let Some(e) = dom.element(n) else {
            return false;
        };
        match p {
            Part::Any(ns) => self.in_ns(ns, n),
            Part::Type { ns, name, lower } => {
                let want = if self.html && e.name.ns == ns!(html) {
                    lower
                } else {
                    name
                };
                e.name.local == *want && self.in_ns(ns, n)
            }
            Part::Id(id) => dom.attr(n, &local_name!("id")).is_some_and(|v| {
                v == id || (self.quirks && v.to_ascii_lower() == id.to_ascii_lower())
            }),
            Part::Class(c) => {
                let class = dom.attr(n, &local_name!("class"));
                class.is_some_and(|v| self.has_class(n, v, c))
            }
            Part::ClassPrefix(c) => dom.attr(n, &local_name!("class")).is_some_and(|v| {
                v.words().iter().any(|w| {
                    w.len() >= c.len() && {
                        let start = w.slice(0, c.len());
                        start == *c || (self.quirks && start.to_ascii_lower() == c.to_ascii_lower())
                    }
                })
            }),
            Part::Attr(a) => self.attribute(a, n),
            // Where nothing is around it, it is what is asked.
            Part::Nest => self.query && self.scope == Some(n),
            Part::Is(l) | Part::Where(l) => self.matches(l, n),
            Part::Not(l) => !self.matches(l, n),
            Part::Has(l) => self.has(l, n),
            Part::Anchor => self.anchor == Some(n),
            Part::Nth(nth) => nth.takes(self.place(nth, n)),
            Part::FirstChild => self.before(n).is_none(),
            Part::LastChild => self.after(n).is_none(),
            Part::OnlyChild => self.before(n).is_none() && self.after(n).is_none(),
            Part::FirstOfType => !self.has_same(n, false),
            Part::LastOfType => !self.has_same(n, true),
            Part::OnlyOfType => !self.has_same(n, false) && !self.has_same(n, true),
            Part::Empty => dom.children(n).all(|c| match &dom.node(c).data {
                Data::Text(t) | Data::CData(t) => t.is_empty(),
                Data::Element(_) => false,
                _ => true,
            }),
            Part::Root => dom.parent(n).is_some_and(|p| dom.document(p).is_some()),
            Part::Scope => match self.scope {
                Some(s) if dom.document(s).is_none() => s == n,
                _ => dom.parent(n).is_some_and(|p| dom.document(p).is_some()),
            },
            Part::Host(_) | Part::HostContext(_) => false,
            Part::HasSlotted(l) => {
                dom.is_html(n, &local_name!("slot"))
                    && self.slotted_in(n).any(|x| self.matches(l, x))
            }
            Part::Defined => matches!(e.custom, CustomState::None | CustomState::Custom),
            Part::Link(_) => {
                (e.name.ns == ns!(html)
                    && matches!(e.name.local, local_name!("a") | local_name!("area"))
                    && dom.has_attr(n, &local_name!("href")))
                    || (e.name.ns == ns!(svg)
                        && e.name.local == local_name!("a")
                        && e.attrs.iter().any(|a| a.name.local == local_name!("href")))
                    || (e.name.ns == ns!(mathml)
                        && e.name.local == local_name!("a")
                        && dom.has_attr(n, &local_name!("href")))
            }
            Part::Visited | Part::Never(_) | Part::OddDir(_) | Part::Comb(_) => false,
            Part::Lang(ranges) => self.language(ranges, n),
            Part::Dir(rtl) => self.states.right_to_left(dom, n) == *rtl,
            Part::Heading(levels) => {
                let level = heading_level(dom, n).map(|l| (l + heading_offset(dom, n)).min(9));
                level.is_some_and(|l| levels.is_empty() || levels.contains(&l))
            }
            Part::State(s, _) => self.states.state(dom, n, *s),
            Part::Custom(name) => self.states.custom(n, name),
            Part::Slotted(l) => {
                // Slots of a tree stand for what is given to them.
                let is_slot = || self.dom.is_html(n, &local_name!("slot"));
                if self.query || is_slot() && self.dom.shadow(self.dom.root(n)).is_some() {
                    return false;
                }
                // The slotted element is outside, where it is like any other.
                let outside = Matcher {
                    host: None,
                    places: RefCell::default(),
                    words: Words::default(),
                    has: RefCell::default(),
                    ..*self
                };
                outside.matches(l, n)
            }
            Part::PartNames(names) => {
                let has = |all: &[Text], n: &str| all.iter().any(|w| w.eq_str(n));
                !self.query
                    && self
                        .as_part(n)
                        .is_some_and(|p| names.iter().all(|n| has(&p.1, n)))
            }
            Part::Element(_) => !self.query,
        }
    }
    fn slotted_in(&self, slot: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let host = self.dom.shadow(self.dom.root(slot)).map(|s| s.host);
        host.into_iter()
            .flat_map(|h| self.dom.children(h))
            .filter(move |&c| self.dom.assigned_slot(c) == Some(slot))
            .flat_map(|c| self.dom.handed_on(c))
    }

    fn attribute(&self, a: &AttrTest, n: NodeId) -> bool {
        let Some(e) = self.dom.element(n) else {
            return false;
        };
        let html = self.html && e.name.ns == ns!(html);
        let name = if html { &a.lower } else { &a.name };
        let old = html && a.html_any_case;
        if matches!(a.ns, NameSpace::None | NameSpace::Unsaid) {
            // The usual kind, of which there can be one only.
            let have = e.attrs.place(&ns!(), name).map(|i| &e.attrs[i].value);
            let any_case = a.any_case.unwrap_or(old);
            return have.is_some_and(|have| value_fits(a.op, have, &a.value, any_case));
        }
        e.attrs.iter().any(|x| {
            x.name.local == *name
                && match &a.ns {
                    NameSpace::None | NameSpace::Unsaid => false,
                    NameSpace::Any => true,
                    NameSpace::Named(_, ns) => x.name.ns == *ns,
                }
                && {
                    let old = old && x.name.ns.is_empty();
                    value_fits(a.op, &x.value, &a.value, a.any_case.unwrap_or(old))
                }
        })
    }

    fn has_same(&self, n: NodeId, later: bool) -> bool {
        let dom = self.dom;
        let step = |n: NodeId| if later { dom.next(n) } else { dom.prev(n) };
        let name = dom.element(n).map(|e| (&e.name.local, &e.name.ns));
        std::iter::successors(step(n), |&s| step(s))
            .any(|s| dom.element(s).map(|e| (&e.name.local, &e.name.ns)) == name)
    }
    /// Which one in the row this is, counted from one; zero for one that is
    /// not counted at all.
    fn place(&self, nth: &Nth, n: NodeId) -> i32 {
        let dom = self.dom;
        let name = dom.element(n).map(|e| (&e.name.local, &e.name.ns));
        let counts = |x: NodeId| {
            dom.is_element(x)
                && (!nth.of_type || dom.element(x).map(|e| (&e.name.local, &e.name.ns)) == name)
                && nth.of.as_ref().is_none_or(|l| self.matches(l, x))
        };
        if !counts(n) {
            return 0;
        }
        let step = |n: NodeId| if nth.last { dom.next(n) } else { dom.prev(n) };
        let key = match &nth.of {
            Some(l) => Rc::as_ptr(l) as usize + usize::from(nth.last),
            None => usize::from(nth.last) + 2 * usize::from(nth.of_type),
        };
        // A row is counted once, unless what counts hangs on more than the
        // tree itself.
        let is_shared = nth.of.as_ref().is_none_or(|l| !l.uses(&is_unsteady));
        let places = || match is_shared {
            true => {
                let mut all = dom.places.borrow_mut();
                if all.version != dom.version {
                    *all = Counted {
                        version: dom.version,
                        ..Counted::default()
                    };
                }
                if let Some(l) = &nth.of {
                    if !all.lists.iter().any(|x| Rc::ptr_eq(x, l)) {
                        all.lists.push(l.clone());
                    }
                }
                RefMut::map(all, |a| &mut a.places)
            }
            false => self.places.borrow_mut(),
        };
        let mut row = Vec::new();
        let mut known = 0;
        let mut far = 0;
        for x in std::iter::successors(step(n), |&s| step(s)) {
            far += 1;
            if !dom.is_element(x) {
                continue;
            }
            if far > SHORT {
                let found = places().get(&(key, x)).copied();
                if let Some(p) = found {
                    // Of types there may be several in the row.
                    if !nth.of_type || counts(x) {
                        known = p;
                        break;
                    }
                }
            }
            if counts(x) {
                row.push(x);
            }
        }
        let place = known + row.len() as i32 + 1;
        if far > SHORT {
            let mut places = places();
            places.insert((key, n), place);
            for (i, x) in row.into_iter().enumerate() {
                places.insert((key, x), place - 1 - i as i32);
            }
        }
        place
    }

    fn has(&self, list: &Rc<SelectorList>, n: NodeId) -> bool {
        let key = (Rc::as_ptr(list) as usize, n);
        if let Some(&known) = self.has.borrow().get(&key) {
            return known;
        }
        let inner = self.with_anchor(n);
        let found = list.all.iter().any(|s| inner.has_one(s, n));
        self.has.borrow_mut().insert(key, found);
        found
    }
    /// Whether one of these elements is what `:has()` with this list looks for
    /// in `n`.
    pub fn has_among(
        &self,
        list: &SelectorList,
        n: NodeId,
        mut among: impl Iterator<Item = NodeId>,
    ) -> bool {
        let inner = self.with_anchor(n);
        let fits = |x| {
            let mut all = list.all.iter().filter(|s| !s.is_invalid());
            all.any(|s| inner.run(&s.parts, x))
        };
        among.any(|x| self.dom.is_element(x) && fits(x))
    }
    fn has_one(&self, s: &Selector, n: NodeId) -> bool {
        if s.is_invalid() {
            return false;
        }
        let dom = self.dom;
        // The combinator next to the anchor says where to look; one that is
        // about siblings can reach their descendants through another.
        let combs: Vec<Comb> = s
            .parts
            .iter()
            .filter_map(|p| match p {
                Part::Comb(c) => Some(*c),
                _ => None,
            })
            .collect();
        let Some(&first) = combs.last() else {
            return false;
        };
        let deep = combs[..combs.len() - 1]
            .iter()
            .any(|c| matches!(c, Comb::Descendant | Comb::Child));
        let tops: Box<dyn Iterator<Item = NodeId>> = match first {
            Comb::Next | Comb::Later => {
                Box::new(std::iter::successors(self.after(n), |&x| self.after(x)))
            }
            // The children of a host, seen from inside, are those of its tree.
            _ if self.host == Some(n) => match dom.element(n).and_then(|e| e.shadow) {
                Some(root) => Box::new(dom.descendants(root)),
                None => return false,
            },
            Comb::Child if !deep => Box::new(dom.children(n)),
            _ => Box::new(dom.descendants(n)),
        };
        let siblings = matches!(first, Comb::Next | Comb::Later);
        for t in tops {
            if !dom.is_element(t) {
                continue;
            }
            if self.run(&s.parts, t) {
                return true;
            }
            if siblings
                && deep
                && dom
                    .descendants(t)
                    .any(|x| dom.is_element(x) && self.run(&s.parts, x))
            {
                return true;
            }
            if first == Comb::Next && combs.len() == 1 {
                return false;
            }
        }
        false
    }

    fn language(&self, ranges: &[Rc<str>], n: NodeId) -> bool {
        let dom = self.dom;
        let mut at = Some(n);
        let mut found = None;
        while let Some(x) = at {
            let lang = dom.attr_ns(x, &ns!(xml), &local_name!("lang")).or_else(|| {
                let e = dom.element(x)?;
                if e.name.ns == ns!(html) || e.name.ns == ns!(svg) || e.name.ns == ns!(mathml) {
                    dom.attr(x, &local_name!("lang"))
                } else {
                    None
                }
            });
            if lang.is_some() {
                found = lang.cloned();
                break;
            }
            at = dom.composed_parent(x);
        }
        let found = found
            .or_else(|| self.states.language(dom, n))
            .map(|t| t.to_str().to_ascii_lowercase())
            .unwrap_or_default();
        ranges.iter().any(|r| in_range(r, &found))
    }
}

/// How much further down headings begin here, as `headingoffset` says. What a
/// slot shows belongs to where it was written, not to the slot.
fn heading_offset(dom: &Dom, n: NodeId) -> i32 {
    let mut sum = 0;
    let mut at = Some(n);
    while let Some(a) = at {
        if dom.element(a).is_some_and(|e| e.name.ns == ns!(html)) {
            if let Some(v) = dom.attr(a, &LocalName::from("headingoffset")) {
                let v = v.to_str();
                let v = v.trim_start().trim_start_matches('+');
                let digits = v.bytes().take_while(u8::is_ascii_digit).count();
                let more = v[..digits].parse().unwrap_or(0);
                sum = (sum + more).min(9);
            }
            if sum == 9 || dom.has_attr(a, &LocalName::from("headingreset")) {
                break;
            }
        }
        at = dom.composed_parent(a);
    }
    sum
}
/// The level of `h1` to `h6`.
pub fn heading_level(dom: &Dom, n: NodeId) -> Option<i32> {
    let e = dom.element(n).filter(|e| e.name.ns == ns!(html))?;
    let digit = e.name.local.strip_prefix('h')?.parse::<i32>().ok()?;
    ((1..=6).contains(&digit) && e.name.local.len() == 2).then_some(digit)
}
/// Whether a language is within a range such as `en` or `*-CH`.
fn in_range(range: &str, lang: &str) -> bool {
    if range.is_empty() || lang.is_empty() {
        return range.is_empty() && lang.is_empty();
    }
    // No part of the name of a language is longer than that, so this is none.
    if lang.split('-').skip(1).any(|s| s.len() > 8) {
        return false;
    }
    let range = range.to_ascii_lowercase();
    let mut want = range.split('-');
    let mut have = lang.split('-');
    let first = want.next().unwrap_or("");
    if have.next() != Some(first) && first != "*" {
        return false;
    }
    'next: for w in want {
        if w == "*" {
            continue;
        }
        for h in have.by_ref() {
            if h == w {
                continue 'next;
            }
            // A single letter begins something of another kind.
            if h.len() == 1 {
                return false;
            }
        }
        return false;
    }
    true
}

/// Whether a word is one of those in a text, such as a class.
pub fn has_word(text: &Text, word: &Text, any_case: bool) -> bool {
    let (len, n) = (text.len(), word.len());
    if n == 0 || len < n {
        return false;
    }
    if len == n {
        return same(text, 0, word, any_case) && !text.units().any(is_space);
    }
    // This is asked for every element and every rule, and class names are
    // nearly always written in small letters of one byte.
    if let (Text::Latin1(t), Text::Latin1(w), false) = (text, word, any_case) {
        // The first letter is there far less often than the end of a word, and
        // what is around it is looked at only then.
        let ends = |at: usize| t.get(at).is_none_or(|&b| is_space(b.into()));
        // The first and last classes are frequent matches. Once those
        // are ruled out the two boundaries are both inside the slice.
        let found = (ends(n) && t.starts_with(w))
            || (ends(len - n - 1) && t.ends_with(w))
            || (1..len - n)
                .any(|i| t[i] == w[0] && ends(i - 1) && ends(i + n) && t[i..i + n] == w[..]);
        return found && !w.iter().any(|&b| is_space(b.into()));
    }
    let mut i = 0;
    while i + n <= len {
        if is_space(text.at(i)) {
            i += 1;
            continue;
        }
        let end = i + (i..len).take_while(|&j| !is_space(text.at(j))).count();
        if end - i == n && same(text, i, word, any_case) {
            return true;
        }
        i = end + 1;
    }
    false
}
/// Whether `part` stands in `text` at `at`, where there is room for it.
fn same(text: &Text, at: usize, part: &Text, any_case: bool) -> bool {
    if let (Text::Latin1(t), Text::Latin1(p)) = (text, part) {
        let t = &t[at..at + p.len()];
        if any_case {
            return t.eq_ignore_ascii_case(p);
        }
        return t == &p[..];
    }
    let low = |u: u16| {
        if any_case && (65..=90).contains(&u) {
            u + 32
        } else {
            u
        }
    };
    (0..part.len()).all(|i| low(text.at(at + i)) == low(part.at(i)))
}
fn value_fits(op: AttrOp, have: &Text, want: &Text, any_case: bool) -> bool {
    let (h, w) = (have.len(), want.len());
    match op {
        AttrOp::Exists => true,
        AttrOp::Equals => h == w && same(have, 0, want, any_case),
        AttrOp::Word => !want.units().any(is_space) && has_word(have, want, any_case),
        AttrOp::Dash => {
            h >= w && same(have, 0, want, any_case) && (h == w || have.at(w) == u16::from(b'-'))
        }
        AttrOp::Prefix => w > 0 && h >= w && same(have, 0, want, any_case),
        AttrOp::Suffix => w > 0 && h >= w && same(have, h - w, want, any_case),
        AttrOp::Within => w > 0 && h >= w && (0..=h - w).any(|i| same(have, i, want, any_case)),
    }
}

// ---- Finding ----

/// Repeated queries often look up different values of the same
/// attribute in a list near the end of a page. Skip only the prefix with
/// no such attribute. The values, including duplicates, are always read
/// again in tree order.
fn find_attribute(m: &Matcher, root: NodeId, a: &AttrTest, most: usize) -> Vec<NodeId> {
    let dom = m.dom;
    let mut saved = dom.before_attr.borrow_mut();
    let before = saved
        .as_ref()
        .filter(|(name, n, scope)| *scope == root && *name == a.name && dom.node(*n).connected)
        .map(|p| p.1);
    let start = before.map_or_else(|| dom.first(root), |n| dom.following(n, root));
    let mut prev = before;
    let mut rest = std::iter::successors(start, |&n| dom.following(n, root));
    let first = rest.find(|&n| {
        if !dom.is_element(n) {
            return false;
        }
        if dom.has_attr(n, &a.name) {
            return true;
        }
        prev = Some(n);
        false
    });
    if before != prev {
        *saved = prev.map(|n| (a.name.clone(), n, root));
    }
    first
        .into_iter()
        .chain(rest)
        .filter(|&n| m.attribute(a, n))
        .take(most)
        .collect()
}

/// The elements below `root` that match, in tree order, at most `most`.
pub fn find(
    dom: &Dom,
    states: &dyn States,
    root: NodeId,
    list: &SelectorList,
    most: usize,
) -> Vec<NodeId> {
    let m = Matcher::query(dom, states, root);
    let mut out = Vec::new();
    if let [s] = &list.all[..] {
        if let [Part::Attr(a)] = &s.parts[..] {
            if a.name == a.lower
                && matches!(a.ns, NameSpace::Unsaid | NameSpace::None)
                && dom.node(root).connected
            {
                return find_attribute(&m, root, a, most);
            }
        }
        // With an identifier in the last compound there are few to look at.
        let id = s.subject().iter().find_map(|p| match p {
            Part::Id(id) => Some(id),
            _ => None,
        });
        if let (Some(id), true, false) = (id, dom.node(root).connected, m.quirks) {
            let mut some: Vec<NodeId> = dom
                .with_id(id)
                .iter()
                .copied()
                .filter(|&n| n != root && dom.contains(root, n) && m.matches_one(s, n))
                .collect();
            dom.sort(&mut some, |&n| n);
            some.truncate(most);
            return some;
        }
        // A lone class or type needs none of the machinery.
        if let [p @ (Part::Class(_) | Part::Type { .. })] = &s.parts[..] {
            let hits = dom.descendants(root).filter(|&n| m.part(p, n));
            return hits.take(most).collect();
        }
    }
    for n in dom.descendants(root) {
        if dom.is_element(n) && m.matches(list, n) {
            out.push(n);
            if out.len() == most {
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_document_attribute_search_skips_only_an_unchanged_prefix() {
        use super::*;
        let (mut dom, doc) = crate::tests::page(
            "<main><b></b><i></i><p data-row='one'></p><p data-row='two'></p><p data-row='two'></p></main>"
        );
        let main = dom.first(dom.body(doc).unwrap()).unwrap();
        let children: Vec<_> = dom.children(main).collect();
        let list = parse("[data-row=two]", &Names::default()).unwrap();
        let check = |dom: &Dom, want| {
            assert_eq!(find(dom, &NoStates, doc, &list, 1), vec![want]);
            assert_eq!(find(dom, &NoStates, doc, &list, usize::MAX)[0], want);
        };
        check(&dom, children[3]);
        assert_eq!(dom.before_attr.borrow().as_ref().unwrap().1, children[1]);
        dom.remove(children[1]);
        check(&dom, children[3]);
        dom.set_attr(children[0], "data-row".into(), Text::from("two"));
        check(&dom, children[0]);
        dom.remove(children[0]);
        check(&dom, children[3]);
        dom.insert(children[4], main, Some(children[2]));
        check(&dom, children[4]);
        dom.set_attr(children[4], "data-row".into(), Text::from("no"));
        check(&dom, children[3]);
        dom.set_attr(children[2], "data-row".into(), Text::from("two"));
        check(&dom, children[2]);
    }

    #[test]
    fn all_attribute_matches_share_a_prefix_but_never_the_values() {
        use super::*;
        let (mut dom, doc) = crate::tests::page(
            "<main><b></b><i></i><p data-row='a'></p><p data-row='ba'></p></main>",
        );
        let main = dom.first(dom.body(doc).unwrap()).unwrap();
        let nodes: Vec<_> = dom.children(main).collect();
        let list = parse("[data-row$=a]", &Names::default()).unwrap();
        let query = |dom: &Dom, limit| find(dom, &NoStates, doc, &list, limit);
        assert_eq!(query(&dom, usize::MAX), nodes[2..]);
        assert_eq!(dom.before_attr.borrow().as_ref().unwrap().1, nodes[1]);
        dom.set_attr(nodes[0], "data-row".into(), Text::from("a"));
        assert_eq!(query(&dom, 2), [nodes[0], nodes[2]]);
        dom.set_attr(nodes[0], "data-row".into(), Text::from("b"));
        dom.insert(nodes[3], main, Some(nodes[1]));
        assert_eq!(query(&dom, usize::MAX), [nodes[3], nodes[2]]);
        assert_eq!(query(&dom, 1), [nodes[3]]);
    }

    #[test]
    fn an_attribute_prefix_belongs_to_its_query_root() {
        use super::*;
        let (mut dom, doc) =
            crate::tests::page("<b data-id></b><main><i></i><p data-id></p></main><b data-id></b>");
        let body = dom.body(doc).unwrap();
        let first = dom.first(body).unwrap();
        let main = dom.next(first).unwrap();
        let item = dom.first(main).unwrap();
        let last = dom.next(item).unwrap();
        let list = parse("[data-id]", &Names::default()).unwrap();
        let query = |dom: &Dom, root| find(dom, &NoStates, root, &list, usize::MAX);
        assert_eq!(query(&dom, main), [last]);
        assert_eq!(query(&dom, doc), [first, last, dom.next(main).unwrap()]);
        assert_eq!(query(&dom, main), [last]);
        dom.remove(last);
        assert!(query(&dom, main).is_empty());
        dom.append(first, main);
        assert_eq!(query(&dom, main), [first]);
        dom.remove(main);
        dom.set_attr(item, "data-id".into(), Text::from("1"));
        assert_eq!(query(&dom, main), [item, first]);
    }

    #[test]
    fn class_tokens_match_only_whole_words() {
        use super::{has_word, Text};
        for text in [
            "a b c",
            "é\tA\r\nb\u{c}c",
            "ax a\u{b}b",
            "a b 合",
            " a  abc  ",
        ] {
            for word in ["a b", "b", "", "a", "é", "abc", "合", "a\u{b}b"] {
                for fold in [false, true] {
                    let want = text.split([' ', '\n', '\r', '\t', '\u{c}']).any(|s| {
                        !s.is_empty()
                            && if fold {
                                s.eq_ignore_ascii_case(word)
                            } else {
                                s == word
                            }
                    });
                    assert_eq!(
                        has_word(&Text::from(text), &Text::from(word), fold),
                        want,
                        "{text:?} {word:?}"
                    );
                }
            }
        }
    }
    use super::*;
    use crate::parse::HtmlParser;

    #[test]
    fn a_part_of_a_passing_view_may_be_asked_whether_it_is_alone_and_nothing_else() {
        let read = |s: &str| parse(s, &Default::default());
        for s in [
            "::view-transition",
            "::view-transition-group(*)",
            r"::view-transition-group(\*.a.b):only-child",
            ".a::view-transition-old(it):only-child",
        ] {
            assert_eq!(read(s).map(|l| l.to_string()).ok().as_deref(), Some(s));
        }
        for s in [
            "::view-transition:only-child",
            "::view-transition-group",
            "::view-transition-group(unset)",
            "::view-transition-group(a b)",
            "::view-transition-new(a):hover",
            "::view-transition-new(a):only-child:only-child",
        ] {
            assert!(read(s).is_err(), "{s}");
        }
        let weight = |s: &str| read(s).map(|l| l.all[0].specificity()).ok();
        assert_eq!(weight("::view-transition-group(*)"), Some(0));
        assert_eq!(weight("::view-transition-group(*.a)"), Some(TYPE));
        assert_eq!(
            weight("::view-transition-group(a):only-child"),
            Some(TYPE + CLASS)
        );
    }

    fn page(html: &str) -> (Dom, NodeId) {
        let mut dom = Dom::new();
        let doc = dom.make_document(crate::DocumentData {
            html: true,
            content_type: "text/html".into(),
            url: "about:blank".into(),
            base: None,
            charset: "UTF-8".into(),
            quirks: Quirks::No,
            registry: crate::NO_REGISTRY,
            declarative_shadows: false,
            template_owner: None,
            has_window: false,
            realm: 0,
        });
        let mut p = HtmlParser::new(doc, Default::default());
        p.push(html);
        p.step(&mut dom);
        p.end(&mut dom);
        (dom, doc)
    }
    fn ids(html: &str, selector: &str) -> String {
        let (dom, doc) = page(html);
        let list = parse(selector, &Names::default()).expect("a good selector");
        let found = find(&dom, &NoStates, doc, &list, usize::MAX);
        let ids: Vec<String> = found
            .iter()
            .map(|&n| {
                dom.attr(n, &local_name!("id"))
                    .map_or("?".into(), Text::to_str)
            })
            .collect();
        ids.join(" ")
    }

    #[test]
    fn a_search_goes_back_to_the_right_place_when_an_outer_part_fails() {
        // The nearest `.b` has the wrong parent, the next one the right one.
        let html = "<div class=a><p class=b id=1></p></div>
            <main class=a><section class=b><i><section class=b><u id=x></u></section></i></section></main>";
        assert_eq!(ids(html, ".a > .b u"), "x");
        let html = "<b class=a></b><i class=b></i><i class=b></i><u id=x></u>";
        assert_eq!(ids(html, ".a + .b ~ u"), "x");
        assert_eq!(ids(html, ".b + .a ~ u"), "");
    }

    #[test]
    fn places_in_a_long_row_are_the_same_as_in_a_short_one() {
        let mut html = String::from("<ul>");
        for i in 1..=40 {
            html += &format!(
                "<li id=l{i} class={}></li>",
                if i % 2 == 0 { "e" } else { "o" }
            );
        }
        assert_eq!(ids(&html, "li:nth-child(13)"), "l13");
        assert_eq!(
            ids(&html, "li:nth-last-child(1), li:nth-last-of-type(40)"),
            "l1 l40"
        );
        assert_eq!(ids(&html, "li:nth-child(20 of .e)"), "l40");
        assert_eq!(ids(&html, "li:nth-child(-n + 2 of .o)"), "l1 l3");
    }

    #[test]
    fn a_selector_that_doubles_with_every_rule_around_it_ends_somewhere() {
        let read = |s: &str| parse_nested(s, &Names::default()).expect("good");
        let mut all = Rc::new(parse("a", &Names::default()).expect("good"));
        for _ in 0..100 {
            all = Rc::new(read(":is(&, .b) &").nested_in(Some(&all)));
        }
        assert!(all.uses(&|p| matches!(p, Part::Never(_))));
        let mut all = Rc::new(parse("a", &Names::default()).expect("good"));
        for _ in 0..100 {
            all = Rc::new(read(".b &").nested_in(Some(&all)));
        }
        assert!(!all.uses(&|p| matches!(p, Part::Never(_))));
    }

    #[test]
    fn a_nested_rule_is_never_about_a_pseudo_element_around_it() {
        let within = |outer: &str, inner: &str| {
            let outer = Rc::new(parse(outer, &Names::default()).expect("good"));
            let inner = parse_nested(inner, &Names::default()).expect("good");
            let whole = inner.nested_in(Some(&outer));
            (whole.to_string(), whole.specificity())
        };
        assert_eq!(within("*, #a::before", "& b"), (":is(*) b".into(), TYPE));
        assert_eq!(within("a::before", "&").1, 0);
        // Nor does it look for something within what is looked for already.
        let outer = Rc::new(parse("a:has(b)", &Names::default()).expect("good"));
        let inner = parse_nested(":has(> &)", &Names::default()).expect("good");
        let whole = inner.nested_in(Some(&outer));
        assert!(whole.uses(&|p| matches!(p, Part::Never(_))));
    }

    #[test]
    fn a_wrong_argument_with_the_rule_around_still_says_where_it_stands() {
        let shown = |s: &str| {
            let list = parse_nested(s, &Names::default()).expect("good");
            list.to_string()
        };
        assert_eq!(shown(":is(.a, !&)"), ":is(.a, !&)");
        assert_eq!(shown(":is(.a, !b)"), "& :is(.a, !b)");
    }

    #[test]
    fn buttons_and_marks_that_scroll_have_states_that_other_parts_do_not() {
        let is_good = |s: &str| parse(s, &Names::default()).is_ok();
        for s in [
            "a::scroll-button(*)",
            "a::scroll-button(inline-end):disabled",
            "a::scroll-marker:target-current",
            "a::column::scroll-marker",
            "a::scroll-marker-group",
            "a:target-before",
        ] {
            assert!(is_good(s), "{s}");
        }
        for s in [
            "a::scroll-button",
            "a::scroll-button(sideways)",
            "a::before:target-current",
            "a::before:disabled",
        ] {
            assert!(!is_good(s), "{s}");
        }
        let shown = |s: &str| parse(s, &Names::default()).expect("good").to_string();
        let both = "a::column::scroll-marker";
        assert_eq!(shown(both), both);
        assert_eq!(shown("a::Scroll-Button( UP )"), "a::scroll-button(up)");
    }

    #[test]
    fn selectors_are_written_in_their_shortest_form() {
        let shown = |s: &str| parse(s, &Names::default()).expect("good").to_string();
        assert_eq!(shown("*|*.a:nth-child( +1N - 0 )>b"), ".a:nth-child(n) > b");
        assert_eq!(shown("a:has(>b ,c)"), "a:has(> b, c)");
        assert_eq!(shown("x::slotted( a )::BEFORE"), "x::slotted(a)::before");
        // A choice that is wrong there is passed over, but still written.
        assert_eq!(shown("::slotted(*):is(#a)"), "::slotted(*):is(#a)");
        assert!(parse("::slotted(*):hover", &Names::default()).is_err());
        assert_eq!(shown("::part(a  b):hover"), "::part(a b):hover");
    }

    #[test]
    fn names_in_a_nested_rule_stand_for_the_rule_around_it() {
        let outer = Rc::new(parse("#a, b", &Names::default()).expect("good"));
        let inner = parse_nested("> .c", &Names::default()).expect("good");
        assert_eq!(inner.to_string(), "& > .c");
        let whole = inner.nested_in(Some(&outer));
        assert_eq!(whole.to_string(), ":is(#a, b) > .c");
        assert_eq!(whole.specificity(), ID + CLASS);
    }

    #[test]
    fn a_language_range_skips_what_it_does_not_name() {
        assert!(in_range("de-DE", "de-latn-de"));
        assert!(in_range("*-ch", "fr-ch"));
        assert!(!in_range("de-de", "de-x-de"));
        assert!(!in_range("en", ""));
    }
}
