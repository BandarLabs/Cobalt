//! Reading windows through what Windows has for programs that speak them
//! aloud.
//!
//! A whole page comes in one answer. Asking about its pieces one at a time
//! means going to the browser and back for each, a few thousand times over.

use super::roles::{self, number, Told};
use crate::engine::Mark;
use crate::piece::{joined, Flow, Piece, Rect, Role};
use crate::styled;
use uiautomation::patterns::{UISelectionItemPattern, UITextPattern};
use uiautomation::types::{
    Handle, TextAttribute, TextPatternRangeEndpoint as End, TextUnit, TreeScope, UIProperty,
};
use uiautomation::variants::Variant;
use uiautomation::{core::UICacheRequest, core::UICondition, UIAutomation, UIElement};

/// Things looked at in a window while looking for the page in it.
const MOST_LOOKED_AT: usize = 1200;

/// Runs of words, and letters in all, that are read of a document.
const MOST_RUNS: usize = 4000;
const MOST_LETTERS: usize = 600_000;

/// How deep one thing in another is followed. Nothing anybody reads is
/// anywhere near as deep.
const DEEPEST: usize = 400;

/// Said of a page that has not all come.
const BUSY: i32 = 0x800;

type Result<T> = uiautomation::Result<T>;

/// One thing on the screen, to ask of again.
#[derive(Clone, Debug)]
pub struct Place(UIElement);

/// A window as the desktop tells of it.
#[derive(Clone, Debug, Default)]
pub struct Window {
    pub handle: isize,
    pub process: u32,
    pub title: String,
    pub class: String,
    pub frame: Rect,
}

/// What a part of a window holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Holds {
    /// A page, which is told of piece by piece.
    Page,
    /// The text of a document or a large field.
    Words,
}

#[derive(Clone, Debug)]
pub struct Pane {
    pub place: Place,
    pub holds: Holds,
    pub view: Rect,
    pub title: String,
    pub address: String,
    pub is_coming: bool,
}

impl Pane {
    fn is_blank(&self) -> bool {
        self.holds == Holds::Page && self.title.is_empty() && self.address.is_empty()
    }
}

/// A page copied out, and where to ask what of it shows.
#[derive(Clone, Debug, Default)]
pub struct Copy {
    pub tree: Piece,
    pub marks: Vec<Mark<Place>>,
}

pub struct Eyes {
    automation: UIAutomation,
    everything: UICondition,
    /// Asks for one thing and what matters of it.
    one: UICacheRequest,
    /// Asks for that of everything in it as well.
    all: UICacheRequest,
}

impl Eyes {
    /// # Errors
    ///
    /// When there is no desktop to read.
    pub fn open() -> Result<Self> {
        // On a screen where everything is made larger, Windows tells a program
        // of places as if nothing were, until the program says that it knows.
        // Taking a picture says so, and a picture of no window is enough.
        let _ = win_screenshot::capture::capture_window(0);
        let automation = UIAutomation::new()?;
        let everything = automation.create_true_condition()?;
        let request = |scope: TreeScope| -> Result<UICacheRequest> {
            let request = automation.create_cache_request()?;
            for property in [
                UIProperty::ControlType,
                UIProperty::Name,
                UIProperty::BoundingRectangle,
                UIProperty::ProcessId,
                UIProperty::ClassName,
                UIProperty::AutomationId,
                UIProperty::NativeWindowHandle,
                UIProperty::IsOffscreen,
                UIProperty::IsPassword,
                UIProperty::IsTextPatternAvailable,
                UIProperty::FrameworkId,
                UIProperty::AriaRole,
                UIProperty::ValueValue,
                UIProperty::LegacyIAccessibleState,
                UIProperty::SelectionItemIsSelected,
                UIProperty::HeadingLevel,
            ] {
                request.add_property(property)?;
            }
            request.set_tree_filter(automation.create_true_condition()?)?;
            request.set_tree_scope(scope)?;
            Ok(request)
        };
        Ok(Self {
            one: request(TreeScope::Element)?,
            all: request(TreeScope::Subtree)?,
            automation,
            everything,
        })
    }

    // MARK: Windows

    /// The whole of the screen, and the number its own window has.
    #[must_use]
    pub fn screen(&self) -> Option<(isize, Rect)> {
        let root = self.automation.get_root_element().ok()?;
        let handle = root.get_native_window_handle().ok()?;
        let frame = root.get_bounding_rectangle().ok()?;
        Some((handle.into(), rect(&frame)))
    }

