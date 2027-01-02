//! Filling in the controls of a painted page.
//!
//! The page stays visible above the field and its keyboard. What is not typed,
//! such as a day or a colour, is picked from a screen of its own. The engine
//! says what a control is, so that this does not depend on what the document
//! as text knows of it.

use crate::address_with_caret;
use crate::inline_field::InlineField;
use kobo_page::control::{wipe, Choice, Control, Keys, Kind, Suggestion};
use kobo_page::dates;
use kobo_page::fill::Entry;
use kobo_sdk::clock::TimeFormat;
use kobo_sdk::keyboard::{Keyboard, Typing};
use kobo_sdk::{action_id, ActionId, CellTone, DisplayMetrics, FieldKind, RowState, ScreenBuilder};
use kobo_ui::Glyph;

/// What an action has come to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Did {
    /// It was meant for something else.
    Nothing,
    /// The same control, looking another way.
    Changed,
    /// The control is done with.
    Over(Vec<(u32, Entry)>, Then),
    /// These files are to go to the page, by their names on the shelf.
    Files(Vec<String>),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Then {
    /// Back to the page.
    Stay,
    /// The next field of the form.
    Next(u32),
    /// The Return key: the form goes off.
    Send,
}

pub(crate) struct Filling {
    pub(crate) control: Control,
    what: What,
    /// What the page has to say about what is there now.
    complaint: Option<String>,
}
enum What {
    Typed(Typed),
    Days(Days),
    Clock(Clock),
    /// A year whose months are shown.
    Months(i32),
    Slider(f64),
    Colors,
    Options(Options),
    Files(Files),
}
/// What of Browse's own can go into a file field.
#[derive(Default)]
struct Files {
    /// This Cobalt sends files.
    are_sent: bool,
    /// The names on the shelf, in the order of the rows.
    keys: Vec<String>,
    /// `None` until the shelf has said what is on it.
    rows: Option<Options>,
    /// They are being read.
    are_on_their_way: bool,
}
struct Options {
    all: Vec<Choice>,
    /// Several may be chosen.
    several: bool,
    /// How many there are on a screen, and which screen is in front.
    size: usize,
    page: usize,
}

/// Text with the keyboard for it.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each says one thing about how the text is shown"
)]
struct Typed {
    field: InlineField,
    secret: bool,
    /// The dots have been taken away from a password.
    open: bool,
    /// The letter before the caret has just been typed and can still be seen.
    fresh: bool,
    lines: bool,
}
impl Drop for Typed {
    fn drop(&mut self) {
        if self.secret {
            self.field.wipe();
        }
    }
}
/// A month, or the years to choose one from.
struct Days {
    year: i32,
    /// From 0.
    month: u32,
    years: bool,
    /// A time belongs to it, which comes next.
    then: Option<(u32, u32)>,
}
struct Clock {
    /// The day it belongs to, as the page writes it.
    day: Option<String>,
    hour: u32,
    minute: u32,
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAY: f64 = 86_400_000.0;
/// Of what a page suggests for a field, so many are shown. A third would leave
/// no room between the field and the keyboard to see the page itself.
const SUGGESTED: usize = 2;
/// Years on one screen.
const YEARS: i32 = 24;
const COLORS: [(&str, &str); 18] = [
    ("Black", "#000000"),
    ("Dark grey", "#555555"),
    ("Grey", "#808080"),
    ("Light grey", "#c0c0c0"),
    ("White", "#ffffff"),
    ("Brown", "#8b4513"),
    ("Dark red", "#8b0000"),
    ("Red", "#ff0000"),
    ("Pink", "#ffc0cb"),
    ("Orange", "#ffa500"),
    ("Yellow", "#ffff00"),
    ("Light green", "#90ee90"),
    ("Green", "#008000"),
    ("Teal", "#008080"),
    ("Light blue", "#add8e6"),
    ("Blue", "#0000ff"),
    ("Dark blue", "#00008b"),
    ("Purple", "#800080"),
];

fn kind_of(keys: Keys) -> FieldKind {
    match keys {
        Keys::Number | Keys::Phone => FieldKind::Number,
        Keys::Email | Keys::Address => FieldKind::Address,
        Keys::Text | Keys::Search => FieldKind::Text,
    }
}

impl Filling {
    /// `today` is in milliseconds, by the reader's clock.
    pub(crate) fn new(control: Control, today: Option<f64>, metrics: &DisplayMetrics) -> Self {
        let what = What::for_control(&control, today, metrics);
        Self {
            control,
            what,
            complaint: None,
        }
    }
    pub(crate) fn with_complaint(mut self, why: String) -> Self {
        self.complain(why);
        self
    }

