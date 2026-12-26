//! XPath 1.0: `document.evaluate`.
//!
//! An expression is read once into a tree of [`Expr`] and can then be asked of
//! any node. Attributes count as nodes in XPath, but making an `Attr` node for
//! each one looked at would be a waste, so inside here a place is an element
//! with the number of an attribute.

use crate::{local_name, ns, Data, Dom, LocalName, Namespace, NodeId, Text};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// How deep an expression may be nested. Reading and asking follow the
/// nesting, and the stack is small.
const DEPTH: usize = 64;
/// How many nodes one question may look at before it is given up. A script
/// cannot be stopped in the middle of it.
const LOOKS: usize = 50_000_000;

/// A node, or with a number above zero an attribute of the element.
pub type Place = (NodeId, u32);

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// Each once, in the order of the document.
    Nodes(Vec<Place>),
    Number(f64),
    Text(String),
    Bool(bool),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XPathError {
    /// This is no expression.
    Syntax,
    /// It needs a set of nodes where it has something else.
    Type,
    /// It would take forever.
    TooLong,
}

/// An expression that has been read.
pub struct XPath {
    expr: Expr,
    /// The prefixes it uses, whose meaning the caller has to know.
    pub prefixes: Vec<String>,
}

enum Expr {
    Number(f64),
    Text(String),
    Negative(Box<Expr>),
    /// Joined by operators of one rank, worked out from the left.
    Chain(Box<Expr>, Vec<(Op, Expr)>),
    Union(Vec<Expr>),
    Call(Function, Vec<Expr>),
    Path(Start, Vec<Step>),
}
enum Start {
    Root,
    Here,
    From(Box<Expr>, Vec<Expr>),
}
struct Step {
    axis: Axis,
    test: Test,
    predicates: Vec<Expr>,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Op {
    Or,
    And,
    Equal,
    Unequal,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Plus,
    Minus,
    Times,
    Div,
    Mod,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Axis {
    Ancestor,
    AncestorOrSelf,
    Attribute,
    Child,
    Descendant,
    DescendantOrSelf,
    Following,
    FollowingSibling,
    Namespace,
    Parent,
    Preceding,
    PrecedingSibling,
    Itself,
}
enum Test {
    /// `*`, or with a prefix's number `p:*`.
    Any(Option<usize>),
    Name(Option<usize>, LocalName, LocalName),
    Node,
    Text,
    Comment,
    Instruction(Option<String>),
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Function {
    Last,
    Position,
    Count,
    Id,
    LocalName,
    NamespaceUri,
    Name,
    String,
    Concat,
    StartsWith,
    Contains,
    SubstringBefore,
    SubstringAfter,
    Substring,
    StringLength,
    NormalizeSpace,
    Translate,
    Boolean,
    Not,
    True,
    False,
    Lang,
    Number,
    Sum,
    Floor,
    Ceiling,
    Round,
}
use Function as F;
/// Name, function, and how many arguments it takes at least and at most.
const FUNCTIONS: &[(&str, F, usize, usize)] = &[
    ("last", F::Last, 0, 0),
    ("position", F::Position, 0, 0),
    ("count", F::Count, 1, 1),
    ("id", F::Id, 1, 1),
    ("local-name", F::LocalName, 0, 1),
    ("namespace-uri", F::NamespaceUri, 0, 1),
    ("name", F::Name, 0, 1),
    ("string", F::String, 0, 1),
    ("concat", F::Concat, 2, usize::MAX),
    ("starts-with", F::StartsWith, 2, 2),
    ("contains", F::Contains, 2, 2),
    ("substring-before", F::SubstringBefore, 2, 2),
    ("substring-after", F::SubstringAfter, 2, 2),
    ("substring", F::Substring, 2, 3),
    ("string-length", F::StringLength, 0, 1),
    ("normalize-space", F::NormalizeSpace, 0, 1),
    ("translate", F::Translate, 3, 3),
    ("boolean", F::Boolean, 1, 1),
    ("not", F::Not, 1, 1),
    ("true", F::True, 0, 0),
    ("false", F::False, 0, 0),
    ("lang", F::Lang, 1, 1),
    ("number", F::Number, 0, 1),
    ("sum", F::Sum, 1, 1),
    ("floor", F::Floor, 1, 1),
    ("ceiling", F::Ceiling, 1, 1),
    ("round", F::Round, 1, 1),
];
const AXES: &[(&str, Axis)] = &[
    ("ancestor", Axis::Ancestor),
    ("ancestor-or-self", Axis::AncestorOrSelf),
    ("attribute", Axis::Attribute),
    ("child", Axis::Child),
    ("descendant", Axis::Descendant),
    ("descendant-or-self", Axis::DescendantOrSelf),
    ("following", Axis::Following),
    ("following-sibling", Axis::FollowingSibling),
    ("namespace", Axis::Namespace),
    ("parent", Axis::Parent),
    ("preceding", Axis::Preceding),
    ("preceding-sibling", Axis::PrecedingSibling),
    ("self", Axis::Itself),
];

// ---- Reading ----

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Text(String),
    /// A name with its prefix. Whether it is an operator is settled already.
    Name(Option<String>, String),
    /// `*` or `p:*` as a name.
    Any(Option<String>),
    Op(Op),
    Sign(&'static str),
}

fn is_name_start(c: char) -> bool {
    c == '_' || c.is_alphabetic() || (c > '\u{BF}' && c != '×' && c != '÷' && c.is_alphanumeric())
}
fn is_name_part(c: char) -> bool {
    is_name_start(c)
        || c.is_alphanumeric()
        || matches!(c, '-' | '.' | '·')
        || ('\u{300}'..='\u{36F}').contains(&c)
}
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

fn tokens(src: &str) -> Result<Vec<Token>, XPathError> {
    let mut out: Vec<Token> = Vec::new();
    let mut rest = src.trim_start_matches(is_space);
    let name = |s: &str| {
        let start = s.starts_with(is_name_start);
        start.then(|| s.find(|c| !is_name_part(c)).unwrap_or(s.len()))
    };
    while let Some(c) = rest.chars().next() {
        // After something that can end an operand, a name or a star can only
        // be an operator.
        let operand_ended = match out.last() {
            None | Some(Token::Op(_)) => false,
            Some(Token::Sign(s)) => matches!(*s, ")" | "]" | "." | ".."),
            Some(_) => true,
        };
        let digits = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        let (token, len) = if c == '"' || c == '\'' {
            let end = rest[1..].find(c).ok_or(XPathError::Syntax)?;
            (Token::Text(rest[1..=end].to_string()), end + 2)
        } else if c.is_ascii_digit()
            || (c == '.' && rest[1..].starts_with(|c: char| c.is_ascii_digit()))
        {
            let mut len = digits(rest);
            if rest[len..].starts_with('.') {
                len += 1 + digits(&rest[len + 1..]);
            }
            (Token::Number(number(&rest[..len])), len)
        } else if c == '*' {
            let t = if operand_ended {
                Token::Op(Op::Times)
            } else {
                Token::Any(None)
            };
            (t, 1)
        } else if let Some(len) = name(rest) {
            let word = &rest[..len];
            if operand_ended {
                let op = match word {
                    "or" => Op::Or,
                    "and" => Op::And,
                    "div" => Op::Div,
                    "mod" => Op::Mod,
                    _ => return Err(XPathError::Syntax),
                };
                (Token::Op(op), len)
            } else {
                let local = rest[len..]
                    .strip_prefix(':')
                    .filter(|s| !s.starts_with(':'));
                match local {
                    Some(s) if s.starts_with('*') => (Token::Any(Some(word.into())), len + 2),
                    Some(s) => {
                        let end = name(s).ok_or(XPathError::Syntax)?;
                        let local = s[..end].to_string();
                        (Token::Name(Some(word.into()), local), len + 1 + end)
                    }
                    None => (Token::Name(None, word.into()), len),
                }
            }
        } else {
            let signs = [
                "::", "//", "..", "(", ")", "[", "]", ".", "@", ",", "/", "|",
            ];
            let ops = [
                ("!=", Op::Unequal),
                ("<=", Op::LessEqual),
                (">=", Op::GreaterEqual),
                ("=", Op::Equal),
                ("<", Op::Less),
                (">", Op::Greater),
                ("+", Op::Plus),
                ("-", Op::Minus),
            ];
            if let Some(s) = signs.iter().find(|s| rest.starts_with(**s)) {
                (Token::Sign(s), s.len())
            } else if let Some((s, op)) = ops.iter().find(|s| rest.starts_with(s.0)) {
                (Token::Op(*op), s.len())
            } else {
                return Err(XPathError::Syntax);
            }
        };
        out.push(token);
        rest = rest[len..].trim_start_matches(is_space);
    }
    Ok(out)
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
    prefixes: Vec<String>,
}

impl XPath {
    pub fn parse(src: &str) -> Result<XPath, XPathError> {
        let mut p = Parser {
            tokens: tokens(src)?,
            at: 0,
            depth: 0,
            prefixes: Vec::new(),
        };
        let expr = p.expr()?;
        if p.at < p.tokens.len() {
            return Err(XPathError::Syntax);
        }
        Ok(XPath {
            expr,
            prefixes: p.prefixes,
        })
    }
}

/// The operators of each rank, from the loosest.
const RANKS: &[&[Op]] = &[
    &[Op::Or],
    &[Op::And],
    &[Op::Equal, Op::Unequal],
    &[Op::Less, Op::LessEqual, Op::Greater, Op::GreaterEqual],
    &[Op::Plus, Op::Minus],
    &[Op::Times, Op::Div, Op::Mod],
];

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }
    fn is(&self, sign: &str) -> bool {
        matches!(self.peek(), Some(Token::Sign(s)) if *s == sign)
    }
    fn take(&mut self, sign: &str) -> bool {
        let is = self.is(sign);
        self.at += usize::from(is);
        is
    }
    fn expect(&mut self, sign: &str) -> Result<(), XPathError> {
        self.take(sign).then_some(()).ok_or(XPathError::Syntax)
    }
    fn expr(&mut self) -> Result<Expr, XPathError> {
        self.depth += 1;
        if self.depth > DEPTH {
            return Err(XPathError::Syntax);
        }
        let e = self.rank(0);
        self.depth -= 1;
        e
    }
    fn rank(&mut self, rank: usize) -> Result<Expr, XPathError> {
        let Some(ops) = RANKS.get(rank) else {
            return self.unary();
        };
        let first = self.rank(rank + 1)?;
        let mut more = Vec::new();
        while let Some(&Token::Op(op)) = self.peek() {
            if !ops.contains(&op) {
                break;
            }
            self.at += 1;
            more.push((op, self.rank(rank + 1)?));
        }
        Ok(if more.is_empty() {
            first
        } else {
            Expr::Chain(Box::new(first), more)
        })
    }
    fn unary(&mut self) -> Result<Expr, XPathError> {
        let mut signs = 0;
        while self.peek() == Some(&Token::Op(Op::Minus)) {
            self.at += 1;
            signs += 1;
        }
        let mut all = vec![self.path()?];
        while self.take("|") {
            all.push(self.path()?);
        }
        let mut e = match all.len() {
            1 => all.remove(0),
            _ => Expr::Union(all),
        };
        // One sign makes it a number and turns it round, two only the first.
        for _ in 0..(if signs > 2 { 2 - signs % 2 } else { signs }) {
            e = Expr::Negative(Box::new(e));
        }
        Ok(e)
    }
    fn path(&mut self) -> Result<Expr, XPathError> {
        if self.take("/") {
            let steps = if self.at_step() {
                self.steps()?
            } else {
                Vec::new()
            };
            return Ok(Expr::Path(Start::Root, steps));
        }
        if self.is("//") {
            let steps = self.steps()?;
            return Ok(Expr::Path(Start::Root, steps));
        }
        if self.at_step() {
            let steps = self.steps()?;
            return Ok(Expr::Path(Start::Here, steps));
        }
        let first = self.primary()?;
        let predicates = self.predicates()?;
        let steps = if self.is("//") || self.take("/") {
            self.steps()?
        } else {
            Vec::new()
        };
        if predicates.is_empty() && steps.is_empty() {
            return Ok(first);
        }
        Ok(Expr::Path(Start::From(Box::new(first), predicates), steps))
    }
    /// Whether a step of a path comes next, and not a function or a value.
    fn at_step(&self) -> bool {
        match self.peek() {
            Some(Token::Any(_)) => true,
            Some(Token::Sign(s)) => matches!(*s, "." | ".." | "@"),
            Some(Token::Name(prefix, name)) => {
                let call = matches!(self.tokens.get(self.at + 1), Some(Token::Sign("(")));
                !call || (prefix.is_none() && is_node_type(name))
            }
            _ => false,
        }
    }
    fn steps(&mut self) -> Result<Vec<Step>, XPathError> {
        let mut steps = Vec::new();
        loop {
            if self.take("//") {
                steps.push(Step {
                    axis: Axis::DescendantOrSelf,
                    test: Test::Node,
                    predicates: Vec::new(),
                });
            } else if !steps.is_empty() && !self.take("/") {
                break;
            }
            let step = self.step()?;
            // `//x` asks for all children of everything, which is everything
            // below unless the place among the children matters.
            let below = matches!(
                steps.last(),
                Some(Step { axis: Axis::DescendantOrSelf, test: Test::Node, predicates })
                    if predicates.is_empty()
            );
            if below && step.axis == Axis::Child && !step.predicates.iter().any(needs_place) {
                steps.pop();
                steps.push(Step {
                    axis: Axis::Descendant,
                    ..step
                });
            } else {
                steps.push(step);
            }
            if !self.is("/") && !self.is("//") {
                break;
            }
        }
        Ok(steps)
    }
    fn step(&mut self) -> Result<Step, XPathError> {
        for (sign, axis) in [(".", Axis::Itself), ("..", Axis::Parent)] {
            if self.take(sign) {
                return Ok(Step {
                    axis,
                    test: Test::Node,
                    predicates: Vec::new(),
                });
            }
        }
        let mut axis = Axis::Child;
        if self.take("@") {
            axis = Axis::Attribute;
        } else if matches!(self.tokens.get(self.at + 1), Some(Token::Sign("::"))) {
            let Some(Token::Name(None, name)) = self.peek() else {
                return Err(XPathError::Syntax);
            };
            let found = AXES.iter().find(|a| a.0 == name);
            axis = found.ok_or(XPathError::Syntax)?.1;
            self.at += 2;
        }
        let token = self.peek().cloned().ok_or(XPathError::Syntax)?;
        self.at += 1;
        let test = match token {
            Token::Any(prefix) => Test::Any(prefix.map(|p| self.prefix(p))),
            Token::Name(None, name) if self.is("(") => {
                self.at += 1;
                let test = match &*name {
                    "node" => Test::Node,
                    "text" => Test::Text,
                    "comment" => Test::Comment,
                    "processing-instruction" => {
                        let target = match self.peek() {
                            Some(Token::Text(t)) => Some(t.clone()),
                            _ => None,
                        };
                        self.at += usize::from(target.is_some());
                        Test::Instruction(target)
                    }
                    _ => return Err(XPathError::Syntax),
                };
                self.expect(")")?;
                test
            }
            Token::Name(prefix, name) => {
                let lower = LocalName::from(name.to_ascii_lowercase());
                let prefix = prefix.map(|p| self.prefix(p));
                Test::Name(prefix, LocalName::from(name), lower)
            }
            _ => return Err(XPathError::Syntax),
        };
        Ok(Step {
            axis,
            test,
            predicates: self.predicates()?,
        })
    }
    fn prefix(&mut self, prefix: String) -> usize {
        match self.prefixes.iter().position(|p| *p == prefix) {
            Some(i) => i,
            None => {
                self.prefixes.push(prefix);
                self.prefixes.len() - 1
            }
        }
    }
    fn predicates(&mut self) -> Result<Vec<Expr>, XPathError> {
        let mut out = Vec::new();
        while self.take("[") {
            out.push(self.expr()?);
            self.expect("]")?;
        }
        Ok(out)
    }
    fn primary(&mut self) -> Result<Expr, XPathError> {
        let token = self.peek().cloned().ok_or(XPathError::Syntax)?;
        self.at += 1;
        match token {
            Token::Number(n) => Ok(Expr::Number(n)),
            Token::Text(t) => Ok(Expr::Text(t)),
            Token::Sign("(") => {
                let e = self.expr()?;
                self.expect(")")?;
                Ok(e)
            }
            Token::Name(None, name) => {
                self.expect("(")?;
                let found = FUNCTIONS.iter().find(|f| f.0 == name);
                let &(_, function, least, most) = found.ok_or(XPathError::Syntax)?;
                let mut args = Vec::new();
                if !self.take(")") {
                    loop {
                        args.push(self.expr()?);
                        if self.take(")") {
                            break;
                        }
                        self.expect(",")?;
                    }
                }
                if args.len() < least || args.len() > most {
                    return Err(XPathError::Syntax);
                }
                Ok(Expr::Call(function, args))
            }
            _ => Err(XPathError::Syntax),
        }
    }
}
fn is_node_type(name: &str) -> bool {
    matches!(name, "node" | "text" | "comment" | "processing-instruction")
}

/// Whether a predicate asks how many nodes came before this one: it says so,
/// or it is a number, which stands for a place.
fn needs_place(e: &Expr) -> bool {
    fn is_number(e: &Expr) -> bool {
        match e {
            Expr::Number(_) | Expr::Negative(_) => true,
            Expr::Chain(_, more) => {
                use Op::{Div, Minus, Mod, Plus, Times};
                matches!(more[0].0, Plus | Minus | Times | Div | Mod)
            }
            Expr::Call(f, _) => matches!(
                f,
                F::Last
                    | F::Position
                    | F::Count
                    | F::StringLength
                    | F::Number
                    | F::Sum
                    | F::Floor
                    | F::Ceiling
                    | F::Round
            ),
            _ => false,
        }
    }
    fn asks(e: &Expr) -> bool {
        match e {
            Expr::Number(_) | Expr::Text(_) => false,
            Expr::Negative(e) => asks(e),
            Expr::Chain(e, more) => asks(e) || more.iter().any(|m| asks(&m.1)),
            Expr::Union(all) => all.iter().any(asks),
            Expr::Call(f, args) => matches!(f, F::Last | F::Position) || args.iter().any(asks),
            // The predicates inside have places of their own.
            Expr::Path(Start::From(e, _), _) => asks(e),
            Expr::Path(..) => false,
        }
    }
    is_number(e) || asks(e)
}

// ---- Values ----

/// What the text of a number is: `NaN` for anything but digits with one point
/// and a minus sign in front.
fn number(s: &str) -> f64 {
    let s = s.trim_matches(is_space);
    let digits = s.strip_prefix('-').unwrap_or(s);
    let good = digits.contains(|c: char| c.is_ascii_digit())
        && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
        && digits.matches('.').count() <= 1;
    if good {
        s.parse().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}
fn number_text(n: f64) -> String {
    if n == 0.0 {
        "0".into()
    } else if n.is_infinite() {
        if n > 0.0 { "Infinity" } else { "-Infinity" }.into()
    } else {
        n.to_string()
    }
}

impl Answer {
    pub fn text(&self, dom: &Dom) -> String {
        match self {
            Answer::Nodes(n) => n.first().map(|&p| dom.xpath_text(p)).unwrap_or_default(),
            Answer::Number(n) => number_text(*n),
            Answer::Text(t) => t.clone(),
            Answer::Bool(b) => b.to_string(),
        }
    }
    pub fn number(&self, dom: &Dom) -> f64 {
        match self {
            Answer::Number(n) => *n,
            Answer::Bool(b) => f64::from(u8::from(*b)),
            _ => number(&self.text(dom)),
        }
    }
    pub fn truth(&self) -> bool {
        match self {
            Answer::Nodes(n) => !n.is_empty(),
            Answer::Number(n) => *n != 0.0 && !n.is_nan(),
            Answer::Text(t) => !t.is_empty(),
            Answer::Bool(b) => *b,
        }
    }
    fn nodes(self) -> Result<Vec<Place>, XPathError> {
        match self {
            Answer::Nodes(n) => Ok(n),
            _ => Err(XPathError::Type),
        }
    }
}

// ---- Asking ----

struct Asking<'a> {
    dom: &'a Dom,
    /// What the prefixes of the expression stand for.
    spaces: &'a [Namespace],
    looks: std::cell::Cell<usize>,
}
/// Where an expression is asked: a node, its number among those the step
/// found, and how many there are.
#[derive(Clone, Copy)]
struct Here {
    node: Place,
    position: usize,
    size: usize,
}

impl Dom {
    /// The answer of an expression for a node. `spaces` are the namespaces of
    /// its prefixes, in the order of [`XPath::prefixes`].
    pub fn xpath(
        &self,
        x: &XPath,
        spaces: &[Namespace],
        node: NodeId,
    ) -> Result<Answer, XPathError> {
        let mut place = (node, 0);
        if let Data::Attr {
            owner: Some(owner), ..
        } = self.node(node).data
        {
            let own = self.element(owner).and_then(|e| {
                let i = e.attrs.iter().position(|a| a.node == Some(node))?;
                Some((owner, i as u32 + 1))
            });
            place = own.unwrap_or(place);
        }
        let asking = Asking {
            dom: self,
            spaces,
            looks: LOOKS.into(),
        };
        let here = Here {
            node: place,
            position: 1,
            size: 1,
        };
        asking.ask(&x.expr, here)
    }
    /// The text a node stands for.
    pub fn xpath_text(&self, (n, attr): Place) -> String {
        if attr > 0 {
            let a = self.element(n).and_then(|e| e.attrs.get(attr as usize - 1));
            return a.map(|a| a.value.to_str()).unwrap_or_default();
        }
        match &self.node(n).data {
            Data::Text(t) | Data::CData(t) | Data::Comment(t) => t.to_str(),
            Data::Instruction(b) => b.1.to_str(),
            Data::Attr { value, .. } => value.to_str(),
            _ => {
                let mut out = Text::new();
                for d in self.descendants(n) {
                    if let Data::Text(t) | Data::CData(t) = &self.node(d).data {
                        out.push(t);
                    }
                }
                out.to_str()
            }
        }
    }
    /// Puts places in the order of the document, each once.
    fn in_order(&self, mut places: Vec<Place>) -> Vec<Place> {
        if places.len() < 2 {
            return places;
        }
        if places.len() < 32 {
            places.sort_by(|a, b| {
                let (ra, rb) = (self.root(a.0), self.root(b.0));
                if ra == rb {
                    self.order(a.0, b.0).then(a.1.cmp(&b.1))
                } else {
                    ra.cmp(&rb)
                }
            });
            places.dedup();
            return places;
        }
        // Many places are quicker found by walking over their tree once. Only
        // `id()` leads from one tree into another.
        let mut wanted: HashMap<NodeId, Vec<u32>> = HashMap::new();
        for p in &places {
            wanted.entry(p.0).or_default().push(p.1);
        }
        let mut out = Vec::with_capacity(places.len());
        for p in &places {
            if !wanted.contains_key(&p.0) {
                continue;
            }
            let root = self.root(p.0);
            for n in std::iter::once(root).chain(self.descendants(root)) {
                if let Some(mut attrs) = wanted.remove(&n) {
                    attrs.sort_unstable();
                    attrs.dedup();
                    out.extend(attrs.into_iter().map(|a| (n, a)));
                    if wanted.is_empty() {
                        break;
                    }
                }
            }
        }
        out
    }
}

impl Asking<'_> {
    fn ask(&self, e: &Expr, here: Here) -> Result<Answer, XPathError> {
        Ok(match e {
            Expr::Number(n) => Answer::Number(*n),
            Expr::Text(t) => Answer::Text(t.clone()),
            Expr::Negative(e) => Answer::Number(-self.ask(e, here)?.number(self.dom)),
            Expr::Chain(first, more) => {
                let mut so_far = self.ask(first, here)?;
                for (op, e) in more {
                    let sure = match op {
                        Op::Or => so_far.truth(),
                        Op::And => !so_far.truth(),
                        _ => false,
                    };
                    if sure {
                        so_far = Answer::Bool(*op == Op::Or);
                        continue;
                    }
                    let next = self.ask(e, here)?;
                    so_far = self.join(*op, &so_far, &next);
                }
                so_far
            }
            Expr::Union(all) => {
                let mut out = Vec::new();
                for e in all {
                    out.extend(self.ask(e, here)?.nodes()?);
                }
                Answer::Nodes(self.dom.in_order(out))
            }
            Expr::Call(f, args) => self.call(*f, args, here)?,
            Expr::Path(start, steps) => {
                let mut at = match start {
                    Start::Here => vec![here.node],
                    Start::Root => vec![(self.dom.root(here.node.0), 0)],
                    Start::From(e, predicates) => {
                        let mut nodes = self.ask(e, here)?.nodes()?;
                        for p in predicates {
                            nodes = self.filter(nodes, p)?;
                        }
                        nodes
                    }
                };
                for s in steps {
                    at = self.step(&at, s)?;
                }
                Answer::Nodes(at)
            }
        })
    }
    /// Keeps the nodes, given in the order of their axis, that a predicate is
    /// true for.
    fn filter(&self, nodes: Vec<Place>, p: &Expr) -> Result<Vec<Place>, XPathError> {
        // The most common one, `[1]`, need not be asked of each.
        if let Expr::Number(n) = p {
            let whole = n.fract() == 0.0 && *n >= 1.0 && *n <= nodes.len() as f64;
            return Ok(whole.then(|| nodes[*n as usize - 1]).into_iter().collect());
        }
        let size = nodes.len();
        let mut out = Vec::new();
        for (i, node) in nodes.into_iter().enumerate() {
            let here = Here {
                node,
                position: i + 1,
                size,
            };
            let keep = match self.ask(p, here)? {
                Answer::Number(n) => n == here.position as f64,
                other => other.truth(),
            };
            if keep {
                out.push(node);
            }
        }
        Ok(out)
    }
    fn look(&self) -> Result<(), XPathError> {
        let left = self.looks.get();
        if left == 0 {
            return Err(XPathError::TooLong);
        }
        self.looks.set(left - 1);
        Ok(())
    }