    /// The windows there is something to see of, in no order that is
    /// promised.
    #[must_use]
    pub fn windows(&self) -> Vec<Window> {
        let Ok(root) = self.automation.get_root_element() else {
            return Vec::new();
        };
        self.inside(&root)
            .iter()
            .filter(|window| window.is_cached_offscreen().ok() != Some(true))
            .filter_map(|window| {
                Some(Window {
                    handle: window.get_cached_native_window_handle().ok()?.into(),
                    process: u32::try_from(window.get_cached_process_id().ok()?).ok()?,
                    title: window.get_cached_name().unwrap_or_default(),
                    class: window.get_cached_classname().unwrap_or_default(),
                    frame: rect(&window.get_cached_bounding_rectangle().ok()?),
                })
            })
            .collect()
    }

    /// What a window is called now, by whoever drew it.
    #[must_use]
    pub fn name(&self, window: isize) -> Option<String> {
        self.window(window)?.get_name().ok()
    }

    /// The program that keys go to, and which thing in it.
    #[must_use]
    pub fn in_use(&self) -> Option<(u32, Vec<i32>)> {
        let focused = self.automation.get_focused_element().ok()?;
        let process = focused.get_process_id().ok()?;
        Some((process, focused.get_runtime_id().unwrap_or_default()))
    }

    fn window(&self, window: isize) -> Option<UIElement> {
        let handle = Handle::from(window);
        self.automation
            .element_from_handle_build_cache(handle, &self.one)
            .ok()
    }

    fn inside(&self, of: &UIElement) -> Vec<UIElement> {
        of.find_all_build_cache(TreeScope::Children, &self.everything, &self.one)
            .unwrap_or_default()
    }

    /// Goes through a window from its outside in. `seek` says of each thing
    /// whether it is one that is looked for and whether to look inside it.
    fn search(&self, window: isize, mut seek: impl FnMut(&UIElement) -> Seek) -> Vec<UIElement> {
        let mut found = Vec::new();
        let mut looked = 0;
        let mut ahead: std::collections::VecDeque<UIElement> =
            self.window(window).into_iter().collect();
        while let Some(next) = ahead.pop_front() {
            looked += 1;
            if looked > MOST_LOOKED_AT {
                break;
            }
            match seek(&next) {
                Seek::Found => found.push(next),
                Seek::Past => {}
                Seek::Inside => ahead.extend(self.inside(&next)),
            }
        }
        found
    }

    /// The parts of a window that hold something to read, the largest first.
    #[must_use]
    pub fn panes(&self, window: isize) -> Vec<Pane> {
        let found = self.search(window, |thing| {
            let control = control(thing);
            if roles::is_furniture(control) || thing.is_cached_offscreen().ok() == Some(true) {
                return Seek::Past;
            }
            match control {
                // A field of one line is no document, and is left out below by
                // its height.
                number::DOCUMENT | number::EDIT => Seek::Found,
                number::TAB_ITEM | number::BUTTON => Seek::Past,
                _ => Seek::Inside,
            }
        });
        let is_open = |thing: &&UIElement| !flag(thing, UIProperty::IsPassword);
        let mut panes: Vec<Pane> = found.iter().filter(is_open).filter_map(pane).collect();
        panes.retain(|pane| pane.view.height > 60.0 && pane.view.width > 60.0);
        // Some browsers have a page with nothing in it in the same place as
        // the one that shows.
        if panes.iter().any(|pane| !pane.is_blank()) {
            panes.retain(|pane| !pane.is_blank());
        }
        panes.sort_by(|one, other| other.view.area().total_cmp(&one.view.area()));
        panes
    }

    /// Whether a browser has a mark beside its address that says a window
    /// leaves no trace. Not every one says so in the name of the window.
    #[must_use]
    pub fn has_private_mark(&self, window: isize) -> bool {
        let found = self.search(window, |thing| {
            if control(thing) == number::DOCUMENT {
                return Seek::Past;
            }
            let name = thing.get_cached_name().unwrap_or_default().to_lowercase();
            let is_mark = control(thing) == number::BUTTON
                && ["incognito", "inprivate", "private browsing"]
                    .iter()
                    .any(|mark| name.starts_with(mark));
            if is_mark {
                Seek::Found
            } else {
                Seek::Inside
            }
        });
        !found.is_empty()
    }

