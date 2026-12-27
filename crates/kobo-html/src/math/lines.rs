//! Setting an equation wider than the page over several lines.
//!
//! An equation is written for a sheet of paper, and a page in the hand is half
//! as wide. Shrinking one to fit was the only answer here, and nearly a third
//! of the displayed equations in a survey of papers were shrunk, some to a
//! third of the size of the words around them. A printer given a narrow
//! column breaks the equation instead, and there are old rules for where:
//! before a relation first, before a plus or a minus next, and inside
//! brackets only when nothing else will do.
//!
//! The rules are applied to the tree the typesetter lays out rather than to
//! the source, because only the tree knows that a sign inside a fraction is
//! not a place to stop, or that the minus of `-1` belongs to its number.

use ratex_layout::hbox::make_hbox;
use ratex_layout::layout_box::{VBoxChild, VBoxChildKind};
use ratex_layout::vbox::make_vbox;
use ratex_layout::{layout, LayoutBox, LayoutOptions};
use ratex_parser::parse_node::{AtomFamily, Measurement, Mode, ParseNode, StyleStr};
use ratex_types::math_style::MathStyle;
use std::collections::BTreeMap;

/// The least of its size an equation may be set at on one line. A reader
/// does not see a tenth, and one line says more at a glance than two.
pub(super) const LEAST_WHOLE: f64 = 0.9;

/// How much larger the type has to come out for breaking to be worth it.
const WORTH_IT: f64 = 0.05;

/// The sizes tried in turn when the lines do not fit at full size.
const SIZES: [f64; 9] = [1.0, 0.95, 0.9, 0.85, 0.8, 0.75, 0.7, 0.65, 0.6];

/// The most of the width a left-hand side may take for the relations after it
/// to be lined up under its own. A longer one would leave them no room.
const SHORT_SIDE: f64 = 0.3;

/// How far a line is set in when it carries on what the line above began:
/// the width of an equals sign and its spaces, so that a term stands under
/// the terms and not under the sign.
const HANGING: f64 = 1.33;

/// The blank between two lines, in ems.
const BETWEEN: f64 = 0.35;

/// A space this wide, in ems, was put there to keep two statements apart.
const STATEMENT_SPACE: f64 = 0.9;

/// Brackets holding less than this, in ems, are never broken inside: `1-x-y`
/// is read in one go, and in two halves it is read as something else.
const SMALL_BRACKETS: f64 = 9.0;

/// The size an equation may lose before it is broken inside its brackets, and
/// then before brackets that grow with their contents are taken apart.
const LEAST_OUTSIDE: f64 = 0.85;

/// More pieces than this is a table of numbers rather than an equation, and
/// weighing every way to break it is not worth the wait.
const MOST_PIECES: usize = 160;

/// How far into its brackets an equation may be broken.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Within {
    /// Not at all.
    Nothing,
    /// Inside those of one size.
    Plain,
    /// Inside the ones that grow with their contents too, whose two halves
    /// are then drawn apart.
    Tall,
}

/// What a symbol does in an equation, as far as breaking it is concerned.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    Term,
    Relation,
    Sign,
    /// A sign that multiplies.
    Product,
    Open,
    Close,
    /// A bar, which opens or closes and does not say which.
    Bar(char),
    Comma,
    Words,
    Space(f64),
}

/// How a line of a broken equation begins.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Begins {
    /// Where the equation does.
    Equation,
    /// At a relation.
    Relation,
    /// At a plus, a minus or a sign like them.
    Sign,
    /// At a sign that multiplies, which holds its two sides closer.
    Product,
    /// At a second statement, set off by a wide space.
    Statement,
    /// At words, such as "for all".
    Words,
    /// After a comma in a list.
    Item,
}

/// A stretch of an equation that no line may break.
#[derive(Debug)]
struct Piece {
    nodes: Vec<ParseNode>,
    begins: Begins,
    /// How many brackets it begins inside.
    depth: usize,
    /// Where the innermost of them opened, in the row it was cut from.
    opener: Option<usize>,
    width: f64,
}

/// One row of the author's own, which starts a line whatever the width.
struct Row {
    nodes: Vec<ParseNode>,
    /// Whether it opens an equation rather than carrying on the row above.
    opens: bool,
}

/// The page an equation is broken for, in pixels.
#[derive(Clone, Copy, Debug)]
pub(super) struct Page {
    pub em: f64,
    pub width: f64,
    pub height: f64,
}

