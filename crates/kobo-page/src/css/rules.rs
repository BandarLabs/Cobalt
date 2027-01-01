//! Style sheets and their rules: reading them, writing them, changing them.
//!
//! A sheet is read when somebody first asks for its rules, and the
//! declarations of a rule when it first matches something or a script looks
//! at it. Most of a page's sheets is never needed, and the reader is slow.

use super::asking::Asking;
use super::decl::{self, block_of, declaration, past_semicolon, Block, Holds};
use super::fill::{self, Taken};
use super::grammar::{self, escaped, is_wide};
use super::media::{self, Query};
use super::value::{self, Cur, Nest};
use crate::timelines::{self, Stretch};
use kobo_dom::select::{self, Names, SelectorList};
use kobo_dom::token::{write_ident, write_string, Tok, Token, Tokenizer};
use kobo_dom::{Namespace, NodeId};
use std::cell::{Cell, OnceCell, Ref, RefCell, RefMut};
use std::rc::{Rc, Weak};

/// A list of media queries, shared by the rule and the object for it.
pub type Media = Rc<RefCell<Vec<Query>>>;

pub struct Sheet {
    /// The element it belongs to, while it does.
    pub owner: Cell<Option<NodeId>>,
    pub owner_rule: RefCell<Weak<Rule>>,
    pub href: Option<String>,
    /// What addresses in it start from.
    pub base: Rc<str>,
    /// How much its server lets others be told of it, if it says.
    pub policy: Option<&'static str>,
    pub title: RefCell<String>,
    pub media: Media,
    pub disabled: Cell<bool>,
    /// For one that `new CSSStyleSheet()` made, its document.
    pub made_in: Option<NodeId>,
    /// It belongs to a page from before the standards.
    pub is_old: bool,
    /// It came from elsewhere, so scripts may not look at its rules.
    pub closed: bool,
    /// `replace()` is at work, and nothing else may change it.
    pub busy: Cell<bool>,
    /// A script changed its rules.
    pub changed: Cell<bool>,
    /// Goes up whenever its rules are others.
    pub stamp: Cell<u32>,
    pub names: RefCell<Names>,
    /// What it was made from.
    text: Rc<str>,
    source: RefCell<Option<Rc<str>>>,
    rules: RefCell<Rules>,
}
pub type Rules = Vec<Rc<Rule>>;

thread_local! {
    /// Whether a sheet was ever read with a `@starting-style` in it.
    static STARTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// Whether what comes into view may have to move there from somewhere. Most
/// pages say nothing of that, and none of their elements is looked at for it.
pub fn has_starting() -> bool {
    STARTING.with(std::cell::Cell::get)
}

pub struct Rule {
    pub what: What,
    pub parent: RefCell<Weak<Rule>>,
    pub sheet: RefCell<Weak<Sheet>>,
    /// Goes up whenever something in it is another.
    pub stamp: Cell<u32>,
}
pub enum What {
    Style {
        selectors: RefCell<Rc<SelectorList>>,
        /// The same with `&` replaced by what the rules around say.
        full: RefCell<Option<Rc<SelectorList>>>,
        body: Body,
        rules: RefCell<Rules>,
    },
    /// Declarations that come after a nested rule.
    Nested(Body),
    Import {
        url: String,
        asking: Box<Asking>,
        media: Media,
        layer: Option<String>,
        supports: Option<String>,
        /// It is only for a part of the tree.
        scope: Option<[Option<Rc<SelectorList>>; 2]>,
        sheet: RefCell<Option<Rc<Sheet>>>,
    },
    Media {
        media: Media,
        rules: RefCell<Rules>,
    },
    Supports {
        text: String,
        holds: bool,
        rules: RefCell<Rules>,
    },
    Layer {
        name: String,
        rules: RefCell<Rules>,
    },
    Layers(Vec<String>),
    Container {
        /// Name and query of each condition.
        conditions: Vec<(String, String)>,
        /// The same as they are asked. A query that nobody knows how to read is
        /// one that never holds.
        asks: Vec<(String, Option<media::Cond>)>,
        rules: RefCell<Rules>,
    },
    Scope {
        start: Option<Rc<SelectorList>>,
        end: Option<Rc<SelectorList>>,
        rules: RefCell<Rules>,
    },
    Starting {
        rules: RefCell<Rules>,
    },
    Page {
        selector: RefCell<String>,
        body: Body,
        rules: RefCell<Rules>,
    },
    Margin {
        name: &'static str,
        body: Body,
    },
    Keyframes {
        name: RefCell<String>,
        rules: RefCell<Rules>,
    },
    Keyframe {
        keys: RefCell<Vec<KeyAt>>,
        body: Body,
    },
    FontFace(Body),
    CounterStyle {
        name: RefCell<String>,
        body: Body,
    },
    FontPalette {
        name: String,
        body: Body,
    },
    PositionTry {
        name: String,
        body: Body,
    },
    /// A function that the page makes.
    Function {
        name: String,
        takes: Vec<Taken>,
        /// The type of what it gives.
        returns: String,
        rules: RefCell<Rules>,
    },
    ViewTransition(Body),
    FontFeatures {
        family: RefCell<String>,
        /// The blocks in it, each with names and their numbers.
        blocks: RefCell<Vec<(&'static str, Features)>>,
    },
    Namespace {
        prefix: Option<String>,
        uri: String,
    },
    Property {
        name: String,
        syntax: String,
        inherits: bool,
        initial: Option<String>,
    },
    CustomMedia {
        name: String,
        /// `true` and `false` are answers of their own.
        fixed: Option<bool>,
        media: Media,
    },
}
pub type Features = Vec<(String, Vec<u32>)>;

/// A block of declarations that is read when it is wanted.
pub struct Body {
    source: Rc<str>,
    range: (u32, u32),
    holds: Holds,
    /// Most are never read, as pages use few of their rules.
    block: OnceCell<Box<RefCell<Block>>>,
}
impl Body {
    fn later(source: &Rc<str>, range: (usize, usize), holds: Holds) -> Body {
        Body {
            source: source.clone(),
            // Nobody has sheets of four gigabytes.
            range: (range.0 as u32, range.1 as u32),
            holds,
            block: OnceCell::new(),
        }
    }
    pub fn ready(block: Block) -> Body {
        let b = Body::later(&"".into(), (0, 0), block.holds);
        let _ = b.block.set(Box::new(RefCell::new(block)));
        b
    }
    fn cell(&self) -> &RefCell<Block> {
        self.block.get_or_init(|| {
            let text = &self.source[self.range.0 as usize..self.range.1 as usize];
            let mut block = block_of(text, self.holds);
            block.list.shrink_to_fit();
            Box::new(RefCell::new(block))
        })
    }
    pub fn get(&self) -> Ref<'_, Block> {
        self.cell().borrow()
    }
    pub fn change(&self) -> RefMut<'_, Block> {
        self.cell().borrow_mut()
    }
    pub fn holds(&self) -> Holds {
        self.holds
    }
}
/// What stands in a block.
enum Content<'a> {
    Declaration(String, Vec<Tok<'a>>),
    /// A rule: where its prelude begins, where its block opens and closes.
    Rule(Piece<'a>),
}
/// A rule as it was found, not looked into yet.
struct Piece<'a> {
    /// The name behind the `@`, in lower case.
    at: Option<String>,
    prelude: Vec<Tok<'a>>,
    /// What is between the braces, if there are any.
    body: Option<(usize, usize)>,
}

/// Takes a block or a sheet apart, one thing at a time.
struct Contents<'a> {
    src: &'a str,
    pos: usize,
}
impl<'a> Contents<'a> {
    fn new(src: &'a str) -> Contents<'a> {
        Contents { src, pos: 0 }
    }
    fn tokens(&self) -> Tokenizer<'a> {
        let mut t = Tokenizer::new(self.src);
        t.pos = self.pos;
        t
    }
    /// Goes past a block whose brace has just been read, and says where it
    /// ends.
    fn skip(t: &mut Tokenizer) -> usize {
        let mut nest = Nest::default();
        nest.see(&Token::Open('{'));
        for k in t.by_ref() {
            nest.see(&k.t);
            if !nest.is_open() {
                return k.from;
            }
        }
        t.pos
    }
    /// The next declaration or rule in a block of declarations.
    fn next(&mut self, into: &Block, nested: bool) -> Option<Content<'a>> {
        loop {
            let mut t = self.tokens();
            let first = t.next()?;
            match first.t {
                Token::White | Token::Semicolon => {
                    self.pos = first.to;
                    continue;
                }
                Token::At(_) => return self.rule(nested).map(Content::Rule),
                _ => {}
            }
            if let Some((name, toks, end)) = declaration(self.src, self.pos) {
                let property = name.starts_with("--")
                    || !into.holds.is_plain()
                    || Block::new(into.holds).read(&name, self.src, &toks);
                if property || !nested {
                    self.pos = end;
                    return Some(Content::Declaration(name, toks));
                }
            }
            if nested {
                let from = self.pos;
                match self.rule(true) {
                    Some(p) if p.body.is_some() => return Some(Content::Rule(p)),
                    _ => {
                        self.pos = from;
                        self.pos = past_semicolon(self.src, self.pos);
                    }
                }
            } else {
                self.pos = past_semicolon(self.src, self.pos);
            }
        }
    }
    /// A rule from here: up to its block, or for one with a name up to a
    /// semicolon.
    fn rule(&mut self, nested: bool) -> Option<Piece<'a>> {
        let mut t = self.tokens();
        let mut at = None;
        let mut prelude = Vec::new();
        let mut nest = Nest::default();
        while let Some(k) = t.next() {
            match &k.t {
                Token::At(name) if at.is_none() && prelude.is_empty() => {
                    at = Some(name.to_ascii_lowercase());
                    continue;
                }
                Token::Open('{') if !nest.is_open() => {
                    let from = k.to;
                    let to = Contents::skip(&mut t);
                    self.pos = t.pos;
                    return Some(Piece {
                        at,
                        prelude,
                        body: Some((from, to)),
                    });
                }
                Token::Semicolon if !nest.is_open() && at.is_some() => break,
                Token::Semicolon if !nest.is_open() && nested => return None,
                x => nest.see(x),
            }
            kobo_dom::token::keep(&mut prelude, k);
        }
        self.pos = t.pos;
        // Without a block only a rule with a name is one.
        at.is_some().then_some(Piece {
            at,
            prelude,
            body: None,
        })
    }
}

