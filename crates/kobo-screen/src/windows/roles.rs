//! What Windows' names for the things in a window mean here.

use crate::piece::{joined, Kind, Piece, Rect, Role};

/// The numbers Windows gives the kinds of thing there are. Only the ones that
/// are told apart here have a name.
pub mod number {
    pub const BUTTON: i32 = 50000;
    pub const CHECK_BOX: i32 = 50002;
    pub const COMBO_BOX: i32 = 50003;
    pub const EDIT: i32 = 50004;
    pub const LINK: i32 = 50005;
    pub const IMAGE: i32 = 50006;
    pub const LIST_ITEM: i32 = 50007;
    pub const LIST: i32 = 50008;
    pub const MENU: i32 = 50009;
    pub const MENU_BAR: i32 = 50010;
    pub const MENU_ITEM: i32 = 50011;
    pub const PROGRESS_BAR: i32 = 50012;
    pub const RADIO_BUTTON: i32 = 50013;
    pub const SCROLL_BAR: i32 = 50014;
    pub const SLIDER: i32 = 50015;
    pub const SPINNER: i32 = 50016;
    pub const STATUS_BAR: i32 = 50017;
    pub const TAB: i32 = 50018;
    pub const TAB_ITEM: i32 = 50019;
    pub const TEXT: i32 = 50020;
    pub const TOOL_BAR: i32 = 50021;
    pub const TOOL_TIP: i32 = 50022;
    pub const THUMB: i32 = 50027;
    pub const DATA_GRID: i32 = 50028;
    pub const DATA_ITEM: i32 = 50029;
    pub const DOCUMENT: i32 = 50030;
    pub const SPLIT_BUTTON: i32 = 50031;
    pub const HEADER_ITEM: i32 = 50035;
    pub const TABLE: i32 = 50036;
    pub const TITLE_BAR: i32 = 50037;
    pub const SEPARATOR: i32 = 50038;
}

/// What a program says of one thing in its window.
#[derive(Clone, Debug, Default)]
pub struct Told {
    pub control: i32,
    /// What a page says that it is, in the words pages have for that.
    pub part: String,
    pub name: String,
    /// What is in a field, or where a link leads.
    pub value: String,
    pub id: String,
    pub class: String,
    pub level: u8,
    pub frame: Rect,
}

/// Whether what is in something is the program's own and never read.
#[must_use]
pub fn is_furniture(control: i32) -> bool {
    matches!(
        control,
        number::MENU
            | number::MENU_BAR
            | number::TOOL_BAR
            | number::SCROLL_BAR
            | number::STATUS_BAR
            | number::TITLE_BAR
            | number::PROGRESS_BAR
            | number::THUMB
            | number::SEPARATOR
    )
}

/// What a page's own word for something means, for the words that say more
/// than the number does.
fn said(part: &str) -> Option<(Role, Kind)> {
    let kind = match part {
        "heading" => return Some((Role::Heading, Kind::Plain)),
        "link" => return Some((Role::Link, Kind::Plain)),
        "img" | "image" => return Some((Role::Image, Kind::Plain)),
        "list" => return Some((Role::List, Kind::Plain)),
        "table" | "grid" | "treegrid" => return Some((Role::Table, Kind::Plain)),
        "row" => return Some((Role::Row, Kind::Plain)),
        "cell" | "gridcell" => return Some((Role::Cell, Kind::Plain)),
        "columnheader" | "rowheader" => return Some((Role::Cell, Kind::Head)),
        "blockquote" => return Some((Role::Quote, Kind::Plain)),
        "switch" => return Some((Role::Switch, Kind::Plain)),
        "tablist" | "tab" => return Some((Role::Tabs, Kind::Plain)),
        "navigation" => Kind::Navigation,
        "banner" => Kind::Banner,
        "contentinfo" => Kind::Foot,
        "complementary" => Kind::Beside,
        "main" => Kind::Main,
        "article" => Kind::Article,
        "search" => Kind::Search,
        "dialog" | "alertdialog" => Kind::Dialog,
        "alert" => Kind::Alert,
        "tooltip" => Kind::Tip,
        "strong" => Kind::Strong,
        "emphasis" => Kind::Emphasis,
        "code" => Kind::Code,
        "superscript" => Kind::Raised,
        "subscript" => Kind::Lowered,
        "deletion" => Kind::Struck,
        "insertion" => Kind::Inserted,
        "figure" => Kind::Figure,
        "caption" => Kind::Caption,
        "math" => Kind::Math,
        "term" => Kind::Term,
        "definition" => Kind::Meaning,
        _ => return None,
    };
    Some((Role::Group, kind))
}

fn meaning(told: &Told, is_leaf: bool) -> (Role, Kind) {
    if let Some(said) = said(told.part.split(' ').next().unwrap_or_default()) {
        return said;
    }
    let what = match told.control {
        number::TEXT if is_leaf => Role::Text,
        number::LINK => Role::Link,
        number::IMAGE => Role::Image,
        number::LIST => Role::List,
        number::TABLE | number::DATA_GRID => Role::Table,
        number::DATA_ITEM => Role::Row,
        number::HEADER_ITEM => return (Role::Cell, Kind::Head),
        number::DOCUMENT => Role::Page,
        // A page that can be written in is said to be one large field, and is
        // read by what is in it.
        number::EDIT if !is_leaf => Role::TextArea,
        number::EDIT => Role::Field,
        number::BUTTON | number::SPLIT_BUTTON => Role::Button,
        number::CHECK_BOX => Role::Check,
        number::RADIO_BUTTON => Role::Radio,
        number::SLIDER => Role::Slider,
        number::SPINNER => Role::Stepper,
        number::COMBO_BOX => Role::Combo,
        number::TAB | number::TAB_ITEM => Role::Tabs,
        number::MENU_ITEM => Role::MenuItem,
        number::TOOL_TIP => return (Role::Group, Kind::Tip),
        control if is_furniture(control) => Role::Furniture,
        _ => Role::Group,
    };
    (what, Kind::Plain)
}