    /// The keyboard, for what is typed.
    pub(crate) fn keyboard(&self) -> Option<&Keyboard> {
        match &self.what {
            What::Typed(t) => Some(t.field.keyboard()),
            _ => None,
        }
    }
    /// A one-line draft for the painted control. Passwords stay in the
    /// editor even when the reader has asked to reveal one there.
    pub(crate) fn preview(&self) -> Option<&InlineField> {
        match &self.what {
            What::Typed(t) if !t.secret && !t.lines => Some(&t.field),
            _ => None,
        }
    }
    /// Whether a letter of a password can be seen that is to go soon.
    pub(crate) fn shows_a_letter(&self) -> bool {
        matches!(&self.what, What::Typed(t) if t.secret && t.fresh && !t.open)
    }
    /// Has this said below the field, or nothing.
    pub(crate) fn complain(&mut self, why: String) {
        self.complaint = Some(why).filter(|w| !w.is_empty());
    }
    /// Puts the dots back, as the reader is about to be put down.
    pub(crate) fn cover(&mut self) {
        if let What::Typed(t) = &mut self.what {
            (t.open, t.fresh) = (false, false);
        }
    }
    /// Whether this is a box for one letter that has just been given it. Codes
    /// are asked for in a row of such, and the page goes on to the next by
    /// itself.
    pub(crate) fn has_filled_its_box(&self) -> bool {
        let What::Typed(t) = &self.what else {
            return false;
        };
        let one = self.control.longest == Some(1) && t.field.text().chars().count() == 1;
        one && t.field.text() != self.control.value
    }
    pub(crate) fn hide_the_letter(&mut self) {
        if let What::Typed(t) = &mut self.what {
            t.fresh = false;
        }
    }
    /// What has been typed so far goes to the page, as when somebody taps
    /// elsewhere. Nothing is picked that way.
    pub(crate) fn leave(self) -> Vec<(u32, Entry)> {
        match &self.what {
            What::Typed(t) => vec![(self.control.node, Entry::Text(t.field.text().to_owned()))],
            _ => Vec::new(),
        }
    }

    /// Goes one step back: from the years to the days, or out of the sheet with
    /// what has been typed.
    fn close(&mut self) -> Did {
        if let What::Days(d) = &mut self.what {
            if std::mem::take(&mut d.years) {
                return Did::Changed;
            }
        }
        let kept = match &self.what {
            What::Typed(t) => {
                vec![(self.control.node, Entry::Text(t.field.text().to_owned()))]
            }
            _ => Vec::new(),
        };
        Did::Over(kept, Then::Stay)
    }
    pub(crate) fn press(&mut self, action: ActionId, held: &str) -> Did {
        let is = |name: &str| action == action_id(name);
        let node = self.control.node;
        if (is("fill-cancel") || is("kb.cancel")) && matches!(self.what, What::Typed(_)) {
            // Edits are local until a value is handed to the page.
            return Did::Over(Vec::new(), Then::Stay);
        }
        if is("fill-close") || is("kb.cancel") || action == ActionId::BACK || is("back") {
            return self.close();
        }
        if is("fill-clear") && !matches!(self.what, What::Typed(_)) {
            return Did::Over(vec![(node, Entry::Text(String::new()))], Then::Stay);
        }
        let picked = (0..SUGGESTED).find(|i| is(&format!("fill-suggested-{i}")));
        if let Some(picked) = picked.and_then(|i| self.suggested().nth(i)) {
            let entry = Entry::Suggested(picked.value.clone());
            return Did::Over(vec![(node, entry)], Then::Stay);
        }
        if let What::Typed(t) = &mut self.what {
            return t.press(action, held, &self.control, &mut self.complaint);
        }
        let text = |t: String| Did::Over(vec![(node, Entry::Text(t))], Then::Stay);
        match &mut self.what {
            What::Days(d) => match d.press(action) {
                Pick::Nothing => Did::Nothing,
                Pick::Changed => Did::Changed,
                Pick::Day(day) => {
                    let ms = day_number(d.year, d.month, day) * DAY;
                    let day = if self.control.kind == Kind::Week {
                        dates::week_text(monday(ms))
                    } else {
                        dates::date_text(ms)
                    };
                    let Some(day) = day else { return Did::Changed };
                    let Some((hour, minute)) = d.then else {
                        return text(day);
                    };
                    let day = Some(day);
                    self.what = What::Clock(Clock { day, hour, minute });
                    Did::Changed
                }
            },
            What::Clock(c) => {
                if is("fill-set") {
                    let time = format!("{:02}:{:02}", c.hour, c.minute);
                    return text(match &c.day {
                        Some(day) => format!("{day}T{time}"),
                        None => time,
                    });
                }
                c.press(action)
            }
            What::Months(year) => {
                if let Some(month) = (0..12).find(|m| is(&format!("fill-month-{m}"))) {
                    return text(format!("{year:04}-{:02}", month + 1));
                }
                let step = i32::from(is("fill-later")) - i32::from(is("fill-earlier"));
                *year = (*year + step).clamp(1, 9999);
                changed(step != 0)
            }
            What::Slider(value) => {
                if is("fill-set") {
                    return text(number(*value));
                }
                let step = f64::from(i8::from(is("fill-more")) - i8::from(is("fill-less")));
                if step != 0.0 {
                    *value = self.control.at_step(*value + step * self.control.stride());
                    return Did::Changed;
                }
                let mark = (0..5).find(|m| is(&format!("fill-mark-{m}")));
                if let Some(m) = mark {
                    *value = self.control.mark(m);
                }
                changed(mark.is_some())
            }
            What::Colors => {
                if is("fill-code") {
                    self.what = What::Typed(Typed::new(&self.control));
                    return Did::Changed;
                }
                let found = (0..COLORS.len()).find(|i| is(&format!("fill-color-{i}")));
                found.map_or(Did::Nothing, |i| text(COLORS[i].1.into()))
            }
            What::Options(o) => o.press(action),
            What::Files(f) => match f.rows.as_mut().map(|rows| rows.press(action)) {
                Some(Did::Over(rows, _)) => {
                    let is_picked = |r: &(u32, Entry)| r.1 == Entry::Checked(true);
                    let picked = rows.into_iter().filter(is_picked);
                    let keys = picked.filter_map(|(at, _)| f.keys.get(at as usize).cloned());
                    f.are_on_their_way = true;
                    Did::Files(keys.collect())
                }
                Some(did) => did,
                None => Did::Nothing,
            },
            What::Typed(_) => Did::Nothing,
        }
    }

