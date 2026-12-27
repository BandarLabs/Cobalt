//! What the desktop's accessibility names for things mean here.

use crate::piece::{Flow, Kind, Rect, Role};

/// The numbers the desktop's own list gives the kinds of thing there are.
/// Only the ones that are told apart here have a name.
pub mod number {
    pub const ALERT: u32 = 2;
    pub const CANVAS: u32 = 6;
    pub const CHECK_BOX: u32 = 7;
    pub const CHECK_MENU_ITEM: u32 = 8;
    pub const COLUMN_HEADER: u32 = 10;
    pub const COMBO_BOX: u32 = 11;
    pub const DIALOG: u32 = 16;
    pub const DRAWING_AREA: u32 = 18;
    pub const FRAME: u32 = 23;
    pub const ICON: u32 = 26;
    pub const IMAGE: u32 = 27;
    pub const LABEL: u32 = 29;
    pub const LIST: u32 = 31;
    pub const LIST_ITEM: u32 = 32;
    pub const MENU: u32 = 33;
    pub const MENU_BAR: u32 = 34;
    pub const MENU_ITEM: u32 = 35;
    pub const PAGE_TAB: u32 = 37;
    pub const PAGE_TAB_LIST: u32 = 38;
    pub const PASSWORD: u32 = 40;
    pub const POPUP_MENU: u32 = 41;
    pub const PROGRESS_BAR: u32 = 42;
    pub const PUSH_BUTTON: u32 = 43;
    pub const RADIO_BUTTON: u32 = 44;
    pub const RADIO_MENU_ITEM: u32 = 45;
    pub const ROW_HEADER: u32 = 47;
    pub const SCROLL_BAR: u32 = 48;
    pub const SEPARATOR: u32 = 50;
    pub const SLIDER: u32 = 51;
    pub const SPIN_BUTTON: u32 = 52;
    pub const STATUS_BAR: u32 = 54;
    pub const TABLE: u32 = 55;
    pub const TABLE_CELL: u32 = 56;
    pub const TABLE_COLUMN_HEADER: u32 = 57;
    pub const TABLE_ROW_HEADER: u32 = 58;
    pub const TERMINAL: u32 = 60;
    pub const TEXT: u32 = 61;
    pub const TOGGLE_BUTTON: u32 = 62;
    pub const TOOL_BAR: u32 = 63;
    pub const TOOL_TIP: u32 = 64;
    pub const WINDOW: u32 = 69;
    pub const AUTOCOMPLETE: u32 = 76;
    pub const ENTRY: u32 = 79;
    pub const DOCUMENT_FRAME: u32 = 82;
    pub const HEADING: u32 = 83;
    pub const LINK: u32 = 88;
    pub const TABLE_ROW: u32 = 90;
    pub const DOCUMENT_TEXT: u32 = 94;
    pub const DOCUMENT_WEB: u32 = 95;
    pub const DOCUMENT_EMAIL: u32 = 96;
    pub const LIST_BOX: u32 = 98;
    pub const TITLE_BAR: u32 = 104;
    pub const BLOCK_QUOTE: u32 = 105;
    pub const AUDIO: u32 = 106;
    pub const VIDEO: u32 = 107;
    pub const ARTICLE: u32 = 109;
    pub const LANDMARK: u32 = 110;
    pub const MATH: u32 = 113;
    pub const STATIC: u32 = 116;
    pub const SUBSCRIPT: u32 = 119;
    pub const SUPERSCRIPT: u32 = 120;
    pub const TERMS: u32 = 121;
    pub const TERM: u32 = 122;
    pub const MEANING: u32 = 123;
    pub const DELETION: u32 = 125;
    pub const INSERTION: u32 = 126;
    pub const MENU_BUTTON: u32 = 129;
    pub const SWITCH: u32 = 130;
}

/// What a page says of one of its pieces, beyond what kind of thing it is.
#[derive(Clone, Debug, Default)]
pub struct Told {
    pub tag: String,
    /// The part of the page it was said to be, in the page's own code.
    pub part: String,
    pub display: String,
    pub id: String,
    pub class: String,
    pub source: String,
    pub level: u8,
    /// Whether a table only sets things beside each other.
    pub is_layout: bool,
}