/// Where a rule stands, which says what may stand there.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    Top,
    /// In `@media` and its like.
    Group,
    /// In a style rule, or in a group within one.
    InStyle,
    InScope,
    InPage,
    InKeyframes,
    InFunction,
}

struct Reader<'s> {
    src: Rc<str>,
    names: &'s RefCell<Names>,
    /// What its blocks of properties are.
    holds: Holds,
    /// How many rules there are around the one that is read.
    depth: Cell<usize>,
}
/// Rules within so many others are left out. Nobody writes them, and whoever
/// goes through the rules calls itself for each level.
/// At 200 levels, nested groups exhausted a default test thread's stack on
/// Apple silicon before reaching the limit. Leave room for the caller too.
const DEEPEST: usize = 100;

pub fn new_rule(what: What) -> Rc<Rule> {
    Rc::new(Rule {
        what,
        parent: RefCell::new(Weak::new()),
        sheet: RefCell::new(Weak::new()),
        stamp: Cell::new(0),
    })
}

/// One of the places a font may come from.
pub const SOURCE: &str = "local( <family> ) | [ <url> [ format( <string> | collection | embedded-opentype | opentype | svg | truetype | woff | woff2 ) ]? [ tech( [ features-opentype | features-aat | features-graphite | color-COLRv0 | color-COLRv1 | color-SVG | color-sbix | color-CBDT | variations | palettes | incremental | incremental-patch | incremental-range | incremental-auto ]# ) ]? ]";
pub const FONT_FACE: &[(&str, &str)] = &[
    ("font-family", "<family>"),
    ("src", SOURCE),
    ("font-style", "auto | normal | italic | oblique <slant>{0,2}"),
    ("font-weight", "auto | [ normal | bold | <weight> ]{1,2}"),
    ("font-stretch", "auto | [ normal | ultra-condensed | extra-condensed | condensed | semi-condensed | semi-expanded | expanded | extra-expanded | ultra-expanded | <percent+> ]{1,2}"),
    ("font-width", "auto | [ normal | ultra-condensed | extra-condensed | condensed | semi-condensed | semi-expanded | expanded | extra-expanded | ultra-expanded | <percent+> ]{1,2}"),
    ("unicode-range", "<urange>#"),
    ("font-variant", "<any>"),
    ("font-feature-settings", "normal | [ <feature-tag> [ <integer+> | on | off ]? ]#"),
    ("font-variation-settings", "normal | [ <feature-tag> <number> ]#"),
    ("font-named-instance", "auto | <string>"),
    ("font-display", "auto | block | swap | fallback | optional"),
    ("font-language-override", "normal | <string>"),
    ("ascent-override", "[ normal | <percent+> ]{1,2}"),
    ("descent-override", "[ normal | <percent+> ]{1,2}"),
    ("line-gap-override", "[ normal | <percent+> ]{1,2}"),
    ("size-adjust", "<percent+>"),
];
/// The signs of a counter that is a sum, the largest first.
pub const ADDED: &str = "[ <integer+> && [ <string> | <image> | <ident> ] ]#";
/// From where to where a counter goes, the smaller end first.
pub const RANGES: &str = "auto | [ [ <integer> | infinite ]{2} ]#";
const COUNTER_STYLE: &[(&str, &str)] = &[
    ("system", "cyclic | numeric | alphabetic | symbolic | additive | [ fixed <integer>? ] | [ extends <style-name> ]"),
    ("symbols", "[ <string> | <image> | <ident> ]+"),
    ("additive-symbols", ADDED),
    ("negative", "[ <string> | <image> | <ident> ]{1,2}"),
    ("prefix", "<string> | <image> | <ident>"),
    ("suffix", "<string> | <image> | <ident>"),
    ("range", RANGES),
    ("pad", "<integer+> && [ <string> | <image> | <ident> ]"),
    ("speak-as", "auto | bullets | numbers | words | spell-out | <style-name>"),
    ("fallback", "<style-name>"),
];
const FONT_PALETTE: &[(&str, &str)] = &[
    ("font-family", "<family-name>#"),
    ("base-palette", "light | dark | <integer+>"),
    ("override-colors", "[ <integer+> <fixed-color> ]#"),
];
const PROPERTY: &[(&str, &str)] = &[
    ("syntax", "<string>"),
    ("inherits", "true | false"),
    ("initial-value", "<any>"),
];
const VIEW_TRANSITION: &[(&str, &str)] = &[
    ("navigation", "auto | none"),
    ("types", "none | <view-type>+"),
];
const MARGINS: &[&str] = &[
    "top-left-corner",
    "top-left",
    "top-center",
    "top-right",
    "top-right-corner",
    "bottom-left-corner",
    "bottom-left",
    "bottom-center",
    "bottom-right",
    "bottom-right-corner",
    "left-top",
    "left-middle",
    "left-bottom",
    "right-top",
    "right-middle",
    "right-bottom",
];
const FEATURE_BLOCKS: &[&str] = &[
    "stylistic",
    "historical-forms",
    "styleset",
    "character-variant",
    "swash",
    "ornaments",
    "annotation",
];