/// Sets an equation over as many lines as it needs, and the size of type they
/// came out in. Nothing when it reads no better than the whole of it on one
/// line at `whole` of its size.
pub(super) fn broken(tree: &[ParseNode], page: Page, whole: f64) -> Option<(LayoutBox, f64)> {
    let mut best: Option<(LayoutBox, f64)> = None;
    for within in [Within::Nothing, Within::Plain, Within::Tall] {
        if let Some((set, size)) = set_over_lines(tree, page, within) {
            if size > best.as_ref().map_or(whole, |(_, size)| *size) + WORTH_IT {
                best = Some((set, size));
            }
        }
        if best
            .as_ref()
            .is_some_and(|(_, size)| *size >= LEAST_OUTSIDE)
        {
            break;
        }
    }
    best
}

fn set_over_lines(tree: &[ParseNode], page: Page, within: Within) -> Option<(LayoutBox, f64)> {
    let open = within == Within::Tall;
    let mut nodes = opened(tree, open);
    let number = take_number(&mut nodes).map(|number| laid_out(&number));
    let rows: Vec<(Vec<Piece>, bool)> = rows(nodes, open)
        .into_iter()
        .map(|row| (pieces(&row.nodes, within != Within::Nothing), row.opens))
        .filter(|(pieces, _)| !pieces.is_empty())
        .collect();
    let count: usize = rows.iter().map(|(pieces, _)| pieces.len()).sum();
    if !(2..=MOST_PIECES).contains(&count) {
        return None;
    }
    SIZES.iter().find_map(|&size| {
        let em = page.em * size;
        let width = page.width / em;
        let lines = lines(&rows, width)?;
        let set = stack(lines, number.clone(), width);
        (set.total_height() * em <= page.height).then_some((set, size))
    })
}

/// The lines every row breaks into at this width, each with how far it is set
/// in, or nothing when a piece is wider than the page.
fn lines(rows: &[(Vec<Piece>, bool)], width: f64) -> Option<Vec<(f64, LayoutBox)>> {
    let mut planned: Vec<(f64, &[Piece])> = Vec::new();
    let mut under = 0.0;
    for (pieces, opens) in rows {
        let opens = *opens || planned.is_empty();
        let relation = pieces.iter().position(Piece::is_outer_relation);
        let side: f64 = pieces[..relation.unwrap_or(0)]
            .iter()
            .map(|piece| piece.width)
            .sum();
        if opens {
            under = if side <= width * SHORT_SIDE {
                side
            } else {
                HANGING
            };
        }
        let starts = role(first_mark(&pieces[0].nodes));
        let mut hanging = Hanging::under(under, opens, starts);
        let mut found = breaks(pieces, &hanging, width);
        // Relations are lined up under the first one, unless the first one is
        // itself sent to the next line and there is nothing to line up under.
        let sent_down = relation.is_some_and(|relation| {
            relation > 0
                && found
                    .as_ref()
                    .is_none_or(|found| found.iter().any(|(from, _)| *from == relation))
        });
        if opens && sent_down && under > HANGING {
            under = HANGING;
            hanging = Hanging::under(under, opens, starts);
            found = breaks(pieces, &hanging, width);
        }
        planned.extend(
            found?
                .into_iter()
                .map(|(from, to)| (hanging.of(from, &pieces[from]), &pieces[from..to])),
        );
    }
    // Nothing is typeset until every row is known to fit: a page is tried at
    // several sizes, and typesetting is the slow part.
    planned
        .into_iter()
        .map(|(indent, pieces)| {
            let line = line(pieces);
            (indent + line.width <= width + 0.01).then_some((indent, line))
        })
        .collect()
}

/// Typesets the pieces of one line together.
fn line(pieces: &[Piece]) -> LayoutBox {
    // A sign with nothing before it is taken for the sign of a number and
    // closed up against it.
    let mut nodes = vec![nothing()];
    nodes.extend(pieces.iter().flat_map(|piece| piece.nodes.iter().cloned()));
    while nodes
        .last()
        .is_some_and(|node| matches!(role(node), Role::Space(_)))
    {
        nodes.pop();
    }
    laid_out(&nodes)
}

/// How far in each kind of line is set.
struct Hanging {
    first: f64,
    relation: f64,
    sign: f64,
}

impl Hanging {
    /// For a row whose relations go `under` that far in.
    fn under(under: f64, opens: bool, starts: Role) -> Self {
        Self {
            first: match starts {
                _ if opens => 0.0,
                Role::Relation => under,
                _ => under + HANGING,
            },
            relation: under,
            // Terms go under the terms, and a row that is all terms has no
            // relation for them to be set in from.
            sign: if starts == Role::Sign {
                0.0
            } else {
                under + HANGING
            },
        }
    }

    fn of(&self, at: usize, piece: &Piece) -> f64 {
        if at == 0 {
            return self.first;
        }
        match piece.begins {
            Begins::Equation => self.first,
            Begins::Relation => self.relation,
            Begins::Sign | Begins::Product | Begins::Item => self.sign,
            Begins::Statement => 0.0,
            Begins::Words => HANGING,
        }
    }
}