    /// What the page suggests that goes with what has been typed so far.
    fn suggested(&self) -> impl Iterator<Item = &Suggestion> {
        let typed = match &self.what {
            What::Typed(t) if !t.secret => Some(t.field.text()),
            _ => None,
        };
        let all = self.control.suggestions.iter();
        // Nobody needs to be told what they have typed in full.
        all.filter(move |s| typed.is_some_and(|t| s.goes_with(t) && s.value != t))
    }

    // ---- How it looks ----

    /// What the page calls the control, or what it is when it does not say.
    fn title(&self) -> String {
        if !self.control.label.is_empty() {
            return self.control.label.clone();
        }
        match self.control.kind {
            Kind::Secret(_) => "Password",
            _ if self.control.enter.as_deref() == Some("search") => "Search",
            Kind::Line(Keys::Email) => "Email",
            Kind::Line(Keys::Phone) => "Phone",
            Kind::Line(Keys::Number) => "Number",
            Kind::Line(Keys::Search) => "Search",
            Kind::Line(_) | Kind::Lines | Kind::Editor => "Text",
            Kind::Date => "Choose a day",
            Kind::DateTime => "Choose a day and time",
            Kind::Month => "Choose a month",
            Kind::Week => "Choose a week",
            Kind::Time => "Choose a time",
            Kind::Range => "Choose a value",
            Kind::Color => "Choose a colour",
            Kind::Choice { .. } => "Choose",
            Kind::File => "Choose a file",
        }
        .into()
    }
    /// A hardware key inserts text at the same caret and under the same
    /// length limit as the on-screen keyboard.
    pub(crate) fn type_text(&mut self, text: &str) -> bool {
        let What::Typed(t) = &mut self.what else {
            return false;
        };
        t.insert(text, &self.control, &mut self.complaint, true);
        true
    }

    pub(crate) fn above(&self, builder: ScreenBuilder) -> ScreenBuilder {
        builder
            .top_bar(self.title())
            .top_bar_action("fill-cancel", "Cancel")
    }

    /// A page can keep the edit without sending it. A sign-in prompt,
    /// which also uses this keyboard, has only Cancel and its return key.
    pub(crate) fn above_page(&self, builder: ScreenBuilder) -> ScreenBuilder {
        let builder = self.above(builder);
        if self.enter() == "Done" {
            builder
        } else {
            builder.top_bar_action("fill-close", "Done")
        }
    }

    /// Keep the active edit just above the keys. The page and its suggestions
    /// take the space above it so a suggestion never moves the keys.
    pub(crate) fn below(&self, builder: ScreenBuilder, can_paste: bool) -> ScreenBuilder {
        let What::Typed(t) = &self.what else {
            return builder;
        };
        let mut builder = builder.fill();
        let suggested = self.suggested().take(SUGGESTED).enumerate().map(|(i, s)| {
            let label = s.label.clone().unwrap_or_default();
            let name = format!("fill-suggested-{i}");
            (name, s.value.clone(), label, Glyph::Circle)
        });
        if let Some(why) = &self.complaint {
            builder = builder.secondary(why.clone());
        } else if self.suggested().next().is_some() {
            builder = builder.rows(suggested);
        }

        let selected = t.field.selection().is_some();
        let mut keys = vec![
            ("kb.left", "<"),
            ("kb.right", ">"),
            (
                if selected {
                    "fill-unselect"
                } else {
                    "kb.select-all"
                },
                if selected { "Selected" } else { "Select all" },
            ),
        ];
        if can_paste {
            keys.push(("fill-paste", "Paste"));
        }
        if t.lines {
            builder = builder.text(t.last_lines());
            keys.extend([("fill-line", "New line"), ("fill-clear", "Clear")]);
        } else {
            let shown = address_with_caret(&t.shown());
            builder = builder.field("fill-value", shown, self.control.hint.clone());
            if !t.field.text().is_empty() {
                builder = builder.field_clear("fill-clear");
            }
            if t.secret {
                keys.push(("fill-show", if t.open { "Hide" } else { "Show" }));
            } else if t.field.keyboard().kind() == FieldKind::Address {
                keys.push(("fill-com", ".com"));
            }
        }
        let columns = u8::try_from(keys.len()).unwrap_or(6);
        builder
            .grid_with_selection(
                columns,
                false,
                keys.into_iter()
                    .map(|(name, label)| (name, label, name == "fill-unselect")),
            )
            .keyboard(t.field.keyboard(), self.enter())
    }