impl Reader<'_> {
    /// The rules of a whole sheet.
    fn sheet(&self) -> Rules {
        let src = self.src.clone();
        let mut c = Contents::new(&src);
        let mut out: Rules = Vec::new();
        // `@import` and `@namespace` only count before everything else.
        let (mut before_imports, mut before_names) = (true, true);
        loop {
            let mut t = c.tokens();
            let Some(first) = t.next() else { break };
            if matches!(first.t, Token::White | Token::Cdo | Token::Cdc) {
                c.pos = first.to;
                continue;
            }
            let Some(p) = c.rule(false) else { continue };
            // An encoding named here is no rule, only what the text began with.
            if p.at.as_deref() == Some("charset") {
                continue;
            }
            let Some(r) = self.rule(p, Place::Top) else {
                continue;
            };
            match r.what {
                What::Import { .. } if !before_imports => continue,
                What::Import { .. } => {}
                What::Namespace { .. } if !before_names => continue,
                What::Namespace { .. } => before_imports = false,
                What::Layers(_) if before_names => {
                    // Naming layers may come before imports but ends names.
                    if !before_imports {
                        before_names = false;
                    }
                }
                _ => (before_imports, before_names) = (false, false),
            }
            if let What::Namespace { prefix, uri } = &r.what {
                add_name(&mut self.names.borrow_mut(), prefix.as_deref(), uri);
            }
            out.push(r);
        }
        out
    }

    fn rule(&self, p: Piece, place: Place) -> Option<Rc<Rule>> {
        let depth = self.depth.get();
        if depth >= DEEPEST {
            return None;
        }
        self.depth.set(depth + 1);
        let rule = self.any_rule(p, place);
        self.depth.set(depth);
        rule
    }
    fn any_rule(&self, p: Piece, place: Place) -> Option<Rc<Rule>> {
        if place == Place::InKeyframes {
            if p.at.is_some() {
                return None;
            }
            let body = p.body?;
            return Some(new_rule(What::Keyframe {
                keys: RefCell::new(keys(&p.prelude)?),
                body: Body::later(&self.src, body, Holds::Keyframe),
            }));
        }
        if let Some(at) = &p.at {
            return self.at_rule(at, &p, place);
        }
        if matches!(place, Place::InPage | Place::InFunction) {
            return None;
        }
        let body = p.body?;
        // `--x:hover {}` at the start of a rule looks like a declaration.
        let mut some = p.prelude.iter().filter(|t| t.t != Token::White);
        if let (Some(a), Some(b)) = (some.next(), some.next()) {
            if matches!(&a.t, Token::Ident(s) if s.starts_with("--")) && b.t == Token::Colon {
                return None;
            }
        }
        let nested = place == Place::InStyle;
        let names = self.names.borrow();
        let list = if place == Place::InScope {
            scoped(&self.src, &p.prelude, &names)?
        } else {
            select::parse_tokens(&self.src, &p.prelude, &names, nested).ok()?
        };
        drop(names);
        let (block, rules) = self.contents(body, Place::InStyle);
        Some(new_rule(What::Style {
            selectors: RefCell::new(Rc::new(list)),
            full: RefCell::new(None),
            body: block,
            rules: RefCell::new(rules),
        }))
    }
    /// A block with declarations and rules mixed.
    fn contents(&self, range: (usize, usize), place: Place) -> (Body, Rules) {
        let text = &self.src[range.0..range.1];
        if !text.contains(['{', '@']) {
            return (Body::later(&self.src, range, self.holds), vec![]);
        }
        let (first, rules) = self.mixed(range, place, true);
        (Body::ready(first), rules)
    }
    /// Declarations and rules in their order. Declarations go to the first
    /// block until a rule comes, if there is one to go to.
    fn mixed(&self, range: (usize, usize), place: Place, own: bool) -> (Block, Rules) {
        let src = self.src.clone();
        let whole = &src[..range.1];
        let mut c = Contents {
            src: whole,
            pos: range.0,
        };
        let holds = match place {
            Place::InFunction => Holds::Function,
            _ => Holds::Properties,
        };
        let mut first = Block::new(holds);
        let mut run: Option<Block> = None;
        let mut rules: Rules = Vec::new();
        let blank = Block::new(holds);
        while let Some(x) = c.next(&blank, true) {
            match x {
                Content::Declaration(name, toks) => {
                    let to = if own && rules.is_empty() && run.is_none() {
                        &mut first
                    } else {
                        run.get_or_insert_with(|| Block::new(holds))
                    };
                    to.read(&name, whole, &toks);
                }
                Content::Rule(p) => {
                    let r = self.rule(p, place);
                    if let Some(b) = run.take().filter(|b| !b.list.is_empty()) {
                        rules.push(new_rule(What::Nested(Body::ready(b))));
                    }
                    rules.extend(r);
                }
            }
        }
        if let Some(b) = run.take().filter(|b| !b.list.is_empty()) {
            rules.push(new_rule(What::Nested(Body::ready(b))));
        }
        (first, rules)
    }
    /// The rules of a block that holds rules.
    fn group(&self, range: (usize, usize), place: Place) -> Rules {
        if matches!(place, Place::InStyle | Place::InScope | Place::InFunction) {
            return self.mixed(range, place, false).1;
        }
        let src = self.src.clone();
        let mut c = Contents {
            src: &src[..range.1],
            pos: range.0,
        };
        let mut out = Vec::new();
        loop {
            let mut t = c.tokens();
            let Some(first) = t.next() else { break };
            if first.t == Token::White
                || matches!(first.t, Token::Semicolon) && place == Place::InPage
            {
                c.pos = first.to;
                continue;
            }
            let Some(p) = c.rule(false) else { continue };
            out.extend(self.rule(p, place));
        }
        out
    }

    fn at_rule(&self, at: &str, p: &Piece, place: Place) -> Option<Rc<Rule>> {
        let src: &str = &self.src;
        let toks: Vec<Tok> = p
            .prelude
            .iter()
            .filter(|t| t.t != Token::White)
            .cloned()
            .collect();
        let inner = match place {
            Place::Top => Place::Group,
            p => p,
        };
        if place == Place::InPage {
            let name = MARGINS.iter().find(|m| **m == at)?;
            if !toks.is_empty() {
                return None;
            }
            return Some(new_rule(What::Margin {
                name,
                body: Body::later(&self.src, p.body?, self.holds),
            }));
        }
        let deep = matches!(place, Place::InStyle | Place::InFunction);
        if place == Place::InFunction && !matches!(at, "media" | "supports" | "container") {
            return None;
        }
        let one_name = || match &toks[..] {
            [Tok {
                t: Token::Ident(s), ..
            }] if !is_wide(s) => Some(s.to_string()),
            _ => None,
        };
        let what = match at {
            "media" => What::Media {
                media: Rc::new(RefCell::new(media::parse_tokens(&p.prelude))),
                rules: RefCell::new(self.group(p.body?, inner)),
            },
            "supports" => {
                let body = p.body?;
                // Only the name of a rule has a usual form of its own.
                let text = decl::verbatim(src, &p.prelude);
                let text = match text.contains("at-rule(") {
                    true => decl::usual(&p.prelude),
                    false => text.to_string(),
                };
                What::Supports {
                    holds: media::supports(
                        decl::verbatim(src, &p.prelude),
                        &self.names.borrow(),
                        self.holds,
                    )?,
                    text,
                    rules: RefCell::new(self.group(body, inner)),
                }
            }
            "layer" => {
                let names = layer_names(&toks)?;
                match p.body {
                    Some(b) if names.len() <= 1 => What::Layer {
                        name: names.into_iter().next().unwrap_or_default(),
                        rules: RefCell::new(self.group(b, inner)),
                    },
                    // Within a style there are only groups of declarations.
                    None if !names.is_empty() && place != Place::InStyle => What::Layers(names),
                    _ => return None,
                }
            }
            "container" => {
                let (conditions, asks) = containers(src, &toks)?;
                What::Container {
                    conditions,
                    asks,
                    rules: RefCell::new(self.group(p.body?, inner)),
                }
            }
            "scope" => {
                let [start, end] = self.scope(Cur::new(&toks), place)?;
                What::Scope {
                    start,
                    end,
                    rules: RefCell::new(self.group(p.body?, Place::InScope)),
                }
            }
            "starting-style" => {
                if !toks.is_empty() {
                    return None;
                }
                STARTING.with(|s| s.set(true));
                What::Starting {
                    rules: RefCell::new(self.group(p.body?, inner)),
                }
            }
            // The rest may not stand inside a style rule.
            _ if deep => return None,
            "import" if place == Place::Top && p.body.is_none() => self.import(&p.prelude)?,
            "namespace" if place == Place::Top && p.body.is_none() => {
                let mut c = Cur::new(&toks);
                let mut prefix = None;
                if let Some(Token::Ident(s)) = c.peek() {
                    prefix = Some(s.to_string());
                    c.at += 1;
                }
                let (uri, _) = address(&mut c)?;
                if !c.done() {
                    return None;
                }
                What::Namespace { prefix, uri }
            }
            "page" => {
                let selector = page_selector(&p.prelude)?;
                let body = p.body?;
                let holds = Holds::Page;
                let block = block_of(&src[body.0..body.1], holds);
                let text = &src[..body.1];
                let mut c = Contents {
                    src: text,
                    pos: body.0,
                };
                let blank = Block::new(holds);
                let mut rules = Vec::new();
                while let Some(x) = c.next(&blank, true) {
                    if let Content::Rule(p) = x {
                        rules.extend(self.rule(p, Place::InPage));
                    }
                }
                What::Page {
                    selector: RefCell::new(selector),
                    body: Body::ready(block),
                    rules: RefCell::new(rules),
                }
            }
            "keyframes" | "-webkit-keyframes" => {
                let name = match &toks[..] {
                    [Tok {
                        t: Token::Str(s), ..
                    }] if !s.is_empty() => s.to_string(),
                    _ => one_name().filter(|n| {
                        let is = |w: &str| n.eq_ignore_ascii_case(w);
                        !is("none") && !is("default")
                    })?,
                };
                What::Keyframes {
                    name: RefCell::new(name),
                    rules: RefCell::new(self.group(p.body?, Place::InKeyframes)),
                }
            }
            "font-face" => {
                if !toks.is_empty() {
                    return None;
                }
                What::FontFace(Body::later(
                    &self.src,
                    p.body?,
                    Holds::Descriptors(FONT_FACE),
                ))
            }
            "counter-style" => {
                let name = one_name()?;
                let taken = [
                    "none",
                    "decimal",
                    "disc",
                    "square",
                    "circle",
                    "disclosure-open",
                    "disclosure-closed",
                ];
                if taken.iter().any(|t| name.eq_ignore_ascii_case(t)) {
                    return None;
                }
                What::CounterStyle {
                    name: RefCell::new(name),
                    body: Body::later(&self.src, p.body?, Holds::Descriptors(COUNTER_STYLE)),
                }
            }
            "font-palette-values" => What::FontPalette {
                name: one_name().filter(|n| n.starts_with("--"))?,
                body: Body::later(&self.src, p.body?, Holds::Descriptors(FONT_PALETTE)),
            },
            "position-try" => What::PositionTry {
                name: one_name().filter(|n| n.starts_with("--"))?,
                body: Body::later(&self.src, p.body?, Holds::Place),
            },
            "function" => {
                let (name, takes, returns) = function(src, &toks)?;
                What::Function {
                    name,
                    takes,
                    returns,
                    rules: RefCell::new(self.group(p.body?, Place::InFunction)),
                }
            }
            "view-transition" => {
                if !toks.is_empty() {
                    return None;
                }
                What::ViewTransition(Body::later(
                    &self.src,
                    p.body?,
                    Holds::Descriptors(VIEW_TRANSITION),
                ))
            }
            "property" if p.body.is_none() => property_in_short(src, &p.prelude)?,
            "property" => {
                let body = p.body?;
                let name = one_name().filter(|n| n.starts_with("--") && n.len() > 2)?;
                let b = block_of(&src[body.0..body.1], Holds::Descriptors(PROPERTY));
                // What is missing or makes no sense is as if it was not said.
                let syntax = string_of(&b.value("syntax"));
                let syntax = syntax.filter(|s| super::registry::is_syntax(s));
                let syntax = syntax.unwrap_or_else(|| "*".into());
                let inherits = &*b.value("inherits") != "false";
                // One that holds nothing is not one that is not there.
                let initial = b.find(&super::decl::Name::Custom("initial-value".into()));
                let initial = initial.map(|d| d.val.shown().to_string());
                super::registry::check(&syntax, initial.as_deref()).ok()?;
                What::Property {
                    name,
                    syntax,
                    inherits,
                    initial,
                }
            }
            "custom-media" if p.body.is_none() => {
                let mut rest = p.prelude.iter().skip_while(|t| t.t == Token::White);
                let Token::Ident(name) = &rest.next()?.t else {
                    return None;
                };
                if !name.starts_with("--") {
                    return None;
                }
                let rest: Vec<Tok> = rest.cloned().collect();
                let text = decl::verbatim(src, &rest);
                let bad = |q: &Query| q.text() == "not all";
                let mut fixed = None;
                for (w, b) in [("true", true), ("false", false)] {
                    if text.eq_ignore_ascii_case(w) {
                        fixed = Some(b);
                    }
                }
                let list = if fixed.is_some() {
                    vec![]
                } else {
                    media::parse(text)
                };
                if list.iter().any(bad) && !text.eq_ignore_ascii_case("not all") {
                    return None;
                }
                What::CustomMedia {
                    name: name.to_string(),
                    fixed,
                    media: Rc::new(RefCell::new(list)),
                }
            }
            "font-feature-values" => {
                let out = grammar::parse("<family>#", decl::verbatim(src, &p.prelude))?;
                let body = p.body?;
                let mut c = Contents {
                    src: &src[..body.1],
                    pos: body.0,
                };
                let mut blocks: Vec<(&'static str, Features)> = Vec::new();
                let blank = Block::default();
                while let Some(x) = c.next(&blank, true) {
                    let Content::Rule(p) = x else { continue };
                    let at = p.at.unwrap_or_default();
                    let Some(name) = FEATURE_BLOCKS.iter().find(|b| **b == at) else {
                        continue;
                    };
                    let Some(b) = p.body else { continue };
                    let most = match at.as_str() {
                        "styleset" => usize::MAX,
                        "character-variant" => 2,
                        _ => 1,
                    };
                    let i = blocks.iter().position(|b| b.0 == *name).unwrap_or_else(|| {
                        blocks.push((name, Vec::new()));
                        blocks.len() - 1
                    });
                    features(&src[b.0..b.1], most, &mut blocks[i].1);
                }
                What::FontFeatures {
                    family: RefCell::new(out.text()),
                    blocks: RefCell::new(blocks),
                }
            }
            _ => return None,
        };
        Some(new_rule(what))
    }
    /// Where a scope begins and where it ends.
    fn scope(&self, mut c: Cur, place: Place) -> Option<[Option<Rc<SelectorList>>; 2]> {
        let names = self.names.borrow();
        let list = |c: &mut Cur, place: Place| -> Option<Rc<SelectorList>> {
            let from = c.at;
            if c.peek()? != &Token::Open('(') {
                return None;
            }
            c.enter()?;
            let text = &self.src[c.toks[from].to..c.toks[c.at - 1].from];
            let list = match place {
                Place::InStyle => select::parse_nested(text, &names),
                Place::InScope => select::parse_scoped(text, &names),
                _ => select::parse(text, &names),
            };
            let is_box = |s: &select::Selector| s.element().is_none();
            let list = list.ok().filter(|l| l.all.iter().all(is_box));
            list.map(Rc::new)
        };
        let start = match c.done() || c.word().is_some() {
            true => None,
            false => Some(list(&mut c, place)?),
        };
        let end = match c.take_word("to") {
            true => Some(list(&mut c, Place::InScope)?),
            false => None,
        };
        c.done().then_some([start, end])
    }
    fn import(&self, prelude: &[Tok]) -> Option<What> {
        let toks: Vec<Tok> = prelude
            .iter()
            .filter(|t| t.t != Token::White)
            .cloned()
            .collect();
        let mut c = Cur::new(&toks);
        let (url, asking) = address(&mut c)?;
        let mut layer = None;
        if c.take_word("layer") {
            layer = Some(String::new());
        } else if c.function().as_deref() == Some("layer") {
            let mut c2 = c;
            let inner = c2.enter()?;
            // One that names no layer is left for the queries, which fail.
            if let Some([one]) = layer_names(inner.toks).as_deref() {
                layer = Some(one.clone());
                c = c2;
            }
        }
        let mut supports = None;
        if c.function().as_deref() == Some("supports") {
            let from = c.at;
            c.enter()?;
            let last = &c.toks[c.at - 1];
            let to = if last.t == Token::Close(')') {
                last.from
            } else {
                last.to
            };
            let text = self.src[c.toks[from].to..to].trim();
            supports = Some(text.to_string());
        }
        let mut scope = None;
        if c.function().as_deref() == Some("scope") {
            scope = Some(self.scope(c.enter()?, Place::Group)?);
        }
        let rest = c.toks.get(c.at).map_or(0, |t| t.from);
        let list = if c.done() {
            vec![]
        } else {
            let rest: Vec<Tok> = prelude.iter().filter(|t| t.from >= rest).cloned().collect();
            media::parse_tokens(&rest)
        };
        Some(What::Import {
            url,
            asking: Box::new(asking),
            media: Rc::new(RefCell::new(list)),
            layer,
            supports,
            scope,
            sheet: RefCell::new(None),
        })
    }
}
fn scope_text([start, end]: &[Option<Rc<SelectorList>>; 2]) -> String {
    let mut out = String::new();
    if let Some(s) = start {
        out += &format!(" ({})", s.write(None));
    }
    if let Some(s) = end {
        out += &format!(" to ({})", s.write(None));
    }
    out
}
/// Selectors in `@scope`, which begin at the scope unless they say more.
fn scoped(src: &str, toks: &[Tok], names: &Names) -> Option<SelectorList> {
    select::scoped_tokens(src, toks, names).ok()
}

