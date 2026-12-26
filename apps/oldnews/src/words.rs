//! The words a computer read from a page.
//!
//! The Library publishes them as ALTO, which gives every word and its place on
//! the scan. Only the words of the part being looked at are taken, a printed
//! line at a time, and joined back into paragraphs. The reading is often poor,
//! and nothing here tries to correct it: the screen says so instead.

use crate::region::{Region, ALL};

/// A word may not be longer than this, which bounds what a damaged file can
/// put on the panel in one unbroken run.
const LONGEST_WORD: usize = 80;

/// One printed line, as it lies on the scan.
#[derive(Clone, Debug, Default)]
struct Line {
    block: u32,
    left: f32,
    top: f32,
    right: f32,
    height: f32,
    text: String,
    /// The line ends in a hyphen that belongs to the printer, not the word.
    broken: bool,
}

/// The paragraphs printed inside `part`, or nothing when the file could not be
/// read as a list of words at all.
pub fn paragraphs(file: &str, part: Region) -> Option<Vec<String>> {
    let start = file.find("<Page")?;
    let page = tag_at(&file[start..])?;
    let (width, height) = (number(page, "WIDTH")?, number(page, "HEIGHT")?);
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let share = |value: u32, side: f32| side * small(value) / small(ALL);
    let bounds = Bounds {
        left: share(part.left, width),
        top: share(part.top, height),
        right: share(part.right(), width),
        bottom: share(part.bottom(), height),
    };
    let mut paragraphs: Vec<String> = Vec::new();
    let mut last: Option<Placed> = None;
    let mut reader = Lines {
        rest: &file[start..],
        block: 0,
        whole_word: false,
    };
    while let Some(line) = reader.next_line() {
        if line.text.is_empty() || !bounds.hold(&line) {
            continue;
        }
        let joined = last.as_ref().and_then(|last| last.continued_by(&line));
        if let (Some(margin), Some(paragraph)) = (joined, paragraphs.last_mut()) {
            if last.as_ref().is_some_and(|last| last.line.broken) {
                if paragraph.ends_with('-') {
                    paragraph.pop();
                }
            } else {
                paragraph.push(' ');
            }
            paragraph.push_str(&line.text);
            last = Some(Placed {
                margin,
                indented: false,
                line,
            });
        } else {
            let indented = last.as_ref().is_some_and(|last| last.is_indent(&line));
            let margin = match &last {
                Some(last) if indented => last.margin,
                _ => line.left,
            };
            paragraphs.push(line.text.clone());
            last = Some(Placed {
                margin,
                indented,
                line,
            });
        }
    }
    Some(paragraphs)
}

/// Whole numbers this small are exact in an `f32`.
#[allow(clippy::cast_precision_loss)]
fn small(value: u32) -> f32 {
    value as f32
}

#[derive(Clone, Copy, Debug)]
struct Bounds {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Bounds {
    /// Whether most of a line lies inside. A column that the edge of the panel
    /// cuts in half is left out, because half of every line reads as nonsense.
    fn hold(&self, line: &Line) -> bool {
        let middle = line.top + line.height / 2.0;
        let inside = line.right.min(self.right) - line.left.max(self.left);
        middle >= self.top && middle < self.bottom && inside >= 0.6 * (line.right - line.left)
    }
}

/// The last line taken, and the margin of the paragraph it belongs to.
#[derive(Clone, Debug)]
struct Placed {
    margin: f32,
    indented: bool,
    line: Line,
}

impl Placed {
    /// Whether a line sits under this one in the same column, in the same type.
    fn is_above(&self, line: &Line) -> bool {
        let (small, large) = (
            self.line.height.min(line.height).max(1.0),
            self.line.height.max(line.height).max(1.0),
        );
        let down = line.top - self.line.top;
        self.line.block == line.block
            && down >= 0.0
            && down < 2.2 * large
            && (line.left - self.margin).abs() < 8.0 * line.height.max(1.0)
            && large < 1.6 * small
    }

    /// A newspaper marks a paragraph by setting its first line in a little.
    fn is_indent(&self, line: &Line) -> bool {
        self.is_above(line) && !self.indented && line.left - self.margin > line.height.max(1.0)
    }

    /// The margin to go on with when `line` belongs to the same paragraph.
    fn continued_by(&self, line: &Line) -> Option<f32> {
        if !self.is_above(line) || self.is_indent(line) {
            return None;
        }
        Some(if self.indented {
            line.left
        } else {
            self.margin.min(line.left)
        })
    }
}

/// Walks the file one printed line at a time.
struct Lines<'a> {
    rest: &'a str,
    block: u32,
    /// The last line gave a word it broke in full, so the half that starts
    /// this one has been read already.
    whole_word: bool,
}