/// Puts together one thing and what is in it.
#[must_use]
pub fn piece(told: Told, children: Vec<(String, Piece)>) -> Piece {
    let (role, kind) = meaning(&told, children.is_empty());
    let is_item = told.control == number::LIST_ITEM || told.part == "listitem";
    let mut inside = Vec::with_capacity(children.len());
    for (part, child) in children {
        // What only stands between a table and its rows.
        if part == "rowgroup" {
            inside.extend(child.children);
        } else {
            inside.push(child);
        }
    }
    let name = joined(told.name);
    // Some programs name a link or a cell and say no more of what is in it.
    let is_named_only = inside.is_empty()
        && !name.trim().is_empty()
        && (is_item || matches!(role, Role::Link | Role::Heading | Role::Cell));
    if is_named_only {
        inside.push(Piece {
            value: name.clone(),
            frame: told.frame,
            ..Piece::new(Role::Text)
        });
    }
    if is_item {
        mark(&mut inside);
    }
    let mut out = Piece {
        role,
        kind,
        level: told.level,
        frame: told.frame,
        id: told.id,
        class: told.class,
        children: inside,
        ..Piece::default()
    };
    match role {
        Role::Text => out.value = name,
        Role::Link => out.address = told.value,
        Role::Field | Role::TextArea | Role::Combo => {
            out.value = joined(told.value);
            out.label = name;
        }
        Role::Page => {
            out.address = told.value;
            out.title = name;
        }
        _ => out.label = name,
    }
    out
}

/// Finds the bullet or the number that an item of a list begins with, which is
/// words like any others here.
fn mark(item: &mut [Piece]) {
    if item.len() < 2 {
        return;
    }
    let first = &mut item[0];
    let words = first.said();
    if is_mark(&words) {
        *first = Piece {
            value: words,
            frame: first.frame,
            ..Piece::new(Role::Marker)
        };
    }
}

fn is_mark(words: &str) -> bool {
    let words = words.trim();
    if matches!(
        words,
        "\u{2022}" | "\u{25e6}" | "\u{25aa}" | "\u{25a0}" | "\u{2043}" | "\u{25b8}" | "\u{25be}"
    ) {
        return true;
    }
    let count = words
        .trim_start_matches('(')
        .strip_suffix(['.', ')'])
        .unwrap_or_default();
    let is_number = count.chars().all(|letter| letter.is_ascii_digit());
    let is_roman = count.chars().all(|letter| "ivxlcIVXLC".contains(letter));
    let is_letter = count.len() == 1 && count.chars().all(char::is_alphabetic);
    !count.is_empty() && count.len() <= 6 && (is_number || is_roman || is_letter)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(words: &str) -> (String, Piece) {
        let told = Told {
            control: number::TEXT,
            name: words.to_owned(),
            ..Told::default()
        };
        (String::new(), piece(told, Vec::new()))
    }

    fn told(control: i32, part: &str) -> Told {
        Told {
            control,
            part: part.to_owned(),
            ..Told::default()
        }
    }

    #[test]
    fn a_page_is_believed_before_the_number_windows_has_for_something() {
        let heading = piece(told(number::TEXT, "heading"), vec![text("Herons")]);
        assert_eq!(heading.role, Role::Heading);
        assert_eq!(heading.said(), "Herons");
        let aside = piece(told(50026, "complementary"), Vec::new());
        assert_eq!((aside.role, aside.kind), (Role::Group, Kind::Beside));
        assert_eq!(piece(told(number::TEXT, ""), Vec::new()).role, Role::Text);
    }

    #[test]
    fn the_rows_of_a_table_are_right_inside_it() {
        let row = piece(told(number::DATA_ITEM, "row"), vec![text("Heron")]);
        let body = piece(told(50026, "rowgroup"), vec![("row".to_owned(), row)]);
        let table = piece(
            told(number::TABLE, "table"),
            vec![("rowgroup".to_owned(), body)],
        );
        assert_eq!(table.children[0].role, Role::Row);
    }

    #[test]
    fn the_bullet_of_an_item_is_told_from_its_words() {
        let item = |parts| piece(told(number::LIST_ITEM, "listitem"), parts);
        let marked = item(vec![text("\u{2022} "), text("By rivers")]);
        assert_eq!(marked.children[0].role, Role::Marker);
        assert_eq!(
            item(vec![text("12. "), text("Reeds")]).children[0].role,
            Role::Marker
        );
        let plain = item(vec![text("It"), text(" stands")]);
        assert_eq!(plain.children[0].role, Role::Text);
        // One with nothing but a number in it says that number.
        assert_eq!(item(vec![text("12.")]).children[0].role, Role::Text);
    }

    #[test]
    fn a_link_that_is_only_named_has_its_name_for_words() {
        let link = Told {
            name: "Herons".to_owned(),
            value: "https://example.org/herons".to_owned(),
            ..told(number::LINK, "link")
        };
        let link = piece(link, Vec::new());
        assert_eq!(link.said(), "Herons");
        assert_eq!(link.address, "https://example.org/herons");
    }
}