/// The best places to break a row: as few lines as will hold it, and among
/// those the ones a printer would choose.
#[allow(clippy::cast_precision_loss)]
fn breaks(pieces: &[Piece], hanging: &Hanging, width: f64) -> Option<Vec<(usize, usize)>> {
    // More than any set of worse places to break, so that a line is never
    // added for the sake of a better one.
    const A_LINE: f64 = 400.0;
    let torn = torn_from_its_side(pieces, width);
    let mut best: Vec<Option<(f64, usize)>> = vec![None; pieces.len() + 1];
    best[0] = Some((0.0, 0));
    for to in 1..=pieces.len() {
        let mut taken = 0.0;
        for from in (0..to).rev() {
            taken += pieces[from].width;
            let room = width - hanging.of(from, &pieces[from]);
            if taken > room {
                break;
            }
            let Some((before, _)) = best[from] else {
                continue;
            };
            let piece = &pieces[from];
            let mut cost = A_LINE + before;
            if from > 0 {
                cost += match piece.begins {
                    Begins::Equation | Begins::Relation | Begins::Statement => 0.0,
                    Begins::Words => 15.0,
                    Begins::Sign => 20.0,
                    Begins::Product => 35.0,
                    Begins::Item => 50.0,
                } + 40.0 * piece.depth as f64
                    + torn[from];
            }
            if to < pieces.len() {
                cost += 15.0 * ((room - taken) / room).powi(2);
            }
            if best[to].is_none_or(|(least, _)| cost < least) {
                best[to] = Some((cost, from));
            }
        }
    }
    let mut found = Vec::new();
    let mut to = pieces.len();
    while to > 0 {
        let (_, from) = best[to]?;
        found.push((from, to));
        to = from;
    }
    found.reverse();
    Some(found)
}

/// What it costs to break before each piece on account of the left-hand side
/// of its equation.
///
/// A little before the sign of an equation whose left-hand side is short,
/// which then stands alone on its line, and a little inside one that is long
/// when the line could have ended at the sign. Much before the sign of a
/// second equation: the end of a line that says `a=b, c` is no place to learn
/// that `c` was about to be equal to something.
fn torn_from_its_side(pieces: &[Piece], width: f64) -> Vec<f64> {
    let last = pieces.iter().rposition(Piece::is_outer_relation);
    let mut related = false;
    let mut later = false;
    let mut side = 0.0;
    pieces
        .iter()
        .enumerate()
        .map(|(at, piece)| {
            if piece.depth == 0 && matches!(piece.begins, Begins::Statement | Begins::Item) {
                (related, later) = (false, true);
            }
            let before = side;
            side += piece.width;
            if related || last.is_none_or(|last| at > last) {
                return 0.0;
            }
            if !piece.is_outer_relation() {
                return if later { 0.0 } else { 30.0 };
            }
            related = true;
            if later {
                150.0
            } else if before <= width * SHORT_SIDE {
                25.0
            } else {
                0.0
            }
        })
        .collect()
}

/// Puts the lines one under another, with the equation's number at the right
/// of the last, or under it when there is no room beside it.
fn stack(lines: Vec<(f64, LayoutBox)>, number: Option<LayoutBox>, width: f64) -> LayoutBox {
    let mut lines = lines;
    let mut widest = lines
        .iter()
        .map(|(indent, line)| indent + line.width)
        .fold(0.0, f64::max);
    if let Some(number) = number {
        widest = width;
        let beside = lines
            .last()
            .map(|(indent, line)| width - indent - line.width - number.width);
        match beside {
            Some(blank) if blank >= 1.0 => {
                if let Some((indent, line)) = lines.pop() {
                    let kern = LayoutBox::new_kern(blank);
                    lines.push((indent, make_hbox(vec![line, kern, number])));
                }
            }
            _ => lines.push(((width - number.width).max(0.0), number)),
        }
    }
    let mut children = Vec::with_capacity(lines.len() * 2);
    for (indent, mut line) in lines {
        if !children.is_empty() {
            children.push(VBoxChild {
                kind: VBoxChildKind::Kern(BETWEEN),
                shift: 0.0,
            });
        }
        // Lines of small letters are kept as far apart as lines of tall ones.
        line.height = line.height.max(0.7);
        line.depth = line.depth.max(0.25);
        children.push(VBoxChild {
            kind: VBoxChildKind::Box(Box::new(line)),
            shift: indent,
        });
    }
    let mut set = make_vbox(children);
    set.width = widest;
    set
}

