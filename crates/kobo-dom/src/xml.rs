//! Reads XML into the document.
//!
//! Small and strict: anything that is not well-formed ends the reading with an
//! error that says where. Entities a document declares for itself are filled
//! in, up to a limit; nothing outside the text is ever fetched. The nesting of
//! elements is kept in a list, so depth costs no stack.

use crate::text::Text;
use crate::tree::{script_flag, Attribute, Data, Dom, Element, NodeId};
use html5ever::{local_name, ns, LocalName, Namespace, Prefix, QualName};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";
/// What entities may grow to, so that a few lines cannot fill the memory.
const MOST_EXPANDED: usize = 1 << 20;
/// Entities inside entities.
const DEEPEST: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmlError {
    pub line: u32,
    pub column: u32,
    pub what: String,
}
type Read<T> = Result<T, String>;

/// A name as the XML standard has it, colons included.
pub fn is_name(s: &str) -> bool {
    s.starts_with(starts_name) && s.chars().all(in_name)
}
fn starts_name(c: char) -> bool {
    matches!(c, ':' | '_' | 'A'..='Z' | 'a'..='z' | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}'
        | '\u{F8}'..='\u{2FF}' | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}'
        | '\u{200C}'..='\u{200D}' | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}'
        | '\u{3001}'..='\u{D7FF}' | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}'
        | '\u{10000}'..='\u{EFFFF}')
}
fn in_name(c: char) -> bool {
    starts_name(c)
        || matches!(c, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}'
            | '\u{203F}'..='\u{2040}')
}
/// Whether XML can hold this character at all.
pub fn is_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)
}
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// Public identifiers that bring HTML's names for characters with them.
const WITH_NAMES: &[&str] = &[
    "-//W3C//DTD XHTML 1.0 Transitional//EN",
    "-//W3C//DTD XHTML 1.1//EN",
    "-//W3C//DTD XHTML 1.0 Strict//EN",
    "-//W3C//DTD XHTML 1.0 Frameset//EN",
    "-//W3C//DTD XHTML Basic 1.0//EN",
    "-//W3C//DTD XHTML 1.1 plus MathML 2.0//EN",
    "-//W3C//DTD XHTML 1.1 plus MathML 2.0 plus SVG 1.1//EN",
    "-//W3C//DTD MathML 2.0//EN",
    "-//WAPFORUM//DTD XHTML Mobile 1.0//EN",
    "-//WAPFORUM//DTD XHTML Mobile 1.1//EN",
    "-//WAPFORUM//DTD XHTML Mobile 1.2//EN",
];

struct Open {
    /// Where its children go: itself, or a template's contents.
    into: NodeId,
    name: String,
    /// How many namespace declarations there were before it.
    names: usize,
}
struct Input {
    text: Rc<str>,
    at: usize,
    /// The entity this is the text of, and how many elements were open.
    entity: String,
    open: usize,
}
/// Why reading paused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XmlStep {
    /// A script has been read to its end and is to run now.
    Script(NodeId),
    /// This custom element was just made and put in its place, and is to come
    /// to life before what is in it is read.
    Custom(NodeId),
    Done,
}
/// Reads a document or a piece of one, and stops for every script.
pub struct XmlParser {
    /// The document's nodes are in here only while it reads.
    dom: Dom,
    top: NodeId,
    open: Vec<Open>,
    names: Vec<(String, String)>,
    input: Vec<Input>,
    /// Text read but not yet made into a node.
    text: String,
    entities: HashMap<String, Option<Rc<str>>>,
    html_names: bool,
    expanded: usize,
    /// Reading a whole document rather than a piece of one.
    whole: bool,
    /// Nothing has been read yet.
    fresh: bool,
    inert: bool,
    script: Option<NodeId>,
    made: Option<NodeId>,
    seen_root: bool,
    seen_doctype: bool,
}

/// Reads a document whose scripts never run. What came before a mistake stays
/// in it.
pub fn parse_document(dom: &mut Dom, doc: NodeId, text: &str) -> Result<(), XmlError> {
    let mut p = XmlParser::new(doc, text, true);
    while p.step(dom)? != XmlStep::Done {}
    Ok(())
}

