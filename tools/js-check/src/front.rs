//! Reads the block of facts at the top of each conformance test.
//!
//! The block is YAML, but the suite's own linter keeps it to a small part of
//! that language: keys at the start of a line, lists in brackets or as dashes,
//! and one nested map. Reading just that part avoids a dependency, and a value
//! this reader does not know, such as the prose in `info`, is simply passed
//! over.

/// What a test expects to be thrown, and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Negative {
    pub phase: String,
    pub name: String,
}

#[derive(Debug, Default, Clone)]
pub struct Front {
    pub flags: Vec<String>,
    pub features: Vec<String>,
    pub includes: Vec<String>,
    pub locale: Vec<String>,
    pub negative: Option<Negative>,
}

/// The ways one file is run. Most files are run twice, because sloppy and
/// strict code follow different rules and a bug can hide in either.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mode {
    Sloppy,
    Strict,
    Module,
    Raw,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Sloppy => "sloppy",
            Mode::Strict => "strict",
            Mode::Module => "module",
            Mode::Raw => "raw",
        }
    }

    pub fn from_name(name: &str) -> Option<Mode> {
        [Mode::Sloppy, Mode::Strict, Mode::Module, Mode::Raw]
            .into_iter()
            .find(|mode| mode.name() == name)
    }
}

impl Front {
    pub fn has(&self, flag: &str) -> bool {
        self.flags.iter().any(|known| known == flag)
    }

    pub fn modes(&self) -> Vec<Mode> {
        // A test can be both raw and a module. It is then a module that gets
        // no harness, which the worker works out from the flag.
        if self.has("module") {
            vec![Mode::Module]
        } else if self.has("raw") {
            vec![Mode::Raw]
        } else if self.has("onlyStrict") {
            vec![Mode::Strict]
        } else if self.has("noStrict") {
            vec![Mode::Sloppy]
        } else {
            vec![Mode::Sloppy, Mode::Strict]
        }
    }

    pub fn parse(source: &str) -> Result<Front, String> {
        let start = source.find("/*---").ok_or("no block of facts")? + 5;
        let end = source[start..]
            .find("---*/")
            .ok_or("the block of facts never ends")?
            + start;
        // Tests about line endings use unusual ones, in their facts as well.
        let block = source[start..end].replace("\r\n", "\n").replace('\r', "\n");

        let mut front = Front::default();
        let mut lines = block.lines().peekable();
        while let Some(line) = lines.next() {
            if line.starts_with([' ', '\t', '#']) {
                continue;
            }
            let Some((key, first)) = line.split_once(':') else {
                continue;
            };
            let mut nested = Vec::new();
            while let Some(next) = lines.peek() {
                if next.trim().is_empty() || next.starts_with([' ', '\t', ']', '-']) {
                    nested.push(next.trim());
                    lines.next();
                } else {
                    break;
                }
            }
            match key {
                "flags" => front.flags = list(first, &nested),
                "features" => front.features = list(first, &nested),
                "includes" => front.includes = list(first, &nested),
                "locale" => front.locale = list(first, &nested),
                "negative" => front.negative = Some(negative(&nested)?),
                _ => {}
            }
        }
        Ok(front)
    }
}

fn list(first: &str, nested: &[&str]) -> Vec<String> {
    let first = bare(first);
    let dashed = first.is_empty() && nested.iter().any(|line| line.starts_with('-'));
    let items: Vec<&str> = if dashed {
        nested
            .iter()
            .filter_map(|line| line.strip_prefix('-'))
            .map(bare)
            .collect()
    } else {
        std::iter::once(first)
            .chain(nested.iter().map(|line| bare(line)))
            .flat_map(|line| line.split(','))
            .collect()
    };
    items
        .into_iter()
        .map(|item| item.trim_matches([' ', '\t', '[', ']', '"', '\'']))
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The value without the comment that may follow it.
fn bare(value: &str) -> &str {
    let value = match value.find(" #") {
        Some(at) => &value[..at],
        None => value,
    };
    value.trim()
}

fn negative(nested: &[&str]) -> Result<Negative, String> {
    let find = |key: &str| {
        nested
            .iter()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.trim() == key)
            .map(|(_, value)| bare(value).to_owned())
            .ok_or(format!("negative has no {key}"))
    };
    Ok(Negative {
        phase: find("phase")?,
        name: find("type")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_are_read_however_they_are_written() {
        let front = Front::parse(
            "// notice\n/*---\ndescription: >\n  words: more\nflags: [generated, async]\n\
             features:\n  - Symbol # why\n  - let\nincludes: [a.js,\n  b.js]\nlocale: []\n---*/\n",
        )
        .unwrap();
        assert_eq!(front.flags, ["generated", "async"]);
        assert_eq!(front.features, ["Symbol", "let"]);
        assert_eq!(front.includes, ["a.js", "b.js"]);
        assert!(front.locale.is_empty());
        assert_eq!(front.modes(), [Mode::Sloppy, Mode::Strict]);
    }

    #[test]
    fn an_expected_error_keeps_its_phase() {
        let front = Front::parse(
            "/*---\rnegative:\r  phase: parse\r  type: SyntaxError\rflags: [module]\r---*/",
        )
        .unwrap();
        let negative = front.negative.clone().unwrap();
        assert_eq!(negative.phase, "parse");
        assert_eq!(negative.name, "SyntaxError");
        assert_eq!(front.modes(), [Mode::Module]);
    }
}