impl Told {
    #[must_use]
    pub fn new(pairs: &[(&str, &str)]) -> Self {
        let mut told = Self::default();
        for (name, value) in pairs {
            let place = match *name {
                "tag" => &mut told.tag,
                "xml-roles" => &mut told.part,
                "display" => &mut told.display,
                "id" => &mut told.id,
                "class" => &mut told.class,
                "src" => &mut told.source,
                "level" => {
                    told.level = value.parse().unwrap_or(0);
                    continue;
                }
                "layout-guess" => {
                    told.is_layout = *value == "true";
                    continue;
                }
                _ => continue,
            };
            (*value).clone_into(place);
        }
        told
    }
}

/// Whether something holds a whole page of its own.
#[must_use]
pub fn is_document(role: u32) -> bool {
    matches!(
        role,
        number::DOCUMENT_WEB
            | number::DOCUMENT_FRAME
            | number::DOCUMENT_TEXT
            | number::DOCUMENT_EMAIL
    )
}

/// Whether what is in it is the program's own and never read.
#[must_use]
pub fn is_furniture(role: u32) -> bool {
    matches!(
        role,
        number::MENU
            | number::MENU_BAR
            | number::POPUP_MENU
            | number::TOOL_BAR
            | number::SCROLL_BAR
            | number::SEPARATOR
            | number::PROGRESS_BAR
            | number::STATUS_BAR
            | number::TITLE_BAR
    )
}

/// What a piece is and what it is for. `is_leaf` says that there is nothing in
/// it.
#[must_use]
pub fn meaning(role: u32, told: &Told, is_leaf: bool) -> (Role, Kind) {
    // One browser says that a list of words and their meanings is a list like
    // any other.
    match told.tag.as_str() {
        "dl" => return (Role::Group, Kind::Terms),
        "dt" => return (Role::Group, Kind::Term),
        "dd" => return (Role::Group, Kind::Meaning),
        _ => {}
    }
    let is_input = matches!(told.tag.as_str(), "input" | "select");
    let what = match role {
        number::STATIC if told.tag == "::marker" => Role::Marker,
        number::STATIC | number::LABEL if told.tag.is_empty() => Role::Text,
        number::LINK => Role::Link,
        number::HEADING => Role::Heading,
        number::IMAGE | number::ICON => Role::Image,
        number::LIST => Role::List,
        number::TABLE => Role::Table,
        number::TABLE_ROW => Role::Row,
        number::TABLE_CELL => Role::Cell,
        number::COLUMN_HEADER
        | number::ROW_HEADER
        | number::TABLE_COLUMN_HEADER
        | number::TABLE_ROW_HEADER => return (Role::Cell, Kind::Head),
        number::BLOCK_QUOTE => Role::Quote,
        role if is_document(role) => Role::Page,
        number::CANVAS | number::DRAWING_AREA => Role::Canvas,
        number::PUSH_BUTTON | number::TOGGLE_BUTTON => Role::Button,
        number::MENU_BUTTON => Role::MenuButton,
        number::COMBO_BOX if told.tag == "select" => Role::Choice,
        number::COMBO_BOX => Role::Combo,
        number::LIST_BOX => Role::Choice,
        // A page that can be written in is said to be one large field, and is
        // read by what is in it.
        number::ENTRY | number::TEXT if !is_input && (!is_leaf || told.tag == "textarea") => {
            Role::TextArea
        }
        number::ENTRY | number::PASSWORD | number::SPIN_BUTTON | number::AUTOCOMPLETE => {
            Role::Field
        }
        number::TEXT => Role::TextArea,
        number::CHECK_BOX | number::CHECK_MENU_ITEM => Role::Check,
        number::RADIO_BUTTON | number::RADIO_MENU_ITEM => Role::Radio,
        number::SLIDER => Role::Slider,
        number::SWITCH => Role::Switch,
        number::MENU_ITEM => Role::MenuItem,
        number::PAGE_TAB | number::PAGE_TAB_LIST => Role::Tabs,
        role if is_furniture(role) => Role::Furniture,
        _ => return (Role::Group, purpose(role, told)),
    };
    (what, Kind::Plain)
}

