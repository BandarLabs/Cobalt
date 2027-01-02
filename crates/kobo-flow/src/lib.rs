//! Where the boxes of a page are.
//!
//! Whoever holds the page gives this a tree of boxes with their styles worked
//! out, and tells it what changes. Nothing is laid out before somebody asks,
//! and what has not changed is kept.
//!
//! Nothing is painted: the answers are numbers.

#![warn(missing_debug_implementations)]

mod absolute;
mod around;
mod balance;
mod block;
mod clamp;
pub mod clusters;
mod columns;
mod ends;
mod flex;
mod floats;
pub mod gaps;
mod grid;
pub mod held;
mod lines;
mod order;
mod places;
mod ruby;
mod store;
pub mod style;
pub mod sums;
mod syllables;
mod table;
pub mod text;
mod tracks;
mod trims;
mod wide;
mod words;

#[cfg(test)]
mod tests;

pub use absolute::Stand;
pub use clamp::Mark as EndMark;
pub use grid::Lines;
pub use style::{Len, Look, Style};
pub use syllables::Hyphens;
pub use text::{Average, Fonts, Metrics};

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use style::{Display, Font, Mode, Which};
use text::Piece;

/// A box in the tree. Numbers of boxes that are gone are given out again.
pub type Id = u32;
/// In place of a box around another one: the page itself.
pub const PAGE: Id = u32::MAX;

/// Weighted stack limit. One retry can use plain blocks in place of
/// deeply nested grids and flex boxes, under the same limit.
const DEEPEST: u32 = 400;
/// So many questions whether to break off are passed over while nothing was
/// finished.
const PATIENCE: u32 = 16;
/// A layout in parts that has laid out so many times more boxes than there are
/// goes round in circles.
const ENOUGH: u64 = 16;
/// Lengths beyond this are cut, so that sums of them stay exact enough.
const FAR: f32 = 1.0e7;

/// What a box is, beside its style.
#[derive(Clone, PartialEq, Debug)]
pub enum Kind {
    Box,
    Text(Rc<str>),
    /// The line ends here.
    Break,
    /// A place where a line may end.
    MayBreak,
    /// Something with a size of its own: a picture, a frame, a field.
    Replaced(Natural),
    /// Made here, for what stands where another kind of box has to be.
    Anonymous,
}
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Natural {
    pub size: [Option<f32>; 2],
    /// Width by height.
    pub ratio: Option<f32>,
    /// A field that something is typed or chosen in fills its area of a grid
    /// as a box does, where a picture keeps its size.
    pub is_field: bool,
}

/// One rectangle of a box in lines, or of a piece of text.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Fragment {
    pub at: [f32; 2],
    pub size: [f32; 2],
    /// Which bytes of the text it shows.
    pub from: u32,
    pub to: u32,
    /// The line its letters stand on, across the lines and from the corner of
    /// the holder.
    pub base: f32,
    /// How much wider than usual each space in it is, so that the line fills
    /// its room.
    pub stretch: f32,
    /// That is so for each letter in it, and not only for spaces.
    pub by_letter: bool,
    /// The letters of a text go from right to left. All of them go one way.
    pub leftward: bool,
    /// What it shows after its text.
    pub end: End,
    /// How much of its end is white space beyond the end of the line, which
    /// nobody has to scroll to.
    pub hangs: f32,
}
/// What a piece of text shows that is not in the text.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum End {
    #[default]
    None,
    /// The line ends within a word.
    Hyphen,
}

/// Where a box has come to be.
#[derive(Clone, PartialEq, Debug)]
pub struct Place {
    /// The box it is measured from, or [`PAGE`].
    pub holder: Id,
    /// The corner of its border box from the corner of the holder's.
    pub at: [f32; 2],
    pub size: [f32; 2],
    /// Top, right, bottom, left.
    pub margin: [f32; 4],
    pub padding: [f32; 4],
    pub border: [f32; 4],
    /// For what runs along lines, in place of one box.
    pub fragments: Vec<Fragment>,
    /// How far from where it would be it has been moved, by `relative`.
    pub moved: [f32; 2],
    /// The room that a title on the border before what is in it takes beyond
    /// that, see [`Place::frame`].
    sunk: f32,
    /// Where a box placed by hand would be if it were not.
    still: [f32; 2],
    still_in: Id,
    /// It comes after the last line that the box around it shows.
    hidden: bool,
}
impl Place {
    /// Its borders with the room that a title on one of them takes, for a box
    /// whose lines go like that.
    fn frame(&self, mode: style::Mode) -> [f32; 4] {
        let mut all = self.border;
        if self.sunk != 0.0 {
            all[mode.side_before()] += self.sunk;
        }
        all
    }
    /// Most have one piece only, and a list makes room for four.
    fn add(&mut self, f: Fragment) {
        if self.fragments.is_empty() {
            self.fragments.reserve_exact(1);
        }
        held::grow(&mut self.fragments);
        self.fragments.push(f);
    }
}
impl Default for Place {
    fn default() -> Self {
        Place {
            holder: PAGE,
            at: [0.0; 2],
            size: [0.0; 2],
            margin: [0.0; 4],
            padding: [0.0; 4],
            border: [0.0; 4],
            fragments: Vec::new(),
            moved: [0.0; 2],
            sunk: 0.0,
            still: [0.0; 2],
            still_in: PAGE,
            hidden: false,
        }
    }
}

/// How much room there is along one axis.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Room {
    Is(f32),
    /// As narrow as can be, or as wide as it likes.
    Least,
    Most,
}
/// What a box that is laid out by itself is told.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Ask {
    /// The size of its border box, where others decide that.
    known: [Option<f32>; 2],
    room: [Room; 2],
    /// What percentages are of.
    whole: [Option<f32>; 2],
    /// Its own style has a say in its size.
    own: bool,
    /// How far down what is in it goes.
    lift: f32,
    /// The height that is known came from what is in it, so that shares of it
    /// are shares of nothing.
    loose: bool,
}
#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Got {
    size: [f32; 2],
    /// Where its first and its last line stand, from its upper edge.
    first: Option<f32>,
    last: Option<f32>,
}
/// How a box was laid out the last time, which its insides still show.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Done {
    ByItself(Ask, Got),
    /// A cell in a row that is higher than it, what it was by itself, and
    /// whether the lines of the table are vertical.
    Stretched(Ask, Got, bool),
    InFlow(block::Told, block::Out),
}

#[derive(Debug)]
struct Node {
    look: Rc<Look>,
    kind: Kind,
    /// Columns and rows a cell goes over.
    spans: [u16; 2],
    parent: Id,
    kids: Rc<[Id]>,
    /// The same as the kind of layout wants them, with those made here.
    boxes: Option<Rc<[Id]>>,
    /// Whether nothing in it takes any room down the page, and which way that is.
    hollow: Option<([bool; 2], block::Hollow)>,
    /// Along lines: there is a block somewhere within.
    parted: bool,
    wide: [Option<[f32; 2]>; 2],
    done: Option<Box<Done>>,
    asked: Option<Box<Asked>>,
    rare: Option<Box<Rare>>,
    pieces: Option<Rc<Vec<Piece>>>,
    /// So many bytes of a text stand in a box of their own before it.
    taken: u32,
    place: Place,
    is_free: bool,
}

/// Sizes that were asked for without need of what is within. Every item of a
/// grid and of a flexible box has some, so they do not go with what is rare:
/// that is several times as large, and nobody counts it for the page.
#[derive(Debug, Default)]
struct Asked(Vec<(Ask, Got)>);

/// What only few boxes have. There is a box for each piece of text on a page, so
/// it counts how large one is.
#[derive(Debug, Default)]
struct Rare {
    /// Boxes made here for what is in it.
    made: Vec<Id>,
    /// Half of the borders that a table or a cell shares with others.
    shared: Option<[f32; 4]>,
    /// How far down its lines come, from its upper edge, if that is further
    /// than there is room for them.
    lined: f32,
    /// What it is in a formula.
    formula: Option<Box<sums::Formula>>,
    /// The look the page gave it, while it is drawn smaller in a formula that
    /// has too little room.
    full: Option<Rc<Look>>,
    /// The middle of each gap between two columns, where it begins and how
    /// long it is, from the corner of what is in it.
    between: Vec<[f32; 3]>,
    /// The gaps in a grid or a flexible box that lines are drawn in.
    gaps: Vec<gaps::Gap>,
    between_rows: Vec<[f32; 3]>,
    /// Forced breaks at the first and last flex line or grid row in block order.
    track_breaks: [bool; 2],
    column_slice: Option<columns::Slice>,
    /// How much of the height of a table its captions take.
    pub(crate) titles: f32,
    /// Its rows of columns, if lines are drawn in the gaps of these.
    column_rows: Option<Box<columns::rules::Rows>>,
    /// The columns from where a box out of the flow would stand in it on.
    stood_slice: Option<columns::Slice>,
    /// The rows or lanes its items stand in, for as long as the page has columns.
    seats: Option<Rc<columns::Seats>>,
    /// Height, space used, and distance to the next enclosing column.
    outer_columns: Option<[f32; 3]>,
    /// What is in its columns stands in those around it already.
    is_in_outer: bool,
    /// Whether no cell in the first row of a table has a line, and none in its
    /// last.
    lineless: [bool; 2],
    /// Whether that is a table with a single row.
    has_one_row: bool,
    /// How far floats push in the first line of an item of a list.
    aside: f32,
    /// What stands at the end of its last line, where more is not shown.
    end_mark: Option<clamp::Mark>,
}
impl Node {
    fn done(&self) -> Option<Done> {
        self.done.as_deref().copied()
    }
    fn is_done(&mut self, how: Done) {
        if let Some(r) = &mut self.rare {
            r.column_slice = None;
        }
        match &mut self.done {
            Some(d) => **d = how,
            None => self.done = Some(Box::new(how)),
        }
    }
    fn rare(&mut self) -> &mut Rare {
        self.rare.get_or_insert_with(Box::default)
    }
    /// A flex or grid parent can ask for a child's size directly, without
    /// entering block layout to replace its old column constraints.
    fn leave_columns(&mut self) {
        if self
            .rare
            .as_ref()
            .is_some_and(|r| r.outer_columns.is_some() || r.column_slice.is_some())
        {
            self.forget();
        }
    }
    fn reparent(&mut self, parent: Id) {
        if self.parent != parent {
            self.leave_columns();
            self.parent = parent;
        }
    }
    /// Its size has to be worked out again.
    fn forget(&mut self) {
        self.done = None;
        self.asked = None;
        self.wide = [None; 2];
        // Only what has a title makes room for it.
        self.place.sunk = 0.0;
        if let Some(r) = &mut self.rare {
            r.column_slice = None;
            r.outer_columns = None;
        }
    }
}