    fn enter(&self) -> &'static str {
        return_key(&self.control).0
    }
    /// The screen of what is not typed.
    pub(crate) fn picker(&self, metrics: &DisplayMetrics) -> ScreenBuilder {
        let builder = |name: &str| {
            ScreenBuilder::new(name)
                .top_bar(self.title())
                .top_bar_glyph("fill-close", "Close", Glyph::Close)
        };
        match &self.what {
            What::Days(d) => d.screen(builder("browser-day"), &self.control),
            What::Clock(c) => c.screen(builder("browser-time"), &self.control, metrics),
            What::Months(year) => {
                let builder = builder("browser-month")
                    .stepper(
                        format!("{year}"),
                        "fill-earlier",
                        Glyph::Previous,
                        "fill-later",
                        Glyph::Next,
                    )
                    .grid_with_selection(
                        3,
                        false,
                        MONTHS.iter().enumerate().map(|(i, month)| {
                            let is = format!("{year:04}-{:02}", i + 1) == self.control.value;
                            (format!("fill-month-{i}"), *month, is)
                        }),
                    );
                self.clearable(builder)
            }
            What::Slider(value) => {
                let c = &self.control;
                let (low, high) = c.ends();
                let marks: Vec<f64> = (0..5).map(|m| c.mark(m)).collect();
                let part = (value - low) / (high - low).max(f64::MIN_POSITIVE);
                builder("browser-value")
                    .stepper(
                        number(*value),
                        "fill-less",
                        Glyph::Minus,
                        "fill-more",
                        Glyph::Plus,
                    )
                    .stepper_ends(*value > low, *value < high)
                    .stepper_track(percent(part))
                    .grid_with_selection(
                        5,
                        false,
                        marks.iter().enumerate().map(|(i, m)| {
                            let is = (m - value).abs() < f64::EPSILON;
                            (format!("fill-mark-{i}"), number(*m), is)
                        }),
                    )
                    .primary_button("fill-set", "Done")
            }
            What::Colors => builder("browser-color")
                .grid_with_selection(
                    3,
                    false,
                    COLORS.iter().enumerate().map(|(i, (name, code))| {
                        let is = self.control.value.eq_ignore_ascii_case(code);
                        (format!("fill-color-{i}"), *name, is)
                    }),
                )
                .button("fill-code", "Enter a colour code"),
            What::Options(o) => o.screen(builder("browser-choices")),
            What::Files(f) => f.screen(builder("browser-files"), &self.control),
            What::Typed(_) => builder("browser-typing"),
        }
    }
    fn clearable(&self, builder: ScreenBuilder) -> ScreenBuilder {
        clearable(builder, &self.control)
    }
    #[cfg(test)]
    pub(crate) fn complaint(&self) -> &str {
        self.complaint.as_deref().unwrap_or_default()
    }
    #[cfg(test)]
    pub(crate) fn seen(&self) -> String {
        match &self.what {
            What::Typed(t) => t.shown().text().to_owned(),
            _ => String::new(),
        }
    }
}
fn changed(is: bool) -> Did {
    if is {
        Did::Changed
    } else {
        Did::Nothing
    }
}
fn clearable(builder: ScreenBuilder, control: &Control) -> ScreenBuilder {
    if control.value.is_empty() {
        builder
    } else {
        builder.button("fill-clear", "Clear")
    }
}
/// A number as a page wants it, without what the machine adds at the far end.
fn number(value: f64) -> String {
    let rounded = (value * 1e9).round() / 1e9;
    rounded.to_string()
}
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "it is between 0 and 100"
)]
fn percent(part: f64) -> u8 {
    (part.clamp(0.0, 1.0) * 100.0).round() as u8
}

/// What a slider goes by.
trait Between {
    fn ends(&self) -> (f64, f64);
    fn stride(&self) -> f64;
    fn at_step(&self, value: f64) -> f64;
    fn mark(&self, which: u8) -> f64;
}
impl Between for Control {
    fn ends(&self) -> (f64, f64) {
        let low = self.min.unwrap_or(0.0);
        (low, self.max.unwrap_or(100.0).max(low))
    }
    /// One step of the page. Without one it is a hundredth of the way.
    fn stride(&self) -> f64 {
        let (low, high) = self.ends();
        self.step
            .filter(|s| *s > 0.0)
            .unwrap_or((high - low) / 100.0)
    }
    fn at_step(&self, value: f64) -> f64 {
        let (low, high) = self.ends();
        let stride = self.stride();
        if stride <= 0.0 {
            return low;
        }
        let most = ((high - low) / stride + 1e-9).floor();
        low + ((value - low) / stride).round().clamp(0.0, most) * stride
    }
    fn mark(&self, which: u8) -> f64 {
        let (low, high) = self.ends();
        self.at_step(low + (high - low) * f64::from(which) / 4.0)
    }
}

impl What {
    fn for_control(control: &Control, today: Option<f64>, metrics: &DisplayMetrics) -> What {
        let near = |ms: f64| {
            let ms = control.min.map_or(ms, |m| ms.max(m));
            control.max.map_or(ms, |m| ms.min(m))
        };
        let now = today.unwrap_or(0.0);
        match control.kind {
            Kind::Line(_) | Kind::Secret(_) | Kind::Lines | Kind::Editor => {
                What::Typed(Typed::new(control))
            }
            Kind::Date | Kind::Week | Kind::DateTime => {
                let own = match control.kind {
                    Kind::Date => dates::date(&control.value),
                    Kind::Week => dates::week(&control.value),
                    _ => dates::date_time(&control.value),
                };
                let ms = own.unwrap_or_else(|| near(now));
                let (year, month) = month_of(ms);
                let then = (control.kind == Kind::DateTime).then(|| time_of(ms));
                What::Days(Days {
                    year,
                    month,
                    years: false,
                    then,
                })
            }
            Kind::Month => {
                let own = control.value.split('-').next().and_then(|y| y.parse().ok());
                What::Months(own.unwrap_or_else(|| month_of(now).0))
            }
            Kind::Time => {
                let ms = dates::time(&control.value).unwrap_or(now);
                let (hour, minute) = time_of(ms);
                What::Clock(Clock {
                    day: None,
                    hour,
                    minute,
                })
            }
            Kind::Range => {
                let (low, high) = control.ends();
                let value = control.value.parse().unwrap_or(f64::midpoint(low, high));
                What::Slider(control.at_step(value))
            }
            Kind::Color => What::Colors,
            Kind::Choice { several } => {
                let all = control.options.clone();
                let grouped = all.iter().any(|o| o.group.is_some());
                let size = kobo_ui::options_per_page(metrics, grouped || !several);
                let size = size.clamp(1, kobo_ui::MAX_ROWS);
                // It opens where the first of those that are chosen is.
                let page = all.iter().position(|o| o.chosen).unwrap_or(0) / size;
                What::Options(Options {
                    all,
                    several,
                    size,
                    page,
                })
            }
            Kind::File => What::Files(Files::default()),
        }
    }
}