/// Reads a piece of XML as if it stood inside `context`, whose namespaces it
/// knows. Gives a fragment.
pub fn parse_fragment(dom: &mut Dom, context: NodeId, text: &str) -> Result<NodeId, XmlError> {
    let doc = dom.node(context).doc;
    let mut names = Vec::new();
    let chain = std::iter::once(context).chain(dom.ancestors(context));
    // Looked up from the end once it is turned round, so what is nearest wins.
    for e in chain.filter_map(|n| dom.element(n)) {
        // What an element declares wins over what it is named by itself.
        for a in e.attrs.iter().filter(|a| &*a.name.ns == XMLNS_NS) {
            let prefix = match a.name.prefix {
                Some(_) => a.name.local.to_string(),
                None => String::new(),
            };
            names.push((prefix, a.value.to_str()));
        }
        let own = e.name.prefix.as_deref().unwrap_or("").to_string();
        names.push((own, e.name.ns.to_string()));
    }
    names.push(("xml".to_string(), XML_NS.to_string()));
    names.reverse();
    let fragment = dom.make_fragment(doc);
    let mut p = XmlParser::new(fragment, text, true);
    (p.names, p.whole) = (names, false);
    while p.step(dom)? != XmlStep::Done {}
    Ok(fragment)
}

impl XmlParser {
    /// Reads a whole document into `doc`. The scripts of an `inert` one never
    /// run.
    pub fn new(doc: NodeId, text: &str, inert: bool) -> XmlParser {
        let text: Rc<str> = if text.contains('\r') {
            text.replace("\r\n", "\n").replace('\r', "\n").into()
        } else {
            text.into()
        };
        XmlParser {
            dom: Dom::new(),
            top: doc,
            open: Vec::new(),
            names: vec![("xml".to_string(), XML_NS.to_string())],
            input: vec![Input {
                text,
                at: 0,
                entity: String::new(),
                open: 0,
            }],
            text: String::new(),
            entities: HashMap::new(),
            html_names: false,
            expanded: 0,
            whole: true,
            fresh: true,
            inert,
            script: None,
            made: None,
            seen_root: false,
            seen_doctype: false,
        }
    }
    /// Nodes that must stay although they may not be in the tree.
    pub fn held(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.open.iter().map(|o| o.into).chain([self.top])
    }
    /// The line it has come to, counted from 1.
    pub fn line(&self) -> u32 {
        self.place().0
    }
    fn place(&self) -> (u32, u32) {
        let i = &self.input[0];
        let before = &i.text[..i.at.min(i.text.len())];
        let line = before.matches('\n').count() as u32 + 1;
        let start = before.rfind('\n').map_or(0, |i| i + 1);
        (line, before[start..].chars().count() as u32 + 1)
    }
    /// Reads up to the end of the next script, or to the next custom element
    /// that has a definition, or to the end.
    pub fn step(&mut self, dom: &mut Dom) -> Result<XmlStep, XmlError> {
        std::mem::swap(&mut self.dom, dom);
        let done = self.all();
        self.flush();
        std::mem::swap(&mut self.dom, dom);
        match done {
            Ok(()) => Ok(match self.made.take() {
                Some(n) => XmlStep::Custom(n),
                None => self.script.take().map_or(XmlStep::Done, XmlStep::Script),
            }),
            Err(what) => {
                let (line, column) = self.place();
                Err(XmlError { line, column, what })
            }
        }
    }