type Math = Rc<dyn Fn(f32) -> f32>;
type Resizing = Rc<dyn Fn(f32, f32) -> f32>;
/// How a box is turned, moved or made larger once it has its place, about its
/// first corner. Only whoever paints it knows.
pub type Turns<'a> = &'a dyn Fn(Id) -> Option<[f32; 6]>;

/// The box around another one that was turned.
fn turned_box(m: [f32; 6], [l, t, r, b]: [f32; 4]) -> [f32; 4] {
    let corners = [(l, t), (r, t), (l, b), (r, b)];
    let all = corners.map(|(x, y)| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]));
    let mut out = [all[0].0, all[0].1, all[0].0, all[0].1];
    for (x, y) in all {
        out = [out[0].min(x), out[1].min(y), out[2].max(x), out[3].max(y)];
    }
    match out.iter().all(|v| v.is_finite()) {
        true => out,
        false => [l, t, r, b],
    }
}

/// A tree of boxes and where they are.
pub struct Flow {
    /// Skip flex edge walks until the first forced break appears. A
    /// removed break may leave this hint set but cannot change layout.
    has_forced_breaks: bool,
    /// Some box asks for no break before it or after it.
    has_kept_breaks: bool,
    /// Until the first absolute or fixed box, there is no second
    /// positioning pass. Removing one can leave this hint set.
    has_out: bool,
    /// Some box has columns, so flexible boxes and grids keep which row each
    /// of their items stands in. Pages without columns never do.
    has_columns: bool,
    nodes: store::Store<Node>,
    free: Vec<Id>,
    root: Option<Id>,
    /// The tracks of grids, for whoever asks where they are.
    grids: HashMap<Id, Rc<Lines>>,
    /// What grids within grids have from those around them.
    given: HashMap<Id, [Option<Rc<places::Given>>; 2]>,
    /// Boxes that were put somewhere by whoever holds the page.
    stands: HashMap<Id, Stand>,
    /// How large the places of boxes placed by hand make them, where shares of
    /// that have a say in how wide what is in them is.
    told: HashMap<Id, [Option<f32>; 2]>,
    followed: usize,
    /// The window the page is shown in.
    view: [f32; 2],
    /// Boxes whose lines go the other way than those around them. They have as
    /// much room as the window.
    turned: HashSet<Id>,
    /// Boxes that ask those in them to do without margins, and which ones do.
    trims: HashSet<Id>,
    trimmed: trims::Trimmed,
    fonts: Rc<dyn Fonts>,
    /// Where words can be parted.
    syllables: syllables::Syllables,
    math: Vec<Math>,
    resizings: Vec<Resizing>,
    held: held::Share,
    /// How many places boxes have on lines that they only go through.
    through: usize,
    /// It is a document that is read as in old times.
    old: bool,
    /// Shares of a height go by the next box around that has one.
    reaching: bool,
    /// See [`Flow::set_fits_formulas`].
    fits_formulas: bool,
    dot: f32,
    depth: u32,
    depth_hit: bool,
    depth_warning: bool,
    /// Only populated for trees that exceeded the stack budget.
    plain: Vec<bool>,
    stale: bool,
    reach: std::cell::OnceCell<Vec<[f32; 4]>>,
    /// The boxes around all pieces of some that run along lines.
    around: std::cell::RefCell<HashMap<Id, Option<[f32; 4]>>>,
    /// How many boxes were laid out, for whoever wants to know what was kept.
    pub work: u64,
    /// So much of it may be done until a layout ends with what it has.
    most: u64,
    /// The last layout gave up: boxes stood in a circle, or were laid out far
    /// more often than there are any. Either is a fault of this program, but
    /// a page that looks wrong is better than one that never comes.
    pub gave_up: bool,
    /// Asked now and then whether to break the layout off.
    over: Option<Rc<dyn Fn() -> bool>>,
    /// How many boxes lie between two such questions, and how many were done
    /// since the last one.
    ask_every: u32,
    asked: u32,
    /// It was broken off. Nothing that is worked out from then on is kept, as
    /// it is made of parts that are missing.
    cut: bool,
    pace: Pace,
    /// The lines of the paragraph in which that was, for as long as nothing in
    /// the tree changes.
    halfway: Option<Box<lines::Halfway>>,
    /// What goes over all columns from within a block in one of them, while
    /// these are laid out.
    spanning: Option<Box<columns::sets::Spanning>>,
    /// The columns that are being filled one after the other.
    pages: Option<Box<columns::pages::Pages>>,
}
/// Sees to it that a layout which is broken off again and again ends all the
/// same: each time has to finish something that stays.
#[derive(Clone, Copy, Default, Debug)]
struct Pace {
    /// Something was finished since this time began.
    gained: bool,
    /// Questions passed over since then, as nothing was.
    waited: u32,
    /// How many times in a row came to nothing. The next goes on for longer.
    vain: u32,
    /// How many boxes had been laid out when the page was last done.
    since: u64,
    /// What is kept takes the place of what was before, and that is wanted
    /// again the next time.
    circles: bool,
}
impl std::fmt::Debug for Flow {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Flow of {} boxes", self.nodes.len() - self.free.len())
    }
}

// ---- The tree ----

