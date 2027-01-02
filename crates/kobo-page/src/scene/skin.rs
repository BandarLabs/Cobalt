//! What an element's styles say about how its box is painted.

use super::read::{self, color, is_clear, number, parts, px, size, Picture, Shadow, Size, CLEAR};
use crate::css::cascade::{self, Key, Names};
use crate::css::matrix::{self, M};
use crate::css::value::{tokens, Cur};
use crate::css::will::Will;
use crate::css::{compute, grammar, props};
use kobo_dom::token::Token;
use kobo_flow::style::Radius;
use kobo_js::Vm;
use kobo_paint::raster::Blend;
use kobo_paint::scene::{Bend, Color, DropShadow, LineStyle, Tint};
use std::rc::Rc;
use std::sync::OnceLock;

macro_rules! names {
    ($($id:ident $name:literal)*) => {
        /// The properties that are read here.
        #[allow(non_camel_case_types)]
        #[derive(Clone, Copy, PartialEq)]
        pub enum P { $($id),* }
        const NAMES: &[&str] = &[$($name),*];
    };
}
names! {
    Appearance "appearance"
    BackgroundAttachment "background-attachment"
    BackgroundBlendMode "background-blend-mode"
    TextFillColor "-webkit-text-fill-color"
    TextStrokeColor "-webkit-text-stroke-color"
    TextStrokeWidth "-webkit-text-stroke-width"
    BackgroundClip "background-clip"
    BackgroundColor "background-color"
    BackgroundImage "background-image"
    BackgroundOrigin "background-origin"
    BackgroundPositionX "background-position-x"
    BackgroundPositionY "background-position-y"
    BackgroundRepeat "background-repeat"
    BackgroundSize "background-size"
    BorderTopColor "border-top-color"
    BorderRightColor "border-right-color"
    BorderBottomColor "border-bottom-color"
    BorderLeftColor "border-left-color"
    BorderTopStyle "border-top-style"
    BorderRightStyle "border-right-style"
    BorderBottomStyle "border-bottom-style"
    BorderLeftStyle "border-left-style"
    BorderTopWidth "border-top-width"
    BorderRightWidth "border-right-width"
    BorderBottomWidth "border-bottom-width"
    BorderLeftWidth "border-left-width"
    BorderTopLeft "border-top-left-radius"
    BorderTopRight "border-top-right-radius"
    BorderBottomRight "border-bottom-right-radius"
    BorderBottomLeft "border-bottom-left-radius"
    BendTopLeft "corner-top-left-shape"
    BendTopRight "corner-top-right-shape"
    BendBottomRight "corner-bottom-right-shape"
    BendBottomLeft "corner-bottom-left-shape"
    BorderCollapse "border-collapse"
    BorderImageSource "border-image-source"
    BorderImageSlice "border-image-slice"
    BorderImageWidth "border-image-width"
    BorderImageOutset "border-image-outset"
    BorderImageRepeat "border-image-repeat"
    BoxShadow "box-shadow"
    Clip "clip"
    ClipPath "clip-path"
    Color "color"
    ColumnRuleBreak "column-rule-break"
    ColumnRuleColor "column-rule-color"
    ColumnRuleStyle "column-rule-style"
    ColumnRuleWidth "column-rule-width"
    RowRuleBreak "row-rule-break"
    RowRuleColor "row-rule-color"
    RowRuleStyle "row-rule-style"
    RowRuleWidth "row-rule-width"
    CounterIncrement "counter-increment"
    CounterReset "counter-reset"
    CounterSet "counter-set"
    Direction "direction"
    Content "content"
    Display "display"
    TransformBox "transform-box"
    EmptyCells "empty-cells"
    Filter "filter"
    BackdropFilter "backdrop-filter"
    BackfaceVisibility "backface-visibility"
    Isolation "isolation"
    ListStyleImage "list-style-image"
    ListStylePosition "list-style-position"
    ListStyleType "list-style-type"
    MaskComposite "mask-composite"
    MaskImage "mask-image"
    MaskPosition "mask-position"
    MaskSize "mask-size"
    MaskRepeat "mask-repeat"
    MaskOrigin "mask-origin"
    MaskClip "mask-clip"
    MaskMode "mask-mode"
    MixBlendMode "mix-blend-mode"
    ObjectFit "object-fit"
    ObjectPosition "object-position"
    ImageAnimation "image-animation"
    ImageRendering "image-rendering"
    OffsetPath "offset-path"
    Opacity "opacity"
    OutlineColor "outline-color"
    OutlineOffset "outline-offset"
    OutlineStyle "outline-style"
    OutlineWidth "outline-width"
    OverflowX "overflow-x"
    OverflowY "overflow-y"
    Perspective "perspective"
    PerspectiveOrigin "perspective-origin"
    PointerEvents "pointer-events"
    Position "position"
    Quotes "quotes"
    Rotate "rotate"
    Scale "scale"
    TextDecorationColor "text-decoration-color"
    TextDecorationInset "text-decoration-inset"
    TextDecorationLine "text-decoration-line"
    TextDecorationSkipInk "text-decoration-skip-ink"
    TextDecorationStyle "text-decoration-style"
    TextDecorationThickness "text-decoration-thickness"
    TextEmphasisColor "text-emphasis-color"
    TextEmphasisStyle "text-emphasis-style"
    TextOverflow "text-overflow"
    TextSecurity "-webkit-text-security"
    TextShadow "text-shadow"
    TextTransform "text-transform"
    TextUnderlineOffset "text-underline-offset"
    TextUnderlinePosition "text-underline-position"
    FontVariantCaps "font-variant-caps"
    Transform "transform"
    TransformOrigin "transform-origin"
    TransformStyle "transform-style"
    Translate "translate"
    Visibility "visibility"
    Width "width"
    Height "height"
    WillChange "will-change"
    WritingMode "writing-mode"
    ZIndex "z-index"
}
pub fn id(p: P) -> u16 {
    static IDS: OnceLock<Vec<u16>> = OnceLock::new();
    IDS.get_or_init(|| NAMES.iter().map(|n| props::id(n)).collect())[p as usize]
}
/// The computed value.
pub fn get(vm: &mut Vm, k: Key, p: P) -> Rc<str> {
    cascade::value(vm, k, id(p))
}