// ---- Typing ----

/// The label and result must agree. In particular, Done and a missing
/// Next destination must never submit a form.
fn return_key(control: &Control) -> (&'static str, Then) {
    let done = ("Done", Then::Stay);
    let next = control.next.map(|n| ("Next", Then::Next(n)));
    if control.kind == Kind::Color {
        return done;
    }
    match control.enter.as_deref() {
        Some("next") => next.unwrap_or(done),
        Some("done" | "previous") => done,
        Some("search") => ("Search", Then::Send),
        Some("send") => ("Send", Then::Send),
        Some("go") => ("Go", Then::Send),
        _ => match control.kind {
            Kind::Lines | Kind::Editor => done,
            Kind::Line(Keys::Search) => next.unwrap_or(("Search", Then::Send)),
            _ => next.unwrap_or(("Go", Then::Send)),
        },
    }
}

impl Typed {
    fn new(control: &Control) -> Self {
        let (keys, secret) = match control.kind {
            Kind::Secret(keys) => (keys, true),
            Kind::Line(keys) => (keys, false),
            _ => (Keys::Text, false),
        };
        let mut field = InlineField::new(kind_of(keys));
        field.open_with(control.value.clone());
        Self {
            field,
            secret,
            open: false,
            fresh: false,
            // A search box implemented with a textarea should still have
            // the same editable query and clear button as a search input.
            lines: matches!(control.kind, Kind::Lines | Kind::Editor)
                && control.enter.as_deref() != Some("search"),
        }
    }
    fn limit(complaint: &mut Option<String>, most: usize) {
        let unit = if most == 1 { "character" } else { "characters" };
        *complaint = Some(format!("This field allows up to {most} {unit}."));
    }

    fn insert(
        &mut self,
        text: &str,
        control: &Control,
        complaint: &mut Option<String>,
        typed: bool,
    ) {
        self.fresh = false;
        if text.is_empty() || (!self.lines && text.contains(['\r', '\n'])) {
            return;
        }
        if let Some(most) = control.longest {
            // HTML maxlength counts UTF-16 units. Only the text outside
            // the selection will still be there after the insertion.
            let selection = self.field.selection().unwrap_or(0..0);
            let kept = self
                .field
                .text()
                .chars()
                .enumerate()
                .filter(|(i, _)| !selection.contains(i))
                .map(|(_, c)| c.len_utf16())
                .sum::<usize>();
            if kept + text.encode_utf16().count() > most {
                Self::limit(complaint, most);
                return;
            }
        }
        self.field.insert(text);
        self.fresh = typed && text.chars().count() == 1;
        *complaint = None;
    }