impl Flow {
    pub fn new(fonts: Rc<dyn Fonts>) -> Flow {
        Flow {
            has_forced_breaks: false,
            has_kept_breaks: false,
            has_out: false,
            has_columns: false,
            nodes: store::Store::default(),
            free: Vec::new(),
            root: None,
            grids: HashMap::new(),
            given: HashMap::new(),
            stands: HashMap::new(),
            told: HashMap::new(),
            followed: 0,
            view: [0.0; 2],
            turned: HashSet::new(),
            trims: HashSet::new(),
            trimmed: trims::Trimmed::new(),
            fonts,
            syllables: syllables::Syllables::default(),
            math: Vec::new(),
            resizings: Vec::new(),
            held: held::Share::default(),
            through: 0,
            old: false,
            reaching: false,
            fits_formulas: false,
            dot: 1.0,
            depth: 0,
            depth_hit: false,
            depth_warning: false,
            plain: Vec::new(),
            stale: true,
            reach: std::cell::OnceCell::new(),
            around: Default::default(),
            work: 0,
            most: u64::MAX,
            gave_up: false,
            over: None,
            ask_every: 0,
            asked: 0,
            cut: false,
            pace: Pace::default(),
            halfway: None,
            spanning: None,
            pages: None,
        }
    }
    /// The text in this counts together with that of the others that have the
    /// same. To be called before there is any.
    pub fn share(&mut self, all: Rc<held::Held>) {
        self.held = held::Share::new(all);
    }
    /// The same, but for text there is no more room for.
    fn fitting(&mut self, kind: Kind) -> Kind {
        let Kind::Text(t) = kind else { return kind };
        let t = self.held.fitting(&t).unwrap_or(t);
        self.held.count_letters(t.len(), 0);
        Kind::Text(t)
    }
    /// Whether a box shows that already, or as much of it as there is room for.
    pub fn has_text(&self, id: Id, text: &str) -> bool {
        match &self.node(id).kind {
            Kind::Text(t) => **t == *text || self.held.is_cut_from(t, text),
            _ => false,
        }
    }
    fn drop_text(&mut self, id: Id) {
        if let Kind::Text(t) = &self.node(id).kind {
            let less = t.len();
            self.held.count_letters(0, less);
        }
        self.drop_pieces(id);
    }
    fn drop_pieces(&mut self, id: Id) {
        let less = held::count(self.node_mut(id).pieces.take());
        self.held.count_pieces(0, less);
    }
    /// The first box with columns has all others laid out once more, as what
    /// they need for it was not kept before.
    fn note_look(&mut self, look: &Look) {
        self.has_out |= look.is_out();
        self.has_forced_breaks |= look.column_breaks != [false; 2];
        self.has_kept_breaks |= look.avoid_column_before || look.avoid_column_after;
        if look.columns.is_some() && !self.has_columns {
            self.has_columns = true;
            if self.nodes.len() > 0 {
                self.forget();
            }
        }
    }
    pub fn add(&mut self, kind: Kind, look: Rc<Look>) -> Id {
        self.note_look(&look);
        let trims = look.trims != [false; 2];
        let kind = self.fitting(kind);
        let node = Node {
            look,
            kind,
            spans: [1, 1],
            parent: PAGE,
            kids: Rc::default(),
            boxes: None,
            hollow: None,
            parted: false,
            wide: [None; 2],
            done: None,
            asked: None,
            rare: None,
            pieces: None,
            taken: 0,
            place: Place::default(),
            is_free: false,
        };
        let id = match self.free.pop() {
            Some(i) => {
                self.nodes[i as usize] = node;
                i
            }
            None => {
                self.nodes.push(node);
                self.nodes.len() as Id - 1
            }
        };
        if trims {
            self.trims.insert(id);
        }
        self.count_boxes();
        id
    }
    fn count_boxes(&mut self) {
        self.held.count_boxes(self.nodes.len() - self.free.len());
    }
    /// Takes one box away. Those within stay, for whoever has another place
    /// for them.
    pub fn remove(&mut self, id: Id) {
        if self.node(id).is_free {
            return;
        }
        self.reset_depth();
        self.touch(id);
        self.unmake(id);
        if self.root == Some(id) {
            self.root = None;
        }
        self.grids.remove(&id);
        self.given.remove(&id);
        self.stands.remove(&id);
        self.trims.remove(&id);
        self.trimmed.remove(&id);
        self.told.remove(&id);
        self.drop_text(id);
        let n = self.node_mut(id);
        n.is_free = true;
        let kids = std::mem::take(&mut n.kids);
        n.kind = Kind::Box;
        n.parent = PAGE;
        n.place = Place::default();
        self.free.push(id);
        self.count_boxes();
        // Its number will be that of another box.
        for &k in kids.iter() {
            if self.node(k).parent == id {
                self.node_mut(k).reparent(PAGE);
            }
        }
    }
    pub fn set_root(&mut self, id: Option<Id>) {
        if self.root != id {
            self.reset_depth();
            if let Some(root) = id {
                self.node_mut(root).leave_columns();
            }
            self.root = id;
            self.stale = true;
        }
    }
    pub fn root(&self) -> Option<Id> {
        self.root
    }
    pub fn set_view(&mut self, size: [f32; 2]) {
        if self.view != size {
            self.view = size;
            self.stale = true;
            for id in std::mem::take(&mut self.turned) {
                if !self.node(id).is_free {
                    self.touch(id);
                }
            }
        }
    }
    /// Whether lines are as high as in documents of old.
    pub fn set_old(&mut self, old: bool) {
        if std::mem::replace(&mut self.old, old) != old {
            self.forget();
        }
    }
    /// Whether shares of a height go by the next box around that has one, as in
    /// documents of old, and not only by the box around itself.
    pub fn set_reaching(&mut self, reaching: bool) {
        if std::mem::replace(&mut self.reaching, reaching) != reaching {
            self.forget();
        }
    }
    /// Nothing that was worked out holds any more.
    fn forget(&mut self) {
        self.stale = true;
        self.halfway = None;
        self.nodes.each(Node::forget);
    }
    /// How large a dot of the screen is. Letters stand on whole ones.
    pub fn set_dot(&mut self, dot: f32) {
        if dot > 0.0 && std::mem::replace(&mut self.dot, dot) != dot {
            self.forget();
        }
    }
    pub fn view(&self) -> [f32; 2] {
        self.view
    }
    pub fn set_kids(&mut self, id: Id, kids: Vec<Id>) {
        if *self.node(id).kids == kids[..] && kids.iter().all(|&k| self.is_within(k, id)) {
            return;
        }
        self.reset_depth();
        for &k in &kids {
            debug_assert!(!self.node(k).is_free, "box {k} has gone");
            self.node_mut(k).reparent(id);
        }
        self.node_mut(id).kids = kids.into();
        self.unmake(id);
        self.touch(id);
    }
    /// Whether a box is in another with nothing between them but boxes that were
    /// made here. Those must hear of what changes in it, or they keep the
    /// layout they had.
    fn is_within(&self, id: Id, around: Id) -> bool {
        let made = |up: &Id| matches!(self.node(*up).kind, Kind::Anonymous);
        self.above(id).find(|up| *up == around || !made(up)) == Some(around)
    }
    /// The boxes around one, the nearest first. It ends even if they stood in
    /// a circle, as nothing would stop a layout that does not.
    pub fn above(&self, id: Id) -> impl Iterator<Item = Id> + Clone + '_ {
        let up = |&at: &Id| Some(self.node(at).parent).filter(|&up| up != PAGE);
        std::iter::successors(up(&id), up).take(self.nodes.len())
    }
    pub fn set_look(&mut self, id: Id, look: Rc<Look>) {
        self.back_to_full(id);
        let old = self.node(id).look.clone();
        if Rc::ptr_eq(&old, &look) {
            return;
        }
        let is_same = old.style == look.style;
        // It may be turned another way, which changes nothing else here.
        self.reach.take();
        self.around.take();
        if !is_same {
            if old.display != look.display {
                self.reset_depth();
            }
            let was_set = old.columns.is_some() && look.columns.is_none();
            if was_set || old.display != look.display {
                self.leave_columns_in(id);
            }
            // Only a table says this of its rows, and it may be none any more.
            if let Some(rare) = self.node_mut(id).rare.as_mut() {
                (rare.lineless, rare.has_one_row) = ([false; 2], false);
            }
            self.drop_pieces(id);
            self.unmake_around(id);
            self.unmake(id);
            self.touch(id);
        }
        self.stands.remove(&id);
        self.note_look(&look);
        if look.trims != [false; 2] {
            self.trims.insert(id);
        }
        // One that is in the flow again has no size from its place any more.
        let was_told = !look.is_out() && self.told.remove(&id).is_some();
        let hands_down = !is_same && (was_told || old.hands_down_another(&look));
        let has_turned = old.mode.vertical != look.mode.vertical;
        self.node_mut(id).look = look;
        if hands_down {
            self.forget_shares_of(id, has_turned);
        }
    }
    /// What is in a box may stand in other columns from now on, or in none. A
    /// block within a box of a line stands in what is around that.
    fn leave_columns_in(&mut self, id: Id) {
        let mut work = vec![id];
        while let Some(at) = work.pop() {
            for &kid in self.node(at).kids.clone().iter() {
                let child = self.node_mut(kid);
                if child.parent != at {
                    continue;
                }
                child.leave_columns();
                let is_passed = matches!(child.kind, Kind::Anonymous)
                    || (matches!(child.kind, Kind::Box) && child.look.display == Display::Inline);
                if is_passed {
                    work.push(kid);
                }
            }
        }
    }
    pub fn set_kind(&mut self, id: Id, kind: Kind) {
        let is_same = match &kind {
            Kind::Text(t) => self.has_text(id, t),
            kind => self.node(id).kind == *kind,
        };
        if !is_same {
            self.drop_text(id);
            let kind = self.fitting(kind);
            let n = self.node_mut(id);
            n.kind = kind;
            n.place.fragments.clear();
            self.unmake_around(id);
            self.touch(id);
        }
    }
    /// So many bytes at the start of a text are not shown with it, as another
    /// box before it shows them.
    pub fn take_from(&mut self, id: Id, taken: u32) {
        if self.node(id).taken != taken && !self.node(id).is_free {
            self.drop_pieces(id);
            let n = self.node_mut(id);
            n.taken = taken;
            n.place.fragments.clear();
            self.unmake_around(id);
            self.touch(id);
        }
    }
    /// Over how many columns and rows a cell goes. No rows stand for all that
    /// are left in its group.
    pub fn set_spans(&mut self, id: Id, spans: [u16; 2]) {
        let spans = [spans[0].clamp(1, 1000), spans[1].min(65_534)];
        if self.node(id).spans != spans {
            self.node_mut(id).spans = spans;
            self.touch(id);
        }
    }
    /// A length that takes some working out, from what a percentage is of.
    pub fn math(&mut self, f: Rc<dyn Fn(f32) -> f32>) -> Len {
        self.math.push(f);
        Len::Math(self.math.len() as u32 - 1)
    }
    /// What comes of a size that the layout finds, given that and what a
    /// percentage is of. The number is for [`style::Resize`].
    pub fn resizing(&mut self, f: Rc<dyn Fn(f32, f32) -> f32>) -> u32 {
        self.resizings.push(f);
        self.resizings.len() as u32 - 1
    }
    /// How many of both kinds of sums there are, for [`Flow::forget_sums`].
    pub fn sums(&self) -> [usize; 2] {
        [self.math.len(), self.resizings.len()]
    }
    /// Lets go of the sums that were told since there were so many. No look may
    /// have one of them any more.
    pub fn forget_sums(&mut self, [math, resizings]: [usize; 2]) {
        self.math.truncate(math);
        self.resizings.truncate(resizings);
    }
    /// What a length comes to, `None` for one that is not a number.
    pub fn length(&self, l: Len, whole: Option<f32>) -> Option<f32> {
        self.len(l, whole)
    }
    pub fn kind(&self, id: Id) -> &Kind {
        &self.node(id).kind
    }
    pub fn look(&self, id: Id) -> &Rc<Look> {
        &self.node(id).look
    }
    pub fn parent(&self, id: Id) -> Id {
        self.node(id).parent
    }
    pub fn kids(&self, id: Id) -> &[Id] {
        &self.node(id).kids
    }
    /// Those of them that are painted and can be touched.
    pub fn shown_kids(&self, id: Id) -> &[Id] {
        match self.node(id).look.unseen {
            true => &[],
            false => self.kids(id),
        }
    }
    /// The same in the order they are painted in. The items of a flexible box or
    /// a grid are painted as they stand there.
    pub fn painted_kids(&self, id: Id) -> std::borrow::Cow<'_, [Id]> {
        let kids = self.shown_kids(id);
        let display = self.node(id).look.display;
        let order = |k: Id| {
            let look = &self.node(k).look;
            match look.is_out() {
                true => 0,
                false => look.tracks.as_ref().map_or(0, |t| t.order),
            }
        };
        if !(display.is_flex() || display.is_grid()) || kids.iter().all(|&k| order(k) == 0) {
            return kids.into();
        }
        let mut kids = kids.to_vec();
        kids.sort_by_key(|&k| order(k));
        kids.into()
    }
    /// The boxes that were made for one because some of what it holds cannot
    /// stand there by itself, such as the table around rows in a block.
    pub fn made(&self, id: Id) -> &[Id] {
        self.node(id).rare.as_ref().map_or(&[], |r| &r.made)
    }

    fn node(&self, id: Id) -> &Node {
        &self.nodes[id as usize]
    }
    fn node_mut(&mut self, id: Id) -> &mut Node {
        &mut self.nodes[id as usize]
    }
    /// Whatever was worked out for a box and those around it holds no more.
    fn touch(&mut self, id: Id) {
        self.stale = true;
        self.halfway = None;
        let mut at = id;
        let mut steps = 0;
        while at != PAGE && steps < 100_000 {
            let n = self.node_mut(at);
            n.forget();
            n.hollow = None;
            n.parted = false;
            at = n.parent;
            steps += 1;
        }
    }
    /// The box one stands in may have to put others between, so those it has
    /// made go.
    fn unmake_around(&mut self, id: Id) {
        let made = |up: &Id| matches!(self.node(*up).kind, Kind::Anonymous);
        let up = self.above(id).find(|up| !made(up));
        if let Some(up) = up {
            self.unmake(up);
        }
    }
    /// Gives back the boxes made for a parent.
    fn unmake(&mut self, id: Id) {
        self.node_mut(id).boxes = None;
        let mut made = match &mut self.node_mut(id).rare {
            Some(r) => std::mem::take(&mut r.made),
            None => Vec::new(),
        };
        if made.is_empty() {
            return;
        }
        // What stood in one of those comes back to the parent. Others in its
        // list may have gone elsewhere since, even around it.
        let mut kids = self.node(id).kids.to_vec();
        kids.retain(|&k| self.is_within(k, id));
        while let Some(m) = made.pop() {
            let n = self.node_mut(m);
            if !n.is_free {
                if let Some(r) = &mut n.rare {
                    made.append(&mut r.made);
                }
                n.is_free = true;
                n.boxes = None;
                n.kids = Rc::default();
                n.place = Place::default();
                self.free.push(m);
            }
        }
        for k in kids {
            self.node_mut(k).reparent(id);
        }
    }
    /// Puts some boxes into one made for the purpose.
    fn wrap(&mut self, owner: Id, look: Rc<Look>, kids: &[Id]) -> Id {
        let id = self.add(Kind::Anonymous, look);
        for &k in kids {
            self.node_mut(k).reparent(id);
        }
        let n = self.node_mut(id);
        n.kids = kids.into();
        n.parent = owner;
        self.node_mut(owner).rare().made.push(id);
        id
    }
}