/// Which part of a box something goes by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Border,
    Padding,
    Content,
    /// Only where there are letters.
    Text,
    /// Only where its border is.
    Edge,
    /// Where its border is and where there are letters.
    EdgeAndText,
    /// Everywhere, also beside the box.
    Everywhere,
}
impl Area {
    pub fn is_in_letters(self) -> bool {
        matches!(self, Area::Text | Area::EdgeAndText)
    }
    pub fn is_in_edge(self) -> bool {
        matches!(self, Area::Edge | Area::EdgeAndText)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repeat {
    No,
    Yes,
    /// As many as go in whole, made to fit.
    Round,
    /// As many as go in whole, with room between them.
    Space,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Fit {
    Sizes([Size; 2]),
    Contain,
    Cover,
}
/// One picture of a background.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub picture: Picture,
    /// Its place in the list.
    pub nth: usize,
    pub at: [Size; 2],
    pub fit: Fit,
    pub repeat: [Repeat; 2],
    pub origin: Area,
    pub clip: Area,
    /// It stays where it is on the screen, as large as that, while the box
    /// that shows a part of it goes by.
    pub still: bool,
    /// How it is mixed with those under it.
    pub blend: Blend,
    /// As a mask it lets through as much as it is bright.
    pub by_light: bool,
    /// Its dots keep their edges where it is drawn larger.
    pub coarse: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    pub width: f32,
    pub style: LineStyle,
    pub color: Color,
    pub offset: f32,
}
/// What hides parts of a box.
#[derive(Clone, Debug, PartialEq)]
pub enum Cut {
    Inset([Size; 4], [[Size; 2]; 4]),
    /// The radii, the middle, and whether it is a circle.
    Ellipse([Wide; 2], [Size; 2], bool),
    /// The corners, and whether what they go around twice is left out.
    Polygon(Vec<[Size; 2]>, bool),
    /// A `path()` or a `shape()` as it was written, and how much larger the
    /// numbers of a path are.
    Line(Box<str>, f32),
}
/// How far a circle or an ellipse goes, before the size of the box is known.
#[derive(Clone, Debug, PartialEq)]
pub enum Wide {
    Of(Size),
    /// To a side or a corner.
    To(Radius),
}
impl Wide {
    pub fn within(&self, whole: f32) -> Radius {
        match self {
            Wide::Of(s) => Radius::Is([s.of(whole), 0.0]),
            Wide::To(r) => *r,
        }
    }
}
/// The part of a box that a shape is measured by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Within {
    Margin,
    #[default]
    Border,
    /// Along the middle of the border.
    HalfBorder,
    Padding,
    Content,
}
/// What a `clip-path` leaves.
#[derive(Clone, Debug, PartialEq)]
pub struct Clipping {
    /// `None` for the box itself, with its round corners.
    pub shape: Option<Cut>,
    pub within: Within,
}
/// How far the parts of a border picture reach into the box.
#[derive(Clone, Debug, PartialEq)]
pub enum Reach {
    /// So many times as far as the border.
    Times(f32),
    Size(Size),
    /// As far as the part of the picture is large.
    Auto,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Slice {
    Dots(f32),
    Share(f32),
}
/// A picture in place of a border. Sides go top, right, bottom, left.
#[derive(Clone, Debug, PartialEq)]
pub struct BorderPicture {
    pub picture: Picture,
    pub slices: [Slice; 4],
    /// The middle is painted too.
    pub fills: bool,
    pub widths: [Reach; 4],
    pub outsets: [Reach; 4],
    /// `None` for one that is stretched.
    pub repeat: [Option<Repeat>; 2],
    /// Its dots keep their edges where it is drawn larger.
    pub coarse: bool,
}

/// Everything that makes a box or what is in it look other than usual. Most
/// boxes have none of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Effects {
    pub opacity: f32,
    /// The parts of the transform, to be read once the box has a size.
    pub transform: Option<Rc<Moves>>,
    pub filter: Option<[f32; 4]>,
    pub tint: Option<Rc<[Tint]>>,
    /// How soft it is.
    pub blur: f32,
    /// How soft what is behind it is seen through it, and with which colors.
    pub glass: Option<Glass>,
    pub shadow: Option<DropShadow>,
    pub cut: Option<Clipping>,
    pub blend: Blend,
    pub turned: Option<Turned>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Glass {
    pub blur: f32,
    pub amounts: [f32; 4],
    pub tint: Option<Rc<[Tint]>>,
}
/// How a box stands in space, or lets others stand there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Turned {
    /// What is in it is in the same space as itself.
    pub keeps: bool,
    /// How far away the eye is for what is in it, and over which place.
    pub seen_from: Option<(f32, [Size; 2])>,
    /// It is not seen from behind.
    pub no_back: bool,
    /// A page has said that it will be moved, so it already has a plane of its
    /// own among others in one space.
    pub alone: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Moves {
    pub origin: [Size; 2],
    /// How far that place is in front of the page.
    pub deep: f32,
    /// Shares are of the box without its padding and its border.
    pub by_content: bool,
    pub translate: Option<[Size; 3]>,
    pub rotate: Rc<str>,
    pub scale: Rc<str>,
    pub transform: Rc<str>,
    /// It has an `offset-path`, of which the layout knows more.
    pub is_along: bool,
}
/// How a box is painted.
#[derive(Clone, Debug, PartialEq)]
pub struct Skin {
    pub visible: bool,
    pub color: Color,
    pub background: Color,
    /// What the color is cut to.
    pub background_clip: Area,
    /// The uppermost first.
    pub layers: Vec<Layer>,
    pub border_colors: [Color; 4],
    pub border_styles: [LineStyle; 4],
    pub border_picture: Option<Rc<BorderPicture>>,
    pub radii: Option<[[Size; 2]; 4]>,
    pub bends: [Bend; 4],
    pub shadows: Vec<Shadow>,
    pub outline: Option<Outline>,
    pub effects: Option<Effects>,
    /// What the older `clip` leaves of it and of what is in it. It does not
    /// keep that together as the effects do.
    pub clip: Option<Cut>,
    /// `None` for `auto`.
    pub z: Option<i32>,
    /// Something keeps what is in it together, apart from its position.
    pub isolated: bool,
    /// Pictures through which it is seen.
    pub mask: Vec<Layer>,
    pub stencil: Option<Stencil>,
}
/// Elements of a drawing in the page, by their names, that say which parts of
/// a box are seen: a `mask` and a `clipPath`. One in another file has the whole
/// address.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stencil {
    pub mask: Option<Rc<str>>,
    pub clip: Option<Rc<str>>,
}
impl Skin {
    /// For a box that no style is about.
    pub fn plain() -> Skin {
        let black = Color([0, 0, 0, 255]);
        Skin {
            visible: true,
            color: black,
            background: CLEAR,
            background_clip: Area::Border,
            layers: Vec::new(),
            border_colors: [black; 4],
            border_styles: [LineStyle::None; 4],
            border_picture: None,
            radii: None,
            bends: Default::default(),
            shadows: Vec::new(),
            outline: None,
            effects: None,
            clip: None,
            z: None,
            isolated: false,
            mask: Vec::new(),
            stencil: None,
        }
    }
    /// Whether there is anything to paint of the box itself.
    pub fn has_back(&self) -> bool {
        !is_clear(self.background)
            || !self.layers.is_empty()
            || !self.shadows.is_empty()
            || self.border_picture.is_some()
            || self.border_styles != [LineStyle::None; 4]
    }
}

pub fn line_style(t: &str) -> LineStyle {
    match t {
        "solid" | "auto" => LineStyle::Solid,
        "dashed" => LineStyle::Dashed,
        "dotted" => LineStyle::Dotted,
        "double" => LineStyle::Double,
        "groove" => LineStyle::Groove,
        "ridge" => LineStyle::Ridge,
        "inset" => LineStyle::Inset,
        "outset" => LineStyle::Outset,
        "wavy" => LineStyle::Wavy,
        _ => LineStyle::None,
    }
}
fn area(t: Option<&str>, or: Area) -> Area {
    match t {
        Some("border-box") => Area::Border,
        Some("padding-box") => Area::Padding,
        Some("content-box" | "fill-box") => Area::Content,
        Some("stroke-box" | "view-box") => Area::Border,
        Some("no-clip") => Area::Everywhere,
        Some("text") => Area::Text,
        Some("border-area") => Area::Edge,
        Some("border-area text" | "text border-area") => Area::EdgeAndText,
        _ => or,
    }
}

pub fn skin(vm: &mut Vm, k: Key) -> Skin {
    let set = cascade::names(vm, k);
    let is = |p: P| set.has(id(p));
    let own = |vm: &mut Vm, p: P| match set.has(id(p)) {
        true => Some(get(vm, k, p)),
        false => None,
    };
    let text = color(&get(vm, k, P::Color)).unwrap_or(Color([0, 0, 0, 255]));
    let will = own(vm, P::WillChange).map_or(Will::default(), |t| Will::of(&t));
    let mut d = Skin {
        visible: &*get(vm, k, P::Visibility) == "visible",
        color: text,
        background: own(vm, P::BackgroundColor)
            .and_then(|t| color(&t))
            .unwrap_or(CLEAR),
        background_clip: Area::Border,
        layers: Vec::new(),
        border_colors: [text; 4],
        border_styles: [LineStyle::None; 4],
        border_picture: None,
        radii: None,
        bends: Default::default(),
        shadows: own(vm, P::BoxShadow).map_or(Vec::new(), |t| read::shadows(&t)),
        outline: None,
        effects: None,
        clip: None,
        z: own(vm, P::ZIndex)
            .and_then(|t| t.parse().ok())
            .or(will.level.then_some(0)),
        isolated: will.apart || own(vm, P::Isolation).is_some_and(|t| &*t == "isolate"),
        mask: Vec::new(),
        stencil: None,
    };
    let mut count = 1;
    if is(P::BackgroundImage) {
        (d.layers, count) = layers(vm, k, BACKGROUND);
        for p in [P::BackgroundAttachment, P::BackgroundBlendMode] {
            let Some(t) = own(vm, p) else { continue };
            let all: Vec<&str> = t.split(", ").collect();
            for l in &mut d.layers {
                let word = all[l.nth % all.len()];
                match p {
                    P::BackgroundAttachment => l.still = word == "fixed",
                    _ => l.blend = Blend::named(word).unwrap_or_default(),
                }
            }
        }
    }
    if is(P::MaskImage) {
        d.mask = layers(vm, k, MASK).0;
        if let Some(t) = own(vm, P::MaskComposite).filter(|_| d.mask.len() > 1) {
            let all: Vec<&str> = t.split(", ").collect();
            // Each is put together with all of those that are under it.
            let last = d.mask.len() - 1;
            for l in &mut d.mask[..last] {
                l.blend = match all[l.nth % all.len()] {
                    "subtract" | "source-out" => Blend::Beyond,
                    "exclude" | "xor" => Blend::Either,
                    "intersect" | "source-in" => Blend::Keep,
                    _ => Blend::Normal,
                };
            }
        }
        if let Some(t) = own(vm, P::MaskMode) {
            let all: Vec<&str> = t.split(", ").collect();
            for l in &mut d.mask {
                l.by_light = all[l.nth % all.len()] == "luminance";
            }
        }
        // One that names an element of the page is no picture to be fetched.
        d.mask.retain(|l| match &l.picture {
            Picture::Address(a) if a.starts_with('#') => {
                d.stencil.get_or_insert_with(Stencil::default).mask = Some(a[1..].into());
                false
            }
            _ => true,
        });
    }
    if is(P::ClipPath) {
        let t = get(vm, k, P::ClipPath);
        if let Some(name) = named_here(&t).or_else(|| named_there(&t)) {
            d.stencil.get_or_insert_with(Stencil::default).clip = Some(name.into());
        }
    }
    if let Some(t) = own(vm, P::BackgroundClip) {
        // The color shares the bottom image's clip. Even a layer with
        // no picture counts, and a shorter list of clips repeats.
        let mut clips = t.split(", ");
        let index = count.saturating_sub(1) % clips.clone().count();
        d.background_clip = area(clips.nth(index), Area::Border);
    }
    let sides = [
        (P::BorderTopStyle, P::BorderTopColor),
        (P::BorderRightStyle, P::BorderRightColor),
        (P::BorderBottomStyle, P::BorderBottomColor),
        (P::BorderLeftStyle, P::BorderLeftColor),
    ];
    for (i, (style, tint)) in sides.into_iter().enumerate() {
        if let Some(t) = own(vm, style) {
            d.border_styles[i] = line_style(&t);
            if d.border_styles[i] != LineStyle::None {
                if let Some(c) = own(vm, tint).and_then(|t| color(&t)) {
                    d.border_colors[i] = c;
                }
            }
        }
    }
    let corners = [
        P::BorderTopLeft,
        P::BorderTopRight,
        P::BorderBottomRight,
        P::BorderBottomLeft,
    ];
    if corners.iter().any(|c| is(*c)) {
        let all = corners.map(|c| radius(&get(vm, k, c)));
        if all.iter().flatten().any(|s| *s != read::NONE) {
            d.radii = Some(all);
            let bends = [
                P::BendTopLeft,
                P::BendTopRight,
                P::BendBottomRight,
                P::BendBottomLeft,
            ];
            for (i, p) in bends.into_iter().enumerate().filter(|b| is(b.1)) {
                d.bends[i] = Bend::new(grammar::bend(&get(vm, k, p)) as f32);
                if let (true, Some(r)) = (d.bends[i].is_square(), &mut d.radii) {
                    r[i] = [read::NONE; 2];
                }
            }
        }
    }
    if is(P::BorderImageSource) {
        d.border_picture = border_picture(vm, k).map(Rc::new);
    }
    if let Some(t) = own(vm, P::OutlineStyle).filter(|t| &**t != "none") {
        let given = get(vm, k, P::OutlineColor);
        let auto = &*t == "auto";
        let width = px(&get(vm, k, P::OutlineWidth));
        let o = Outline {
            width: if auto { width.max(2.0) } else { width },
            style: line_style(&t),
            color: color(&given).unwrap_or(text),
            offset: px(&get(vm, k, P::OutlineOffset)),
        };
        d.outline = (o.width > 0.0 && !is_clear(o.color)).then_some(o);
    }
    d.effects = effects(vm, k, &set);
    // Links to skip a menu are hidden with it. It only counts for what is
    // placed on its own.
    if let Some(t) = own(vm, P::Clip).filter(|t| &**t != "auto") {
        if matches!(&*get(vm, k, P::Position), "absolute" | "fixed") {
            d.clip = cut(&t, 1.0);
        }
    }
    d
}
/// The name in `url("#name")`.
fn named_here(t: &str) -> Option<&str> {
    let name = t.strip_prefix("url(\"#")?;
    Some(&name[..name.find('"')?])
}
/// The address in `url("file#name")`.
fn named_there(t: &str) -> Option<&str> {
    let address = t.strip_prefix("url(\"")?.split('"').next()?;
    address.contains('#').then_some(address)
}
/// The values for all sides from those for one to four.
fn sides<T: Clone>(all: &[T]) -> Option<[T; 4]> {
    let first = all.first()?.clone();
    let right = all.get(1).unwrap_or(&first).clone();
    let bottom = all.get(2).unwrap_or(&first).clone();
    let left = all.get(3).unwrap_or(&right).clone();
    Some([first, right, bottom, left])
}
fn border_picture(vm: &mut Vm, k: Key) -> Option<BorderPicture> {
    let source = get(vm, k, P::BorderImageSource);
    let picture = read::read_picture(&mut Cur::new(&tokens(&source)), 2.0)?;
    if picture == Picture::None {
        return None;
    }
    let slice = get(vm, k, P::BorderImageSlice);
    let slices: Vec<Slice> = tokens(&slice)
        .iter()
        .filter_map(|t| match &t.t {
            Token::Number(n) => Some(Slice::Dots(n.value as f32)),
            Token::Percent(n) => Some(Slice::Share(n.value as f32 / 100.0)),
            _ => None,
        })
        .collect();
    let reaches = |t: &str| -> Option<[Reach; 4]> {
        let toks = tokens(t);
        let mut c = Cur::new(&toks);
        let mut all = Vec::new();
        while let Some(t) = c.peek() {
            let one = match t {
                Token::Number(n) => {
                    c.at += 1;
                    Reach::Times(n.value as f32)
                }
                _ if c.take_word("auto") => Reach::Auto,
                _ => Reach::Size(read::read_size(&mut c)?),
            };
            all.push(one);
        }
        sides(&all)
    };
    let repeat = get(vm, k, P::BorderImageRepeat);
    let mut repeat = repeat.split(' ').map(|w| match w {
        "repeat" => Some(Repeat::Yes),
        "round" => Some(Repeat::Round),
        "space" => Some(Repeat::Space),
        _ => None,
    });
    let across = repeat.next().flatten();
    Some(BorderPicture {
        picture,
        slices: sides(&slices)?,
        fills: slice.contains("fill"),
        widths: reaches(&get(vm, k, P::BorderImageWidth))?,
        outsets: reaches(&get(vm, k, P::BorderImageOutset))?,
        repeat: [across, repeat.next().unwrap_or(across)],
        coarse: is_coarse(vm, k),
    })
}
/// Whether pictures that are drawn larger are to have sharp edges.
/// What is around an element may say that for it.
pub fn is_coarse(vm: &mut Vm, k: Key) -> bool {
    matches!(&*get(vm, k, P::ImageRendering), "pixelated" | "crisp-edges")
}
fn radius(t: &str) -> [Size; 2] {
    let (a, b) = match t.split_once(' ') {
        Some((a, b)) if !t.contains('(') => (a, b),
        _ => (t, t),
    };
    [size(a).unwrap_or(read::NONE), size(b).unwrap_or(read::NONE)]
}

/// The image, where it is on both axes, its size, how it is repeated, and the
/// boxes it goes by.
const BACKGROUND: [P; 7] = [
    P::BackgroundImage,
    P::BackgroundPositionX,
    P::BackgroundPositionY,
    P::BackgroundSize,
    P::BackgroundRepeat,
    P::BackgroundOrigin,
    P::BackgroundClip,
];
const MASK: [P; 7] = [
    P::MaskImage,
    P::MaskPosition,
    P::MaskPosition,
    P::MaskSize,
    P::MaskRepeat,
    P::MaskOrigin,
    P::MaskClip,
];
/// The visible pictures and the number of layers, including `none`.
fn layers(vm: &mut Vm, k: Key, all: [P; 7]) -> (Vec<Layer>, usize) {
    let image = get(vm, k, all[0]);
    let both = matches!(all[1], P::MaskPosition);
    if &*image == "none" {
        return (Vec::new(), 1);
    }
    let image = tokens(&image);
    let pictures = parts(&image)
        .into_iter()
        .map(|mut c| read::read_picture(&mut c, 2.0));
    let pictures: Vec<_> = pictures.map(|p| p.unwrap_or(Picture::None)).collect();
    let texts: Vec<_> = all[1..].iter().map(|p| get(vm, k, *p)).collect();
    let toks: Vec<_> = texts.iter().map(|t| tokens(t)).collect();
    let lists: Vec<_> = toks.iter().map(|t| parts(t)).collect();
    // A list that is too short begins again.
    let nth = |list: usize, i: usize| -> Cur {
        let l = &lists[list];
        match l.len() {
            0 => Cur::new(&[]),
            n => l[i % n],
        }
    };
    let word = |c: Cur| c.word().map(|w| w.to_string());
    let mut out = Vec::new();
    let count = pictures.len();
    // Of masks that are put together each counts, also one that lets nothing
    // through.
    let keeps_all = both && pictures.iter().any(|p| *p != Picture::None);
    let coarse = is_coarse(vm, k);
    for (i, picture) in pictures.into_iter().enumerate() {
        if picture == Picture::None && !keeps_all {
            continue;
        }
        let one = |l: usize| read::read_size(&mut nth(l, i)).unwrap_or(read::NONE);
        let mut c = nth(2, i);
        let fit = if c.take_word("contain") {
            Fit::Contain
        } else if c.take_word("cover") {
            Fit::Cover
        } else {
            let a = read::read_size(&mut c).unwrap_or(Size::Auto);
            Fit::Sizes([a, read::read_size(&mut c).unwrap_or(Size::Auto)])
        };
        let mut c = nth(3, i);
        let mut repeat = [Repeat::Yes; 2];
        let mut n = 0;
        while let Some(w) = c.word() {
            c.at += 1;
            let r = match &*w {
                "repeat-x" => {
                    repeat = [Repeat::Yes, Repeat::No];
                    break;
                }
                "repeat-y" => {
                    repeat = [Repeat::No, Repeat::Yes];
                    break;
                }
                "no-repeat" => Repeat::No,
                "round" => Repeat::Round,
                "space" => Repeat::Space,
                _ => Repeat::Yes,
            };
            if n == 0 {
                repeat = [r; 2];
            } else {
                repeat[1] = r;
            }
            n += 1;
        }
        out.push(Layer {
            picture,
            nth: i,
            at: match both {
                true => read::read_place(&mut nth(0, i)).unwrap_or([read::NONE, read::NONE]),
                false => [one(0), one(1)],
            },
            fit,
            repeat,
            origin: area(
                word(nth(4, i)).as_deref(),
                if both { Area::Border } else { Area::Padding },
            ),
            clip: {
                let mut c = nth(5, i);
                let first = c.word();
                c.at += 1;
                match (first.as_deref(), c.word().is_some()) {
                    // Only these two are ever said together.
                    (Some("border-area" | "text"), true) => Area::EdgeAndText,
                    (one, _) => area(one, Area::Border),
                }
            },
            still: false,
            blend: Blend::Normal,
            by_light: false,
            coarse,
        });
    }
    (out, count)
}

// ---- Effects ----

fn effects(vm: &mut Vm, k: Key, set: &Names) -> Option<Effects> {
    let own = |vm: &mut Vm, p: P| match set.has(id(p)) {
        true => Some(get(vm, k, p)).filter(|t| &**t != "none"),
        false => None,
    };
    let mut e = Effects {
        opacity: 1.0,
        transform: None,
        filter: None,
        tint: None,
        blur: 0.0,
        glass: None,
        shadow: None,
        cut: None,
        blend: Blend::Normal,
        turned: None,
    };
    if let Some(t) = own(vm, P::Opacity) {
        e.opacity = number(&t).unwrap_or(1.0).clamp(0.0, 1.0);
    }
    let none: Rc<str> = "none".into();
    let moves = [P::Transform, P::Rotate, P::Scale, P::Translate].map(|p| own(vm, p));
    let is_along = own(vm, P::OffsetPath).is_some();
    if is_along || moves.iter().any(Option::is_some) {
        let [transform, rotate, scale, translate] = moves;
        let origin = get(vm, k, P::TransformOrigin);
        let toks = tokens(&origin);
        let mut c = Cur::new(&toks);
        let mut one = || read::read_size(&mut c).unwrap_or(Size::Sum(0.0, 0.5));
        let origin = [one(), one()];
        let deep = read::read_size(&mut c).map_or(0.0, |s| s.of(0.0));
        let which = own(vm, P::TransformBox);
        let by_content = matches!(which.as_deref(), Some("content-box" | "fill-box"));
        let translate = translate.map(|t| {
            let toks = tokens(&t);
            let mut c = Cur::new(&toks);
            let mut one = || read::read_size(&mut c).unwrap_or(read::NONE);
            [one(), one(), one()]
        });
        e.transform = Some(Rc::new(Moves {
            origin,
            deep,
            by_content,
            translate,
            rotate: rotate.unwrap_or(none.clone()),
            scale: scale.unwrap_or(none.clone()),
            transform: transform.unwrap_or(none),
            is_along,
        }));
    }
    if let Some(t) = own(vm, P::Filter) {
        let f = super::filters::of(vm, k.0, &t).unwrap_or_else(|| filter(&t));
        e.shadow = f.shadow;
        e.tint = f.tint;
        e.blur = f.blur;
        e.opacity *= f.opacity;
        e.filter = (f.amounts != PLAIN).then_some(f.amounts);
    }
    if let Some(t) = own(vm, P::BackdropFilter) {
        let f = super::filters::of(vm, k.0, &t).unwrap_or_else(|| filter(&t));
        let mut tint = f.tint;
        if f.opacity < 1.0 {
            let faint = super::filters::faded(f.opacity);
            let all = tint.iter().flat_map(|t| t.iter().cloned());
            tint = Some(all.chain([faint]).collect());
        }
        let is_plain = f.blur <= 0.0 && f.amounts == PLAIN && tint.is_none();
        e.glass = (!is_plain).then_some(Glass {
            blur: f.blur,
            amounts: f.amounts,
            tint,
        });
    }
    if let Some(t) = own(vm, P::ClipPath) {
        // Only the numbers of a path do not say what they are.
        let zoom = match t.contains("path(") {
            true => cascade::base(vm, k).zoom as f32,
            false => 1.0,
        };
        e.cut = clipping(&t, zoom);
    }
    if let Some(t) = own(vm, P::MixBlendMode) {
        e.blend = Blend::named(&t).unwrap_or_default();
    }
    let mut t = Turned {
        no_back: own(vm, P::BackfaceVisibility).is_some_and(|t| &*t == "hidden")
            && (e.transform.is_some() || super::depth::is_kept(vm, k.0)),
        ..Turned::default()
    };
    if e.transform.is_none() && set.has(id(P::WillChange)) {
        let said = get(vm, k, P::WillChange);
        let moves = |x: &str| {
            let all = ["transform", "translate", "rotate", "scale", "perspective"];
            all.contains(&x.trim())
        };
        t.alone = said.split(',').any(moves) && super::depth::is_kept(vm, k.0);
    }
    if let Some(far) = own(vm, P::Perspective).and_then(|t| compute::pixels(&t)) {
        let origin = get(vm, k, P::PerspectiveOrigin);
        let toks = tokens(&origin);
        let mut c = Cur::new(&toks);
        let mut one = || read::read_size(&mut c).unwrap_or(Size::Sum(0.0, 0.5));
        t.seen_from = Some((far as f32, [one(), one()]));
    }
    t.keeps = own(vm, P::TransformStyle).is_some() && super::depth::keeps_space(vm, k);
    e.turned = (t != Turned::default()).then_some(t);
    let plain = e.opacity == 1.0
        && e.turned.is_none()
        && e.transform.is_none()
        && e.filter.is_none()
        && e.tint.is_none()
        && e.blur == 0.0
        && e.glass.is_none()
        && e.shadow.is_none()
        && e.cut.is_none()
        && e.blend == Blend::Normal;
    (!plain).then_some(e)
}
/// Where the shadow of a list of filters lies from what throws it, and how much
/// further it goes than that.
pub fn cast(t: &str) -> Option<([f32; 2], f32)> {
    let shadow = filter(t).shadow.filter(|s| s.color.0[3] > 0)?;
    // Further out than three of these nothing is left of it.
    Some((shadow.offset, shadow.sigma * 3.0))
}
/// Grayscale, brightness, contrast and invert that change nothing.
pub(super) const PLAIN: [f32; 4] = [0.0, 1.0, 1.0, 0.0];
/// What a list of filters comes to.
#[derive(Debug, PartialEq)]
pub(super) struct Filters {
    pub amounts: [f32; 4],
    /// How much of the box is left to see.
    pub opacity: f32,
    pub shadow: Option<DropShadow>,
    pub blur: f32,
    pub tint: Option<Rc<[Tint]>>,
}
pub(super) fn filter(t: &str) -> Filters {
    let toks = tokens(t);
    let mut c = Cur::new(&toks);
    let (mut f, mut opacity, mut shadow) = (PLAIN, 1.0, None);
    let mut blur = 0.0f32;
    while let Some(name) = c.function() {
        let Some(mut inner) = c.enter() else { break };
        if name == "drop-shadow" {
            let (mut n, mut tint) = (Vec::new(), Color([0, 0, 0, 255]));
            while !inner.done() {
                match read::read_size(&mut inner) {
                    Some(s) => n.push(s.of(0.0)),
                    None => match read::read_color(&mut inner) {
                        Some(c) => tint = c,
                        None => break,
                    },
                }
            }
            if n.len() >= 2 {
                shadow = Some(DropShadow {
                    offset: [n[0], n[1]],
                    sigma: n.get(2).map_or(0.0, |s| s.max(0.0)),
                    color: tint,
                });
            }
            continue;
        }
        if name == "blur" {
            // Two of them add up as their squares do.
            let one = read::read_size(&mut inner).map_or(0.0, |s| s.of(0.0));
            blur = blur.hypot(one.max(0.0));
            continue;
        }
        let amount = match inner.next() {
            Some(Token::Number(n)) => n.value as f32,
            Some(Token::Percent(n)) => n.value as f32 / 100.0,
            _ => 1.0,
        };
        let part = amount.clamp(0.0, 1.0);
        match &*name {
            "grayscale" => f[0] = part.max(f[0]),
            "saturate" => f[0] = (1.0 - amount).max(f[0]).min(1.0),
            "brightness" => f[1] *= amount.max(0.0),
            "contrast" => f[2] *= amount.max(0.0),
            // Once more turns it back.
            "invert" => f[3] = f[3] * (1.0 - part) + (1.0 - f[3]) * part,
            "opacity" => opacity *= part,
            _ => {}
        }
    }
    Filters {
        amounts: f,
        opacity,
        shadow,
        blur,
        tint: None,
    }
}
/// What a `clip-path` leaves: a shape, the name of a part of the box, or both.
pub(super) fn clipping(t: &str, zoom: f32) -> Option<Clipping> {
    let (from, to) = match (t.find('('), t.rfind(')')) {
        (Some(i), Some(end)) if i < end => (t[..i].rfind(' ').map_or(0, |i| i + 1), end + 1),
        _ => (t.len(), t.len()),
    };
    let named = format!("{} {}", &t[..from], &t[to..]);
    let mut within = None;
    for w in named.split_ascii_whitespace() {
        within = Some(match w {
            "margin-box" => Within::Margin,
            "half-border-box" => Within::HalfBorder,
            "padding-box" => Within::Padding,
            "content-box" | "fill-box" => Within::Content,
            _ => Within::Border,
        });
    }
    let shape = match from < to {
        true => Some(cut(&t[from..to], zoom)?),
        false => None,
    };
    (shape.is_some() || within.is_some()).then(|| Clipping {
        shape,
        within: within.unwrap_or_default(),
    })
}
/// `zoom` is for the numbers of a path that is written out.
pub(crate) fn cut(t: &str, zoom: f32) -> Option<Cut> {
    let toks = tokens(t);
    let mut c = Cur::new(&toks);
    let name = c.function()?;
    let mut c = c.enter()?;
    match &*name {
        "inset" | "rect" | "xywh" => {
            let mut n = Vec::new();
            while let Some(s) = read::read_size(&mut c) {
                n.push(s);
                c.take(&Token::Comma);
            }
            let sides = around(&n)?;
            let mut radii = [
                [read::NONE, read::NONE],
                [read::NONE, read::NONE],
                [read::NONE, read::NONE],
                [read::NONE, read::NONE],
            ];
            if c.take_word("round") {
                let mut list = [Vec::new(), Vec::new()];
                let mut second = false;
                while !c.done() {
                    if c.take(&Token::Delim('/')) {
                        second = true;
                    } else {
                        list[usize::from(second)].push(read::read_size(&mut c)?);
                    }
                }
                let a = around(&list[0])?;
                let b = around(&list[1]).unwrap_or(a.clone());
                radii = std::array::from_fn(|i| [a[i].clone(), b[i].clone()]);
            }
            let far = |s: &Size| match s {
                Size::Sum(px, part) => Size::Sum(-px, 1.0 - part),
                s => s.clone(),
            };
            let sides = match &*name {
                "inset" => sides,
                // From the upper left corner in place of each side.
                "rect" => [
                    sides[0].clone(),
                    far(&sides[1]),
                    far(&sides[2]),
                    sides[3].clone(),
                ],
                _ => {
                    let [x, y, w, h] =
                        [&n.first()?, &n.get(1)?, &n.get(2)?, &n.get(3)?].map(|s| match s {
                            Size::Sum(a, b) => (*a, *b),
                            _ => (0.0, 0.0),
                        });
                    let end = |a: (f32, f32), b: (f32, f32)| Size::Sum(-a.0 - b.0, 1.0 - a.1 - b.1);
                    [
                        Size::Sum(y.0, y.1),
                        end(x, w),
                        end(y, h),
                        Size::Sum(x.0, x.1),
                    ]
                }
            };
            Some(Cut::Inset(sides, radii))
        }
        "circle" | "ellipse" => {
            let near = Wide::To(Radius::NEAR);
            let mut radii = [near.clone(), near];
            let mut n = 0;
            let mut at = [Size::Sum(0.0, 0.5), Size::Sum(0.0, 0.5)];
            while !c.done() {
                if c.take_word("at") {
                    at = read::read_place(&mut c)?;
                    continue;
                }
                let r = match read::read_size(&mut c) {
                    Some(s) => Wide::Of(s),
                    None => {
                        let word = c.word();
                        c.next();
                        Wide::To(match word.as_deref() {
                            Some("farthest-side") => Radius::Side { far: true },
                            Some("closest-corner") => Radius::Corner { far: false },
                            Some("farthest-corner") => Radius::Corner { far: true },
                            _ => Radius::NEAR,
                        })
                    }
                };
                if let Some(at) = radii.get_mut(n) {
                    *at = r;
                }
                n += 1;
            }
            Some(Cut::Ellipse(radii, at, name == "circle"))
        }
        "polygon" => {
            let mut all = Vec::new();
            let mut is_odd = false;
            for mut p in parts(c.toks) {
                let word = p.word();
                if matches!(word.as_deref(), Some("nonzero" | "evenodd" | "round")) {
                    is_odd |= word.as_deref() == Some("evenodd");
                    continue;
                }
                all.push([read::read_size(&mut p)?, read::read_size(&mut p)?]);
            }
            Some(Cut::Polygon(all, is_odd))
        }
        "path" => Some(Cut::Line(t.into(), zoom)),
        "shape" => Some(Cut::Line(t.into(), 1.0)),
        _ => None,
    }
}
/// One to four values for the four sides.
fn around(n: &[Size]) -> Option<[Size; 4]> {
    let at = |i: usize| n[i].clone();
    Some(match n.len() {
        0 => return None,
        1 => [at(0), at(0), at(0), at(0)],
        2 => [at(0), at(1), at(0), at(1)],
        3 => [at(0), at(1), at(2), at(1)],
        _ => [at(0), at(1), at(2), at(3)],
    })
}

impl Effects {
    /// Whether it only says where a box goes, which means nothing for what
    /// runs along lines.
    pub fn is_only_moved(&self) -> bool {
        self.opacity == 1.0
            && self.filter.is_none()
            && self.tint.is_none()
            && self.blur == 0.0
            && self.glass.is_none()
            && self.shadow.is_none()
            && self.cut.is_none()
            && self.blend == Blend::Normal
    }
}
impl Moves {
    /// The matrix about the corner of the page, for a border box there.
    pub fn matrix(&self, at: [f32; 2], size: [f32; 2]) -> Option<[f32; 6]> {
        let m = self.whole(at, size, None);
        let middle = [0, 1].map(|i| f64::from(at[i] + size[i] / 2.0));
        let m = super::depth::flat(&m, middle);
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        let still = m.iter().zip(STILL).all(|(a, b)| near(*a, b));
        (!still && m.iter().all(|x| x.is_finite())).then_some(m)
    }
    /// The same in space, with what an `offset-path` does.
    pub fn whole(&self, at: [f32; 2], size: [f32; 2], along: Option<M>) -> M {
        let [w, h] = size;
        let one = |t: &str| -> Option<M> {
            if t == "none" {
                return None;
            }
            matrix::read(&in_pixels(t, size)).map(|m| m.0)
        };
        let mut m = matrix::ONE;
        if let Some([x, y, z]) = &self.translate {
            m[12..15].copy_from_slice(&[x.of(w), y.of(h), z.of(0.0)].map(f64::from));
        }
        if &*self.rotate != "none" {
            if let Some(r) = one(&turned(&self.rotate)) {
                m = matrix::times(&m, &r);
            }
        }
        if &*self.scale != "none" {
            let list = self.scale.replace(' ', ", ");
            let name = if list.matches(',').count() == 2 {
                "scale3d"
            } else {
                "scale"
            };
            if let Some(s) = one(&format!("{name}({list})")) {
                m = matrix::times(&m, &s);
            }
        }
        if let Some(t) = along {
            m = matrix::times(&m, &t);
        }
        if let Some(t) = one(&self.transform) {
            m = matrix::times(&m, &t);
        }
        let o = [at[0] + self.origin[0].of(w), at[1] + self.origin[1].of(h)];
        super::depth::about_in([o[0], o[1], self.deep].map(f64::from), &m)
    }
}
const STILL: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
/// `rotate` with an axis before or after the angle as a function.
fn turned(t: &str) -> String {
    let mut axis = None;
    let mut angle = "0deg";
    let mut n = Vec::new();
    for w in t.split(' ') {
        match w {
            "x" => axis = Some("1, 0, 0".to_string()),
            "y" => axis = Some("0, 1, 0".to_string()),
            "z" => axis = Some("0, 0, 1".to_string()),
            w if w.parse::<f32>().is_ok() => n.push(w),
            w => angle = w,
        }
    }
    if n.len() == 3 {
        axis = Some(n.join(", "));
    }
    match axis {
        Some(a) => format!("rotate3d({a}, {angle})"),
        None => format!("rotate({angle})"),
    }
}
/// Shares of the box in the arguments of functions that move things.
fn in_pixels(t: &str, size: [f32; 2]) -> String {
    if !t.contains('%') && !t.contains("calc(") {
        return t.into();
    }
    use std::fmt::Write;
    let toks = tokens(t);
    let mut c = Cur::new(&toks);
    let mut out = String::new();
    while let Some(name) = c.function() {
        let Some(inner) = c.enter() else { break };
        let mut args = Vec::new();
        for (i, p) in parts(inner.toks).into_iter().enumerate() {
            let whole = match &*name {
                "translatey" => size[1],
                "translate" | "translate3d" if i == 1 => size[1],
                "translatez" => 0.0,
                _ if i == 2 => 0.0,
                _ => size[0],
            };
            let first = p.toks.first().map_or(0, |t| t.from);
            let last = p.toks.last().map_or(0, |t| t.to);
            // The bracket that closes a sum belongs to it.
            let text = &t[first..last];
            args.push(match read::size(text) {
                Some(s) if name.starts_with("translate") => format!("{}px", s.of(whole)),
                _ => text.to_string(),
            });
        }
        let _ = write!(out, "{name}({}) ", args.join(", "));
    }
    out
}
pub fn times(a: [f32; 6], b: [f32; 6]) -> [f32; 6] {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hard_edges_go_down_from_what_is_around_an_element() {
        let options = crate::Options::default();
        let net = Box::new(crate::net::Offline::new());
        let mut p = crate::live::LivePage::new("https://a.test/", options, net);
        p.read(
            "<!DOCTYPE html><p></p><div style='image-rendering:pixelated'>\
             <b></b><i style='image-rendering:auto'></i></div>",
        );
        p.end();
        let found = ["p", "div", "b", "i"].map(|name| {
            let doc = p.page().doc();
            let dom = &p.page().dom;
            let all: Vec<_> = dom.descendants(doc).collect();
            let is = |n: &kobo_dom::NodeId| dom.local(*n).is_some_and(|l| **l == *name);
            let n = all.into_iter().find(is);
            is_coarse(&mut p.vm, (n.expect("it is there"), 0))
        });
        assert_eq!(found, [false, true, true, false]);
    }
    #[test]
    fn a_box_moved_by_half_of_itself_stays_in_the_middle() {
        let m = Moves {
            origin: [Size::Sum(0.0, 0.5), Size::Sum(0.0, 0.5)],
            deep: 0.0,
            by_content: false,
            translate: None,
            rotate: "none".into(),
            scale: "none".into(),
            transform: "translate(-50%, calc(100% - 10px))".into(),
            is_along: false,
        };
        let m = m.matrix([30.0, 40.0], [100.0, 50.0]).expect("it moves");
        assert_eq!(m, [1.0, 0.0, 0.0, 1.0, -50.0, 40.0]);
    }
    #[test]
    fn a_box_grows_about_its_middle() {
        let m = Moves {
            origin: [Size::Sum(0.0, 0.5), Size::Sum(0.0, 0.5)],
            deep: 0.0,
            by_content: false,
            translate: None,
            rotate: "none".into(),
            scale: "2".into(),
            transform: "none".into(),
            is_along: false,
        };
        let m = m.matrix([10.0, 10.0], [100.0, 100.0]).expect("it grows");
        assert_eq!(m, [2.0, 0.0, 0.0, 2.0, -60.0, -60.0]);
    }
    #[test]
    fn a_filter_that_turns_colors_round_twice_does_nothing() {
        let f = filter("invert(1) invert(100%) grayscale(1)");
        assert_eq!((f.amounts, f.opacity), ([1.0, 1.0, 1.0, 0.0], 1.0));
        let f = filter("saturate(180%) blur(3px) blur(4px)");
        assert_eq!((f.amounts, f.blur), (PLAIN, 5.0));
    }
    #[test]
    fn a_cut_from_the_sides_has_round_corners() {
        let Some(Cut::Inset(sides, radii)) = cut("inset(10px 20% round 4px)", 1.0) else {
            panic!("no inset")
        };
        assert_eq!(sides[1], Size::Sum(0.0, 0.2));
        assert_eq!(radii[2][0], Size::Sum(4.0, 0.0));
    }
}