fn laid_out(nodes: &[ParseNode]) -> LayoutBox {
    layout(
        nodes,
        &LayoutOptions {
            style: MathStyle::Display,
            ..LayoutOptions::default()
        },
    )
}

/// The symbols of an equation, out of the wrappers that only say how to set
/// what is in them. With `open`, out of grouping braces and of brackets that
/// grow with their contents as well.
fn opened(nodes: &[ParseNode], open: bool) -> Vec<ParseNode> {
    let mut out = Vec::with_capacity(nodes.len());
    let alone = nodes.len() == 1;
    for node in nodes {
        match node {
            ParseNode::Styling {
                style: StyleStr::Display,
                body,
                ..
            } => out.extend(opened(body, open)),
            // A comma or a sign alone in braces was put there to lose the
            // space it would have had.
            ParseNode::OrdGroup { body, .. } if alone || (open && body.len() > 1) => {
                out.extend(opened(body, open));
            }
            ParseNode::LeftRight {
                mode,
                body,
                left,
                right,
                right_color,
                loc,
            } if open && can_come_apart(body) => {
                let half = |left: &str, right: &str| ParseNode::LeftRight {
                    mode: *mode,
                    body: vec![as_tall_as(body)],
                    left: left.to_owned(),
                    right: right.to_owned(),
                    right_color: right_color.clone(),
                    loc: loc.clone(),
                };
                out.push(half(left, "."));
                out.extend(opened(body, open));
                out.push(half(".", right));
            }
            other => out.push(other.clone()),
        }
    }
    out
}

/// Whether brackets hold a line of symbols with somewhere to break it, and no
/// bar in the middle or rows of a table that they have to be as tall as.
fn can_come_apart(body: &[ParseNode]) -> bool {
    let body = opened(body, false);
    let held =
        |node: &ParseNode| matches!(node, ParseNode::Middle { .. } | ParseNode::Array { .. });
    !body.iter().any(held) && cut(&body).0.len() > 1
}

/// Something with the height of `body` that shows nothing and takes no room.
fn as_tall_as(body: &[ParseNode]) -> ParseNode {
    ParseNode::VPhantom {
        mode: Mode::Math,
        body: Box::new(group(body.to_vec())),
        loc: None,
    }
}

const fn group(body: Vec<ParseNode>) -> ParseNode {
    ParseNode::OrdGroup {
        mode: Mode::Math,
        body,
        semisimple: None,
        loc: None,
    }
}

const fn nothing() -> ParseNode {
    group(Vec::new())
}

/// Takes the number off the end of an equation: a wide space, then brackets
/// and nothing after them.
fn take_number(nodes: &mut Vec<ParseNode>) -> Option<Vec<ParseNode>> {
    let space = nodes
        .iter()
        .rposition(|node| matches!(role(node), Role::Space(width) if width >= 1.9))?;
    let number = &nodes[space + 1..];
    let brackets = matches!(number.first().map(role), Some(Role::Open))
        && number
            .iter()
            .filter(|node| role(node) == Role::Open)
            .count()
            == 1
        && matches!(number.last().map(role), Some(Role::Close));
    if space == 0 || !brackets {
        return None;
    }
    let number = nodes.split_off(space + 1);
    nodes.pop();
    Some(number)
}

/// The rows the author set an equation in, or the whole of it as one.
fn rows(nodes: Vec<ParseNode>, open: bool) -> Vec<Row> {
    let breaks = |node: &ParseNode| matches!(node, ParseNode::Cr { .. });
    let one = |nodes: Vec<ParseNode>| {
        nodes
            .split(breaks)
            .filter(|nodes| !nodes.is_empty())
            .map(|nodes| Row {
                opens: !carries_on(first_mark(nodes)),
                nodes: nodes.to_vec(),
            })
            .collect()
    };
    let [ParseNode::Array {
        body,
        hlines_before_row,
        col_separation_type,
        ..
    }] = nodes.as_slice()
    else {
        return one(nodes);
    };
    let columns = body.iter().map(Vec::len).max().unwrap_or(0);
    let ruled = hlines_before_row.iter().any(|lines| !lines.is_empty());
    let aligned = col_separation_type
        .as_deref()
        .is_some_and(|kind| kind.starts_with("align") || kind.starts_with("gather"));
    if ruled || !(columns == 1 || aligned) {
        return one(nodes);
    }
    body.iter()
        .map(|cells| {
            let mut nodes = Vec::new();
            let mut opens = false;
            for (column, cell) in cells.iter().enumerate() {
                let cell: Vec<ParseNode> = opened(std::slice::from_ref(cell), open)
                    .into_iter()
                    .filter(|node| !is_nothing(node))
                    .collect();
                if column == 0 {
                    opens = cell.first().is_some_and(|node| !carries_on(node));
                } else if column % 2 == 0 && !cell.is_empty() && !nodes.is_empty() {
                    // The next of several equations sharing the row.
                    nodes.push(wide_space());
                }
                nodes.extend(cell);
            }
            Row { nodes, opens }
        })
        .collect()
}