// ---- Lengths ----

/// The edges of a box, top, right, bottom and left.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Edges {
    margin: [f32; 4],
    /// Which margins take what room is left.
    auto: [bool; 4],
    padding: [f32; 4],
    border: [f32; 4],
    /// How much of the borders along each axis is there for a title only.
    sunk: [f32; 2],
}
impl Edges {
    /// Borders and padding together.
    fn inner(&self) -> [f32; 4] {
        std::array::from_fn(|i| self.border[i] + self.padding[i])
    }
    /// How much of it there is along an axis.
    fn inner_along(&self, axis: usize) -> f32 {
        let e = self.inner();
        if axis == 0 {
            e[1] + e[3]
        } else {
            e[0] + e[2]
        }
    }
    fn margin_along(&self, axis: usize) -> f32 {
        if axis == 0 {
            self.margin[1] + self.margin[3]
        } else {
            self.margin[0] + self.margin[2]
        }
    }
}

impl Flow {
    /// A length in pixels, if it has a number and that can be known.
    fn len(&self, l: Len, whole: Option<f32>) -> Option<f32> {
        let x = match l {
            Len::Px(x) => x,
            // Shares of shares of a page without end would leave all numbers.
            Len::Part(p) => (p * whole?).clamp(-1e9, 1e9),
            Len::Math(i) => {
                let f = self.math.get(i as usize)?;
                f(whole?)
            }
            _ => return None,
        };
        Some(if x.is_nan() { 0.0 } else { x.clamp(-FAR, FAR) })
    }
    /// The same for a box whose size comes from them before it is laid out.
    /// What borders a table shares is only known from its rows and cells.
    fn edges_first(&mut self, id: Id, whole: Option<f32>) -> Edges {
        let n = self.node(id);
        if n.look.collapse_borders && n.look.display.is_table() && n.done.is_none() {
            self.learn_borders(id);
        }
        self.edges(id, whole)
    }
    fn edges(&self, id: Id, whole: Option<f32>) -> Edges {
        let look = &self.node(id).look;
        let mut e = Edges::default();
        let whole = Some(whole.unwrap_or(0.0));
        for i in 0..4 {
            e.auto[i] = look.margin[i].is_auto();
            e.margin[i] = self.len(look.margin[i], whole).unwrap_or(0.0);
            e.padding[i] = self.len(look.padding[i], whole).unwrap_or(0.0).max(0.0);
            e.border[i] = look.border[i].clamp(0.0, FAR);
        }
        if let Some(t) = self.trimmed.get(&id) {
            for i in (0..4).filter(|&i| t[i]) {
                (e.margin[i], e.auto[i]) = (0.0, false);
            }
        }
        match look.display {
            // Neighbors share their borders.
            Display::Cell | Display::Table | Display::InlineTable if look.collapse_borders => {
                let half = || e.border.map(|b| b / 2.0);
                let shared = self.node(id).rare.as_ref().and_then(|r| r.shared);
                e.border = shared.unwrap_or_else(half);
                if look.display != Display::Cell {
                    e.padding = [0.0; 4];
                }
            }
            d if d.is_group()
                || matches!(d, Display::Row | Display::Column | Display::ColumnGroup) =>
            {
                return Edges::default();
            }
            _ => {}
        }
        let sunk = self.node(id).place.sunk;
        if sunk != 0.0 {
            e.sunk[look.mode.block()] = sunk;
            e.border[look.mode.side_before()] += sunk;
        }
        if look.display == Display::Cell {
            e.margin = [0.0; 4];
            e.auto = [false; 4];
        }
        e
    }
    /// The same for a box whose shares are of a room that is known on both
    /// sides: those of its edges are all of how long lines are around it.
    fn edges_in(&self, id: Id, whole: [Option<f32>; 2]) -> Edges {
        let n = self.node(id);
        let around = match n.look.is_out() {
            true => self.holder(id),
            false => n.parent,
        };
        let line = match around {
            PAGE => 0,
            up => self.node(up).look.mode.line(),
        };
        self.edges(id, whole[line])
    }
    /// The size of the border box along an axis that the style names.
    fn named(&self, id: Id, l: Len, axis: usize, whole: Option<f32>, e: &Edges) -> Option<f32> {
        if l == Len::Stretch {
            // What is placed by hand has room of its own and asks for that.
            let whole = whole.filter(|_| !self.node(id).look.is_out())?;
            return Some((whole - e.margin_along(axis)).max(e.inner_along(axis)));
        }
        let x = self.len(l, whole)?.max(0.0);
        let inner = e.inner_along(axis);
        Some(match self.node(id).look.border_box {
            true => x.max(inner),
            // The title on a border goes into the height that is named.
            false => x + inner - e.sunk[axis],
        })
    }
    /// The same for its own size, which may be worked out from another one.
    fn named_own(&self, id: Id, axis: usize, whole: Option<f32>, e: &Edges) -> Option<f32> {
        let l = self.node(id).look.size[axis];
        let x = self.named(id, l, axis, whole, e)?;
        Some(self.resized(id, Which::Own, axis, x, whole, e))
    }
    /// What the style makes of a size of the border box that the layout found.
    /// Shares of what is known have been worked out as a whole before.
    fn resized(
        &self,
        id: Id,
        which: Which,
        axis: usize,
        size: f32,
        whole: Option<f32>,
        e: &Edges,
    ) -> f32 {
        let look = &self.node(id).look;
        let Some(by) = look.resized_by(which, axis) else {
            return size;
        };
        let l = match which {
            Which::Own => look.size[axis],
            Which::Least => look.min[axis],
            Which::Most => look.max[axis],
            Which::Basis => look.tracks.as_ref().map_or(Len::Auto, |t| t.basis),
        };
        if whole.is_some() && tracks::is_share(l) {
            return size;
        }
        let inner = e.inner_along(axis);
        let edge = match look.border_box {
            true => 0.0,
            false => inner - e.sunk[axis],
        };
        (self.resize(by, size - edge, whole) + edge).max(inner)
    }
    fn resize(&self, by: u32, size: f32, whole: Option<f32>) -> f32 {
        let Some(f) = self.resizings.get(by as usize) else {
            return size;
        };
        let x = f(size.max(0.0), whole.unwrap_or(0.0));
        if x.is_nan() {
            return 0.0;
        }
        x.clamp(0.0, FAR)
    }
    /// What to ask of a box whose size across hangs on what its contents make
    /// of it, where those go by that size too: how far it goes is found first,
    /// and then it is laid out as one that others have made that large.
    fn ask_resized(&mut self, id: Id, ask: &Ask) -> Option<Ask> {
        let look = self.node(id).look.clone();
        let (along, across) = (look.mode.line(), look.mode.block());
        let is_open = ask.own && ask.known[across].is_none();
        if !is_open || !look.is_resized(Which::Own, across) {
            return None;
        }
        let e = self.edges_in(id, ask.whole);
        let whole = ask.whole[across];
        let l = look.size[across];
        let line = self.first_size(id, ask, along, &e);
        let mut new = *ask;
        new.known[along] = Some(line);
        let natural = match (l, ask.room[across]) {
            (Len::Stretch, Room::Is(r)) => r,
            _ => match self.named(id, l, across, whole, &e) {
                Some(_) if l != Len::Stretch => return None,
                Some(x) => x,
                None => match look.ratio {
                    Some(r) => {
                        let is_whole = look.border_box && !r.1;
                        block::across_ratio(line, r.0, across, is_whole, &e)
                    }
                    None => self.size_of(id, Ask { own: false, ..new }).size[across],
                },
            },
        };
        let size = self.resized(id, Which::Own, across, natural, whole, &e);
        let limits = self.bounds(id, across, whole, &e);
        let (least, most) = self.limits_by(id, across, line, natural, limits, whole, &e);
        new.known[across] = Some(size.min(most).max(least));
        new.loose = true;
        Some(new)
    }
    /// The smallest and the largest size the style lets the border box have.
    fn bounds(&mut self, id: Id, axis: usize, whole: Option<f32>, e: &Edges) -> (f32, f32) {
        let look = self.node(id).look.clone();
        let is_named = |l: &Len| block::is_by_contents(*l);
        let by_name = [look.min[axis], look.max[axis]].iter().any(is_named);
        // With a shape and its other side those have their size already.
        let shape = match by_name && axis == look.mode.line() {
            true => self.shaped(id, axis, None, e),
            false => None,
        };
        let find = |flow: &mut Flow, l: Len, is_most: bool| match l {
            l if shape.is_some() && block::is_by_contents(l) => shape,
            // A picture that is a share of what is not known may be as small as
            // nothing, but that does not hold it to nothing.
            Len::MinContent if is_most && matches!(flow.node(id).kind, Kind::Replaced(_)) => {
                Some(flow.wide(id, axis)[1])
            }
            Len::MinContent => Some(flow.wide(id, axis)[0]),
            Len::MaxContent => Some(flow.wide(id, axis)[1]),
            Len::FitContent => {
                let [least, most] = flow.wide(id, axis);
                let room = whole.map(|w| w - e.margin_along(axis));
                Some(most.min(room.unwrap_or(f32::MAX)).max(least))
            }
            l => flow.named(id, l, axis, whole, e),
        };
        let one = |flow: &mut Flow, l: Len, which: Which, none: f32| {
            let x = find(flow, l, matches!(which, Which::Most)).unwrap_or(none);
            flow.resized(id, which, axis, x, whole, e)
        };
        let least = match whole {
            // What is said beside a share still counts where that is of
            // something unknown.
            None if tracks::is_share(look.min[axis]) => {
                let least = self.named(id, look.min[axis], axis, Some(0.0), e);
                self.resized(id, Which::Least, axis, least.unwrap_or(0.0), whole, e)
            }
            _ => one(self, look.min[axis], Which::Least, 0.0),
        };
        let mut least = least.max(e.inner_along(axis));
        if look.keeps_line && axis == look.mode.block() && look.size[axis].is_auto() {
            let line = text::line_height(&*self.fonts, &look);
            least = least.max(line + e.inner_along(axis));
        }
        let most = one(self, look.max[axis], Which::Most, f32::INFINITY);
        (least, most.max(least))
    }
    /// Whether whoever waits for all this wants something else. From then on
    /// nothing more is laid out.
    fn is_over(&mut self) -> bool {
        if let Some(over) = self.over.as_ref().filter(|_| !self.cut) {
            self.asked += 1;
            if self.asked >= self.ask_every {
                self.asked = 0;
                self.pace.waited += 1;
                let long = self.pace.waited >> self.pace.vain.min(31) >= PATIENCE;
                let gained = self.pace.gained && !self.pace.circles;
                self.cut = (gained || long) && over();
            }
        }
        self.cut
    }
    /// The same at a place where all that was done can stay, after some work
    /// for which nobody was asked.
    fn may_end_here(&mut self, more: u32) -> bool {
        self.asked += more;
        let before = std::mem::replace(&mut self.pace.gained, true);
        let over = self.is_over();
        if !over {
            self.pace.gained = before;
        }
        over
    }
    /// Something is worked out for good, unless what it is made of changes.
    fn gain(&mut self) {
        self.pace.gained = true;
    }
    /// Goes one box deeper, if it is not too deep already.
    fn deeper<R: Default>(&mut self, by: u32, f: impl FnOnce(&mut Flow) -> R) -> R {
        if self.depth + by > DEEPEST && !self.cut {
            self.depth_hit = true;
            self.depth_warning = true;
            return R::default();
        }
        if self.cut {
            return R::default();
        }
        if self.is_over() {
            return R::default();
        }
        if self.work > self.most {
            self.gave_up = true;
            return R::default();
        }
        self.depth += by;
        let r = f(self);
        self.depth -= by;
        r
    }
}