/// `add_name` keeps what a prefix stands for.
fn add_name(names: &mut Names, prefix: Option<&str>, uri: &str) {
    let ns = Namespace::from(uri);
    match prefix {
        None => names.default = Some(ns),
        Some(p) => {
            names.prefixes.retain(|x| x.0 != p);
            names.prefixes.push((p.into(), ns));
        }
    }
}
/// `@property` without a block. All that it does not say is as usual.
fn property_in_short(src: &str, prelude: &[Tok]) -> Option<What> {
    let at = prelude.iter().position(|t| t.t != Token::White)?;
    let Token::Ident(name) = &prelude[at].t else {
        return None;
    };
    if !name.starts_with("--") || name.len() < 3 {
        return None;
    }
    let rest = decl::verbatim(src, &prelude[at + 1..]);
    let (syntax, initial) = super::registry::in_short(rest)?;
    super::registry::check(&syntax, initial.as_deref()).ok()?;
    Some(What::Property {
        name: name.to_string(),
        syntax,
        inherits: true,
        initial,
    })
}
fn string_of(s: &str) -> Option<String> {
    match &value::tokens(s)[..] {
        [Tok {
            t: Token::Str(s), ..
        }] => Some(s.to_string()),
        _ => None,
    }
}
/// A string or `url()`, and how to ask for what is there.
fn address(c: &mut Cur) -> Option<(String, Asking)> {
    let s = match c.peek()? {
        Token::Str(s) | Token::Url(s) => s.to_string(),
        Token::Function(f) if ["url", "src"].iter().any(|n| f.eq_ignore_ascii_case(n)) => {
            let mut inner = c.enter()?;
            let Token::Str(s) = inner.next()? else {
                return None;
            };
            return Some((s.to_string(), Asking::read(&mut inner)?));
        }
        _ => return None,
    };
    c.at += 1;
    Some((s, Asking::default()))
}
/// Names of layers with dots in them, by commas.
fn layer_names(toks: &[Tok]) -> Option<Vec<String>> {
    if toks.is_empty() {
        return Some(vec![]);
    }
    let mut out = Vec::new();
    for part in toks.split(|t| t.t == Token::Comma) {
        let mut name = String::new();
        for (i, t) in part.iter().enumerate() {
            match &t.t {
                Token::Ident(s) if i % 2 == 0 && !is_wide(s) => name += &escaped(s),
                Token::Delim('.') if i % 2 == 1 => name.push('.'),
                _ => return None,
            }
            if i > 0 && part[i - 1].to != t.from {
                return None;
            }
        }
        if part.len() % 2 == 0 {
            return None;
        }
        out.push(name);
    }
    Some(out)
}
/// Name and query of each condition, to be read and to be asked.
type Conditions = (Vec<(String, String)>, Vec<(String, Option<media::Cond>)>);
fn containers(src: &str, toks: &[Tok]) -> Option<Conditions> {
    let mut out = Vec::new();
    let mut asks = Vec::new();
    for part in super::fill::split(toks, &Token::Comma) {
        let mut rest = part;
        let (mut name, mut called) = (String::new(), String::new());
        if let Some(Token::Ident(s)) = part.first().map(|t| &t.t) {
            if ["none", "and", "or", "not", "default"]
                .iter()
                .all(|w| !s.eq_ignore_ascii_case(w))
                && !is_wide(s)
            {
                name = escaped(s);
                called = s.to_string();
                rest = &part[1..];
            }
        }
        if name.is_empty() && rest.is_empty() {
            return None;
        }
        let good =
            |t: &Tok| matches!(&t.t, Token::Open('(') | Token::Function(_)) || t.t.is_ident("not");
        if rest.first().is_some_and(|t| !good(t)) {
            return None;
        }
        let cond = media::of_container(src, rest);
        if cond.is_none() && !rest.is_empty() {
            return None;
        }
        out.push((name, cond.as_ref().map_or(String::new(), media::Cond::text)));
        asks.push((called, cond));
    }
    Some((out, asks))
}
/// Where in an animation a keyframe is, in parts of a hundred: of all of it, or
/// of a part of the way of its timeline that has a name.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct KeyAt {
    pub on: Option<Stretch>,
    pub at: f64,
}
impl KeyAt {
    /// What it says where it is not a part of all of the animation.
    pub fn place(&self) -> Option<timelines::Place> {
        let far = format!("{}%", self.at).into();
        let on = Some(self.on?);
        Some(timelines::Place { on, far })
    }
}
pub fn keys(toks: &[Tok]) -> Option<Vec<KeyAt>> {
    let toks: Vec<Tok> = toks
        .iter()
        .filter(|t| t.t != Token::White)
        .cloned()
        .collect();
    let mut out = Vec::new();
    for part in toks.split(|t| t.t == Token::Comma) {
        let share = |t: &Tok| match &t.t {
            Token::Percent(n) => Some(n.value),
            _ => None,
        };
        let plain = |at: f64| KeyAt { on: None, at };
        out.push(match part {
            [t] if t.t.is_ident("from") => plain(0.0),
            [t] if t.t.is_ident("to") => plain(100.0),
            [t] => plain(share(t).filter(|n| (0.0..=100.0).contains(n))?),
            [t, far] => {
                let Token::Ident(name) = &t.t else {
                    return None;
                };
                KeyAt {
                    on: Some(Stretch::read(name)?),
                    at: share(far)?,
                }
            }
            _ => return None,
        });
    }
    Some(out)
}
pub fn keys_of(text: &str) -> Option<Vec<KeyAt>> {
    let toks = kobo_dom::token::all(text);
    keys(&toks)
}
fn page_selector(toks: &[Tok]) -> Option<String> {
    let first = toks.iter().position(|t| t.t != Token::White);
    let last = toks.iter().rposition(|t| t.t != Token::White);
    let (Some(a), Some(b)) = (first, last) else {
        return Some(String::new());
    };
    let mut lists = Vec::new();
    for part in toks[a..=b].split(|t| t.t == Token::Comma) {
        let from = part.iter().position(|t| t.t != Token::White)?;
        let to = part.iter().rposition(|t| t.t != Token::White)?;
        let mut out = String::new();
        let mut it = part[from..=to].iter().peekable();
        if let Some(Tok {
            t: Token::Ident(s), ..
        }) = it.peek()
        {
            out = escaped(s);
            it.next();
        }
        while let Some(t) = it.next() {
            if t.t != Token::Colon {
                return None;
            }
            let Token::Ident(s) = &it.next()?.t else {
                return None;
            };
            let s = s.to_ascii_lowercase();
            if !matches!(&*s, "first" | "left" | "right" | "blank") {
                return None;
            }
            out.push(':');
            out += &s;
        }
        lists.push(out);
    }
    Some(lists.join(", "))
}
pub fn page_selector_of(text: &str) -> Option<String> {
    let toks = kobo_dom::token::all(text);
    page_selector(&toks)
}
fn features(text: &str, most: usize, out: &mut Features) {
    let mut c = Contents::new(text);
    while let Some((name, toks, end)) = {
        while let Some(t) = c.tokens().next() {
            if !matches!(t.t, Token::White | Token::Semicolon) {
                break;
            }
            c.pos = t.to;
        }
        declaration(text, c.pos)
    } {
        c.pos = end;
        let nums: Option<Vec<u32>> = toks
            .iter()
            .filter(|t| t.t != Token::White)
            .map(|t| match &t.t {
                Token::Number(n) if n.int && n.value >= 0.0 => Some(n.value as u32),
                _ => None,
            })
            .collect();
        if let Some(n) = nums.filter(|n| (1..=most).contains(&n.len())) {
            match out.iter_mut().find(|f| f.0 == name) {
                Some(f) => f.1 = n,
                None => out.push((name, n)),
            }
        }
    }
}