    /// The tab that is open in a browser's window.
    #[must_use]
    pub fn open_tab(&self, window: isize) -> Option<Place> {
        let found = self.search(window, |thing| match control(thing) {
            number::TAB_ITEM if flag(thing, UIProperty::SelectionItemIsSelected) => Seek::Found,
            number::TAB_ITEM | number::DOCUMENT => Seek::Past,
            _ => Seek::Inside,
        });
        found.into_iter().next().map(Place)
    }

    /// Goes to a tab, and says whether it is still there to go to.
    #[must_use]
    pub fn select(&self, tab: &Place) -> bool {
        let pattern = tab.0.get_pattern::<UISelectionItemPattern>();
        pattern.is_ok_and(|pattern| pattern.select().is_ok())
    }

    // MARK: What is in them

    /// Copies out everything in a part of a window.
    #[must_use]
    pub fn copy(&self, pane: &Pane) -> Option<Copy> {
        let mut copy = self.copied(&pane.place.0)?;
        copy.tree.address.clone_from(&pane.address);
        copy.tree.title.clone_from(&pane.title);
        Some(copy)
    }

    /// Copies out a whole window.
    #[must_use]
    pub fn whole(&self, window: isize) -> Option<Copy> {
        self.copied(&self.window(window)?)
    }

    fn copied(&self, thing: &UIElement) -> Option<Copy> {
        let thing = thing.build_updated_cache(&self.all).ok()?;
        let mut marks = Vec::new();
        let mut tree = copied(&thing, &mut marks, 0);
        // What a page ends a line with is in its words here.
        tree.flow = Flow::Alone;
        Some(Copy { tree, marks })
    }

    /// Where words are now that were copied out before, and nothing for any
    /// that have gone.
    #[must_use]
    pub fn whereabouts(&self, places: &[Place]) -> Vec<Option<Rect>> {
        let where_is = |place: &Place| place.0.get_bounding_rectangle().ok();
        places
            .iter()
            .map(|place| where_is(place).map(|frame| rect(&frame)))
            .collect()
    }

    /// The words of a document, with how they are set. The oldest kind of
    /// field has all of them set one way, and gives them as one value.
    #[must_use]
    pub fn styled(&self, pane: &Pane) -> Vec<styled::Run> {
        runs(&pane.place.0).unwrap_or_else(|_| {
            let all = words(&pane.place.0, UIProperty::ValueValue);
            let end = all.char_indices().nth(MOST_LETTERS).map(|(at, _)| at);
            let text = lines(&all[..end.unwrap_or(all.len())]);
            let run = styled::Run {
                text,
                ..styled::Run::default()
            };
            vec![run]
        })
    }

    /// The first words of a document that show.
    #[must_use]
    pub fn first_in_view(&self, pane: &Pane) -> Option<String> {
        let pattern = pane.place.0.get_pattern::<UITextPattern>().ok()?;
        let showing = pattern.get_visible_ranges().ok()?;
        let words = showing.first()?.get_text(600).ok()?;
        let mut lines = words.split(['\r', '\n']).map(str::trim);
        lines
            .find(|line| line.split_whitespace().nth(3).is_some())
            .map(str::to_owned)
    }
}

enum Seek {
    Found,
    Past,
    Inside,
}

/// Its own width and height count the dots at both ends, one more than there
/// are.
fn rect(frame: &uiautomation::types::Rect) -> Rect {
    let (left, top) = (frame.get_left(), frame.get_top());
    Rect::new(
        f64::from(left),
        f64::from(top),
        f64::from(frame.get_right() - left),
        f64::from(frame.get_bottom() - top),
    )
}

fn control(thing: &UIElement) -> i32 {
    kept(thing, UIProperty::ControlType)
        .and_then(|value| value.try_into().ok())
        .unwrap_or(0)
}

fn kept(thing: &UIElement, property: UIProperty) -> Option<Variant> {
    thing.get_cached_property_value(property).ok()
}

fn flag(thing: &UIElement, property: UIProperty) -> bool {
    kept(thing, property).and_then(|value| value.try_into().ok()) == Some(true)
}

fn words(thing: &UIElement, property: UIProperty) -> String {
    kept(thing, property)
        .filter(Variant::is_string)
        .and_then(|value| value.get_string().ok())
        .unwrap_or_default()
}

fn whole(thing: &UIElement, property: UIProperty) -> i32 {
    kept(thing, property)
        .and_then(|value| value.try_into().ok())
        .unwrap_or(0)
}