    fn press(
        &mut self,
        action: ActionId,
        held: &str,
        control: &Control,
        complaint: &mut Option<String>,
    ) -> Did {
        let is = |name: &str| action == action_id(name);
        let was_fresh = std::mem::take(&mut self.fresh);
        if is("fill-show") && self.secret {
            self.open = !self.open;
            return Did::Changed;
        }
        if is("fill-clear") {
            self.field.clear();
            self.open = false;
            *complaint = None;
            return Did::Changed;
        }
        if is("fill-unselect") || (is("fill-value") && self.field.selection().is_some()) {
            self.field.clear_selection();
            return Did::Changed;
        }
        if is("fill-value") || is("kb.select-all") {
            self.field.select_all();
            return Did::Changed;
        }
        if is("fill-line") && self.lines {
            self.insert("\n", control, complaint, false);
            return Did::Changed;
        }
        if is("fill-com") && self.field.keyboard().kind() == FieldKind::Address {
            self.insert(".com", control, complaint, false);
            return Did::Changed;
        }
        if is("fill-paste") {
            if self.lines || !held.contains(['\r', '\n']) {
                self.insert(held, control, complaint, false);
            } else {
                let mut line = held.replace(['\r', '\n'], " ");
                self.insert(line.trim(), control, complaint, false);
                if self.secret {
                    wipe(&mut line);
                }
            }
            return Did::Changed;
        }
        let before = self.field.text().len();
        let caret = self.field.caret();
        let selected = self.field.selection().is_some();
        // One on-screen key adds at most two UTF-16 units. Only keep a
        // rollback copy if the field is close enough to its limit.
        let mut backup = control
            .longest
            .filter(|&most| self.field.text().encode_utf16().count() + 2 > most)
            .map(|most| (most, self.field.text().to_owned()));
        let did = match self.field.press_verbatim(action) {
            Some(Typing::Submitted(text)) => Did::Over(
                vec![(control.node, Entry::Text(text))],
                return_key(control).1,
            ),
            Some(Typing::Changed) => {
                let now = self.field.text().len();
                let replaced = selected
                    && self.field.selection().is_none()
                    && !is("kb.left")
                    && !is("kb.right")
                    && !is("kb.home")
                    && !is("kb.end");
                if now != before || replaced {
                    *complaint = None;
                    self.fresh = now > before || (replaced && now > 0);
                    if let Some((most, whole)) = &mut backup {
                        if self.fresh && self.field.text().encode_utf16().count() > *most {
                            self.field.open_with(std::mem::take(whole));
                            self.field.put_caret(caret);
                            if selected {
                                self.field.select_all();
                            }
                            self.fresh = false;
                            Self::limit(complaint, *most);
                        }
                    }
                }
                Did::Changed
            }
            None => {
                // No redraw follows an unclaimed action. The timer still
                // needs to cover the password letter on the panel.
                self.fresh = was_fresh;
                Did::Nothing
            }
            Some(_) => Did::Changed,
        };
        if let Some((_, whole)) = &mut backup {
            if self.secret {
                wipe(whole);
            }
        }
        did
    }
    /// The field as it may be seen: dots in place of a password.
    fn shown(&self) -> InlineField {
        let mut out = InlineField::default();
        if !self.secret || self.open {
            out.open_with(self.field.text());
        } else {
            let last = self.field.caret().checked_sub(1).filter(|_| self.fresh);
            let letters = self.field.text().chars().enumerate();
            let dots = letters.map(|(i, c)| if Some(i) == last { c } else { '\u{2022}' });
            out.open_with(dots.collect::<String>());
        }
        if self.field.selection().is_some() {
            out.select_all();
        } else {
            out.put_caret(self.field.caret());
        }
        out
    }
    /// The lines around the caret. All of a long text would leave no room for
    /// the keyboard.
    fn last_lines(&self) -> String {
        const LINE: usize = 36;
        const LINES: usize = 3;
        let text = self.field.text();
        if self.field.selection().is_some() {
            let preview: String = text
                .chars()
                .take(LINE * 2)
                .map(|c| if c.is_whitespace() { ' ' } else { c })
                .collect();
            return format!("All selected · {preview}");
        }
        let (head, tail) = text.split_at(self.field.byte_offset());
        // Bound the preview work even for a book-sized textarea. Track
        // the insertion point separately from any literal '|' in the text.
        let mut preceding = head.chars().rev().take(LINES * LINE).collect::<Vec<_>>();
        preceding.reverse();
        let middle = preceding.len();
        let whole = preceding
            .into_iter()
            .chain(['|'])
            .chain(tail.chars().take(LINES * LINE));
        let mut lines: Vec<String> = vec![String::new()];
        let mut at = 0;
        for (index, c) in whole.enumerate() {
            let last = lines.last_mut().expect("there is always one");
            if c == '\n' {
                lines.push(String::new());
                continue;
            }
            last.push(c);
            if index == middle {
                at = lines.len() - 1;
            }
            let full = lines[lines.len() - 1].chars().count() >= LINE;
            if full {
                // The word that does not fit goes with it.
                let last = lines.last_mut().expect("there is always one");
                let cut = last.rfind(' ').map_or(last.len(), |i| i + 1);
                let rest = last.split_off(cut);
                if index >= middle && index - middle < rest.chars().count() {
                    at = lines.len();
                }
                lines.push(rest);
            }
        }
        let start = (at + 1).saturating_sub(LINES);
        lines[start..lines.len().min(start + LINES)].join("\n")
    }
}

// ---- Days and times ----