// ---- Asking ----

impl Flow {
    /// Brings everything up to date, unless it is told in between that this is
    /// over, which it asks after so many boxes. Then nothing holds but what was
    /// finished, and the next time goes on from there. Tells whether all is
    /// done.
    pub fn lay_out_unless(&mut self, over: Rc<dyn Fn() -> bool>, every: u32) -> bool {
        self.over = Some(over);
        self.ask_every = every;
        (self.pace.gained, self.pace.waited) = (false, 0);
        self.lay_out();
        self.over = None;
        let done = !std::mem::take(&mut self.cut);
        self.stale |= !done;
        let p = &mut self.pace;
        p.circles = !done && self.work - p.since > ENOUGH * self.nodes.len() as u64;
        p.vain = match done {
            true => 0,
            false if p.circles || !p.gained => p.vain + 1,
            false => p.vain.saturating_sub(1),
        };
        if done {
            p.since = self.work;
        }
        done
    }
    /// Brings everything up to date.
    pub fn lay_out(&mut self) {
        // What is left out after a round may bring something else to where
        // it takes more, but not again and again.
        for _ in 0..4 {
            if !std::mem::take(&mut self.stale) {
                return;
            }
            self.lay_out_once();
            if self.cut || !self.held.may_be_too_much() {
                return;
            }
            self.end_text();
        }
    }
    /// Ends the text where all of it takes more memory than there is for it.
    /// Only now it is known how many lines there are.
    fn end_text(&mut self) {
        let is_text = |n: &Node| matches!(n.kind, Kind::Text(_));
        let parts = |n: &Node| n.place.fragments.len();
        let (mut all, mut boxes) = (0, 0);
        for i in 0..self.nodes.len() {
            let n = &self.nodes[i];
            *(if is_text(n) { &mut all } else { &mut boxes }) += parts(n);
        }
        // Boxes around the text have a part on each of its lines as well.
        let more = (boxes / held::BOXES) as f64 / all.max(1) as f64;
        let parts = |n: &Node| parts(n) + (parts(n) as f64 * more) as usize;
        let Some(most) = self.held.too_much(all + boxes / held::BOXES) else {
            return;
        };
        let mut sum = 0;
        let mut work: Vec<Id> = self.root.into_iter().collect();
        while let Some(id) = work.pop() {
            let n = self.node(id);
            work.extend(n.kids.iter().rev());
            let Kind::Text(t) = &n.kind else { continue };
            let pieces = n.pieces.as_ref().map_or(0, |p| p.len());
            let own = held::cost(t.len(), pieces, parts(n));
            if sum + own <= most {
                sum += own;
                continue;
            }
            // The first text that is too much ends within, and those after it
            // are not there at all.
            let is_first = sum < most;
            let share = (most - sum.min(most)) as f64 / own as f64;
            sum = most;
            let from = n.taken as usize;
            // Lines are made up to a number only, for as much of the text.
            let to = n.place.fragments.last().map_or(t.len(), |f| f.to as usize);
            let mut end = from + ((to.saturating_sub(from)) as f64 * share) as usize;
            while !t.is_char_boundary(end) {
                end -= 1;
            }
            let text: Rc<str> = match is_first {
                true => (t[..end].to_string() + held::MARK).into(),
                false => "".into(),
            };
            if text.len() < t.len() {
                self.set_kind(id, Kind::Text(text));
            }
        }
    }
    fn lay_out_once(&mut self) {
        self.reach.take();
        self.around.take();
        self.depth = 0;
        self.through = 0;
        let Some(root) = self.root else { return };
        self.trim_margins();
        self.stale = false;
        self.gave_up = false;
        self.most = self.work + 20_000 + 200 * self.nodes.len() as u64;
        self.place_tree(root);
        if !self.cut
            && std::mem::take(&mut self.depth_hit)
            && !self.gave_up
            && self.plain.is_empty()
        {
            self.find_deep(root);
            if !self.plain.is_empty() {
                // Cached sizes may include the empty answer at the limit.
                // Keep both the original work budget and the interrupt check.
                self.forget();
                // A grid that becomes a block will never replace the first
                // pass tracks or inherited subgrid measurements.
                self.grids.clear();
                self.given.clear();
                self.stale = false;
                self.through = 0;
                self.place_tree(root);
            }
        }
        self.most = u64::MAX;
    }