    /// One step from each of these places, which are in order.
    fn step(&self, from: &[Place], s: &Step) -> Result<Vec<Place>, XPathError> {
        let dom = self.dom;
        // Where places do not matter, what one place finds need not be looked
        // for again from another.
        let placeless = !s.predicates.iter().any(needs_place);
        let mut out = Vec::new();
        let mut parents = HashSet::new();
        let mut covered: Option<NodeId> = None;
        let back = s.axis == Axis::PrecedingSibling && placeless;
        let turned: Vec<Place> = from.iter().rev().filter(|_| back).copied().collect();
        let from = if back { &turned } else { from };
        for &p in from {
            if placeless && p.1 == 0 {
                match s.axis {
                    Axis::Descendant | Axis::DescendantOrSelf => {
                        if covered.is_some_and(|c| dom.contains(c, p.0)) {
                            continue;
                        }
                        covered = Some(p.0);
                    }
                    Axis::FollowingSibling | Axis::PrecedingSibling
                        if !parents.insert(dom.parent(p.0)) =>
                    {
                        continue
                    }
                    _ => {}
                }
            }
            let mut found = self.along(p, s)?;
            for pred in &s.predicates {
                found = self.filter(found, pred)?;
            }
            out.extend(found);
        }
        let forward = !matches!(
            s.axis,
            Axis::Ancestor | Axis::AncestorOrSelf | Axis::Preceding | Axis::PrecedingSibling
        );
        let sorted =
            forward && (from.len() == 1 || matches!(s.axis, Axis::Itself | Axis::Attribute));
        Ok(if sorted { out } else { dom.in_order(out) })
    }
    /// The nodes along an axis that pass the test, nearest first.
    fn along(&self, (n, attr): Place, s: &Step) -> Result<Vec<Place>, XPathError> {
        let dom = self.dom;
        let mut out = Vec::new();
        let mut add = |p: Place| -> Result<(), XPathError> {
            self.look()?;
            if self.passes(p, s) {
                out.push(p);
            }
            Ok(())
        };
        let is_attr = attr > 0;
        match s.axis {
            Axis::Itself => add((n, attr))?,
            Axis::Parent => {
                let up = if is_attr { Some(n) } else { dom.parent(n) };
                if let Some(p) = up {
                    add((p, 0))?;
                }
            }
            Axis::Ancestor | Axis::AncestorOrSelf => {
                if s.axis == Axis::AncestorOrSelf {
                    add((n, attr))?;
                }
                if is_attr {
                    add((n, 0))?;
                }
                for a in dom.ancestors(n) {
                    add((a, 0))?;
                }
            }
            Axis::Attribute if !is_attr => {
                let count = dom.element(n).map_or(0, |e| e.attrs.len());
                for i in 1..=count as u32 {
                    add((n, i))?;
                }
            }
            Axis::Child if !is_attr => {
                for c in dom.children(n) {
                    add((c, 0))?;
                }
            }
            Axis::Descendant | Axis::DescendantOrSelf => {
                if s.axis == Axis::DescendantOrSelf {
                    add((n, attr))?;
                }
                if !is_attr {
                    for d in dom.descendants(n) {
                        add((d, 0))?;
                    }
                }
            }
            Axis::FollowingSibling if !is_attr => {
                let mut at = dom.next(n);
                while let Some(x) = at {
                    add((x, 0))?;
                    at = dom.next(x);
                }
            }
            Axis::PrecedingSibling if !is_attr => {
                let mut at = dom.prev(n);
                while let Some(x) = at {
                    add((x, 0))?;
                    at = dom.prev(x);
                }
            }
            Axis::Following => {
                let root = dom.root(n);
                // What an element holds comes after its attributes.
                let mut at = if is_attr {
                    dom.following(n, root)
                } else {
                    dom.after(n, root)
                };
                while let Some(x) = at {
                    add((x, 0))?;
                    at = dom.following(x, root);
                }
            }
            Axis::Preceding => {
                let root = dom.root(n);
                let mut above: Vec<NodeId> = dom.ancestors(n).collect();
                above.reverse();
                let mut at = dom.preceding(n, root);
                while let Some(x) = at {
                    if above.last() == Some(&x) {
                        above.pop();
                    } else {
                        add((x, 0))?;
                    }
                    at = dom.preceding(x, root);
                }
            }
            _ => {}
        }
        Ok(out)
    }
    fn passes(&self, (n, attr): Place, s: &Step) -> bool {
        let dom = self.dom;
        let data = &dom.node(n).data;
        let by_name = matches!(s.test, Test::Any(_) | Test::Name(..));
        if by_name {
            let on_attributes = s.axis == Axis::Attribute;
            if (attr > 0) != on_attributes {
                return false;
            }
            let Some(e) = dom.element(n) else {
                return false;
            };
            let name = match attr {
                0 => &e.name,
                i => &e.attrs[i as usize - 1].name,
            };
            // Namespace declarations are no attributes to XPath.
            if attr > 0 && name.ns == ns!(xmlns) {
                return false;
            }
            return match &s.test {
                Test::Any(None) => true,
                Test::Any(Some(i)) => name.ns == self.spaces[*i],
                Test::Name(Some(i), local, _) => name.ns == self.spaces[*i] && name.local == *local,
                Test::Name(None, local, lower) => {
                    let loose = e.name.ns == ns!(html) && dom.is_html_doc(n);
                    if loose && (attr == 0 || name.ns == ns!()) {
                        name.local == *lower || name.local == *local
                    } else {
                        name.ns == ns!() && name.local == *local
                    }
                }
                _ => false,
            };
        }
        match &s.test {
            Test::Node => true,
            Test::Text => attr == 0 && matches!(data, Data::Text(_) | Data::CData(_)),
            Test::Comment => attr == 0 && matches!(data, Data::Comment(_)),
            Test::Instruction(target) => match data {
                Data::Instruction(b) => target.as_ref().is_none_or(|t| b.0.eq_str(t)),
                _ => false,
            },
            _ => false,
        }
    }

