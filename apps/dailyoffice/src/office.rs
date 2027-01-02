//! One office, set in order as a document to read from beginning to end.
//!
//! The order is that of Daily Morning Prayer and Daily Evening Prayer, Rite
//! Two. The few directions kept on the page are the book's own words, and
//! only those that still say something to one person with the office open.

use crate::cal::Observance;
use crate::cite::{Psalm, Verse};
use crate::keep::Settings;
use crate::lectionary::{appointed, Appointed, Office, Reading};
use crate::names::{self, Tide};
use crate::texts::{self, Titled};
use kobo_doc::{Block, Contents, Document, InlineSpan, InlineStyle, RichBlock};

/// Half of a verse, and every line that hangs under another, stands in by
/// this much. It is spaces rather than a margin because the lines of a verse
/// are one block, which the page may then keep together, and these spaces
/// because the reading face has them and a wider one it would have to make
/// do for.
const INDENT: &str = "\u{a0}\u{a0}\u{a0}\u{a0}";

const PLAIN: InlineStyle = InlineStyle {
    ruby: None,
    family: None,
    strikethrough: false,
    task: None,
    strong: false,
    small_caps: false,
    code: false,
    emphasis: false,
    underline: false,
    superscript: false,
    subscript: false,
};

const ITALIC: InlineStyle = InlineStyle {
    emphasis: true,
    ..PLAIN
};

const RAISED: InlineStyle = InlineStyle {
    superscript: true,
    ..PLAIN
};

/// The page being set.
#[derive(Default)]
struct Page {
    document: Document,
}

/// A paragraph being gathered from pieces in different styles.
#[derive(Default)]
struct Words {
    spans: Vec<InlineSpan>,
}

impl Words {
    fn push(&mut self, text: &str, style: InlineStyle) {
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.spans.last_mut().filter(|last| last.style == style) {
            last.text.push_str(text);
        } else {
            self.spans.push(InlineSpan {
                text: text.to_owned(),
                style,
                formula: None,
            });
        }
    }

    fn plain(mut self, text: &str) -> Self {
        self.push(text, InlineStyle::default());
        self
    }

    fn italic(mut self, text: &str) -> Self {
        self.push(text, ITALIC);
        self
    }

    fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }
}

impl Page {
    /// Adds a block, keeping its styles beside it when it has any.
    fn block(&mut self, words: Words, make: impl FnOnce(String) -> Block) {
        if words.is_empty() {
            return;
        }
        let text: String = words.spans.iter().map(|span| span.text.as_str()).collect();
        let styled = words
            .spans
            .iter()
            .any(|span| span.style != InlineStyle::default());
        if styled {
            self.document.rich.insert(
                self.document.blocks.len(),
                RichBlock {
                    spans: words.spans,
                    ..RichBlock::default()
                },
            );
        }
        self.document.blocks.push(make(text));
    }

    fn paragraph(&mut self, words: Words) {
        self.block(words, Block::Paragraph);
    }

    fn plain(&mut self, text: &str) {
        self.paragraph(Words::default().plain(text));
    }

    /// A heading that the reader's list of contents can go to. The first is
    /// the title of the whole office, and the rest stand under it so that
    /// none of them starts a new page.
    fn heading(&mut self, level: u8, text: &str) {
        self.document.contents.push(Contents {
            title: text.to_owned(),
            block: self.document.blocks.len(),
            depth: level - 1,
        });
        self.document.blocks.push(Block::Heading {
            level,
            text: text.to_owned(),
        });
    }

    /// A line said by one and answered by the rest.
    fn answered(&mut self, first: &str, answer: &str) {
        self.paragraph(
            Words::default()
                .italic("Officiant")
                .plain(&format!("{INDENT}{first}\n"))
                .italic("People")
                .plain(&format!("{INDENT}{answer}")),
        );
    }

    /// Lines of verse as the book prints them: a blank line parts two
    /// stanzas, a tab sets a line in, and `!` marks a small heading.
    fn verse(&mut self, lines: &str) {
        let mut stanza = Words::default();
        for line in lines.lines() {
            if line.is_empty() {
                self.paragraph(std::mem::take(&mut stanza));
            } else if let Some(small) = line.strip_prefix('!') {
                self.paragraph(std::mem::take(&mut stanza));
                self.paragraph(Words::default().italic(small));
            } else {
                if !stanza.is_empty() {
                    stanza.push("\n", InlineStyle::default());
                }
                stanza.push(&line.replace('\t', INDENT), InlineStyle::default());
            }
        }
        self.paragraph(stanza);
    }

    /// A sentence of Scripture, with where it is from on a line below.
    fn sentence(&mut self, (words, source): texts::Sentence) {
        let mut said = Words::default().plain(&words.replace('|', "\n"));
        if !source.is_empty() {
            said = said.plain("\n").italic(source);
        }
        self.paragraph(said);
    }