    fn place_tree(&mut self, root: Id) {
        self.root_block(root);
        if self.has_out {
            self.place_out(root);
        }
    }

    /// Whether the document exceeded the layout stack budget.
    pub fn take_depth_warning(&mut self) -> bool {
        std::mem::take(&mut self.depth_warning)
    }

    fn layout_display(&self, id: Id) -> Display {
        let display = self.node(id).look.display;
        if self.plain.get(id as usize) == Some(&true) {
            Display::FlowRoot
        } else {
            display
        }
    }

    fn reset_depth(&mut self) {
        if !self.plain.is_empty() {
            self.plain = Vec::new();
            self.forget();
        }
    }

    #[cold]
    fn find_deep(&mut self, root: Id) {
        // Walk bottom up without recursion. Only change a box if its own
        // branch runs out of stack. Keep the outer fifth of the budget for
        // normal layout, leaving room for at least 300 ordinary blocks.
        let mut path = vec![(root, 0, 0, false)];
        let mut left = self.nodes.len();
        while let Some((id, depth, child, deep)) = path.pop() {
            let n = self.node(id);
            let d = n.look.display;
            // Positioned boxes start afresh in place_out. Neither their
            // depth nor their overflow belongs to the surrounding box.
            let independent = n.look.is_out();
            let depth = if independent { 0 } else { depth };
            let end = depth + self.stack_weight(id, d);
            if left > 0 && path.len() < DEEPEST as usize {
                if let Some(&kid) = n.kids.get(child) {
                    left -= 1;
                    path.push((id, depth, child + 1, deep));
                    path.push((kid, end, 0, false));
                    continue;
                }
            }
            if deep || end > DEEPEST {
                if !independent {
                    if let Some(parent) = path.last_mut() {
                        parent.3 = true;
                    }
                }
                if depth >= DEEPEST / 5 && (d.is_grid() || d.is_flex()) {
                    if self.plain.is_empty() {
                        self.plain.resize(self.nodes.len(), false);
                    }
                    self.plain[id as usize] = true;
                }
            }
        }
    }
    /// Whether boxes stand in a circle and which ones, for whoever looks for
    /// the fault.
    pub fn circle(&self) -> String {
        let mut met = vec![false; self.nodes.len()];
        let mut work: Vec<Id> = self.root.into_iter().collect();
        while let Some(id) = work.pop() {
            if std::mem::replace(&mut met[id as usize], true) {
                let n = self.node(id);
                let kind = std::mem::discriminant(&n.kind);
                let of = |k: &&Id| self.nodes[**k as usize].kids.contains(&id);
                let all: Vec<Id> = (0..self.nodes.len() as Id).collect();
                let in_them: Vec<&Id> = all.iter().filter(of).collect();
                return format!(
                    "box {id} ({kind:?}, free {}, parent {}) stands in {in_them:?}",
                    n.is_free, n.parent
                );
            }
            work.extend(self.node(id).kids.iter());
        }
        "too much work and no circle".into()
    }
    /// Counts anew how many boxes [`Flow::stand`] takes along, and tells how
    /// many it were.
    pub fn count_followed(&mut self) -> usize {
        std::mem::take(&mut self.followed)
    }
    /// Puts a box out of the flow somewhere by hand, once everything is laid
    /// out, with a look that is worked out for that place. It stays until it
    /// gets another look.
    pub fn stand(&mut self, id: Id, look: Rc<Look>, stand: Stand) {
        if self.stands.get(&id) == Some(&stand) && self.node(id).look == look {
            return;
        }
        self.note_look(&look);
        self.node_mut(id).look = look;
        self.stands.insert(id, stand);
        self.node_mut(id).done = None;
        self.place_one(id);
        self.followed += self.place_out(id);
        self.reach.take();
        self.around.take();
    }
    pub fn is_stale(&self) -> bool {
        self.stale
    }
    pub fn place(&self, id: Id) -> &Place {
        &self.node(id).place
    }
    /// How far floats push in the first line of an item of a list, and its mark
    /// with that.
    pub fn aside(&self, id: Id) -> f32 {
        self.node(id).rare.as_ref().map_or(0.0, |r| r.aside)
    }
    /// Where the first corner of a box is on the page.
    pub fn origin(&self, id: Id) -> [f32; 2] {
        self.up_to(id, PAGE).0
    }
    /// The same from the corner of another one, which most often is around it.
    fn origin_in(&self, id: Id, from: Id) -> [f32; 2] {
        let (at, met) = self.up_to(id, from);
        if met || from == PAGE {
            return at;
        }
        let o = self.origin(from);
        [at[0] - o[0], at[1] - o[1]]
    }
    /// Adds up the places from a box to one around it, or to the page if that
    /// is not. Tells whether it was.
    fn up_to(&self, id: Id, from: Id) -> ([f32; 2], bool) {
        let mut at = [0.0; 2];
        let mut i = id;
        let mut steps = 0;
        while i != PAGE && i != from && steps < 100_000 {
            let p = &self.node(i).place;
            at = [at[0] + p.at[0], at[1] + p.at[1]];
            i = p.holder;
            steps += 1;
        }
        (at, i == from)
    }
    /// Margin, border and padding of a box that runs along lines, each from the
    /// upper side on. Its pieces have them in them, so that its place says
    /// nothing of them.
    pub fn line_edges(&self, id: Id) -> [[f32; 4]; 3] {
        let whole = match self.node(id).place.holder {
            PAGE => None,
            up => {
                let n = self.node(up);
                let (l, p) = (n.look.mode.line(), &n.place);
                let ends = [[3, 1], [0, 2]][l];
                let edges: f32 = ends.iter().map(|&i| p.border[i] + p.padding[i]).sum();
                Some((p.size[l] - edges).max(0.0))
            }
        };
        let e = self.edges(id, whole);
        [e.margin, e.border, e.padding]
    }
    /// Along lines, so that it has fragments and no box.
    pub fn is_in_lines(&self, id: Id) -> bool {
        let n = self.node(id);
        match n.kind {
            Kind::Text(_) | Kind::Break | Kind::MayBreak => true,
            Kind::Replaced(_) | Kind::Anonymous => false,
            Kind::Box => n.look.display == Display::Inline && !n.look.is_out() && !n.look.floats(),
        }
    }
    /// How far the letters of a box within the lines stand below those of what
    /// it is in, as its style says. Not for one that goes by the height of the
    /// line or of the letters around it.
    pub fn lowered(&self, id: Id) -> f32 {
        let n = self.node(id);
        let align = n.look.vertical_align;
        if align == style::VerticalAlign::Baseline || n.parent == PAGE || !self.is_in_lines(id) {
            return 0.0;
        }
        let outer = self.node(n.parent).look.font.size;
        match align {
            style::VerticalAlign::Sub => outer / 5.0 + self.dot,
            style::VerticalAlign::Super => -(outer / 3.0 + self.dot),
            style::VerticalAlign::Raise(l) => {
                let whole = text::line_height(&*self.fonts, &n.look);
                -self.len(l, Some(whole)).unwrap_or(0.0)
            }
            _ => 0.0,
        }
    }
    /// The middle of each gap between two columns of a text, where that begins
    /// and how long it is, from the corner of the contents.
    pub fn between_columns(&self, id: Id) -> &[[f32; 3]] {
        let rare = self.node(id).rare.as_deref();
        rare.map_or(&[], |r| &r.between)
    }
    /// As for columns, with the length along a line.
    pub fn between_rows(&self, id: Id) -> &[[f32; 3]] {
        self.node(id)
            .rare
            .as_deref()
            .map_or(&[], |r| &r.between_rows)
    }
    /// The rectangles of a box along lines, from the corner of its holder. Where
    /// a block stands in it, the box goes all the way across there.
    pub fn line_boxes(&self, id: Id) -> Vec<[f32; 4]> {
        let place = &self.node(id).place;
        let one = |f: &Fragment| [f.at[0], f.at[1], f.size[0], f.size[1]];
        let own: Vec<_> = place.fragments.iter().map(one).collect();
        if !matches!(self.node(id).kind, Kind::Box) || place.holder == PAGE {
            return own;
        }
        // Whoever looks for what is under a finger asks for every box, and in
        // most there is no block.
        if !self.node(id).parted {
            return own;
        }
        let holder = &self.node(place.holder).place;
        let mode = self.node(place.holder).look.mode;
        let (l, b) = (mode.line(), mode.block());
        let inner = [
            holder.border[3] + holder.padding[3],
            holder.border[0] + holder.padding[0],
        ];
        let taken = [
            inner[0] + holder.border[1] + holder.padding[1],
            inner[1] + holder.border[2] + holder.padding[2],
        ];
        let mut out: Vec<[f32; 4]> = Vec::new();
        let mut rest = own.iter().peekable();
        let mut joins = false;
        let mut work = vec![id];
        while let Some(i) = work.pop() {
            let n = self.node(i);
            if n.look.is_out() || n.look.floats() {
                continue;
            }
            if self.is_in_lines(i) {
                if n.parted {
                    let kids = n.boxes.as_deref().unwrap_or(&n.kids);
                    work.extend(kids.iter().rev());
                }
                continue;
            }
            if n.look.display.is_inline() {
                continue;
            }
            let p = &n.place;
            while let Some(r) = rest.next_if(|r| r[b] < p.at[b]) {
                out.push(*r);
                joins = false;
            }
            if out.is_empty() {
                // The line ahead of it, on which there is nothing.
                let mut r = [0.0; 4];
                r[l] = inner[l];
                r[b] = p.at[b] - p.margin[if mode.vertical { 3 } else { 0 }].max(0.0);
                out.push(r);
            }
            match out.last_mut().filter(|_| joins) {
                Some(r) => r[b + 2] = p.at[b] + p.size[b] - r[b],
                None => {
                    let mut r = [0.0; 4];
                    r[l] = inner[l] + place.moved[l];
                    r[b] = p.at[b];
                    r[l + 2] = (holder.size[l] - taken[l]).max(0.0);
                    r[b + 2] = p.size[b];
                    out.push(r);
                    joins = true;
                }
            }
        }
        out.extend(rest);
        out
    }
    /// The one rectangle around all of [`Flow::line_boxes`]: its left, top, right
    /// and bottom. A box that stays on the screen is asked for it once for each
    /// that stands in it, so it is kept until the next layout.
    pub fn around_lines(&self, id: Id) -> Option<[f32; 4]> {
        if let Some(r) = self.around.borrow().get(&id) {
            return *r;
        }
        let all = self.line_boxes(id);
        let sides = all.iter().map(|r| [r[0], r[1], r[0] + r[2], r[1] + r[3]]);
        let r = sides.reduce(|a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        });
        self.around.borrow_mut().insert(id, r);
        r
    }
    /// Whether a box scrolls to the left, and up, from where it is at first:
    /// where its lines, its letters or its items go that way.
    pub fn goes_back(&self, id: Id) -> [bool; 2] {
        self.ways_back(&self.node(id).look)
    }
    /// How far what is in a box reaches: left, top, right and bottom from the
    /// first corner of its border box, its own padding box included.
    pub fn reach(&self, id: Id, turns: Turns) -> [f32; 4] {
        let all = self.reach.get_or_init(|| self.all_reaches(turns));
        all.get(id as usize).copied().unwrap_or_default()
    }
    /// What the font of a box measures.
    pub fn metrics(&self, id: Id) -> Metrics {
        *text::metrics(&*self.fonts, &self.node(id).look)
    }
    /// What a piece of text shows: white space that counts as one space is
    /// one here.
    pub fn shown(&self, id: Id, f: &Fragment) -> std::borrow::Cow<'_, str> {
        let n = self.node(id);
        let Kind::Text(text) = &n.kind else {
            return "".into();
        };
        let part = text.get(f.from as usize..f.to as usize).unwrap_or("");
        let shown = text::shown(part, n.look.space.collapse);
        match f.end {
            End::None => shown,
            End::Hyphen => (shown.into_owned() + n.look.hyphen()).into(),
        }
    }
    /// The same for the page as a whole.
    pub fn page_reach(&self, turns: Turns) -> [f32; 4] {
        self.reach(self.nodes.len() as Id, turns)
    }
    fn all_reaches(&self, turns: Turns) -> Vec<[f32; 4]> {
        let count = self.nodes.len();
        let mut all = vec![[0.0f32; 4]; count + 1];
        let mut order = Vec::with_capacity(count);
        let mut work: Vec<Id> = self.root.into_iter().collect();
        // A box that stands by itself may also be in a cell made for it. Those
        // in it would count twice as often with each table around them.
        let mut seen = vec![false; count];
        while let Some(i) = work.pop() {
            if std::mem::replace(&mut seen[i as usize], true) {
                continue;
            }
            let n = self.node(i);
            if n.place.hidden {
                continue;
            }
            order.push(i);
            match &n.boxes {
                None => work.extend(n.kids.iter()),
                Some(b) => {
                    work.extend(n.kids.iter().filter(|&&k| self.node(k).look.is_out()));
                    work.extend(b.iter());
                }
            }
            let p = &n.place;
            let pieces = self.column_pieces(i);
            all[i as usize] = if pieces.is_empty() {
                [
                    p.border[3],
                    p.border[0],
                    p.size[0] - p.border[1],
                    p.size[1] - p.border[2],
                ]
            } else {
                let mut bounds = [0.0; 4];
                for [x, y, extent] in pieces {
                    let mut size = p.size;
                    size[n.look.mode.block()] = extent;
                    join(&mut bounds, [x, y, x + size[0], y + size[1]]);
                }
                bounds
            };
        }
        // What takes up room in a box that scrolls can be seen with the margins
        // around it, and with the padding of the box after that.
        let mut filled: HashMap<Id, [f32; 4]> = HashMap::new();
        // A page that goes to the left shows what is out there, and nothing
        // that lies beyond its right edge.
        let page_back = self.root.map_or([false; 2], |r| self.goes_back(r));
        let page_end = self.view;
        fn join(t: &mut [f32; 4], r: [f32; 4]) {
            t[0] = t[0].min(r[0]);
            t[1] = t[1].min(r[1]);
            t[2] = t[2].max(r[2]);
            t[3] = t[3].max(r[3]);
        }
        // Holders are always around what they hold, so those within are done
        // first when going back.
        for &i in order.iter().rev() {
            let n = self.node(i);
            let p = &n.place;
            let to = match p.holder {
                PAGE => count,
                h => h as usize,
            };
            if let Some(down) = n.rare.as_ref().map(|r| r.lined).filter(|d| *d > 0.0) {
                // Its borders are no part of what is scrolled, and its padding
                // is added to all of this below.
                let mut r = [
                    p.border[3] + p.padding[3],
                    p.border[0] + p.padding[0],
                    p.size[0] - p.border[1] - p.padding[1],
                    p.size[1] - p.border[2] - p.padding[2],
                ];
                match (n.look.mode.vertical, n.look.mode.from_right) {
                    (false, _) => r[3] = down,
                    (_, false) => r[2] = down,
                    _ => r[0] = p.size[0] - down,
                }
                join(&mut all[i as usize], r);
                if !block::shows_all(n.look.overflow) {
                    join(filled.entry(i).or_insert(r), r);
                }
            }
            if !block::shows_all(n.look.overflow) {
                // Tracks can be scrolled to as well, if nothing fills them.
                if let Some(r) = self.tracks_reach(i) {
                    join(filled.entry(i).or_insert(r), r);
                }
            }
            if let Some(r) = filled.remove(&i) {
                let r = [
                    r[0] - p.padding[3],
                    r[1] - p.padding[0],
                    r[2] + p.padding[1],
                    r[3] + p.padding[2],
                ];
                join(&mut all[i as usize], r);
            }
            if n.look.position == style::Position::Fixed && p.holder == PAGE {
                continue;
            }
            let scrolls = match p.holder {
                PAGE => true,
                h => !block::shows_all(self.node(h).look.overflow),
            };
            let mut fill = |r: [f32; 4]| {
                if scrolls {
                    join(filled.entry(p.holder).or_insert(r), r);
                }
            };
            // How far down its lines and blocks come a block has kept by itself:
            // letters may be higher than their line, and margins fall together.
            let kept = match p.holder {
                PAGE => None,
                h => Some(&self.node(h).look).filter(|h| {
                    let d = h.display;
                    h.columns.is_none() && !(d.is_flex() || d.is_grid() || d.is_table())
                }),
            };
            let kept = kept.map(|h| (h.mode.block(), h.mode.vertical && h.mode.from_right));
            if self.is_in_lines(i) {
                for f in &p.fragments {
                    let mut r = [f.at[0], f.at[1], f.at[0] + f.size[0], f.at[1] + f.size[1]];
                    if f.hangs > 0.0 {
                        let mode = match p.holder {
                            PAGE => n.look.mode,
                            h => self.node(h).look.mode,
                        };
                        let axis = mode.line();
                        match mode.reversed {
                            true => r[axis] = (r[axis] + f.hangs).min(r[axis + 2]),
                            false => r[axis + 2] = (r[axis + 2] - f.hangs).max(r[axis]),
                        }
                    }
                    join(&mut all[to], r);
                    match kept {
                        Some((b, true)) => r[b] = r[b + 2],
                        Some((b, false)) => r[b + 2] = r[b],
                        None => {}
                    }
                    fill(r);
                }
                continue;
            }
            let fragmented = n.rare.as_ref().is_some_and(|r| r.column_slice.is_some());
            let own = if fragmented {
                let [l, t, r, b] = all[i as usize];
                [p.at[0] + l, p.at[1] + t, p.at[0] + r, p.at[1] + b]
            } else {
                [p.at[0], p.at[1], p.at[0] + p.size[0], p.at[1] + p.size[1]]
            };
            if !n.look.is_out() {
                let mut margin = p.margin;
                if let Some((b, back)) = kept.filter(|_| !n.look.floats() && !self.is_inline(i)) {
                    let end = match (b, back) {
                        (0, true) => 3,
                        (0, false) => 1,
                        _ => 2,
                    };
                    margin[end] = margin[end].min(0.0);
                }
                // Where it would be if it had not been moved.
                let r = [
                    own[0] - p.moved[0] - margin[3],
                    own[1] - p.moved[1] - margin[0],
                    own[2] - p.moved[0] + margin[1],
                    own[3] - p.moved[1] + margin[2],
                ];
                if r[0] <= r[2] && r[1] <= r[3] {
                    fill(r);
                }
            }
            let r = all[i as usize];
            let shown = n.look.overflow;
            let mut out = match fragmented {
                true => r,
                false => [0.0, 0.0, p.size[0], p.size[1]],
            };
            // A box without a size shows nothing itself, only what is in it.
            if out[2] <= 0.0 || out[3] <= 0.0 {
                out = r;
            }
            for i in [0, 1] {
                if shown[i] == style::Overflow::Visible {
                    out[i] = out[i].min(r[i]);
                    out[i + 2] = out[i + 2].max(r[i + 2]);
                }
            }
            // Each piece of a box in columns turns about its own middle, and not
            // all of them about that of the whole. Only moving them all is the
            // same for each.
            let is_moved = |m: &[f32; 6]| m[..4] == [1.0, 0.0, 0.0, 1.0];
            let turn = turns(i).filter(|m| !fragmented || is_moved(m));
            if let Some(m) = turn.filter(|_| n.look.holds) {
                out = turned_box(m, out);
            }
            let [x, y] = p.at;
            let seen = [x + out[0], y + out[1], x + out[2], y + out[3]];
            // Nor does one that is shown where nothing can be scrolled to.
            let is_lost = scrolls && {
                let (back, end, border) = match p.holder {
                    PAGE => (page_back, page_end, [0.0; 4]),
                    h => (self.goes_back(h), self.place(h).size, self.place(h).border),
                };
                let first = [border[3], border[0]];
                let last = [end[0] - border[1], end[1] - border[2]];
                (0..2).any(|i| match back[i] {
                    true => seen[i] >= last[i],
                    false => seen[i + 2] <= first[i],
                })
            };
            if out[2] > out[0] && out[3] > out[1] && !is_lost {
                join(&mut all[to], seen);
            }
            if self.is_inline(i) && p.holder != PAGE {
                // A line is as long as the boxes in it are with their margins.
                let around = self.node(p.holder).look.display;
                if !around.is_flex() && !around.is_grid() {
                    let axis = n.look.mode.line();
                    let mut r = own;
                    r[axis] -= p.margin[[3, 0][axis]].max(0.0);
                    r[axis + 2] += p.margin[[1, 2][axis]].max(0.0);
                    join(&mut all[to], r);
                }
            }
        }
        if let Some(r) = filled.remove(&PAGE) {
            join(&mut all[count], r);
        }
        all
    }
    /// The lines of a text that show some of its bytes, cut to those.
    pub fn text_boxes(&self, id: Id, from: u32, to: u32) -> Vec<Fragment> {
        let all = self.node(id).place.fragments.iter();
        all.filter_map(|f| self.cut_to(id, f, from, to)).collect()
    }
    /// A piece of a text cut to those of its bytes that are among these. `None`
    /// where it shows none of them.
    pub fn cut_to(&self, id: Id, f: &Fragment, from: u32, to: u32) -> Option<Fragment> {
        let n = self.node(id);
        let Kind::Text(text) = &n.kind else {
            return None;
        };
        let axis = n.look.mode.line();
        let width = |part: &str| {
            let shown = text::shown(part, n.look.space.collapse);
            text::width(&*self.fonts, &n.look.font, &shown)
        };
        let (a, b) = (from.max(f.from), to.min(f.to));
        if a > b || (a == b && from != to) {
            return None;
        }
        let upto = |x: u32| {
            if x == f.to {
                return f.size[axis];
            }
            if x == f.from {
                return 0.0;
            }
            let part = text.get(f.from as usize..x as usize).unwrap_or("");
            let whole = text.get(f.from as usize..f.to as usize).unwrap_or("");
            // A hyphen at the end belongs to the letter that asks for it.
            let own = match f.end {
                End::Hyphen => f.size[axis] - text::hyphen(&*self.fonts, &n.look),
                _ => f.size[axis],
            };
            // The spaces in it may be wider than usual, or gone.
            match width(whole) {
                all if all > 0.0 => {
                    let change =
                        text::pair_change(&*self.fonts, &n.look.font, whole, part.len(), true);
                    (width(part) + change) / all * own
                }
                _ => 0.0,
            }
        };
        let (x, end) = (upto(a), upto(b));
        let mut g = *f;
        (g.from, g.to) = (a, b);
        g.at[axis] += if f.leftward { f.size[axis] - end } else { x };
        g.size[axis] = end - x;
        Some(g)
    }

    // ---- From lines and blocks to left and top ----

    /// Turns what was placed along lines and blocks in a box into places from
    /// its first corner. `block` is how much of the box the contents may take
    /// up across lines.
    fn settle(&mut self, owner: Id, placed: &[Id], mode: Mode, line: f32, block: f32, lift: f32) {
        // They are placed again, and lines that are there already are to stay
        // as they are until then.
        if self.cut {
            return;
        }
        let inner = {
            let n = self.node(owner);
            let (p, frame) = (&n.place, n.place.frame(n.look.mode));
            [frame[3] + p.padding[3], frame[0] + p.padding[0]]
        };
        let (l, b) = (mode.line(), mode.block());
        let flip = |at: &mut [f32; 2], size: [f32; 2], moved: [f32; 2]| {
            let (mut x, mut y) = (at[0], at[1] + lift);
            if mode.reversed {
                x = line - x - size[l];
            }
            if mode.vertical && mode.from_right {
                y = block - y - size[b];
            }
            at[l] = x + inner[l] + moved[l];
            at[b] = y + inner[b] + moved[b];
        };
        for &id in placed {
            let in_lines = self.is_in_lines(id);
            let n = self.node_mut(id);
            // Letters that lie on their side have their upper end at the right.
            let from_right = mode.vertical && n.look.font.turned() != style::Turned::Upward;
            let p = &mut n.place;
            p.holder = owner;
            if in_lines {
                for f in &mut p.fragments {
                    // So far they are along the line and across it.
                    let up = f.base - f.at[1];
                    flip(&mut f.at, f.size, p.moved);
                    f.base = f.at[b]
                        + match from_right {
                            true => f.size[b] - up,
                            false => up,
                        };
                }
            } else if n.look.is_out() {
                p.still_in = owner;
                if let Some(r) = &mut n.rare {
                    r.stood_slice = None;
                }
                flip(&mut p.still, [0.0; 2], [0.0; 2]);
            } else {
                flip(&mut p.at, p.size, p.moved);
            }
        }
    }
    /// How far `position: relative` takes a box.
    fn moved(&self, id: Id, whole: [Option<f32>; 2]) -> [f32; 2] {
        let look = &self.node(id).look;
        if look.position != style::Position::Relative {
            return [0.0; 2];
        }
        let [top, right, bottom, left] = look.inset;
        let one = |near: Len, far: Len, whole: Option<f32>, far_first: bool| {
            let (n, f) = (self.len(near, whole), self.len(far, whole));
            match (n, f) {
                (Some(_), Some(f)) if far_first => -f,
                (Some(n), _) => n,
                (None, Some(f)) => -f,
                _ => 0.0,
            }
        };
        // Which side counts where both are said is up to the way of the block it
        // is in, and not to its own.
        let mut up = self.node(id).parent;
        while up != PAGE && self.is_in_lines(up) {
            up = self.node(up).parent;
        }
        let mode = match self.nodes.get(up as usize) {
            Some(n) => n.look.mode,
            None => look.mode,
        };
        let far = !mode.vertical && mode.reversed;
        [
            one(left, right, whole[0], far),
            one(top, bottom, whole[1], false),
        ]
    }
}