/// What a box is for.
fn purpose(role: u32, told: &Told) -> Kind {
    match role {
        number::DIALOG => return Kind::Dialog,
        number::ALERT => return Kind::Alert,
        number::TOOL_TIP => return Kind::Tip,
        number::ARTICLE => return Kind::Article,
        number::MATH => return Kind::Math,
        number::VIDEO => return Kind::Video,
        number::AUDIO => return Kind::Audio,
        number::SUPERSCRIPT => return Kind::Raised,
        number::SUBSCRIPT => return Kind::Lowered,
        number::DELETION => return Kind::Struck,
        number::INSERTION => return Kind::Inserted,
        number::TERMS => return Kind::Terms,
        number::TERM => return Kind::Term,
        number::MEANING => return Kind::Meaning,
        _ => {}
    }
    match told.part.split(' ').next().unwrap_or_default() {
        "navigation" => return Kind::Navigation,
        "banner" => return Kind::Banner,
        "contentinfo" => return Kind::Foot,
        "complementary" => return Kind::Beside,
        "main" => return Kind::Main,
        "search" => return Kind::Search,
        "article" => return Kind::Article,
        "dialog" | "alertdialog" => return Kind::Dialog,
        _ => {}
    }
    match told.tag.as_str() {
        "strong" | "b" => Kind::Strong,
        "em" | "i" | "cite" => Kind::Emphasis,
        "code" | "kbd" | "samp" | "tt" => Kind::Code,
        "pre" => Kind::Listing,
        "sup" => Kind::Raised,
        "sub" => Kind::Lowered,
        "del" | "s" => Kind::Struck,
        "ins" => Kind::Inserted,
        "blockquote" => Kind::Quote,
        "figure" => Kind::Figure,
        "figcaption" => Kind::Caption,
        "math" => Kind::Math,
        "mfrac" => Kind::Fraction,
        "msqrt" => Kind::SquareRoot,
        "mroot" => Kind::Root,
        "msub" | "msup" | "msubsup" => Kind::Scripts,
        "munder" | "mover" | "munderover" => Kind::UnderOver,
        "mtable" => Kind::MathTable,
        "mtr" => Kind::MathRow,
        "mtd" => Kind::MathCell,
        "mtext" => Kind::MathText,
        "mi" => Kind::Identifier,
        "mn" => Kind::Number,
        "mo" => Kind::Operator,
        _ => Kind::Plain,
    }
}

/// Whether a box is part of a line, by how the page has it shown.
#[must_use]
pub fn flow(display: &str, frame: &Rect) -> Flow {
    // Words nobody is to see and that are only said out loud are drawn in a
    // box of one dot, set apart from the line they belong to.
    if (0.1..1.5).contains(&frame.width) && frame.height < 1.5 {
        return Flow::InLine;
    }
    match display {
        // One set in a line with sides of its own may hold a whole column, so
        // nothing is said by that.
        "" => Flow::Unsaid,
        "inline" | "math" => Flow::InLine,
        display if display.starts_with("inline") => Flow::Unsaid,
        _ => Flow::Alone,
    }
}

/// Which way the smaller part of a formula goes, by the name of the box.
#[must_use]
pub fn direction(tag: &str) -> &'static str {
    match tag {
        "msup" | "mover" => "raised",
        "msub" | "munder" => "lowered",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(tag: &str, part: &str) -> Told {
        Told::new(&[("tag", tag), ("xml-roles", part)])
    }

    #[test]
    fn a_run_of_words_is_told_from_a_box_that_goes_by_the_same_name() {
        let is = |role, tag| meaning(role, &told(tag, ""), true);
        assert_eq!(is(number::STATIC, "").0, Role::Text);
        assert_eq!(is(number::STATIC, "::marker").0, Role::Marker);
        assert_eq!(is(number::STATIC, "span"), (Role::Group, Kind::Plain));
        assert_eq!(is(number::LABEL, "label"), (Role::Group, Kind::Plain));
    }

    #[test]
    fn a_page_that_can_be_written_in_is_no_field_to_fill_in() {
        let is = |tag, is_leaf| meaning(number::ENTRY, &told(tag, ""), is_leaf).0;
        assert_eq!(is("input", false), Role::Field);
        assert_eq!(is("div", false), Role::TextArea);
        assert_eq!(is("div", true), Role::Field);
        assert_eq!(is("textarea", true), Role::TextArea);
    }

    #[test]
    fn the_parts_of_a_page_are_known_by_what_the_page_calls_them() {
        let is = |part| meaning(number::LANDMARK, &told("div", part), false).1;
        assert_eq!(is("navigation"), Kind::Navigation);
        assert_eq!(is("contentinfo"), Kind::Foot);
        assert_eq!(is("region"), Kind::Plain);
        let set = |tag| meaning(85, &told(tag, ""), false).1;
        assert_eq!(set("em"), Kind::Emphasis);
        assert_eq!(set("mfrac"), Kind::Fraction);
        assert_eq!(set("div"), Kind::Plain);
    }
}