    /// The Latin name and the source of a canticle, on one quiet line.
    fn byline(&mut self, latin: &str, source: &str) {
        let between = if latin.is_empty() || source.is_empty() {
            ""
        } else {
            ". "
        };
        self.paragraph(
            Words::default()
                .italic(latin)
                .plain(between)
                .plain(&source.replace('-', "\u{2013}")),
        );
    }

    fn canticle(&mut self, title: &str, canticle: &Titled) {
        self.heading(3, title);
        self.byline(canticle.latin, canticle.source);
        self.verse(canticle.lines);
    }

    fn psalm(&mut self, psalm: &Psalm) {
        self.heading(3, &format!("Psalm {}", psalm.in_full()));
        self.byline(psalm.latin(), "");
        let parts = psalm.parts();
        for (number, words) in psalm.verses() {
            if let Some((_, name, latin)) = parts.iter().find(|(first, ..)| *first == number) {
                self.paragraph(Words::default().plain(&format!("{name}. ")).italic(latin));
            }
            let text = format!("{number}. {}", words.replace('|', &format!("\n{INDENT}")));
            self.document.blocks.push(Block::Item {
                ordered: true,
                text,
                depth: 1,
            });
        }
    }

    fn reading(&mut self, reading: &Reading, numbers: bool) {
        let name = reading.citation.in_full();
        self.heading(3, &name);
        self.paragraph(
            Words::default().italic(&format!("A Reading from {}.", reading.citation.book)),
        );
        for run in reading.citation.verses() {
            self.verses(&run, numbers);
        }
        self.paragraph(
            Words::default()
                .plain("The Word of the Lord.\n")
                .italic("Answer")
                .plain(&format!("{INDENT}Thanks be to God.")),
        );
    }

    /// Sets a run of verses in the paragraphs and lines of the translation.
    fn verses(&mut self, verses: &[Verse], numbers: bool) {
        let mut words = Words::default();
        // Whether the paragraph being gathered is lines of verse.
        let mut lines = false;
        for verse in verses {
            let mut number = numbers.then_some(verse.number);
            let mut rest = verse.words;
            if lines && !rest.starts_with(['|', '\u{b6}']) {
                // Prose taken up again after lines of verse.
                self.paragraph(std::mem::take(&mut words));
                lines = false;
            } else if !words.is_empty() && !lines && !rest.starts_with(['|', '\u{b6}']) {
                words.push(" ", InlineStyle::default());
            }
            while !rest.is_empty() {
                if let Some(after) = rest.strip_prefix('\u{b6}') {
                    self.paragraph(std::mem::take(&mut words));
                    lines = false;
                    rest = after;
                } else if let Some(after) = rest.strip_prefix('|') {
                    if lines {
                        words.push("\n", InlineStyle::default());
                    } else {
                        self.paragraph(std::mem::take(&mut words));
                        lines = true;
                    }
                    rest = after;
                    if let Some(after) = rest.strip_prefix('>') {
                        words.push(INDENT, InlineStyle::default());
                        rest = after;
                    }
                }
                let end = rest.find(['|', '\u{b6}']).unwrap_or(rest.len());
                let (piece, after) = rest.split_at(end);
                if !piece.is_empty() {
                    if let Some(number) = number.take() {
                        words.push(&number.to_string(), RAISED);
                        words.push("\u{a0}", InlineStyle::default());
                    }
                }
                words.push(piece, InlineStyle::default());
                rest = after;
            }
        }
        self.paragraph(words);
    }

    /// A prayer with a heading over it.
    fn prayer(&mut self, title: &str, words: &str) {
        self.heading(3, title);
        self.plain(words);
    }
}

/// Glory to the Father, as it stands at the end of the psalms.
fn glory(page: &mut Page) {
    page.verse(texts::fixed("gloria"));
}

/// Sets a whole office.
pub fn compose(seen: &Observance, office: Office, settings: Settings) -> Document {
    let given = appointed(seen, office, settings.sharing, settings.optional);
    let tide = texts::tide(seen, office);
    let mut page = Page::default();
    page.document.title = Some(office.title().to_owned());
    page.document.language = Some("en-US".to_owned());
    page.heading(1, office.title());
    let title = match office {
        Office::Evening => names::eve(seen),
        Office::Morning => None,
    }
    .unwrap_or_else(|| names::title(seen));
    page.paragraph(
        Words::default()
            .plain(&title)
            .plain("\n")
            .italic(&seen.day.in_full()),
    );
    if let Some(sentence) = texts::opening(seen, office) {
        page.sentence(sentence);
    }
    if settings.confession {
        confession(&mut page, office, settings);
    }
    page.heading(2, "The Invitatory and Psalter");
    match office {
        Office::Morning => page.answered(
            "Lord, open our lips.",
            "And our mouth shall proclaim your praise.",
        ),
        Office::Evening => page.answered(
            "O God, make speed to save us.",
            "O Lord, make haste to help us.",
        ),
    }
    // Printed as one sentence here and as a verse in two halves elsewhere.
    let mut praise = texts::fixed("gloria").replace(" *\n\t", " ");
    if !tide.is_lent() {
        praise.push_str(" Alleluia.");
    }
    page.plain(&praise);
    match office {
        Office::Morning => invitatory(&mut page, seen, tide, &given),
        Office::Evening => {
            let hymn = texts::named("phos");
            page.canticle(hymn.title, &hymn);
        }
    }
    page.heading(
        2,
        if given.psalms.len() == 1 {
            "The Psalm Appointed"
        } else {
            "The Psalms Appointed"
        },
    );
    for psalm in &given.psalms {
        page.psalm(psalm);
    }
    glory(&mut page);
    lessons(&mut page, seen, office, settings, &given);
    page.heading(2, "The Apostles\u{2019} Creed");
    page.verse(texts::fixed("creed"));
    prayers(&mut page, seen, office, settings, tide);
    page.document
}