/// Why a rule could not be put in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Syntax,
    Place,
    /// `@namespace` after rules that may already use names.
    State,
}

/// Reads a text that is one rule and nothing else.
pub fn single(text: &str, names: &RefCell<Names>, place: Place) -> Result<Rc<Rule>, Refused> {
    single_in(text, names, Holds::Properties, place, 0)
}
/// The same for a rule that goes into others, so many of them, or that is read
/// as its sheet was.
pub fn single_in(
    text: &str,
    names: &RefCell<Names>,
    holds: Holds,
    place: Place,
    depth: usize,
) -> Result<Rc<Rule>, Refused> {
    let src: Rc<str> = kobo_dom::token::preprocess(text).into();
    let r = Reader {
        src: src.clone(),
        names,
        holds,
        depth: Cell::new(depth),
    };
    let mut c = Contents::new(&src);
    let skip = |c: &mut Contents| {
        while let Some(t) = c.tokens().next() {
            if t.t != Token::White {
                return;
            }
            c.pos = t.to;
        }
    };
    skip(&mut c);
    let p = c.rule(false).ok_or(Refused::Syntax)?;
    skip(&mut c);
    if c.pos < src.len() {
        return Err(Refused::Syntax);
    }
    let import = matches!(p.at.as_deref(), Some("import" | "namespace")) && p.body.is_none();
    if import && !matches!(place, Place::Top | Place::InKeyframes) {
        return Err(Refused::Place);
    }
    let alone = [
        "font-face",
        "page",
        "keyframes",
        "property",
        "counter-style",
    ];
    let in_style = matches!(place, Place::InStyle);
    if in_style && p.at.as_deref().is_some_and(|a| alone.contains(&a)) {
        return Err(Refused::Place);
    }
    r.rule(p, place).ok_or(Refused::Syntax)
}
/// Whether a rule with this name says something to us somewhere.
pub fn is_at_rule(name: &str) -> bool {
    const KNOWN: &[&str] = &[
        "annotation",
        "character-variant",
        "container",
        "counter-style",
        "custom-media",
        "font-face",
        "font-feature-values",
        "font-palette-values",
        "function",
        "import",
        "keyframes",
        "-webkit-keyframes",
        "layer",
        "media",
        "namespace",
        "ornaments",
        "page",
        "position-try",
        "property",
        "scope",
        "starting-style",
        "styleset",
        "stylistic",
        "supports",
        "swash",
        "view-transition",
    ];
    KNOWN.contains(&name)
}
/// Declarations alone, as may be put into a nested group.
pub fn loose(text: &str, holds: Holds) -> Option<Rc<Rule>> {
    let block = block_of(&kobo_dom::token::preprocess(text), holds);
    (!block.list.is_empty()).then(|| new_rule(What::Nested(Body::ready(block))))
}