/// Whether a row beginning with this goes on with the row above it.
fn carries_on(node: &ParseNode) -> bool {
    matches!(role(node), Role::Relation | Role::Sign | Role::Product)
}

fn wide_space() -> ParseNode {
    ParseNode::Kern {
        mode: Mode::Math,
        dimension: Measurement {
            number: 1.0,
            unit: "em".to_owned(),
        },
        loc: None,
    }
}

fn is_nothing(node: &ParseNode) -> bool {
    matches!(node, ParseNode::OrdGroup { body, .. } if body.is_empty())
}

fn first_mark(nodes: &[ParseNode]) -> &ParseNode {
    nodes
        .iter()
        .find(|node| !is_nothing(node) && !matches!(role(node), Role::Space(_)))
        .unwrap_or(&nodes[0])
}

/// Cuts a row at every place a line could begin, and says where the bracket
/// at each place closes.
fn cut(nodes: &[ParseNode]) -> (Vec<Piece>, Vec<usize>) {
    let roles: Vec<Role> = nodes.iter().map(role).collect();
    let paired = |bar: char| roles.iter().filter(|role| **role == Role::Bar(bar)).count() % 2 == 0;
    let mut out: Vec<Piece> = Vec::new();
    // What is open where the row has got to: the mark that opened it, and
    // where that stands.
    let mut open: Vec<(char, usize)> = Vec::new();
    let mut closed_at = vec![nodes.len(); nodes.len()];
    let mut before: Option<Role> = None;
    let mut space = 0.0;
    for (at, (node, &found)) in nodes.iter().zip(&roles).enumerate() {
        if let Role::Space(width) = found {
            space += width;
            match out.last_mut() {
                Some(piece) => piece.nodes.push(node.clone()),
                None => out.push(Piece::beginning(Begins::Equation, &open, node)),
            }
            continue;
        }
        let role = match found {
            // The colon of a function belongs to its name.
            Role::Relation if is_colon(node) && roles.get(at + 1) != Some(&Role::Relation) => {
                Role::Comma
            }
            Role::Bar(bar) if !paired(bar) => Role::Term,
            Role::Bar(bar) if open.last().is_some_and(|(mark, _)| *mark == bar) => Role::Close,
            Role::Bar(_) => Role::Open,
            Role::Sign | Role::Product if binds_what_follows(before) => Role::Term,
            role => role,
        };
        match (begins(before, role, space), out.last_mut()) {
            (None, Some(piece)) => piece.nodes.push(node.clone()),
            (begins, _) => out.push(Piece::beginning(
                begins.unwrap_or(Begins::Equation),
                &open,
                node,
            )),
        }
        match (found, role) {
            (Role::Bar(bar), Role::Open) => open.push((bar, at)),
            (_, Role::Open) => open.push(('(', at)),
            (Role::Bar(_), Role::Close) => {
                if let Some((_, from)) = open.pop() {
                    closed_at[from] = at;
                }
            }
            // A bar left open inside brackets closes with them: the one in a
            // conditional probability never had another.
            (_, Role::Close) => {
                while let Some((mark, from)) = open.pop() {
                    closed_at[from] = at;
                    if mark == '(' {
                        break;
                    }
                }
            }
            _ => {}
        }
        before = Some(role);
        space = 0.0;
    }
    (out, closed_at)
}

/// The pieces of a row, each as large as it may be and measured. Places
/// inside brackets count only with `inside`, and only in long ones.
fn pieces(nodes: &[ParseNode], inside: bool) -> Vec<Piece> {
    let (cut, closed_at) = cut(nodes);
    let mut long: BTreeMap<usize, bool> = BTreeMap::new();
    let mut breaks_inside = |from: usize| {
        inside
            && *long.entry(from).or_insert_with(|| {
                let to = closed_at[from].min(nodes.len() - 1);
                laid_out(&nodes[from..=to]).width >= SMALL_BRACKETS
            })
    };
    let mut kept: Vec<Piece> = Vec::with_capacity(cut.len());
    for piece in cut {
        match kept.last_mut() {
            Some(last) if piece.opener.is_some_and(|from| !breaks_inside(from)) => {
                last.nodes.extend(piece.nodes);
            }
            _ => kept.push(piece),
        }
    }
    for piece in &mut kept {
        piece.nodes.insert(0, nothing());
        piece.width = laid_out(&piece.nodes).width;
        piece.nodes.remove(0);
    }
    kept
}