impl Lines<'_> {
    fn next_line(&mut self) -> Option<Line> {
        let mut line: Option<Line> = None;
        let mut heights = Vec::new();
        let mut first = true;
        while let Some(at) = self.rest.find('<') {
            let rest = &self.rest[at..];
            // A file cut off inside a tag ends here, with what came before.
            let Some(tag) = tag_at(rest) else {
                self.rest = "";
                break;
            };
            match name_of(tag) {
                "TextBlock" => self.block += 1,
                "TextLine" => {
                    if line.is_some() {
                        // The next line begins: leave it for the next call.
                        self.rest = rest;
                        break;
                    }
                    line = Some(Line {
                        block: self.block,
                        ..Line::default()
                    });
                }
                "/TextLine" => {
                    self.rest = &rest[tag.len()..];
                    break;
                }
                "HYP" => {
                    if let Some(line) = &mut line {
                        line.broken = !self.whole_word;
                    }
                }
                "String" => {
                    if let Some(line) = &mut line {
                        self.word(line, &mut heights, tag, first);
                        first = false;
                    }
                }
                _ => {}
            }
            self.rest = &rest[tag.len()..];
        }
        let mut line = line?;
        heights.sort_by(f32::total_cmp);
        line.height = heights.get(heights.len() / 2).copied().unwrap_or_default();
        Some(line)
    }

    fn word(&mut self, line: &mut Line, heights: &mut Vec<f32>, tag: &str, first: bool) {
        let place = |name| number(tag, name).unwrap_or_default();
        let (left, top) = (place("HPOS"), place("VPOS"));
        let right = left + place("WIDTH");
        if first {
            (line.left, line.top, line.right) = (left, top, right);
        } else {
            line.left = line.left.min(left);
            line.top = line.top.min(top);
            line.right = line.right.max(right);
        }
        heights.push(place("HEIGHT"));
        let whole = attribute(tag, "SUBS_CONTENT").filter(|word| !word.is_empty());
        let half = attribute(tag, "SUBS_TYPE").unwrap_or_default();
        let read_already = std::mem::take(&mut self.whole_word);
        let written = match (half, whole) {
            ("HypPart1", Some(whole)) => {
                self.whole_word = true;
                whole
            }
            ("HypPart2", _) if first && read_already => return,
            _ => attribute(tag, "CONTENT").unwrap_or_default(),
        };
        let word = unescaped(written);
        if word.is_empty() {
            return;
        }
        if !line.text.is_empty() {
            line.text.push(' ');
        }
        line.text.extend(word.chars().take(LONGEST_WORD));
    }
}

/// The tag at the start of `text`, brackets and all.
fn tag_at(text: &str) -> Option<&str> {
    text.find('>').map(|end| &text[..=end])
}

fn name_of(tag: &str) -> &str {
    tag.trim_start_matches('<')
        .split(|c: char| c.is_whitespace() || c == '>')
        .next()
        .unwrap_or_default()
        .trim_end_matches('/')
}

/// The value of an attribute, still escaped.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(at) = tag[from..].find(name) {
        let start = from + at;
        let after = &tag[start + name.len()..];
        // "CONTENT" is also the end of "SUBS_CONTENT", so the name has to
        // stand on its own.
        let alone = tag[..start].ends_with(char::is_whitespace);
        if let (true, Some(value)) = (alone, after.strip_prefix("=\"")) {
            return value.split('"').next();
        }
        from = start + name.len();
    }
    None
}

fn number(tag: &str, name: &str) -> Option<f32> {
    attribute(tag, name)?
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
}