    // ---- Operators ----

    fn join(&self, op: Op, a: &Answer, b: &Answer) -> Answer {
        let number =
            |f: fn(f64, f64) -> f64| Answer::Number(f(a.number(self.dom), b.number(self.dom)));
        match op {
            Op::Or | Op::And => Answer::Bool(b.truth()),
            Op::Plus => number(|a, b| a + b),
            Op::Minus => number(|a, b| a - b),
            Op::Times => number(|a, b| a * b),
            Op::Div => number(|a, b| a / b),
            Op::Mod => number(|a, b| a % b),
            Op::Equal | Op::Unequal => Answer::Bool(self.equal(a, b, op == Op::Equal)),
            _ => {
                // `a < b` for some of the nodes holds if it does for the
                // smallest on the left and the largest on the right.
                let (a, b, or_equal) = match op {
                    Op::Less => (a, b, false),
                    Op::LessEqual => (a, b, true),
                    Op::Greater => (b, a, false),
                    _ => (b, a, true),
                };
                let least = self.extreme(a, b, f64::min);
                let most = self.extreme(b, a, f64::max);
                Answer::Bool(match least.partial_cmp(&most) {
                    Some(Ordering::Less) => true,
                    Some(Ordering::Equal) => or_equal,
                    _ => false,
                })
            }
        }
    }
    fn extreme(&self, a: &Answer, other: &Answer, pick: fn(f64, f64) -> f64) -> f64 {
        match a {
            // Against true or false, a set only counts as empty or not.
            Answer::Nodes(all) if !matches!(other, Answer::Bool(_)) => all
                .iter()
                .map(|&p| number(&self.dom.xpath_text(p)))
                .fold(f64::NAN, pick),
            Answer::Nodes(_) => f64::from(u8::from(a.truth())),
            _ => a.number(self.dom),
        }
    }
    fn equal(&self, a: &Answer, b: &Answer, want: bool) -> bool {
        let text = |&p: &Place| self.dom.xpath_text(p);
        match (a, b) {
            (Answer::Bool(_), _) | (_, Answer::Bool(_)) => (a.truth() == b.truth()) == want,
            (Answer::Nodes(x), Answer::Nodes(y)) => {
                let x: HashSet<String> = x.iter().map(text).collect();
                if want {
                    return y.iter().any(|p| x.contains(&text(p)));
                }
                match x.len() {
                    0 => false,
                    1 => y.iter().any(|p| !x.contains(&text(p))),
                    _ => !y.is_empty(),
                }
            }
            (Answer::Nodes(set), one) | (one, Answer::Nodes(set)) => match one {
                Answer::Number(n) => set.iter().any(|p| (number(&text(p)) == *n) == want),
                _ => {
                    let one = one.text(self.dom);
                    set.iter().any(|p| (text(p) == one) == want)
                }
            },
            (Answer::Number(_), _) | (_, Answer::Number(_)) => {
                (a.number(self.dom) == b.number(self.dom)) == want
            }
            _ => (a.text(self.dom) == b.text(self.dom)) == want,
        }
    }