/// Whether a sign after `before` is the sign of what comes next, and not one
/// that joins two things.
const fn binds_what_follows(before: Option<Role>) -> bool {
    matches!(
        before,
        None | Some(Role::Open | Role::Relation | Role::Sign | Role::Product | Role::Comma)
    )
}

/// How a line would begin at `role`, or nothing where no line may.
fn begins(before: Option<Role>, role: Role, space: f64) -> Option<Begins> {
    match (before?, role) {
        (Role::Open, _) | (_, Role::Close) | (Role::Relation, Role::Relation) => None,
        (_, Role::Relation) => Some(Begins::Relation),
        (_, Role::Sign) => Some(Begins::Sign),
        (_, Role::Product) => Some(Begins::Product),
        (Role::Relation | Role::Sign | Role::Product | Role::Words, _) | (_, Role::Comma) => None,
        (_, Role::Words) if space < STATEMENT_SPACE => Some(Begins::Words),
        _ if space >= STATEMENT_SPACE => Some(Begins::Statement),
        (Role::Comma, _) => Some(Begins::Item),
        _ => None,
    }
}

impl Piece {
    fn beginning(begins: Begins, open: &[(char, usize)], node: &ParseNode) -> Self {
        Self {
            nodes: vec![node.clone()],
            begins,
            depth: open.len(),
            opener: open.last().map(|(_, at)| *at),
            width: 0.0,
        }
    }

    fn is_outer_relation(&self) -> bool {
        self.begins == Begins::Relation && self.depth == 0
    }
}

fn is_colon(node: &ParseNode) -> bool {
    matches!(node, ParseNode::Atom { text, .. } if text == ":")
}

fn role(node: &ParseNode) -> Role {
    match node {
        ParseNode::Atom { family, text, .. } => match family {
            // The bar of a set or of a condition reads as part of what it
            // stands in.
            AtomFamily::Rel if text == "\\mid" || text == "∣" => Role::Term,
            AtomFamily::Rel => Role::Relation,
            AtomFamily::Bin => match text.as_str() {
                "\\cdot" | "\\times" | "\\otimes" | "\\circ" | "\\ast" | "*" | "\\bullet"
                | "\\star" | "\\odot" | "\\div" => Role::Product,
                _ => Role::Sign,
            },
            AtomFamily::Open => Role::Open,
            AtomFamily::Close => Role::Close,
            AtomFamily::Punct => Role::Comma,
            AtomFamily::Inner => Role::Term,
        },
        ParseNode::XArrow { .. } => Role::Relation,
        ParseNode::MClass { mclass, .. } => named(mclass),
        ParseNode::DelimSizing { mclass, delim, .. } => match named(mclass) {
            Role::Term if mclass == "mord" => bracket(delim),
            role => role,
        },
        ParseNode::LeftRight { left, right, .. } if right == "." && left != "." => half(node),
        ParseNode::LeftRight { left, right, .. } if left == "." && right != "." => half(node),
        ParseNode::HtmlMathMl { html, .. } => html.first().map_or(Role::Term, role),
        // A relation with a note above it is still a relation, and a bracket
        // with a power on it still closes.
        ParseNode::SupSub {
            base: Some(base), ..
        } => match role(base) {
            Role::Words | Role::Space(_) | Role::Comma => Role::Term,
            role => role,
        },
        ParseNode::TextOrd { text, .. } => bracket(text),
        ParseNode::Text { body, .. } if body.len() > 2 => Role::Words,
        ParseNode::Kern { dimension, .. } => Role::Space(match dimension.unit.as_str() {
            "em" => dimension.number,
            "mu" => dimension.number / 18.0,
            _ => 0.0,
        }),
        ParseNode::SpacingNode { text, .. } => {
            Role::Space(if text == "\\nobreak" { 0.0 } else { 0.25 })
        }
        _ => Role::Term,
    }
}

/// Which half of a pair of brackets this is, when the pair was taken apart
/// here. An author's own lone brace, in front of a list of cases, holds
/// what it opens and is a term like any other.
fn half(node: &ParseNode) -> Role {
    let ParseNode::LeftRight { body, right, .. } = node else {
        return Role::Term;
    };
    match body.as_slice() {
        [ParseNode::VPhantom { .. }] if right == "." => Role::Open,
        [ParseNode::VPhantom { .. }] => Role::Close,
        _ => Role::Term,
    }
}

fn named(class: &str) -> Role {
    match class {
        "mrel" => Role::Relation,
        "mbin" => Role::Sign,
        "mopen" => Role::Open,
        "mclose" => Role::Close,
        "mpunct" => Role::Comma,
        _ => Role::Term,
    }
}