fn pane(thing: &UIElement) -> Option<Pane> {
    let address = words(thing, UIProperty::ValueValue);
    let framework = words(thing, UIProperty::FrameworkId);
    let is_document = control(thing) == number::DOCUMENT;
    let is_page = is_document
        && (address.contains("://") || matches!(framework.as_str(), "Chrome" | "Gecko"));
    Some(Pane {
        holds: if is_page { Holds::Page } else { Holds::Words },
        view: rect(&thing.get_cached_bounding_rectangle().ok()?),
        title: thing.get_cached_name().unwrap_or_default(),
        address: if is_page { address } else { String::new() },
        is_coming: whole(thing, UIProperty::LegacyIAccessibleState) & BUSY != 0,
        place: Place(thing.clone()),
    })
}

fn copied(thing: &UIElement, marks: &mut Vec<Mark<Place>>, depth: usize) -> Piece {
    piece(thing, marks, depth).1
}

fn piece(thing: &UIElement, marks: &mut Vec<Mark<Place>>, depth: usize) -> (String, Piece) {
    let control = control(thing);
    let is_closed =
        roles::is_furniture(control) || depth > DEEPEST || flag(thing, UIProperty::IsPassword);
    let told = Told {
        control,
        part: words(thing, UIProperty::AriaRole),
        name: thing.get_cached_name().unwrap_or_default(),
        value: if is_closed {
            String::new()
        } else {
            words(thing, UIProperty::ValueValue)
        },
        id: thing.get_cached_automation_id().unwrap_or_default(),
        class: thing.get_cached_classname().unwrap_or_default(),
        level: level(whole(thing, UIProperty::HeadingLevel)),
        frame: thing
            .get_cached_bounding_rectangle()
            .map(|frame| rect(&frame))
            .unwrap_or_default(),
    };
    let own = marks.len();
    let inside = if is_closed {
        Vec::new()
    } else {
        thing.get_cached_children().unwrap_or_default()
    };
    let children = inside
        .iter()
        .map(|child| piece(child, marks, depth + 1))
        .collect();
    let part = told.part.clone();
    let piece = roles::piece(told, children);
    // A few words say nothing of where in a page somebody is.
    if piece.role == Role::Text && piece.value.split_whitespace().nth(3).is_some() {
        let mark = Mark {
            words: joined(piece.value.clone()),
            frame: piece.frame,
            place: Place(thing.clone()),
        };
        marks.insert(own, mark);
    }
    (part, piece)
}

/// A heading's depth, which Windows counts from a number of its own.
fn level(number: i32) -> u8 {
    const NONE: i32 = 80050;
    u8::try_from(number - NONE)
        .ok()
        .filter(|level| *level <= 9)
        .unwrap_or(0)
}

/// Words with their lines ended as they are everywhere else.
fn lines(words: &str) -> String {
    joined(words.replace("\r\n", "\n").replace('\r', "\n"))
}

/// The runs of a document that are each set one way.
fn runs(thing: &UIElement) -> Result<Vec<styled::Run>> {
    let pattern = thing.get_pattern::<UITextPattern>()?;
    let whole = pattern.get_document_range()?;
    let run = pattern.get_document_range()?;
    run.move_endpoint_by_range(End::End, &whole, End::Start)?;
    let mut out: Vec<styled::Run> = Vec::new();
    let mut letters = 0;
    while out.len() < MOST_RUNS && letters < MOST_LETTERS {
        if run.move_endpoint_by_unit(End::End, TextUnit::Format, 1)? == 0 {
            break;
        }
        let words = run.get_text(-1)?;
        if words.is_empty() {
            break;
        }
        letters += words.len();
        let value = |attribute| run.get_attribute_value(attribute).ok();
        let size: Option<f64> = value(TextAttribute::FontSize).and_then(|own| own.try_into().ok());
        let weight: Option<i32> =
            value(TextAttribute::FontWeight).and_then(|own| own.try_into().ok());
        let italic: Option<bool> =
            value(TextAttribute::IsItalic).and_then(|own| own.try_into().ok());
        out.push(styled::Run {
            text: lines(&words),
            size: size.unwrap_or(0.0),
            bold: weight.is_some_and(|weight| weight >= 600),
            italic: italic == Some(true),
            ..styled::Run::default()
        });
        run.move_endpoint_by_range(End::Start, &run, End::End)?;
    }
    Ok(out)
}