    // ---- Functions ----

    fn call(&self, f: Function, args: &[Expr], here: Here) -> Result<Answer, XPathError> {
        let dom = self.dom;
        // Most functions of one argument ask the node itself without it.
        let arg = |i: usize| match args.get(i) {
            Some(e) => self.ask(e, here),
            None => Ok(Answer::Nodes(vec![here.node])),
        };
        let text = |i: usize| arg(i).map(|a| a.text(dom));
        let num = |i: usize| arg(i).map(|a| a.number(dom));
        Ok(match f {
            F::Last => Answer::Number(here.size as f64),
            F::Position => Answer::Number(here.position as f64),
            F::Count => Answer::Number(arg(0)?.nodes()?.len() as f64),
            F::Id => {
                let ids = match arg(0)? {
                    Answer::Nodes(n) => n.iter().map(|&p| dom.xpath_text(p) + " ").collect(),
                    other => other.text(dom),
                };
                // Also for a node that is not in the tree of its document.
                let root = dom.node(here.node.0).doc;
                let found = ids
                    .split_ascii_whitespace()
                    .filter_map(|id| dom.by_id(root, &Text::from(id)))
                    .map(|n| (n, 0));
                Answer::Nodes(dom.in_order(found.collect()))
            }
            F::LocalName | F::NamespaceUri | F::Name => {
                let first = arg(0)?.nodes()?.first().copied();
                Answer::Text(first.map(|p| self.name(f, p)).unwrap_or_default())
            }
            F::String => Answer::Text(text(0)?),
            F::Concat => {
                let mut out = String::new();
                for i in 0..args.len() {
                    out.push_str(&text(i)?);
                }
                Answer::Text(out)
            }
            F::StartsWith => Answer::Bool(text(0)?.starts_with(&*text(1)?)),
            F::Contains => Answer::Bool(text(0)?.contains(&*text(1)?)),
            F::SubstringBefore | F::SubstringAfter => {
                let (s, mark) = (text(0)?, text(1)?);
                let parts = s.split_once(&*mark).unwrap_or_default();
                let part = if f == F::SubstringBefore {
                    parts.0
                } else {
                    parts.1
                };
                Answer::Text(part.into())
            }
            F::Substring => {
                let (s, from) = (text(0)?, round(num(1)?));
                let to = match args.len() {
                    3 => from + round(num(2)?),
                    _ => f64::INFINITY,
                };
                let inside = |i: usize| {
                    let place = (i + 1) as f64;
                    place >= from && place < to
                };
                let kept = s.chars().enumerate().filter(|(i, _)| inside(*i));
                Answer::Text(kept.map(|(_, c)| c).collect())
            }
            F::StringLength => Answer::Number(text(0)?.chars().count() as f64),
            F::NormalizeSpace => {
                let s = text(0)?;
                let words: Vec<&str> = s.split(is_space).filter(|w| !w.is_empty()).collect();
                Answer::Text(words.join(" "))
            }
            F::Translate => {
                let (s, from, to) = (text(0)?, text(1)?, text(2)?);
                let mut to = to.chars();
                let mut map = HashMap::new();
                for c in from.chars() {
                    let instead = to.next();
                    map.entry(c).or_insert(instead);
                }
                let out = s.chars().filter_map(|c| *map.get(&c).unwrap_or(&Some(c)));
                Answer::Text(out.collect())
            }
            F::Boolean => Answer::Bool(arg(0)?.truth()),
            F::Not => Answer::Bool(!arg(0)?.truth()),
            F::True => Answer::Bool(true),
            F::False => Answer::Bool(false),
            F::Lang => {
                let want = text(0)?.to_ascii_lowercase();
                let n = here.node.0;
                let own = std::iter::once(n).chain(dom.ancestors(n));
                let lang = own.filter_map(|a| self.language(a)).next();
                Answer::Bool(lang.is_some_and(|l| {
                    let rest = l.strip_prefix(&*want);
                    rest.is_some_and(|r| r.is_empty() || r.starts_with('-'))
                }))
            }
            F::Number => Answer::Number(num(0)?),
            F::Sum => {
                let nodes = arg(0)?.nodes()?;
                let all = nodes.iter().map(|&p| number(&dom.xpath_text(p)));
                Answer::Number(all.sum::<f64>() + 0.0)
            }
            F::Floor => Answer::Number(num(0)?.floor()),
            F::Ceiling => Answer::Number(num(0)?.ceil()),
            F::Round => Answer::Number(round(num(0)?)),
        })
    }
    fn name(&self, f: Function, (n, attr): Place) -> String {
        let dom = self.dom;
        if let (0, Data::Instruction(b)) = (attr, &dom.node(n).data) {
            return match f {
                F::NamespaceUri => String::new(),
                _ => b.0.to_str(),
            };
        }
        let name = match (dom.element(n), &dom.node(n).data) {
            (Some(e), _) if attr > 0 => &e.attrs[attr as usize - 1].name,
            (Some(e), _) => &e.name,
            (_, Data::Attr { name, .. }) => &**name,
            _ => return String::new(),
        };
        match (f, &name.prefix) {
            (F::NamespaceUri, _) => name.ns.to_string(),
            (F::Name, Some(p)) => format!("{p}:{}", name.local),
            _ => name.local.to_string(),
        }
    }
    fn language(&self, n: NodeId) -> Option<String> {
        let e = self.dom.element(n)?;
        let of = |ns: Namespace| {
            let lang = local_name!("lang");
            let found = e.attrs.iter();
            found
                .filter(|a| a.name.ns == ns && a.name.local == lang)
                .map(|a| a.value.to_str().to_ascii_lowercase())
                .next()
        };
        of(ns!(xml)).or_else(|| of(ns!()).filter(|_| e.name.ns == ns!(html)))
    }
}
/// To the nearest whole number, and up from halfway.
fn round(n: f64) -> f64 {
    if n.is_finite() {
        (n + 0.5).floor()
    } else {
        n
    }
}
