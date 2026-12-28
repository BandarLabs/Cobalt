//! Fonts a page brings along: which rules it has for them, and which files
//! have been asked for and have come.

use super::matching::{Slope, Span};
use super::{bundled, woff, Bytes, File, Shelf};
use std::rc::Rc;

/// What one `@font-face` rule says, or one `FontFace` of a script.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    /// In small letters, as [`super::matching::names`] gives it.
    pub family: String,
    pub weight: (f32, f32),
    pub stretch: (f32, f32),
    pub slope: Slope,
    /// The letters it is for, in order. All when there are none.
    pub letters: Rc<[Span]>,
    /// Where to find it, the best first.
    pub sources: Vec<Source>,
    /// Parts of the em, in place of what the file says.
    pub ascent: Option<f32>,
    pub descent: Option<f32>,
    pub gap: Option<f32>,
    /// How much larger it is drawn.
    pub scale: f32,
    pub features: Vec<([u8; 4], u32)>,
    pub axes: Vec<([u8; 4], f32)>,
    /// Text is not shown in another face before this one is there. This is
    /// for signs that are written as words.
    pub hides: bool,
}
impl Default for Rule {
    fn default() -> Self {
        Rule {
            family: String::new(),
            weight: (400.0, 400.0),
            stretch: (100.0, 100.0),
            slope: Slope::Normal,
            letters: Rc::default(),
            sources: Vec::new(),
            ascent: None,
            descent: None,
            gap: None,
            scale: 1.0,
            features: Vec::new(),
            axes: Vec::new(),
            hides: false,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// A face that is here already, by its own name.
    Local(String),
    /// A whole address.
    Url(Rc<str>),
    /// What a script gave.
    Bytes(Rc<[u8]>),
}

/// How far the file of a rule has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Unloaded,
    Loading,
    Loaded,
    Failed,
}

/// Where a file is on its way.
pub(super) enum Load {
    Wanted,
    Asked,
    Here(usize),
    Failed,
}
/// What there is of a rule now.
pub(super) enum Found {
    File(usize),
    /// It has to come from here.
    Waits(Rc<str>),
    Nothing,
}

/// All fonts of a page may take so much memory together.
pub const ROOM: usize = 8 << 20;

impl Shelf {
    pub(super) fn find(&mut self, rule: &Rule) -> Found {
        for s in &rule.sources {
            match s {
                Source::Local(name) => {
                    if let Some(n) = local(name) {
                        return Found::File(self.bundled(n));
                    }
                }
                Source::Url(url) => match self.loads.get(url) {
                    Some(Load::Here(file)) => return Found::File(*file),
                    Some(Load::Failed) => {}
                    _ => return Found::Waits(url.clone()),
                },
                Source::Bytes(b) => {
                    let known = self.given.iter().find(|g| Rc::ptr_eq(&g.0, b));
                    let file = match known {
                        Some(g) => g.1,
                        None => {
                            let file = self.open(b);
                            self.given.push((b.clone(), file));
                            file
                        }
                    };
                    if let Some(file) = file {
                        return Found::File(file);
                    }
                }
            }
        }
        Found::Nothing
    }
    /// Takes a font file in, when it is one and there is room.
    fn open(&mut self, bytes: &[u8]) -> Option<usize> {
        let plain = woff::open(bytes, ROOM.checked_sub(self.taken)?)?;
        self.taken += plain.len();
        self.files.push(File::read(Bytes::Web(plain.into()))?);
        Some(self.files.len() - 1)
    }
    /// The file is needed, unless it has been asked for.
    pub(super) fn want(&mut self, url: &Rc<str>) {
        self.loads.entry(url.clone()).or_insert_with(|| {
            self.wanted.push(url.clone());
            Load::Wanted
        });
    }
    pub(super) fn take_wanted(&mut self) -> Vec<Rc<str>> {
        let all = std::mem::take(&mut self.wanted);
        for url in &all {
            self.loads.insert(url.clone(), Load::Asked);
        }
        all
    }
    pub(super) fn arrived(&mut self, url: &str, bytes: Option<&[u8]>) -> bool {
        let file = bytes.and_then(|b| self.open(b));
        let load = file.map_or(Load::Failed, Load::Here);
        self.loads.insert(url.into(), load);
        // Styles that looked out for it are made anew.
        let styles = &self.styles;
        let words = &mut self.words;
        let before = self.asked.len();
        let old = &mut self.before;
        self.asked.retain(|(asked, n)| {
            let waited = styles[*n].waits_for(url);
            if waited {
                self.old_words[*n] = super::Words::default();
                let words = std::mem::take(&mut words[*n]);
                self.kept -= words.len().min(self.kept);
                old.push((asked.clone(), words));
            }
            !waited
        });
        self.asked.len() < before
    }
    pub(super) fn status(&mut self, rule: &Rule) -> Status {
        match self.find(rule) {
            Found::File(_) => Status::Loaded,
            Found::Nothing => Status::Failed,
            Found::Waits(url) => match self.loads.get(&url) {
                Some(_) => Status::Loading,
                None => Status::Unloaded,
            },
        }
    }
}

/// A bundled face by its full name, like `Arial Bold`, or by the one that
/// programs use for it, like `Arial-BoldMT`.
fn local(name: &str) -> Option<usize> {
    let name = name.to_lowercase().replace('-', " ");
    let mut base = name.as_str();
    let (mut bold, mut italic) = (false, false);
    loop {
        base = base.trim_end();
        if let Some(b) = base.strip_suffix("mt").filter(|b| b.len() > 3) {
            base = b;
        } else if let Some(b) = base.strip_suffix("regular") {
            base = b;
        } else if let Some(b) = base.strip_suffix("bold") {
            (base, bold) = (b, true);
        } else if let Some(b) = base.strip_suffix("italic") {
            (base, italic) = (b, true);
        } else {
            break;
        }
    }
    // Only faces that are drawn to the same widths, or are themselves here.
    let files = match base {
        "arial" | "helvetica" | "liberation sans" | "arimo" | "literata" | "dejavu sans mono" => {
            bundled::family(base)?.files
        }
        "liberationsans" => bundled::SANS,
        _ => return None,
    };
    files.iter().copied().find(|&n| {
        let f = bundled::file(n);
        f.italic == italic && (f.weight >= super::BOLD) == bold
    })
}