    fn rest(&self) -> &str {
        let i = &self.input[self.input.len() - 1];
        &i.text[i.at..]
    }
    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }
    fn skip(&mut self, bytes: usize) {
        let last = self.input.len() - 1;
        self.input[last].at += bytes;
    }
    fn eat(&mut self, s: &str) -> bool {
        let there = self.rest().starts_with(s);
        if there {
            self.skip(s.len());
        }
        there
    }
    fn expect(&mut self, s: &str) -> Read<()> {
        if self.eat(s) {
            return Ok(());
        }
        Err(format!("'{s}' is missing here"))
    }
    fn space(&mut self) -> bool {
        let rest = self.rest();
        let n = rest.len() - rest.trim_start_matches(is_space).len();
        self.skip(n);
        n > 0
    }
    fn need_space(&mut self) -> Read<()> {
        if self.space() {
            return Ok(());
        }
        Err("A space is missing here".into())
    }
    fn name(&mut self) -> Read<String> {
        let rest = self.rest();
        if !rest.starts_with(starts_name) {
            return Err("A name is missing here".into());
        }
        let end = rest.find(|c| !in_name(c)).unwrap_or(rest.len());
        let name = rest[..end].to_string();
        self.skip(end);
        Ok(name)
    }
    /// Everything up to `end`, which is passed over.
    fn until(&mut self, end: &str, what: &str) -> Read<String> {
        let rest = self.rest();
        let Some(i) = rest.find(end) else {
            return Err(format!("The {what} never ends"));
        };
        let t = rest[..i].to_string();
        if let Some(c) = t.chars().find(|&c| !is_char(c)) {
            return Err(format!("XML has no character {:#x}", c as u32));
        }
        self.skip(i + end.len());
        Ok(t)
    }
    fn quoted(&mut self) -> Read<String> {
        match self.peek() {
            Some(q @ ('"' | '\'')) => {
                self.skip(1);
                self.until(q.encode_utf8(&mut [0; 4]), "text in quotes")
            }
            _ => Err("Quotes are missing here".into()),
        }
    }

    fn target(&self) -> NodeId {
        self.open.last().map_or(self.top, |o| o.into)
    }
    fn flush(&mut self) {
        if self.text.is_empty() {
            return;
        }
        let t = std::mem::take(&mut self.text);
        let (doc, into) = (self.dom.node(self.target()).doc, self.target());
        let n = self.dom.make_text(doc, Text::from(t.as_str()));
        self.dom.append(n, into);
    }
    fn add(&mut self, data: Data) {
        self.flush();
        let (doc, into) = (self.dom.node(self.target()).doc, self.target());
        let n = self.dom.make(Some(doc), data);
        self.dom.append(n, into);
    }
    /// Whether text may stand here.
    fn inside(&self) -> bool {
        !self.whole || !self.open.is_empty()
    }

    fn all(&mut self) -> Read<()> {
        if std::mem::take(&mut self.fresh) && self.whole {
            self.eat("\u{FEFF}");
            let rest = self.rest();
            if rest.starts_with("<?xml") && rest[5..].starts_with(is_space) {
                self.declaration()?;
            }
        }
        loop {
            if self.script.is_some() || self.made.is_some() {
                return Ok(());
            }
            if self.dom.is_full() {
                self.dom.cut_short();
                self.input.truncate(1);
                let rest = self.rest().len();
                self.skip(rest);
                return Ok(());
            }
            match self.peek() {
                Some('<') => self.markup()?,
                Some('&') => self.reference()?,
                Some(_) => self.characters()?,
                None if self.input.len() > 1 => {
                    let i = self.input.pop().expect("just counted");
                    if i.open != self.open.len() {
                        return Err(format!("The entity {} is cut in the middle", i.entity));
                    }
                }
                None => break,
            }
        }
        if let Some(o) = self.open.last() {
            return Err(format!("The element {} never ends", o.name));
        }
        if self.whole && !self.seen_root {
            return Err("There is no root element".into());
        }
        Ok(())
    }
    fn declaration(&mut self) -> Read<()> {
        self.skip(5);
        self.need_space()?;
        self.expect("version")?;
        self.equals()?;
        let version = self.quoted()?;
        let good = version.strip_prefix("1.");
        if !good.is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())) {
            return Err("There is no such version of XML".into());
        }
        let mut spaced = self.space();
        if spaced && self.eat("encoding") {
            self.equals()?;
            let name = self.quoted()?;
            let ok = name.starts_with(|c: char| c.is_ascii_alphabetic())
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
            if !ok {
                return Err("This is no name of an encoding".into());
            }
            spaced = self.space();
        }
        if spaced && self.eat("standalone") {
            self.equals()?;
            if !matches!(self.quoted()?.as_str(), "yes" | "no") {
                return Err("Standalone is either yes or no".into());
            }
            self.space();
        }
        self.expect("?>")
    }
    fn equals(&mut self) -> Read<()> {
        self.space();
        self.expect("=")?;
        self.space();
        Ok(())
    }

    fn characters(&mut self) -> Read<()> {
        let rest = self.rest();
        let end = rest.find(['<', '&']).unwrap_or(rest.len());
        let t = &rest[..end];
        if !self.inside() && t.contains(|c| !is_space(c)) {
            return Err("There is text outside the root element".into());
        }
        if t.contains("]]>") {
            return Err("']]>' cannot stand in text".into());
        }
        if let Some(c) = t.chars().find(|&c| !is_char(c)) {
            return Err(format!("XML has no character {:#x}", c as u32));
        }
        if self.inside() {
            let t = t.to_string();
            self.text.push_str(&t);
        }
        self.skip(end);
        Ok(())
    }

    // ---- References ----

    /// What stands between `&` and `;`: a character, or the name of an entity.
    fn read_reference(&mut self) -> Read<Result<char, String>> {
        self.skip(1);
        if !self.eat("#") {
            let name = self.name()?;
            self.expect(";")?;
            return Ok(Err(name));
        }
        let radix = if self.eat("x") { 16 } else { 10 };
        let digits = self.until(";", "reference to a character")?;
        let good = !digits.is_empty() && digits.chars().all(|c| c.is_digit(radix));
        let c = good
            .then(|| u32::from_str_radix(&digits, radix).ok())
            .flatten()
            .and_then(char::from_u32)
            .filter(|&c| is_char(c));
        c.map(Ok)
            .ok_or_else(|| "This is the number of no character".into())
    }
    /// The text of an entity. `Ok(Err(c))` for the five that every document
    /// has, which are never read as markup.
    fn entity(&mut self, name: &str) -> Read<Result<Rc<str>, String>> {
        let known = match name {
            "lt" => "<",
            "gt" => ">",
            "amp" => "&",
            "quot" => "\"",
            "apos" => "'",
            _ => "",
        };
        if !known.is_empty() {
            return Ok(Err(known.into()));
        }
        match self.entities.get(name) {
            Some(Some(t)) => {
                let t = t.clone();
                self.expanded += t.len() + 1;
                if self.expanded > MOST_EXPANDED {
                    return Err("The entities of this document are too much".into());
                }
                return Ok(Ok(t));
            }
            // Declared to be somewhere else, where nobody looks.
            Some(None) => return Ok(Err(String::new())),
            None => {}
        }
        if self.html_names {
            let named = html5ever::data::NAMED_ENTITIES.get(&*format!("{name};"));
            if let Some(&(a, b)) = named.filter(|n| n.0 != 0) {
                let cs = [a, b].into_iter().filter(|&c| c != 0);
                return Ok(Err(cs.filter_map(char::from_u32).collect()));
            }
        }
        Err(format!("There is no entity named {name}"))
    }
    fn reference(&mut self) -> Read<()> {
        if !self.inside() {
            return Err("There is text outside the root element".into());
        }
        match self.read_reference()? {
            Ok(c) => self.text.push(c),
            Err(name) => match self.entity(&name)? {
                Err(t) => self.text.push_str(&t),
                Ok(text) => {
                    if self.input.len() > DEEPEST || self.input.iter().any(|i| i.entity == name) {
                        return Err(format!("The entity {name} contains itself"));
                    }
                    self.input.push(Input {
                        text,
                        at: 0,
                        entity: name,
                        open: self.open.len(),
                    });
                }
            },
        }
        Ok(())
    }
    fn attr_value(&mut self) -> Read<String> {
        let quote = match self.peek() {
            Some(q @ ('"' | '\'')) => q,
            _ => return Err("The value of an attribute needs quotes".into()),
        };
        self.skip(1);
        let mut out = String::new();
        loop {
            let rest = self.rest();
            let Some(end) = rest.find([quote, '<', '&', '\n', '\t']) else {
                return Err("The value of an attribute never ends".into());
            };
            let t = &rest[..end];
            if let Some(c) = t.chars().find(|&c| !is_char(c)) {
                return Err(format!("XML has no character {:#x}", c as u32));
            }
            out.push_str(t);
            let c = rest[end..].chars().next();
            self.skip(end);
            match c {
                Some('<') => return Err("'<' cannot stand in an attribute".into()),
                Some('&') => match self.read_reference()? {
                    Ok(c) => out.push(c),
                    Err(name) => self.expand(&name, &mut out, &mut Vec::new())?,
                },
                Some(c) if c == quote => {
                    self.skip(1);
                    return Ok(out);
                }
                _ => {
                    self.skip(1);
                    out.push(' ');
                }
            }
        }
    }
    /// Writes out an entity in the value of an attribute.
    fn expand(&mut self, name: &str, out: &mut String, within: &mut Vec<String>) -> Read<()> {
        let text = match self.entity(name)? {
            Err(t) => {
                out.push_str(&t);
                return Ok(());
            }
            Ok(t) => t,
        };
        if within.len() > DEEPEST || within.iter().any(|w| w == name) {
            return Err(format!("The entity {name} contains itself"));
        }
        within.push(name.to_string());
        self.input.push(Input {
            text,
            at: 0,
            entity: name.to_string(),
            open: 0,
        });
        let mut done = Ok(());
        while let (true, Some(c)) = (done.is_ok(), self.peek()) {
            match c {
                '<' => done = Err("'<' cannot stand in an attribute".into()),
                '&' => {
                    done = self.read_reference().and_then(|r| match r {
                        Ok(c) => {
                            out.push(c);
                            Ok(())
                        }
                        Err(name) => self.expand(&name, out, within),
                    });
                }
                c => {
                    self.skip(c.len_utf8());
                    out.push(if is_space(c) { ' ' } else { c });
                }
            }
        }
        self.input.pop();
        within.pop();
        done
    }

    // ---- Markup ----

    fn markup(&mut self) -> Read<()> {
        if self.eat("<!--") {
            let t = self.until("--", "comment")?;
            self.expect(">")?;
            self.add(Data::Comment(Text::from(t.as_str())));
            return Ok(());
        }
        if self.rest().starts_with("<![CDATA[") {
            if !self.inside() {
                return Err("There is text outside the root element".into());
            }
            self.skip(9);
            let t = self.until("]]>", "CDATA section")?;
            self.add(Data::CData(Text::from(t.as_str())));
            return Ok(());
        }
        if self.rest().starts_with("<!DOCTYPE") {
            if !self.whole || self.seen_root || self.seen_doctype || self.input.len() > 1 {
                return Err("The doctype is in the wrong place".into());
            }
            self.seen_doctype = true;
            self.skip(9);
            return self.doctype();
        }
        if self.eat("<?") {
            let (target, data) = self.instruction()?;
            self.add(Data::Instruction(Box::new((
                Text::from(target.as_str()),
                Text::from(data.as_str()),
            ))));
            return Ok(());
        }
        if self.eat("</") {
            let name = self.name()?;
            self.space();
            self.expect(">")?;
            return self.close(&name);
        }
        self.skip(1);
        self.start()
    }
    fn instruction(&mut self) -> Read<(String, String)> {
        let target = self.name()?;
        if target.eq_ignore_ascii_case("xml") {
            return Err("The XML declaration has to come first".into());
        }
        if target.contains(':') {
            return Err("The name of an instruction has no colon".into());
        }
        if self.eat("?>") {
            return Ok((target, String::new()));
        }
        self.need_space()?;
        Ok((target, self.until("?>", "instruction")?))
    }
    fn close(&mut self, name: &str) -> Read<()> {
        let floor = self.input.last().map_or(0, |i| i.open);
        match self.open.last() {
            Some(o) if o.name == name && self.open.len() > floor => {}
            Some(o) => return Err(format!("The end of {} is missing before </{name}>", o.name)),
            None => return Err(format!("Nothing began that </{name}> could end")),
        }
        self.flush();
        if let Some(o) = self.open.pop() {
            self.names.truncate(o.names);
            self.ended(o.into);
        }
        Ok(())
    }
    /// An element has been read to its end.
    fn ended(&mut self, n: NodeId) {
        let is_script = |e: &Element| {
            e.name.local == local_name!("script") && matches!(e.name.ns, ns!(html) | ns!(svg))
        };
        if !self.inert && self.dom.element(n).is_some_and(is_script) {
            self.script = Some(n);
        }
    }
    fn lookup(&self, prefix: &str) -> Option<&str> {
        let found = self.names.iter().rev().find(|n| n.0 == prefix);
        found.map(|n| n.1.as_str())
    }
    fn split(name: &str) -> Read<(Option<&str>, &str)> {
        let Some((prefix, local)) = name.split_once(':') else {
            return Ok((None, name));
        };
        if prefix.is_empty() || !local.starts_with(starts_name) || local.contains(':') {
            return Err(format!("{name} is not a name with a namespace"));
        }
        Ok((Some(prefix), local))
    }
    fn start(&mut self) -> Read<()> {
        if self.whole && self.open.is_empty() && self.seen_root {
            return Err("There can be only one root element".into());
        }
        let name = self.name()?;
        let mut attrs: Vec<(String, String)> = Vec::new();
        let mut taken = HashSet::new();
        let empty = loop {
            let spaced = self.space();
            if self.eat("/>") {
                break true;
            }
            if self.eat(">") {
                break false;
            }
            if self.peek().is_none() {
                return Err(format!("The tag of {name} never ends"));
            }
            if !spaced {
                return Err("A space is missing here".into());
            }
            let key = self.name()?;
            self.equals()?;
            let value = self.attr_value()?;
            if !taken.insert(key.clone()) {
                return Err(format!("The attribute {key} is there twice"));
            }
            attrs.push((key, value));
        };
        self.flush();
        self.seen_root = true;
        let before = self.names.len();
        for (key, value) in &attrs {
            let prefix = match key.strip_prefix("xmlns:") {
                Some(p) => p,
                None if key == "xmlns" => "",
                None => continue,
            };
            let wrong = match prefix {
                "" => value == XML_NS || value == XMLNS_NS,
                "xml" => value != XML_NS,
                "xmlns" => true,
                _ => value.is_empty() || value == XML_NS || value == XMLNS_NS,
            };
            if wrong {
                return Err(format!("{key} cannot stand for \"{value}\""));
            }
            self.names.push((prefix.to_string(), value.clone()));
        }
        let qualified = self.qualify(&name, true)?;
        let doc = self.dom.node(self.target()).doc;
        let n = self.dom.make_element(doc, qualified);
        let mut all = Vec::with_capacity(attrs.len());
        let mut taken = HashSet::new();
        for (key, value) in attrs {
            let name = self.qualify(&key, false)?;
            if !name.ns.is_empty() && !taken.insert((name.ns.clone(), name.local.clone())) {
                return Err(format!("The attribute {key} is there twice"));
            }
            all.push(Attribute {
                name,
                value: Text::from(value.as_str()),
                node: None,
            });
        }
        let into = self.target();
        let is = all
            .iter()
            .find(|a| &*a.name.local == "is" && a.name.ns == ns!());
        if let Some(is) = is.map(|a| LocalName::from(a.value.to_str())) {
            self.dom.set_is(n, is);
        }
        if let Some(e) = self.dom.element_mut(n) {
            e.attrs = all.into();
            if e.name.local == local_name!("script") {
                e.script = if self.inert {
                    script_flag::STARTED
                } else {
                    script_flag::PARSED | script_flag::NOT_ASYNC
                };
            }
        }
        crate::parse::registry_for(&mut self.dom, n, into);
        self.dom.note_handlers(n);
        self.dom.append(n, into);
        if !self.inert && self.dom.definition_of(n).is_some() {
            self.made = Some(n);
        }
        if empty {
            self.names.truncate(before);
            self.ended(n);
            return Ok(());
        }
        let content = self
            .dom
            .is_html(n, &local_name!("template"))
            .then(|| self.dom.element(n).and_then(|e| e.content))
            .flatten();
        self.open.push(Open {
            into: content.unwrap_or(n),
            name,
            names: before,
        });
        Ok(())
    }
    fn qualify(&self, name: &str, element: bool) -> Read<QualName> {
        let (prefix, local) = Self::split(name)?;
        let ns = match prefix {
            None if element => self.lookup("").unwrap_or(""),
            None if name == "xmlns" => XMLNS_NS,
            None => "",
            Some("xmlns") if element => return Err("No element can be called xmlns".into()),
            Some("xmlns") => XMLNS_NS,
            Some(p) => self
                .lookup(p)
                .ok_or_else(|| format!("Nobody said what the prefix {p} stands for"))?,
        };
        Ok(QualName::new(
            prefix.map(Prefix::from),
            Namespace::from(ns),
            LocalName::from(local),
        ))
    }

    // ---- The doctype ----

    fn doctype(&mut self) -> Read<()> {
        self.need_space()?;
        let name = self.name()?;
        let spaced = self.space();
        let (public, system) = if spaced {
            self.outside()?
        } else {
            (String::new(), String::new())
        };
        self.html_names = WITH_NAMES.contains(&public.as_str());
        self.space();
        let parts = [&name, &public, &system].map(|t| Text::from(t.as_str()));
        self.add(Data::Doctype(Box::new(parts)));
        if self.eat("[") {
            self.subset()?;
            self.space();
        }
        self.expect(">")
    }
    /// Names of something that is elsewhere.
    fn outside(&mut self) -> Read<(String, String)> {
        if self.eat("PUBLIC") {
            self.need_space()?;
            let public = self.quoted()?;
            self.need_space()?;
            return Ok((public, self.quoted()?));
        }
        if self.eat("SYSTEM") {
            self.need_space()?;
            return Ok((String::new(), self.quoted()?));
        }
        Ok((String::new(), String::new()))
    }
    fn subset(&mut self) -> Read<()> {
        // After a reference to declarations nobody has read, later ones may
        // not be what counts.
        let mut sure = true;
        loop {
            self.space();
            if self.eat("]") {
                return Ok(());
            }
            if self.eat("%") {
                self.name()?;
                self.expect(";")?;
                sure = false;
            } else if self.eat("<!--") {
                self.until("--", "comment")?;
                self.expect(">")?;
            } else if self.eat("<?") {
                self.instruction()?;
            } else if self.eat("<!ENTITY") {
                self.need_space()?;
                self.declare(sure)?;
            } else if self.eat("<!ELEMENT") || self.eat("<!ATTLIST") || self.eat("<!NOTATION") {
                self.need_space()?;
                self.name()?;
                loop {
                    match self.peek() {
                        Some('>') => break self.skip(1),
                        Some('"' | '\'') => drop(self.quoted()?),
                        Some('<') | None => return Err("A declaration never ends".into()),
                        Some(c) => self.skip(c.len_utf8()),
                    }
                }
            } else {
                return Err("The doctype says something unknown".into());
            }
        }
    }
    fn declare(&mut self, sure: bool) -> Read<()> {
        let of_doctype = self.eat("%");
        if of_doctype {
            self.need_space()?;
        }
        let name = self.name()?;
        self.need_space()?;
        let text = if matches!(self.peek(), Some('"' | '\'')) {
            let raw = self.quoted()?;
            Some(Rc::from(self.entity_value(&raw)?))
        } else {
            let (_, system) = self.outside()?;
            if system.is_empty() {
                return Err(format!("The entity {name} has no text"));
            }
            if self.space() && self.eat("NDATA") {
                self.need_space()?;
                self.name()?;
            }
            None
        };
        self.space();
        self.expect(">")?;
        if !of_doctype && sure {
            self.entities.entry(name).or_insert(text);
        }
        Ok(())
    }
    /// Characters given by number count at once; other references wait until
    /// the entity is used.
    fn entity_value(&mut self, raw: &str) -> Read<String> {
        if raw.contains('%') {
            return Err("'%' cannot stand in the text of an entity here".into());
        }
        let mut out = String::new();
        self.input.push(Input {
            text: raw.into(),
            at: 0,
            entity: String::new(),
            open: 0,
        });
        let mut done = Ok(());
        while let (true, Some(c)) = (done.is_ok(), self.peek()) {
            if c != '&' {
                self.skip(c.len_utf8());
                out.push(c);
                continue;
            }
            match self.read_reference() {
                Ok(Ok(c)) => out.push(c),
                Ok(Err(name)) => out.push_str(&format!("&{name};")),
                Err(e) => done = Err(e),
            }
        }
        self.input.pop();
        done.map(|()| out)
    }
}