impl Sheet {
    pub fn new(source: &str, base: &str) -> Sheet {
        let text: Rc<str> = kobo_dom::token::preprocess(source).into();
        super::decl::look_ahead(&text);
        Sheet {
            owner: Cell::new(None),
            owner_rule: RefCell::new(Weak::new()),
            href: None,
            base: base.into(),
            policy: None,
            title: RefCell::default(),
            media: Media::default(),
            disabled: Cell::new(false),
            made_in: None,
            is_old: false,
            closed: false,
            busy: Cell::new(false),
            changed: Cell::new(false),
            stamp: Cell::new(0),
            names: RefCell::new(Names::default()),
            source: RefCell::new(Some(text.clone())),
            text,
            rules: RefCell::new(Vec::new()),
        }
    }
    /// Consecutive copies of plain inline rules have the same effect as
    /// their last copy. Keep distinct sheets for CSSOM and never skip an
    /// at-rule (imports, anonymous layers, scopes and names have identity).
    pub(super) fn repeats(&self, other: &Sheet) -> bool {
        let plain = |s: &Sheet| {
            s.owner.get().is_some()
                && s.href.is_none()
                && s.stamp.get() == 0
                && !s.disabled.get()
                && s.media.borrow().is_empty()
        };
        self.text == other.text
            && plain(self)
            && plain(other)
            && self.is_old == other.is_old
            && self.base == other.base
            && !self.text.contains('@')
    }
    /// How much is told of whoever asks for what it names. What stands in the
    /// page itself goes by the rules of the page.
    pub fn policy(&self) -> &'static str {
        match self.href {
            Some(_) => self.policy.unwrap_or("strict-origin-when-cross-origin"),
            None => "",
        }
    }
    /// The rules, read now if nobody asked before.
    pub fn rules(self: &Rc<Sheet>) -> Ref<'_, Rules> {
        let source = self.source.borrow_mut().take();
        if let Some(src) = source {
            let r = Reader {
                src,
                names: &self.names,
                holds: Holds::of_page(self.is_old),
                depth: Cell::new(0),
            };
            let rules = r.sheet();
            for r in &rules {
                r.settle(&Weak::new(), &Rc::downgrade(self));
            }
            *self.rules.borrow_mut() = rules;
        }
        self.rules.borrow()
    }
    /// Its rules are not those of its text any more.
    pub fn touched(&self) {
        self.changed.set(true);
        self.renewed();
    }
    /// Its rules are others, or those of a sheet it has as a part of its own.
    pub fn renewed(&self) {
        self.stamp.set(self.stamp.get() + 1);
        // Those that import it have it as a part of their own.
        let home = |r: &RefCell<Weak<Rule>>| r.borrow().upgrade()?.home();
        let mut at = home(&self.owner_rule);
        for _ in 0..32 {
            let Some(s) = at else { break };
            s.stamp.set(s.stamp.get() + 1);
            at = home(&s.owner_rule);
        }
    }
    /// Roughly how many bytes it takes.
    pub fn weigh(&self) -> usize {
        let mut sum = 500 + self.text.len();
        if self.source.borrow().is_some() {
            return sum;
        }
        let mut work: Vec<Rc<Rule>> = self.rules.borrow().clone();
        while let Some(r) = work.pop() {
            sum += 400;
            if let Some(b) = r.what.body() {
                sum += (b.range.1 - b.range.0) as usize * 2;
                sum += b.block.get().map_or(0, |b| b.borrow().list.len() * 60);
            }
            if let What::Style { selectors, .. } = &r.what {
                sum += selectors.borrow().weigh();
            }
            work.extend(r.what.rules().iter().flat_map(|r| r.borrow().clone()));
        }
        sum
    }
    /// Whether it was made from this text and has not been looked into, or
    /// not changed since.
    pub fn is_from(&self, text: &str) -> bool {
        *self.text == *kobo_dom::token::preprocess(text)
    }
    /// Whether its text has an `@import` somewhere, which may be a comment.
    pub fn may_import(&self) -> bool {
        let t = self.text.as_bytes();
        let mark = b"@import";
        t.windows(mark.len()).any(|w| w.eq_ignore_ascii_case(mark))
    }
    /// Puts other text in its place.
    pub fn replace(self: &Rc<Sheet>, text: &str) {
        drop(self.rules());
        for r in self.rules.take() {
            r.settle(&Weak::new(), &Weak::new());
        }
        *self.names.borrow_mut() = Names::default();
        let text = kobo_dom::token::preprocess(text);
        super::decl::look_ahead(&text);
        *self.source.borrow_mut() = Some(text.into());
        // Imports have no place in a sheet that a script made.
        drop(self.rules());
        self.rules
            .borrow_mut()
            .retain(|r| !matches!(r.what, What::Import { .. }));
        self.touched();
    }
    pub fn insert(self: &Rc<Sheet>, at: usize, rule: Rc<Rule>) -> Result<(), Refused> {
        {
            let rules = self.rules();
            let head = |r: &Rule| match r.what {
                What::Import { .. } => 0,
                What::Namespace { .. } => 1,
                What::Layers(_) => 3,
                _ => 2,
            };
            let own = head(&rule);
            let before = rules[..at].iter().map(|r| head(r)).filter(|h| *h < 3).max();
            let after = rules[at..].iter().map(|r| head(r)).filter(|h| *h < 3).min();
            let wrong = match own {
                3 => false,
                _ => before.is_some_and(|b| b > own) || after.is_some_and(|a| a < own),
            };
            if wrong {
                return Err(Refused::Place);
            }
            if own == 1 && rules.iter().any(|r| head(r) >= 2) {
                return Err(Refused::State);
            }
        }
        if let What::Namespace { prefix, uri } = &rule.what {
            add_name(&mut self.names.borrow_mut(), prefix.as_deref(), uri);
        }
        rule.settle(&Weak::new(), &Rc::downgrade(self));
        self.rules.borrow_mut().insert(at, rule);
        self.touched();
        Ok(())
    }
    pub fn remove(self: &Rc<Sheet>, at: usize) -> Result<Rc<Rule>, Refused> {
        {
            let rules = self.rules();
            let names =
                |r: &Rc<Rule>| matches!(r.what, What::Namespace { .. } | What::Import { .. });
            if matches!(rules[at].what, What::Namespace { .. }) && !rules.iter().all(names) {
                return Err(Refused::State);
            }
        }
        let r = self.rules.borrow_mut().remove(at);
        r.settle(&Weak::new(), &Weak::new());
        if matches!(r.what, What::Namespace { .. }) {
            let mut names = Names::default();
            for r in self.rules.borrow().iter() {
                if let What::Namespace { prefix, uri } = &r.what {
                    add_name(&mut names, prefix.as_deref(), uri);
                }
            }
            *self.names.borrow_mut() = names;
        }
        self.touched();
        Ok(r)
    }
    /// All its rules as text.
    pub fn text(self: &Rc<Sheet>) -> String {
        let all: Vec<String> = self.rules().iter().map(|r| r.text()).collect();
        all.join("\n")
    }
}