/// Puts back the characters XML writes another way.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let named = rest
            .find(';')
            .filter(|end| *end <= 10)
            .and_then(|end| Some((character(&rest[1..end])?, end)));
        if let Some((character, end)) = named {
            out.push(character);
            rest = &rest[end + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out.retain(|c| !c.is_control());
    out
}

fn character(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A printed line of words, twelve units high, starting at `left`.
    fn line(left: u32, top: u32, words: &str) -> String {
        use std::fmt::Write as _;
        let mut out = format!("<TextLine HPOS=\"{left}\" VPOS=\"{top}\">");
        for (index, word) in words.split(' ').enumerate() {
            let at = left + 40 * u32::try_from(index).unwrap();
            write!(
                out,
                "<String CONTENT=\"{word}\" HPOS=\"{at}\" VPOS=\"{top}\" WIDTH=\"36\" HEIGHT=\"12.0\"/><SP/>"
            )
            .unwrap();
        }
        out + "</TextLine>"
    }

    fn page(lines: &str) -> String {
        format!("<alto><Page ID=\"P1\" HEIGHT=\"1000\" WIDTH=\"1000\"><TextBlock>{lines}</TextBlock></Page></alto>")
    }

    #[test]
    fn lines_of_one_column_join_and_an_indent_starts_a_paragraph() {
        let file = page(
            &[
                line(100, 100, "THE NEWS"),
                line(100, 115, "of the day."),
                line(120, 130, "A new matter"),
                line(100, 145, "goes on here."),
            ]
            .concat(),
        );
        assert_eq!(
            paragraphs(&file, Region::WHOLE).unwrap(),
            ["THE NEWS of the day.", "A new matter goes on here."]
        );
    }

    #[test]
    fn only_the_words_of_the_part_on_the_panel_are_taken() {
        let file = page(&[line(100, 100, "left side"), line(600, 100, "right side")].concat());
        let left = Region {
            width: ALL / 2,
            ..Region::WHOLE
        };
        assert_eq!(paragraphs(&file, left).unwrap(), ["left side"]);
        // Half of a column that runs off the edge is left out altogether.
        let cut = Region {
            width: 1300,
            ..Region::WHOLE
        };
        assert!(paragraphs(&file, cut).unwrap().is_empty());
    }

    #[test]
    fn a_word_broken_at_the_end_of_a_line_is_made_whole_once() {
        let file = page(
            "<TextLine><String CONTENT=\"Be\" SUBS_TYPE=\"HypPart1\" SUBS_CONTENT=\"Before\" HPOS=\"10\" VPOS=\"10\" WIDTH=\"30\" HEIGHT=\"12\"/><HYP CONTENT=\"-\"/></TextLine>\
             <TextLine><String CONTENT=\"fore\" SUBS_TYPE=\"HypPart2\" SUBS_CONTENT=\"Before\" HPOS=\"10\" VPOS=\"25\" WIDTH=\"30\" HEIGHT=\"12\"/><String CONTENT=\"noon\" HPOS=\"45\" VPOS=\"25\" WIDTH=\"30\" HEIGHT=\"12\"/></TextLine>",
        );
        assert_eq!(paragraphs(&file, Region::WHOLE).unwrap(), ["Before noon"]);
        let halves = page(
            "<TextLine><String CONTENT=\"news\" HPOS=\"10\" VPOS=\"10\" WIDTH=\"30\" HEIGHT=\"12\"/><HYP CONTENT=\"-\"/></TextLine>\
             <TextLine><String CONTENT=\"paper\" HPOS=\"10\" VPOS=\"25\" WIDTH=\"30\" HEIGHT=\"12\"/></TextLine>",
        );
        assert_eq!(paragraphs(&halves, Region::WHOLE).unwrap(), ["newspaper"]);
    }

    #[test]
    fn a_headline_does_not_run_into_the_small_print_below_it() {
        let headline = "<TextLine><String CONTENT=\"STRIKE\" HPOS=\"100\" VPOS=\"100\" WIDTH=\"300\" HEIGHT=\"40\"/></TextLine>";
        let file = page(&[headline.to_owned(), line(100, 145, "The men")].concat());
        assert_eq!(
            paragraphs(&file, Region::WHOLE).unwrap(),
            ["STRIKE", "The men"]
        );
    }

    #[test]
    fn marks_written_another_way_are_put_back() {
        assert_eq!(unescaped("&quot;A &amp; B&#39;s&#x27;"), "\"A & B's'");
        assert_eq!(
            unescaped("fish & chips &nonsense;"),
            "fish & chips &nonsense;"
        );
        assert_eq!(unescaped("a&#7;b"), "ab");
    }

    #[test]
    fn a_damaged_file_gives_what_it_can_and_never_stops_the_reader() {
        assert_eq!(paragraphs("", Region::WHOLE), None);
        assert_eq!(
            paragraphs("<Page WIDTH=\"0\" HEIGHT=\"4\">", Region::WHOLE),
            None
        );
        assert_eq!(
            paragraphs("<Page WIDTH=\"NaN\" HEIGHT=\"4\">", Region::WHOLE),
            None
        );
        let whole = page(&line(100, 100, "kept words"));
        let cut = &whole[..whole.find("</TextLine>").unwrap()];
        assert_eq!(paragraphs(cut, Region::WHOLE).unwrap(), ["kept words"]);
        let inside_a_tag = &whole[..whole.len() - 30];
        assert!(paragraphs(inside_a_tag, Region::WHOLE).is_some());
    }
}