fn bracket(mark: &str) -> Role {
    match mark {
        "(" | "[" | "\\{" | "\\lbrace" | "\\lbrack" | "\\langle" | "\\lfloor" | "\\lceil"
        | "\\lvert" | "\\lVert" => Role::Open,
        ")" | "]" | "\\}" | "\\rbrace" | "\\rbrack" | "\\rangle" | "\\rfloor" | "\\rceil"
        | "\\rvert" | "\\rVert" => Role::Close,
        "|" | "\\vert" => Role::Bar('|'),
        "\\|" | "\\Vert" | "∥" => Role::Bar('‖'),
        _ => Role::Term,
    }
}

#[cfg(test)]
mod tests {
    use super::{breaks, broken, lines, opened, pieces, rows, take_number, Begins, Hanging, Page};
    use crate::math::read;

    const PAGE: Page = Page {
        em: 37.0,
        width: 900.0,
        height: 1060.0,
    };

    /// How each line of a broken equation begins.
    fn begins(latex: &str, width: f64) -> Vec<Begins> {
        let row = pieces(&opened(&read(latex).unwrap(), false), true);
        let hanging = Hanging {
            first: 0.0,
            relation: 1.0,
            sign: 2.0,
        };
        breaks(&row, &hanging, width)
            .expect("no way to break it")
            .into_iter()
            .map(|(from, _)| row[from].begins)
            .collect()
    }

    fn cuts(latex: &str) -> Vec<(Begins, usize)> {
        pieces(&opened(&read(latex).unwrap(), false), true)
            .iter()
            .map(|piece| (piece.begins, piece.depth))
            .collect()
    }

    #[test]
    fn an_equation_breaks_at_its_relations_before_its_signs() {
        let latex = "f(x)=aaaa+bbbb+cccc=dddd+eeee+ffff=gggg+hhhh";
        assert_eq!(
            begins(latex, 12.0),
            [Begins::Equation, Begins::Relation, Begins::Relation]
        );
    }

    #[test]
    fn a_long_sum_breaks_before_a_sign_and_never_after_one() {
        let latex =
            r"S=\alpha_{1}x_{1}+\alpha_{2}x_{2}+\alpha_{3}x_{3}-\alpha_{4}x_{4}+\alpha_{5}x_{5}";
        let lines = begins(latex, 9.0);
        assert!(
            lines.len() > 1 && lines[1..].iter().all(|line| *line == Begins::Sign),
            "{lines:?}"
        );
    }

    #[test]
    fn the_sign_of_a_number_is_not_a_place_to_stop() {
        assert_eq!(cuts("x=-1"), [(Begins::Equation, 0), (Begins::Relation, 0)]);
        assert_eq!(cuts(r"y-|-x|").len(), 2);
        assert_eq!(cuts(r"a\times-b").len(), 2);
    }

    #[test]
    fn two_relations_side_by_side_stay_together() {
        assert_eq!(cuts("a:=b").len(), 2);
        assert_eq!(cuts(r"a\not=b").len(), 2);
        assert_eq!(cuts(r"a\neq b").len(), 2);
    }

    #[test]
    fn a_break_inside_brackets_knows_how_deep_it_is() {
        assert_eq!(
            cuts(
                r"a+(bbbbbbbbbbbbb+ccccccccccccc)+\|dddddddddddddd-eeeeeeeeeeeee\|+P(ffffffffff|gggggggggg)+h"
            ),
            [
                (Begins::Equation, 0),
                (Begins::Sign, 0),
                (Begins::Sign, 1),
                (Begins::Sign, 0),
                (Begins::Sign, 1),
                (Begins::Sign, 0),
                (Begins::Sign, 0),
            ]
        );
    }

    #[test]
    fn a_short_pair_of_brackets_is_never_broken_inside() {
        assert_eq!(cuts("a+(1-x-y)").len(), 2);
        assert_eq!(cuts("f(x,y)").len(), 1);
    }

    #[test]
    fn a_bar_with_an_index_on_it_still_closes() {
        assert_eq!(cuts(r"a\|b-c\|_{2}+\|d-e\|^{2}").len(), 2);
    }

    #[test]
    fn a_long_left_hand_side_ends_its_line_at_the_sign() {
        let latex = "aaaaa+bbbbb-ccccc=ddddd+eeeee+fff";
        assert_eq!(begins(latex, 12.0), [Begins::Equation, Begins::Relation]);
    }

    #[test]
    fn a_second_equation_on_the_line_is_not_torn_from_its_own_sign() {
        let latex = r"R(t,x)=r(t,x)-\psi(y)dy,\qquad S(t,x)=s(t,x)-\psi(y)dy";
        assert_eq!(begins(latex, 16.0), [Begins::Equation, Begins::Statement]);
        let latex = r"L=MN,\qquad\text{where}\quad\rho=\frac{1}{4}aaaaaaaa";
        assert_eq!(begins(latex, 12.0), [Begins::Equation, Begins::Statement]);
    }