fn confession(page: &mut Page, office: Office, settings: Settings) {
    page.heading(2, "Confession of Sin");
    page.plain(texts::fixed(match office {
        Office::Morning => "confession.bidding.morning",
        Office::Evening => "confession.bidding.evening",
    }));
    page.paragraph(Words::default().italic("Silence may be kept."));
    page.verse(texts::fixed("confession"));
    page.plain(texts::fixed(if settings.priest {
        "absolution.priest"
    } else {
        "absolution.lay"
    }));
}

fn invitatory(page: &mut Page, seen: &Observance, tide: Tide, given: &Appointed) {
    // Christ our Passover takes the place of the psalm through Easter Week,
    // and has its own alleluias, so no antiphon stands with it.
    if tide == Tide::EasterWeek && !given.whole_venite {
        let hymn = texts::named("pascha");
        page.canticle(hymn.title, &hymn);
        return;
    }
    let antiphon = texts::antiphon(seen);
    if given.whole_venite {
        page.heading(3, "Psalm 95");
        page.paragraph(Words::default().italic(&antiphon));
        let whole = Psalm::whole(95);
        let mut words = Words::default();
        for (index, (_, lines)) in whole.verses().into_iter().enumerate() {
            if index > 0 {
                words.push("\n", InlineStyle::default());
            }
            words.push(
                &lines.replace('|', &format!("\n{INDENT}")),
                InlineStyle::default(),
            );
        }
        page.paragraph(words);
    } else {
        let psalm = texts::named("venite");
        page.heading(3, psalm.title);
        page.byline("", psalm.latin);
        page.paragraph(Words::default().italic(&antiphon));
        page.verse(psalm.lines);
    }
    page.paragraph(Words::default().italic(&antiphon));
}

fn lessons(
    page: &mut Page,
    seen: &Observance,
    office: Office,
    settings: Settings,
    given: &Appointed,
) {
    page.heading(2, "The Lessons");
    let alone = given.readings.len() == 1;
    for (index, reading) in given.readings.iter().enumerate() {
        page.reading(reading, settings.numbers);
        // "If three Lessons are used, the Lesson from the Gospel is read
        // after the second Canticle", and the Creed follows it.
        if index < 2 {
            let number = texts::canticle_after(seen, office, reading.part, alone);
            let canticle = texts::canticle(number);
            page.canticle(canticle.title, &canticle);
        }
    }
}

fn prayers(page: &mut Page, seen: &Observance, office: Office, settings: Settings, tide: Tide) {
    page.heading(2, "The Prayers");
    page.answered("The Lord be with you.", "And also with you.");
    page.paragraph(
        Words::default()
            .italic("Officiant")
            .plain(&format!("{INDENT}Let us pray.")),
    );
    page.heading(3, "The Lord\u{2019}s Prayer");
    page.verse(texts::fixed(if settings.contemporary {
        "lordsprayer.contemporary"
    } else {
        "lordsprayer.traditional"
    }));
    page.heading(3, "Suffrages");
    page.verse(texts::fixed(match (settings.second_suffrages, office) {
        (false, _) => "suffrages.a",
        (true, Office::Morning) => "suffrages.b.morning",
        (true, Office::Evening) => "suffrages.b.evening",
    }));
    if let Some(collect) = texts::collect_of_the_day(seen, office) {
        page.prayer("The Collect of the Day", &collect);
    }
    let weekday = texts::weekday_collect(seen, office);
    page.prayer(weekday.title, weekday.lines);
    page.prayer("Prayer for Mission", texts::mission(seen, office));
    page.heading(3, "The General Thanksgiving");
    page.verse(texts::fixed("thanksgiving"));
    page.prayer("A Prayer of St. Chrysostom", texts::fixed("chrysostom"));
    let (bless, thanks) = if tide.is_easter() {
        (
            "Let us bless the Lord. Alleluia, alleluia.",
            "Thanks be to God. Alleluia, alleluia.",
        )
    } else {
        ("Let us bless the Lord.", "Thanks be to God.")
    };
    page.answered(bless, thanks);
    if let Some(sentence) = texts::conclusion(seen, office) {
        page.sentence(sentence);
    }
}