enum Pick {
    Nothing,
    Changed,
    /// Of the month that is shown, from 1.
    Day(u32),
}
impl Days {
    fn press(&mut self, action: ActionId) -> Pick {
        let is = |name: &str| action == action_id(name);
        let step = i32::from(is("fill-later")) - i32::from(is("fill-earlier"));
        if self.years {
            if step != 0 {
                self.year = (self.year + step * YEARS).clamp(1, 9999);
                return Pick::Changed;
            }
            let first = first_year(self.year);
            let found = (first..first + YEARS).find(|y| is(&format!("fill-year-{y}")));
            if let Some(year) = found {
                self.year = year;
                self.years = false;
                return Pick::Changed;
            }
            return Pick::Nothing;
        }
        if step != 0 {
            let months = self.year * 12 + i32::try_from(self.month).unwrap_or(0) + step;
            let months = months.clamp(12, 9999 * 12 + 11);
            self.year = months.div_euclid(12);
            self.month = u32::try_from(months.rem_euclid(12)).unwrap_or(0);
            return Pick::Changed;
        }
        if is("fill-years") {
            self.years = true;
            return Pick::Changed;
        }
        let day = (1..=days_in(self.year, self.month)).find(|d| is(&format!("fill-day-{d}")));
        day.map_or(Pick::Nothing, Pick::Day)
    }
    fn screen(&self, builder: ScreenBuilder, control: &Control) -> ScreenBuilder {
        if self.years {
            let first = first_year(self.year);
            return builder
                .stepper(
                    format!("{first} to {}", first + YEARS - 1),
                    "fill-earlier",
                    Glyph::Previous,
                    "fill-later",
                    Glyph::Next,
                )
                .grid_with_selection(
                    4,
                    false,
                    (first..first + YEARS)
                        .map(|y| (format!("fill-year-{y}"), y.to_string(), y == self.year)),
                );
        }
        let first = day_number(self.year, self.month, 1);
        // The week begins on Monday; the first day of all was a Thursday.
        let before = (first + 3.0).rem_euclid(7.0);
        let own = match control.kind {
            Kind::Week => dates::week(&control.value),
            Kind::DateTime => dates::date_time(&control.value),
            _ => dates::date(&control.value),
        };
        let own = own.map(|ms| (ms / DAY).floor());
        let week = control.kind == Kind::Week;
        // As a calendar is printed: the chosen day is black, and what cannot
        // be chosen is faint.
        let faint = |text: String| ("fill-none".to_owned(), text, CellTone::Faded);
        let mut cells: Vec<(String, String, CellTone)> = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
            .map(|n| faint(n.into()))
            .into();
        let blanks = (0..7).filter(|&place| f64::from(place) < before);
        cells.extend(blanks.map(|_| faint(String::new())));
        for day in 1..=days_in(self.year, self.month) {
            let number = first + f64::from(day - 1);
            let ms = number * DAY;
            // A week counts by its Monday.
            let ms = if week { monday(ms) } else { ms };
            let open =
                control.min.is_none_or(|m| ms + DAY > m) && control.max.is_none_or(|m| ms <= m);
            if !open {
                cells.push(faint(day.to_string()));
                continue;
            }
            let last = if week { 7.0 } else { 1.0 };
            let chosen = own.is_some_and(|o| (o..o + last).contains(&number));
            let tone = if chosen {
                CellTone::Solid
            } else {
                CellTone::Plain
            };
            cells.push((format!("fill-day-{day}"), day.to_string(), tone));
        }
        while cells.len() % 7 != 0 {
            cells.push(faint(String::new()));
        }
        let month = MONTHS[self.month.min(11) as usize];
        let builder = builder
            .stepper(
                format!("{month} {}", self.year),
                "fill-earlier",
                Glyph::Previous,
                "fill-later",
                Glyph::Next,
            )
            .board_with_tones(7, cells);
        let mut buttons = vec![("fill-years", "Choose a year")];
        if !control.value.is_empty() {
            buttons.push(("fill-clear", "Clear"));
        }
        builder.buttons(buttons)
    }
}
impl Clock {
    fn press(&mut self, action: ActionId) -> Did {
        let is = |name: &str| action == action_id(name);
        if let Some(hour) = (0..24).find(|h| is(&format!("fill-hour-{h}"))) {
            self.hour = hour;
            return Did::Changed;
        }
        if let Some(minute) = (0..60).find(|m| is(&format!("fill-minute-{m}"))) {
            self.minute = minute;
            return Did::Changed;
        }
        if is("fill-more") {
            self.minute = (self.minute + 1) % 60;
            return Did::Changed;
        }
        if is("fill-less") {
            self.minute = (self.minute + 59) % 60;
            return Did::Changed;
        }
        Did::Nothing
    }
    fn screen(
        &self,
        builder: ScreenBuilder,
        control: &Control,
        metrics: &DisplayMetrics,
    ) -> ScreenBuilder {
        let format = kobo_sdk::clock::reader_time_format();
        let written = |part: u32| u8::try_from(part).unwrap_or(0);
        // Six across in 12-hour time, so a half of the day is two whole rows
        // and "12 AM" has room. A panel on its side has that room with eight,
        // but no height for a fourth row: Done went off the foot of it.
        let is_wide = metrics.width > metrics.height;
        let across = match format {
            TimeFormat::Hours12 if !is_wide => 6,
            _ => 8,
        };
        let builder = builder
            .section("Hour")
            .grid_with_selection(
                across,
                false,
                (0..24).map(|h| {
                    let label = format.hour(written(h));
                    (format!("fill-hour-{h}"), label, h == self.hour)
                }),
            )
            .section("Minute")
            .grid_with_selection(
                6,
                false,
                (0..60).step_by(5).map(|m| {
                    let is = m == self.minute;
                    (format!("fill-minute-{m}"), format!("{m:02}"), is)
                }),
            )
            .stepper(
                format.time(written(self.hour), written(self.minute)),
                "fill-less",
                Glyph::Minus,
                "fill-more",
                Glyph::Plus,
            );
        if control.value.is_empty() {
            return builder.primary_button("fill-set", "Done");
        }
        // Side by side, as the four rows of hours leave no height for a second
        // button below the first.
        builder.buttons([("fill-set", "Done"), ("fill-clear", "Clear")])
    }
}
fn first_year(year: i32) -> i32 {
    year - year.rem_euclid(YEARS)
}
fn is_leap(year: i32) -> bool {
    year % 4 == 0 && year % 100 != 0 || year % 400 == 0
}
fn days_in(year: i32, month: u32) -> u32 {
    match month {
        1 if is_leap(year) => 29,
        1 => 28,
        3 | 5 | 8 | 10 => 30,
        _ => 31,
    }
}
/// The days since 1970 of a day, whose month is counted from 0.
fn day_number(year: i32, month: u32, day: u32) -> f64 {
    let months = f64::from(year - 1970) * 12.0 + f64::from(month);
    (dates::month_start(months) / DAY).round() + f64::from(day) - 1.0
}
fn monday(ms: f64) -> f64 {
    let day = (ms / DAY).floor();
    (day - (day + 3.0).rem_euclid(7.0)) * DAY
}
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a page knows no year beyond 275760"
)]
fn month_of(ms: f64) -> (i32, u32) {
    let months = dates::month_of(ms).floor();
    let year = 1970.0 + (months / 12.0).floor();
    (year as i32, months.rem_euclid(12.0) as u32)
}
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a day has 1440 minutes"
)]
fn time_of(ms: f64) -> (u32, u32) {
    let minutes = (ms.rem_euclid(DAY) / 60_000.0).floor() as u32;
    (minutes / 60, minutes % 60)
}

// ---- Options ----