impl Rule {
    /// Says to a rule and all in it where they are now.
    fn settle(self: &Rc<Rule>, parent: &Weak<Rule>, sheet: &Weak<Sheet>) {
        *self.parent.borrow_mut() = parent.clone();
        let mut work = vec![self.clone()];
        while let Some(r) = work.pop() {
            *r.sheet.borrow_mut() = sheet.clone();
            r.forget_full();
            if let Some(rules) = r.what.rules() {
                for c in rules.borrow().iter() {
                    *c.parent.borrow_mut() = Rc::downgrade(&r);
                    work.push(c.clone());
                }
            }
        }
    }
    fn forget_full(&self) {
        if let What::Style { full, .. } = &self.what {
            *full.borrow_mut() = None;
        }
    }
    /// The sheet it is in.
    pub fn home(&self) -> Option<Rc<Sheet>> {
        self.sheet.borrow().upgrade()
    }
    pub fn above(&self) -> Option<Rc<Rule>> {
        self.parent.borrow().upgrade()
    }
    /// What a rule put into this one may be.
    pub fn place(&self) -> Place {
        match &self.what {
            What::Style { .. } => return Place::InStyle,
            What::Page { .. } => return Place::InPage,
            What::Keyframes { .. } => return Place::InKeyframes,
            What::Scope { .. } => return Place::InScope,
            What::Function { .. } => return Place::InFunction,
            _ => {}
        }
        let mut at = self.above();
        while let Some(r) = at {
            match r.what {
                What::Style { .. } => return Place::InStyle,
                What::Scope { .. } => return Place::InScope,
                What::Function { .. } => return Place::InFunction,
                _ => at = r.above(),
            }
        }
        Place::Group
    }
    pub fn insert(self: &Rc<Rule>, at: usize, rule: Rc<Rule>) {
        rule.settle(&Rc::downgrade(self), &self.sheet.borrow().clone());
        if let Some(rules) = self.what.rules() {
            rules.borrow_mut().insert(at, rule);
        }
        self.touched();
    }
    pub fn remove(self: &Rc<Rule>, at: usize) -> Option<Rc<Rule>> {
        let r = self.what.rules()?.borrow_mut().remove(at);
        r.settle(&Weak::new(), &Weak::new());
        self.touched();
        Some(r)
    }
    /// Notes that a script changed the sheet.
    pub fn touched(&self) {
        self.stamp.set(self.stamp.get() + 1);
        if let Some(s) = self.home() {
            s.touched();
        }
    }
    /// The selectors with every `&` filled in.
    pub fn full(&self) -> Option<Rc<SelectorList>> {
        let What::Style {
            selectors, full, ..
        } = &self.what
        else {
            return None;
        };
        if let Some(f) = &*full.borrow() {
            return Some(f.clone());
        }
        let out = self.filled(&selectors.borrow().clone());
        *full.borrow_mut() = Some(out.clone());
        Some(out)
    }
    /// Selectors of this rule with every `&` filled in.
    pub fn filled(&self, own: &Rc<SelectorList>) -> Rc<SelectorList> {
        if !(own.has_nest() || own.is_relative()) {
            return own.clone();
        }
        let mut at = self.above();
        let mut outer = None;
        while let Some(r) = at {
            if let Some(f) = r.full() {
                outer = Some(f);
                break;
            }
            if let What::Scope { .. } = r.what {
                break;
            }
            at = r.above();
        }
        Rc::new(own.nested_in(outer.as_ref()))
    }
    /// Puts other selectors in. `false` if the text has none.
    pub fn set_selectors(self: &Rc<Rule>, text: &str) -> bool {
        let What::Style { selectors, .. } = &self.what else {
            return false;
        };
        let names = match self.home() {
            Some(s) => s.names.borrow().clone(),
            None => Names::default(),
        };
        let read = match self.above().map(|p| p.place()) {
            Some(Place::InStyle) => select::parse_nested(text, &names),
            Some(Place::InScope) => select::parse_scoped(text, &names),
            _ => select::parse(text, &names),
        };
        let Ok(l) = read else { return false };
        *selectors.borrow_mut() = Rc::new(l);
        let (parent, sheet) = (self.parent.borrow().clone(), self.sheet.borrow().clone());
        self.settle(&parent, &sheet);
        self.touched();
        true
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        let quoted = |s: &str| {
            let mut out = String::new();
            write_string(&mut out, s);
            out
        };
        let block = |head: String, b: &Body| {
            let t = b.get().text();
            if t.is_empty() {
                format!("{head} {{ }}")
            } else {
                format!("{head} {{ {t} }}")
            }
        };
        let group = |head: String, rules: &RefCell<Rules>| {
            let mut out = head + " {\n";
            for r in rules.borrow().iter() {
                indented(&mut out, &r.text());
            }
            out + "}"
        };
        match &self.what {
            What::Style {
                selectors,
                body,
                rules,
                ..
            } => {
                let default = self.home().and_then(|s| s.names.borrow().default.clone());
                out += &selectors.borrow().write(default.as_ref());
                if rules.borrow().is_empty() {
                    return block(out, body);
                }
                let t = body.get().text();
                out += " {\n";
                if !t.is_empty() {
                    indented(&mut out, &t);
                }
                for r in rules.borrow().iter() {
                    indented(&mut out, &r.text());
                }
                out + "}"
            }
            What::Nested(b) => b.get().text(),
            What::Import {
                url,
                asking,
                media,
                layer,
                supports,
                scope,
                ..
            } => {
                out = format!("@import url({}{})", quoted(url), asking.text());
                match layer.as_deref() {
                    Some("") => out += " layer",
                    Some(l) => out += &format!(" layer({l})"),
                    None => {}
                }
                if let Some(s) = supports {
                    out += &format!(" supports({s})");
                }
                if let Some(s) = scope {
                    out += &format!(" scope({})", scope_text(s).trim());
                }
                let m = media::text(&media.borrow());
                if !m.is_empty() {
                    out.push(' ');
                    out += &m;
                }
                out + ";"
            }
            What::Media { media, rules } => {
                group(format!("@media {}", media::text(&media.borrow())), rules)
            }
            What::Supports { text, rules, .. } => group(format!("@supports {text}"), rules),
            What::Layer { name, rules } if name.is_empty() => group("@layer".into(), rules),
            What::Layer { name, rules } => group(format!("@layer {name}"), rules),
            What::Layers(names) => format!("@layer {};", names.join(", ")),
            What::Container { rules, .. } => {
                group(format!("@container {}", self.what.condition()), rules)
            }
            What::Scope { start, end, rules } => {
                out = "@scope".to_string() + &scope_text(&[start.clone(), end.clone()]);
                group(out, rules)
            }
            What::Starting { rules } => group("@starting-style".into(), rules),
            What::Page {
                selector,
                body,
                rules,
            } => {
                let s = selector.borrow();
                let head = if s.is_empty() {
                    "@page".to_string()
                } else {
                    format!("@page {s}")
                };
                if rules.borrow().is_empty() {
                    return block(head, body);
                }
                let mut parts = vec![body.get().text()];
                parts.extend(rules.borrow().iter().map(|r| r.text()));
                parts.retain(|p| !p.is_empty());
                format!("{head} {{ {} }}", parts.join(" "))
            }
            What::Margin { name, body } => block(format!("@{name}"), body),
            What::Keyframes { name, rules } => {
                let n = name.borrow();
                let mut head = String::from("@keyframes ");
                if is_wide(&n)
                    || ["none", "default"]
                        .iter()
                        .any(|w| n.eq_ignore_ascii_case(w))
                {
                    write_string(&mut head, &n);
                } else {
                    write_ident(&mut head, &n);
                }
                group(head, rules)
            }
            What::Keyframe { keys, body } => block(key_text(&keys.borrow()), body),
            What::FontFace(b) => block("@font-face".into(), b),
            What::CounterStyle { name, body } => {
                block(format!("@counter-style {}", escaped(&name.borrow())), body)
            }
            What::FontPalette { name, body } => {
                block(format!("@font-palette-values {}", escaped(name)), body)
            }
            What::PositionTry { name, body } => {
                block(format!("@position-try {}", escaped(name)), body)
            }
            What::Function {
                name,
                takes,
                returns,
                rules,
            } => {
                let takes: Vec<String> = takes.iter().map(taken_text).collect();
                out = format!("@function {}({})", escaped(name), takes.join(", "));
                if returns != "*" {
                    out += &format!(" returns {}", type_text(returns));
                }
                out += " { ";
                for r in rules.borrow().iter() {
                    out += &r.text();
                    out.push(' ');
                }
                out + "}"
            }
            What::ViewTransition(b) => block("@view-transition".into(), b),
            What::FontFeatures { family, blocks } => {
                out = format!("@font-feature-values {} {{ ", family.borrow());
                for (name, all) in blocks.borrow().iter() {
                    out += &format!("@{name} {{ ");
                    for (n, v) in all {
                        let v: Vec<String> = v.iter().map(u32::to_string).collect();
                        out += &format!("{}: {}; ", escaped(n), v.join(" "));
                    }
                    out += "} ";
                }
                out + "}"
            }
            What::Namespace { prefix, uri } => {
                out = "@namespace ".into();
                if let Some(p) = prefix {
                    write_ident(&mut out, p);
                    out.push(' ');
                }
                out + &format!("url({});", quoted(uri))
            }
            What::Property {
                name,
                syntax,
                inherits,
                initial,
            } => {
                out = format!(
                    "@property {} {{ syntax: {}; inherits: {inherits};",
                    escaped(name),
                    quoted(syntax)
                );
                if let Some(i) = initial {
                    out += &format!(" initial-value: {i};");
                }
                out + " }"
            }
            What::CustomMedia { name, fixed, media } => {
                out = format!("@custom-media {}", escaped(name));
                let t = match fixed {
                    Some(b) => b.to_string(),
                    None => media::text(&media.borrow()),
                };
                if !t.is_empty() {
                    out.push(' ');
                    out += &t;
                }
                out + ";"
            }
        }
    }
}
/// What stands before the block of `@function`: its name, what it takes, and
/// the type of what it gives.
fn function(src: &str, toks: &[Tok]) -> Option<(String, Vec<Taken>, String)> {
    let Token::Function(name) = &toks.first()?.t else {
        return None;
    };
    if !name.starts_with("--") || name.len() == 2 {
        return None;
    }
    let end = value::close_of(toks, 0);
    let rest = toks.get(end + 1..)?;
    let inner = toks.get(1..end)?;
    let mut takes: Vec<Taken> = Vec::new();
    if !inner.is_empty() {
        for part in fill::split(inner, &Token::Comma) {
            let one = taken(src, part)?;
            if takes.iter().any(|t| t.name == one.name) {
                return None;
            }
            takes.push(one);
        }
    }
    let returns = match rest {
        [] => "*".into(),
        [word, kind @ ..] if word.t.is_ident("returns") => type_of(src, kind)?,
        _ => return None,
    };
    Some((name.to_string(), takes, returns))
}
fn taken(src: &str, toks: &[Tok]) -> Option<Taken> {
    let (first, rest) = toks.split_first()?;
    let Token::Ident(name) = &first.t else {
        return None;
    };
    if !name.starts_with("--") {
        return None;
    }
    let kind = fill::split(rest, &Token::Colon).first()?.len();
    let syntax = match &rest[..kind] {
        [] => "*".into(),
        kind => type_of(src, kind)?,
    };
    let instead = match rest.get(kind + 1..) {
        None => None,
        Some([]) => return None,
        Some(toks) => {
            let text = decl::verbatim(src, toks);
            let is_open = toks
                .iter()
                .any(|t| matches!(&t.t, Token::Function(f) if fill::is_later(f)));
            let fits = decl::is_custom_value(src, toks)
                && (is_open || super::registry::read(&syntax, text).is_some());
            fits.then_some(())?;
            Some(text.into())
        }
    };
    Some(Taken {
        name: (&**name).into(),
        syntax,
        instead,
    })
}
/// A type: one word of a syntax, or a whole one in `type()`.
fn type_of(src: &str, toks: &[Tok]) -> Option<String> {
    let first = toks.first()?;
    let text = match &first.t {
        Token::Function(f) if f.eq_ignore_ascii_case("type") => {
            let end = value::close_of(toks, 0);
            (end + 1 == toks.len()).then_some(())?;
            decl::verbatim(src, toks.get(1..end)?)
        }
        _ => {
            let is_many = |t: &Tok| t.t == Token::Delim('|');
            let is_any = first.t == Token::Delim('*');
            (!is_any && !toks.iter().any(is_many)).then_some(())?;
            decl::verbatim(src, toks)
        }
    };
    super::registry::is_syntax(text).then(|| text.trim().to_string())
}
fn type_text(syntax: &str) -> String {
    match syntax.contains('|') {
        true => format!("type({syntax})"),
        false => syntax.into(),
    }
}
fn taken_text(t: &Taken) -> String {
    let mut out = escaped(&t.name);
    if t.syntax != "*" {
        out.push(' ');
        out += &type_text(&t.syntax);
    }
    if let Some(i) = &t.instead {
        out += &format!(": {i}");
    }
    out
}
/// One rule or run of declarations of a block, on a line of its own. What is in
/// it is not moved further in.
fn indented(out: &mut String, text: &str) {
    if !text.is_empty() {
        out.push_str("  ");
        out.push_str(text);
        out.push('\n');
    }
}
pub fn key_text(keys: &[KeyAt]) -> String {
    let text = |k: &KeyAt| match k.on {
        Some(on) => format!("{} {}%", on.name(), value::number(k.at)),
        None => value::number(k.at) + "%",
    };
    let all: Vec<String> = keys.iter().map(text).collect();
    all.join(", ")
}
impl What {
    /// The rules inside, for a rule that has some.
    pub fn rules(&self) -> Option<&RefCell<Rules>> {
        match self {
            What::Style { rules, .. }
            | What::Media { rules, .. }
            | What::Supports { rules, .. }
            | What::Layer { rules, .. }
            | What::Container { rules, .. }
            | What::Scope { rules, .. }
            | What::Starting { rules }
            | What::Page { rules, .. }
            | What::Function { rules, .. }
            | What::Keyframes { rules, .. } => Some(rules),
            _ => None,
        }
    }
    pub fn body(&self) -> Option<&Body> {
        match self {
            What::Style { body, .. }
            | What::Nested(body)
            | What::Page { body, .. }
            | What::Margin { body, .. }
            | What::Keyframe { body, .. }
            | What::FontFace(body)
            | What::CounterStyle { body, .. }
            | What::FontPalette { body, .. }
            | What::PositionTry { body, .. }
            | What::ViewTransition(body) => Some(body),
            _ => None,
        }
    }
    /// The condition of a group that has one, as text.
    pub fn condition(&self) -> String {
        match self {
            What::Media { media, .. } => media::text(&media.borrow()),
            What::Supports { text, .. } => text.clone(),
            What::Container { conditions, .. } => {
                let all: Vec<String> = conditions
                    .iter()
                    .map(|(n, q)| match (n.is_empty(), q.is_empty()) {
                        (true, _) => q.clone(),
                        (_, true) => n.clone(),
                        _ => format!("{n} {q}"),
                    })
                    .collect();
                all.join(", ")
            }
            _ => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(s: &str) -> Rc<Sheet> {
        Rc::new(Sheet::new(s, "http://a.test/"))
    }
    fn shown(s: &str) -> String {
        sheet(s).text()
    }

    #[test]
    fn brackets_far_too_deep_in_each_other_come_to_nothing_at_once() {
        let deep = |open: &str, n: usize| open.repeat(n) + "1px" + &")".repeat(n);
        let start = std::time::Instant::now();
        for open in ["calc(", "(", "min(", "var(--a,", "env(a,"] {
            let value = deep(open, 10_000);
            let rules = format!("a{{width:{value};--b:{value}}} @supports (width:{value}) {{}}");
            // A question nobody can read is no rule at all.
            assert_eq!(sheet(&rules).rules().len(), 1, "{open}");
            assert!(!super::super::media::declaration("width", &value), "{open}");
        }
        for (open, close) in [
            ("@container (", ")"),
            ("@media (", ")"),
            ("@supports (", ")"),
        ] {
            let rest = open.split_once(' ').map_or("", |o| o.1);
            let n = 10_000;
            let text = open.to_string() + &rest.repeat(n) + "width>1px" + &close.repeat(n + 1);
            sheet(&(text + "{b{color:red}}")).rules();
        }
        assert!(super::super::media::declaration(
            "width",
            &deep("calc(", 30)
        ));
        assert!(super::super::media::declaration(
            "width",
            &deep("var(--a,", 60)
        ));
        let took = start.elapsed();
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
    }
    #[test]
    fn rules_far_too_deep_in_each_other_are_left_out() {
        for open in ["@media all{", "@supports (color:red){", "b{", "@scope (b){"] {
            let text = open.repeat(30_000) + "i{color:red}";
            let s = sheet(&(text + &"}".repeat(30_000) + "u{color:red}"));
            assert_eq!(s.rules().len(), 2, "{open}");
            let mut depth = 0;
            let mut at = Some(s.rules()[0].clone());
            while let Some(r) = at {
                depth += 1;
                at = r.what.rules().and_then(|r| r.borrow().first().cloned());
            }
            assert_eq!(depth, DEEPEST, "{open}");
        }
    }
    #[test]
    fn text_of_megabytes_where_a_rule_was_to_be_is_none_and_the_next_one_counts() {
        let long = "a ".repeat(kobo_dom::token::MOST);
        for one in [
            format!("{long} {{ color: red }}"),
            format!("@media {long} {{ a {{ color: red }} }}"),
            format!("@page {long};"),
        ] {
            let kept = sheet(&(one + " b { color: red }"));
            let last = kept.rules().last().map(|r| r.text());
            assert_eq!(last.as_deref(), Some("b { color: red; }"));
        }
        let s = sheet(&format!("a {{ --x: {long}; width: {long}; color: red }}"));
        assert_eq!(s.text(), "a { color: red; }");
        // A long word is one token however long it is.
        let word = "a".repeat(kobo_dom::token::MOST * 3);
        assert!(shown(&format!("a {{ --x: {word} }}")).len() > word.len());
    }

    #[test]
    fn rules_are_written_in_the_usual_form() {
        assert_eq!(shown("a{color:red;color:12}"), "a { color: red; }");
        assert_eq!(
            shown("@media screen{a{}b{top:1px}}"),
            "@media screen {\n  a { }\n  b { top: 1px; }\n}"
        );
        assert_eq!(
            shown("a{top:1px;&:hover{left:2px}right:3px}"),
            "a {\n  top: 1px;\n  &:hover { left: 2px; }\n  right: 3px;\n}"
        );
        assert_eq!(
            shown("@import 'x' layer(a.b) screen;"),
            "@import url(\"x\") layer(a.b) screen;"
        );
        assert_eq!(
            shown("@font-face{font-family:x;src:url(a) format('woff2')}"),
            "@font-face { font-family: x; src: url(\"a\") format(\"woff2\"); }"
        );
    }

    #[test]
    fn a_broken_rule_takes_nothing_else_with_it() {
        assert_eq!(shown("a[ {top:1px} b{top:2px}"), "");
        assert_eq!(shown("a:: {top:1px} b{top:2px}"), "b { top: 2px; }");
        assert_eq!(shown("a{top 1px;left:2px}"), "a { left: 2px; }");
        assert_eq!(shown("a{top:1px;x{y;z}"), "a {\n  top: 1px;\n  & x { }\n}");
        assert_eq!(shown("--x:hover{top:1px} b{top:2px}"), "b { top: 2px; }");
        assert_eq!(shown("@x y; b{top:2px"), "b { top: 2px; }");
    }

    #[test]
    fn imports_count_only_at_the_start() {
        let s = sheet("@charset 'x'; @layer a; @import 'a'; b{} @import 'b';");
        assert_eq!(s.rules().len(), 3);
        let r = single("@import 'c';", &s.names, Place::Top).ok();
        let r = r.map(|r| s.insert(3, r));
        assert_eq!(r, Some(Err(Refused::Place)));
    }

    #[test]
    fn an_address_may_say_how_its_file_is_asked_for() {
        for (s, is) in [
            (
                "@import url('x' referrer-policy(no-referrer) Cross-Origin(anonymous)) screen;",
                "@import url(\"x\" cross-origin(anonymous) referrer-policy(no-referrer)) screen;",
            ),
            (
                "a{background-image:url('x' integrity('y'))}",
                "a { background-image: url(\"x\" integrity(\"y\")); }",
            ),
        ] {
            assert_eq!(shown(s), is);
        }
        for twice in [
            "integrity('y') integrity('z')",
            "cross-origin(some)",
            "other(y)",
        ] {
            let s = format!("a{{background-image:url('x' {twice})}}");
            assert_eq!(shown(&s), "a { }");
        }
    }
    #[test]
    fn a_name_for_letters_said_twice_keeps_its_place_and_has_the_last_numbers() {
        let of = |s: &str| {
            let sheet = sheet(s);
            let rules = sheet.rules();
            let What::FontFeatures { blocks, .. } = &rules[0].what else {
                panic!("another rule");
            };
            format!("{:?}", blocks.borrow())
        };
        assert_eq!(
            of(
                "@font-feature-values a{@styleset{x:1 2;y:3} @swash{z:1;w:1 2}
                @styleset{x:4} @character-variant{v:1 2;u:1 2 3}}"
            ),
            "[(\"styleset\", [(\"x\", [4]), (\"y\", [3])]), (\"swash\", [(\"z\", [1])]), \
             (\"character-variant\", [(\"v\", [1, 2])])]"
        );
    }
    #[test]
    fn a_palette_has_colors_that_are_the_same_everywhere() {
        let palette = |s: &str| shown(&format!("@font-palette-values --a{{{s}}}"));
        assert_eq!(
            palette("font-family:b;override-colors:0 red"),
            "@font-palette-values --a { font-family: b; override-colors: 0 red; }"
        );
        for s in [
            "font-family:serif",
            "override-colors:0 currentcolor",
            "override-colors:0 color-mix(in lch, red, canvas)",
            "base-palette:sibling-index()",
        ] {
            assert_eq!(palette(s), "@font-palette-values --a { }", "{s}");
        }
    }
    #[test]
    fn a_nested_rule_knows_what_it_is_nested_in() {
        let s = sheet("a,b{@media all{c &{top:1px}}}");
        let media = s.rules()[0].what.rules().map(|r| r.borrow()[0].clone());
        let inner = media.and_then(|m| m.what.rules().map(|r| r.borrow()[0].clone()));
        let full = inner.and_then(|r| r.full()).map(|f| f.to_string());
        assert_eq!(full.as_deref(), Some("c :is(a, b)"));
    }
}

#[cfg(test)]
mod sizes {
    use super::*;
    use std::mem::size_of;

    /// A page may have thirty thousand rules.
    #[test]
    fn what_there_is_many_of_stays_small() {
        assert!(size_of::<Rule>() <= 168);
        assert!(size_of::<Body>() <= 56);
        assert!(size_of::<kobo_dom::select::Part>() <= 48);
        assert!(size_of::<kobo_dom::select::Selector>() <= 48);
        assert!(size_of::<super::super::decl::Decl>() <= 48);
        assert!(size_of::<super::super::index::Entry>() <= 64);
    }
}