    #[test]
    fn what_is_inside_a_fraction_or_an_index_is_never_cut() {
        assert_eq!(cuts(r"\frac{a+b=c}{d+e}").len(), 1);
        assert_eq!(cuts(r"x_{i=1,j+k}").len(), 1);
        assert_eq!(cuts(r"\sum_{i=1}^{n+1}x_{i}").len(), 1);
    }

    #[test]
    fn the_number_of_an_equation_is_taken_off_its_end_and_nothing_else_is() {
        let number = |latex: &str| take_number(&mut opened(&read(latex).unwrap(), false)).is_some();
        assert!(number(r"a=b\qquad(12)"));
        assert!(number(r"\displaystyle a=b\qquad(A.10)"));
        assert!(!number(r"a=b,\qquad f(x)=(c)"));
        assert!(!number(r"a=b\quad(12)"));
    }

    #[test]
    fn the_rows_an_author_wrote_are_kept_as_lines() {
        let latex = r"\begin{split}a&=b\\ &=c+d\\ e&=f\end{split}";
        let rows = rows(opened(&read(latex).unwrap(), false), false);
        let opens: Vec<bool> = rows.iter().map(|row| row.opens).collect();
        assert_eq!(opens, [true, false, true]);
        let rows: Vec<_> = rows
            .into_iter()
            .map(|row| (pieces(&row.nodes, true), row.opens))
            .collect();
        let set = lines(&rows, 24.0).unwrap();
        assert_eq!(set.len(), 3);
        assert!(set[0].0 == 0.0 && set[1].0 > 0.0 && set[2].0 == 0.0);
    }

    #[test]
    fn a_line_break_in_the_source_starts_a_line() {
        let nodes = opened(&read(r"a=b+c\\ =d\\ e=f").unwrap(), false);
        let opens: Vec<bool> = rows(nodes, false).iter().map(|row| row.opens).collect();
        assert_eq!(opens, [true, false, true]);
    }

    #[test]
    fn a_wide_equation_is_set_at_full_size_and_stays_inside_the_page() {
        for latex in [
            r"L^{\prime}=M_{-}M_{+}=L(\rho_{-})L(\rho_{+}),\qquad\text{where}\quad\rho_{\pm}=\frac{1}{4}\left(\alpha\pm\sqrt{4c_{1}-3\alpha^{2}}\right).\qquad(37)",
            r"\overset{(a)}{\leq}\tau_{x}\alpha_{0}^{-2}\|x^{0}-x\|^{2}+\frac{1}{2\eta_{y}}\|y^{0}-y\|^{2}+\frac{1}{2\eta_{z}}\|\hat{z}^{0}-z\|^{2}+\frac{1}{2\eta_{z}}\|\eta_{z}^{0}m^{0}\|^{2}_{\mathbf{P}}",
            r"(1,1,[{\text{I}}]),(1,1,[{\text{II}}]),(1,1,[{\text{III}}]),(1,1,[\infty_{1}]),(1,1,[\infty_{\omega}]),(1,1,[\infty_{\bar{\omega}}]).",
        ] {
            let (set, size) = broken(&read(latex).unwrap(), PAGE, 0.7).expect(latex);
            assert!((size - 1.0).abs() < 1e-9, "{size}: {latex}");
            assert!(set.width * PAGE.em <= PAGE.width + 1.0, "{latex}");
            assert!(set.total_height() * PAGE.em <= PAGE.height, "{latex}");
        }
    }

    #[test]
    fn tall_brackets_come_apart_only_when_nothing_else_will_do() {
        let term = r"\frac{\alpha_{i}\beta_{j}}{\gamma_{k}}x_{i}y_{j}";
        let latex = format!(r"\left({term}+{term}+{term}+{term}+{term}+{term}\right)");
        let (set, size) = broken(&read(&latex).unwrap(), PAGE, 0.5).expect("kept shut");
        assert!((size - 1.0).abs() < 1e-9 && set.width * PAGE.em <= 901.0);
        let cases = r"f=\left\{\begin{array}{ll}a+b&c\\ d&e\end{array}\right.";
        assert_eq!(cuts(cases).len(), 2, "a list of cases is one thing");
    }

    #[test]
    fn an_equation_with_nowhere_to_break_is_left_as_it_was() {
        let latex = r"\frac{aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa+bbbbbbbbbbbbbbbbbbbbbbbbb}{c}";
        assert!(broken(&read(latex).unwrap(), PAGE, 0.6).is_none());
    }
}