impl Filling {
    pub(crate) fn wants_files(&self) -> bool {
        matches!(&self.what, What::Files(f) if !f.are_on_their_way)
    }
    /// Puts the files on the shelf up to choose from: the name there, how it is
    /// called, and its size. `longest` is the most that can be sent, and nothing
    /// is where this Cobalt sends no files.
    pub(crate) fn offer(
        &mut self,
        files: impl Iterator<Item = (String, String, u32)>,
        longest: u32,
        metrics: &DisplayMetrics,
    ) {
        let What::Files(f) = &mut self.what else {
            return;
        };
        let accepts = &self.control.accepts;
        let files = files.filter(|(_, name, _)| is_accepted(accepts, name));
        let (keys, all) = files
            .enumerate()
            .map(|(at, (key, name, size))| {
                let choice = Choice {
                    node: u32::try_from(at).unwrap_or(u32::MAX),
                    label: name,
                    group: Some(weight(size)),
                    chosen: false,
                    disabled: size > longest,
                };
                (key, choice)
            })
            .unzip();
        let size = kobo_ui::options_per_page(metrics, true).clamp(1, kobo_ui::MAX_ROWS);
        *f = Files {
            are_sent: longest > 0,
            keys,
            rows: Some(Options {
                all,
                several: self.control.several,
                size,
                page: 0,
            }),
            are_on_their_way: false,
        };
    }
}
impl Files {
    fn screen(&self, builder: ScreenBuilder, control: &Control) -> ScreenBuilder {
        let Some(rows) = &self.rows else {
            return builder.text("Looking for files on this reader.");
        };
        if !self.are_sent {
            return builder
                .heading("Update Cobalt to send files")
                .text("The version on this reader can send only what you type.")
                .button("fill-close", "Back to the page");
        }
        if self.are_on_their_way {
            return builder.text("Opening the file.");
        }
        if !rows.all.is_empty() {
            return rows.screen(builder);
        }
        let asks = if control.accepts.is_empty() {
            String::new()
        } else {
            format!(" This page asks for {}.", control.accepts.join(", "))
        };
        builder
            .heading("No files to send")
            .text(format!(
                "You can send files that you downloaded and articles that you saved in Browse.{asks}"
            ))
            .button("fill-close", "Back to the page")
    }
}
/// The type of a file by its name. Only these are ever put on the shelf.
pub(crate) fn type_of(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, end)| end) {
        Some("epub") => "application/epub+zip",
        Some("pdf") => "application/pdf",
        Some("txt") => "text/plain",
        _ => "",
    }
}
/// Whether a field takes a file of this name. One that names no kinds takes any.
fn is_accepted(accepts: &[String], name: &str) -> bool {
    let kind = type_of(name);
    accepts.is_empty()
        || accepts.iter().any(|a| match a.strip_suffix("/*") {
            Some("*") => true,
            Some(group) => kind.split('/').next() == Some(group),
            None if a.starts_with('.') => name.to_ascii_lowercase().ends_with(a.as_str()),
            None => a == kind,
        })
}
fn weight(bytes: u32) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", bytes.div_ceil(1024))
    } else {
        format!("{:.1} MB", f64::from(bytes) / 1_048_576.0)
    }
}

impl Options {
    fn pages(&self) -> usize {
        self.all.len().div_ceil(self.size).max(1)
    }
    fn press(&mut self, action: ActionId) -> Did {
        let is = |name: &str| action == action_id(name);
        if is("fill-set") {
            let entry = |o: &Choice| (o.node, Entry::Checked(o.chosen));
            return Did::Over(self.all.iter().map(entry).collect(), Then::Stay);
        }
        if is("fill-next") {
            self.page = (self.page + 1).min(self.pages() - 1);
            return Did::Changed;
        }
        if is("fill-previous") {
            self.page = self.page.saturating_sub(1);
            return Did::Changed;
        }
        let found = (0..self.all.len()).find(|i| is(&format!("fill-option-{i}")));
        let Some(option) = found.and_then(|i| self.all.get_mut(i)) else {
            return Did::Nothing;
        };
        if option.disabled {
            return Did::Changed;
        }
        if self.several {
            option.chosen = !option.chosen;
            return Did::Changed;
        }
        Did::Over(vec![(option.node, Entry::Checked(true))], Then::Stay)
    }
    fn screen(&self, builder: ScreenBuilder) -> ScreenBuilder {
        let shown = self.all.iter().enumerate();
        let shown = shown.skip(self.page * self.size).take(self.size);
        let shown = shown.map(|(i, o)| {
            let note = match (&o.group, o.disabled) {
                (_, true) => "Not available",
                (Some(group), _) => group,
                (None, _) if o.chosen && !self.several => "Selected",
                (None, _) => "",
            };
            let texts = (o.label.clone(), note.to_owned());
            (format!("fill-option-{i}"), texts, o.chosen)
        });
        let builder = builder
            .page_turns("fill-previous", "fill-next")
            .page_position(
                u16::try_from(self.page + 1).unwrap_or(u16::MAX),
                u16::try_from(self.pages()).unwrap_or(u16::MAX),
            );
        if !self.several {
            // Boxes to tick would say that more than one may be chosen.
            return builder.rows(shown.map(|(name, (label, note), chosen)| {
                let lead = if chosen { Glyph::Check } else { Glyph::Circle };
                (name, label, note, lead)
            }));
        }
        builder
            .checked_rows(shown.map(|(name, (label, note), chosen)| {
                let state = if chosen {
                    RowState::Checked
                } else {
                    RowState::Unchecked
                };
                (name, label, note, Glyph::Circle, state)
            }))
            .primary_button("fill-set", "Done")
    }
}

#[cfg(test)]
#[path = "filling_tests.rs"]
mod tests;
