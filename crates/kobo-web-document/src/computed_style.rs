//! Per-property cascade and inherited values for the future box tree.
//!
//! This is separate from the older reader's visibility approximation. A box
//! renderer must ask for computed values on each DOM element, not flatten
//! markup into paragraphs before applying CSS.

/// Properties the first box-tree phase understands. More properties belong
/// here as their parsing and used-value rules are implemented and tested.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Property {
    Display,
    Position,
    Float,
    Clear,
    /// EXTENDED-CSS opt-in only: `content` (`""` or normal/none).
    Content,
    Top,
    Right,
    Bottom,
    Left,
    Color,
    Width,
    Height,
    BoxSizing,
    FlexGrow,
    FlexShrink,
    FlexBasis,
    MinWidth,
    MinHeight,
    /// CANDIDATE FL40 (ext entry only): px `max-height` (or `none`=auto); stored in `Positioned::max_height`; not inherited.
    MaxHeight,
    OverflowHidden,
    BoxShadow,
    OutlineSolid,
    OutlineWidth,
    OutlineColor,
    OutlineOffset,
    ColumnRule,
    PaintContainment,
    Opacity,
    ContentVisible,
    WidthDeduction,
    HeightDeduction,
    RowRule,
    RuleBreak,
    RuleOverlap,
    ColumnGap,
    PageMarker,
    FlexDirection,
    FlexWrap,
    RowGap,
    GridColumns,
    GridRows,
    GridColumnStart,
    GridColumnEnd,
    GridRowStart,
    GridRowEnd,
    ColumnCount,
    ColumnHeight,
    ColumnNoWrap,
    ColumnWidth,
    ColumnFillAuto,
    VerticalFlow,
    IntrinsicWidth,
    AspectRatio,
    ColumnSpan,
    CloneDecoration,
    BreakAfter,
    BreakInside,
    MarkerPosition,
    AlignContent,
    AlignSelf,
    PageShadow,
    PaddingBottomPercent,

    MaxWidth,
    JustifyContent,
    AlignItems,
    MarginLeft,
    MarginRight,
    MarginTop,
    MarginBottom,
    Direction,
    UnicodeBidi,
    CaptionSide,
    TableLayout,
    BorderCollapse,
    BorderSpacing,
    TextTransform,
    TextAlign,
    TextAlignLast,
    FontVariantNumeric,
    TextIndent,
    VerticalAlign,
    /// CANDIDATE (ext entry only): `list-style-type: none`; inherited. Every other value is refused by the parser.
    ListStyleType,
    /// CANDIDATE FL38 (ext entry only): `visibility: hidden|visible`; inherited (stored in `Positioned::hidden`).
    Visibility,
    ZIndex,
    /// CANDIDATE (ext entry only): `white-space: nowrap|normal`; inherited. See `BoxTree::from_style` for the admission check.
    WhiteSpace,
    /// EXPERIMENTAL: `text-decoration` underline|none only; not inherited.
    TextDecoration,
    FontFamily,
    FontSize,
    FontWeight,
    FontStyle,
    LineHeight,
    BackgroundColor,
    /// `mask-image`/`-webkit-mask-image` with a value other than `none`. The image itself is
    /// never fetched or rasterised; the flag exists so the element does not paint a solid box
    /// where a mask would have cut it out.
    MaskImage,
    PaddingLeft,
    PaddingRight,
    PaddingTop,
    PaddingBottom,
    BorderTopWidth,
    BorderRightWidth,
    BorderBottomWidth,
    BorderLeftWidth,
    BorderTopStyle,
    BorderRightStyle,
    BorderBottomStyle,
    BorderLeftStyle,
    BorderTopColor,
    BorderRightColor,
    BorderBottomColor,
    BorderLeftColor,
    BackgroundClip,
    BackgroundLayers,
    /// `background-image: url(...)`: index into the style tree's URL table plus one; 0 is none.
    BackgroundImageUrl,
    BackgroundSize,
    BackgroundPosition,
    BackgroundRepeat,
}

impl Property {
    /// Properties kept together in [`Decor`]: none of them is inherited.
    const DECOR: [Self; 18] = [
        Self::BorderTopWidth,
        Self::BorderRightWidth,
        Self::BorderBottomWidth,
        Self::BorderLeftWidth,
        Self::BorderTopStyle,
        Self::BorderRightStyle,
        Self::BorderBottomStyle,
        Self::BorderLeftStyle,
        Self::BorderTopColor,
        Self::BorderRightColor,
        Self::BorderBottomColor,
        Self::BorderLeftColor,
        Self::BackgroundClip,
        Self::BackgroundLayers,
        Self::BackgroundImageUrl,
        Self::BackgroundSize,
        Self::BackgroundPosition,
        Self::BackgroundRepeat,
    ];
}

/// Ext-only hard box shadow (FL26): one outer shadow, blur 0, no inset, spread >= 0, explicit opaque colour. The shape is the
/// border box grown by `spread` and moved by (`dx`, `dy`); only the part outside the border box is painted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shadow {
    pub dx: i32,
    pub dy: i32,
    pub spread: u32,
    pub rgb: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Flow {
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Wrap {
    NoWrap,
    Wrap,
    Reverse,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Track {
    Auto,
    Px(u16),
    Fraction(u16),
    Percent(u16),
    Fit(u16),
}
/// A bounded explicit track list. Repeated identical tracks use one slot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Tracks {
    pub items: [Track; 6],
    pub len: u8,
    pub repeat: u8,
}
impl Tracks {
    pub const EMPTY: Self = Self {
        items: [Track::Auto; 6],
        len: 0,
        repeat: 1,
    };
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PageShadow {
    pub dx: i32,
    pub dy: i32,
    pub spread: i32,
    pub inset: bool,
    pub rgb: u32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ListMarker {
    Disc,
    Circle,
    Square,
    Decimal,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
    Open,
    Closed,
}

impl ListMarker {
    #[must_use]
    pub fn label(self, n: usize) -> String {
        let mut label = String::new();
        match self {
            Self::Disc => return "• ".into(),
            Self::Circle => return "○ ".into(),
            Self::Square => return "▪ ".into(),
            Self::Open => return "▼ ".into(),
            Self::Closed => return "▶ ".into(),
            Self::LowerAlpha | Self::UpperAlpha if n > 0 => {
                let mut value = n;
                while value > 0 {
                    value -= 1;
                    label.insert(0, char::from(b'A' + u8::try_from(value % 26).unwrap_or(0)));
                    value /= 26;
                }
            }
            Self::LowerRoman | Self::UpperRoman if (1..=3999).contains(&n) => {
                let mut value = n;
                for (amount, digits) in [
                    (1000, "M"),
                    (900, "CM"),
                    (500, "D"),
                    (400, "CD"),
                    (100, "C"),
                    (90, "XC"),
                    (50, "L"),
                    (40, "XL"),
                    (10, "X"),
                    (9, "IX"),
                    (5, "V"),
                    (4, "IV"),
                    (1, "I"),
                ] {
                    while value >= amount {
                        label.push_str(digits);
                        value -= amount;
                    }
                }
            }
            _ => label = n.to_string(),
        }
        if matches!(self, Self::LowerAlpha | Self::LowerRoman) {
            label.make_ascii_lowercase();
        }
        label.push_str(". ");
        label
    }
}

/// Keep currentColor unresolved through the cascade, including when a rule
/// is copied to an anonymous column set. Both variants fit in eight bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GapRule {
    CurrentColor(u16),
    Opaque(u16, u32),
}

impl GapRule {
    pub(crate) fn resolve(self, foreground: u32) -> (u16, u32) {
        match self {
            Self::CurrentColor(width) => (width, foreground),
            Self::Opaque(width, color) => (width, color),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "Independent CSS property switches"
)]
pub struct PageLayout {
    pub flex_direction: Flow,
    pub flex_wrap: Wrap,
    pub row_gap: Length,
    pub grid_columns: Tracks,
    pub grid_rows: Tracks,
    pub grid_column_start: i16,
    pub grid_column_end: i16,
    pub grid_row_start: i16,
    pub grid_row_end: i16,
    pub column_rule: Option<GapRule>,
    pub contain_paint: bool,
    pub opacity: u8,
    pub content_visible: Option<bool>,
    pub width_deduction: u16,
    pub height_deduction: u16,
    pub row_rule: Option<GapRule>,
    pub rule_break: bool,
    pub rule_overlap: bool,
    pub column_count: u8,
    pub column_row: bool,
    pub justify_left: bool,
    pub marker: Option<ListMarker>,
    pub column_height: u16,
    pub column_no_wrap: bool,
    pub column_width: u16,
    pub column_fill_auto: bool,
    pub vertical_flow: bool,
    pub intrinsic_width: bool,
    pub align_content: Option<JustifyContent>,
    pub align_self: Option<AlignItems>,
    pub page_shadow: Option<PageShadow>,
    pub padding_bottom_percent: u16,
    /// Native progress/meter value in thousandths and whether this is a meter.
    pub gauge: Option<(u16, bool)>,
    pub last_baseline: bool,
    pub self_baseline: Option<bool>,
    pub inline_math: bool,
    pub operator_shift: Option<i16>,
    pub aspect_ratio: (u16, u16),
    pub stretch_width: bool,
    pub stretch_height: bool,
    pub fit_width: bool,
    pub max_intrinsic_width: bool,
    pub max_intrinsic_height: bool,
    pub column_span: bool,
    pub clone_decoration: bool,
    pub intrinsic_height: bool,
    pub avoid_inside: bool,
    pub avoid_after: bool,
    pub legend: bool,
    pub fieldset: bool,
    pub outside_marker: Option<bool>,
}
impl PageLayout {
    pub const INITIAL: Self = Self {
        flex_direction: Flow::Row,
        flex_wrap: Wrap::NoWrap,
        row_gap: Length::Auto,
        grid_columns: Tracks::EMPTY,
        grid_rows: Tracks::EMPTY,
        grid_column_start: 0,
        grid_column_end: 0,
        grid_row_start: 0,
        grid_row_end: 0,
        column_rule: None,
        contain_paint: false,
        opacity: 255,
        content_visible: None,
        width_deduction: 0,
        height_deduction: 0,
        row_rule: None,
        rule_break: false,
        rule_overlap: false,
        column_count: 0,
        column_row: false,
        justify_left: false,
        marker: None,
        column_height: 0,
        column_no_wrap: false,
        column_width: 0,
        column_fill_auto: false,
        vertical_flow: false,
        intrinsic_width: false,
        align_content: None,
        align_self: None,
        page_shadow: None,
        padding_bottom_percent: 0,
        gauge: None,
        last_baseline: false,
        self_baseline: None,
        inline_math: false,
        operator_shift: None,
        aspect_ratio: (0, 0),
        stretch_width: false,
        stretch_height: false,
        fit_width: false,
        max_intrinsic_width: false,
        max_intrinsic_height: false,
        column_span: false,
        clone_decoration: false,
        intrinsic_height: false,
        avoid_inside: false,
        avoid_after: false,
        legend: false,
        fieldset: false,
        outside_marker: None,
    };
}
/// Which box edge the background colour is clipped to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Clip {
    Border,
    Padding,
    Content,
}

/// Retained line style. Non-solid styles need separately proven geometry;
/// parsing one does not mean every border shape can be painted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BorderStyle {
    None,
    Solid,
    Dashed,
    Dotted,
    Double,
}

/// Computed borders and background layer clipping. Sides are top, right,
/// bottom, left. A border whose style is `none` has no width when used.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Decor {
    pub border_width: [u32; 4],
    pub border_style: [BorderStyle; 4],
    pub border_color: [BorderColor; 4],
    /// Number of background layers: the length of the `background-image` list.
    pub layers: u8,
    /// `background-clip` list; it repeats to cover every layer.
    pub clips: [Clip; 4],
    pub clip_len: u8,
    /// The one background image's URL as an index into the style tree's table
    /// plus one; 0 means none. Placement is in `bg`.
    pub image: u16,
    pub bg: crate::bg_image::Spec,
}

impl Decor {
    pub const INITIAL: Self = Self {
        border_width: [3; 4],
        border_style: [BorderStyle::None; 4],
        border_color: [BorderColor::CurrentColor; 4],
        layers: 1,
        clips: [Clip::Border; 4],
        clip_len: 1,
        image: 0,
        bg: crate::bg_image::Spec::INITIAL,
    };

    /// Whether any border would be drawn in a colour other than transparent.
    #[must_use]
    pub fn has_painted_border(self) -> bool {
        (0..4).any(|side| {
            self.border_style[side] != BorderStyle::None
                && self.border_width[side] > 0
                && self.border_color[side] != BorderColor::Transparent
        })
    }

    /// Used border widths, with `none` styles collapsed to zero.
    #[must_use]
    pub fn used_border(self) -> [u32; 4] {
        let mut used = [0; 4];
        for (side, slot) in used.iter_mut().enumerate() {
            if self.border_style[side] != BorderStyle::None {
                *slot = self.border_width[side];
            }
        }
        used
    }

    /// The clip of the bottom-most layer, which is the one that bounds the
    /// background colour (CSS Backgrounds 3, section 3.2).
    #[must_use]
    pub fn colour_clip(self) -> Clip {
        let layers = usize::from(self.layers.max(1));
        let len = usize::from(self.clip_len.max(1));
        self.clips[(layers - 1) % len]
    }

    fn get(self, property: Property) -> Value {
        match property {
            Property::BorderTopWidth => Value::Padding(self.border_width[0]),
            Property::BorderRightWidth => Value::Padding(self.border_width[1]),
            Property::BorderBottomWidth => Value::Padding(self.border_width[2]),
            Property::BorderLeftWidth => Value::Padding(self.border_width[3]),
            Property::BorderTopStyle => Value::BorderStyle(self.border_style[0]),
            Property::BorderRightStyle => Value::BorderStyle(self.border_style[1]),
            Property::BorderBottomStyle => Value::BorderStyle(self.border_style[2]),
            Property::BorderLeftStyle => Value::BorderStyle(self.border_style[3]),
            Property::BorderTopColor => Value::BorderColor(self.border_color[0]),
            Property::BorderRightColor => Value::BorderColor(self.border_color[1]),
            Property::BorderBottomColor => Value::BorderColor(self.border_color[2]),
            Property::BorderLeftColor => Value::BorderColor(self.border_color[3]),
            Property::BackgroundClip => Value::BackgroundClips {
                clips: self.clips,
                len: self.clip_len,
            },
            Property::BackgroundImageUrl => Value::BackgroundImage(self.image),
            Property::BackgroundSize => Value::BackgroundSize(self.bg.size),
            Property::BackgroundPosition => Value::BackgroundPosition(self.bg.x, self.bg.y),
            Property::BackgroundRepeat => {
                Value::BackgroundRepeat(self.bg.repeat_x, self.bg.repeat_y)
            }
            _ => Value::BackgroundLayers(self.layers),
        }
    }

    fn set(&mut self, property: Property, value: Value) {
        match (property, value) {
            (Property::BorderTopWidth, Value::Padding(px)) => self.border_width[0] = px,
            (Property::BorderRightWidth, Value::Padding(px)) => self.border_width[1] = px,
            (Property::BorderBottomWidth, Value::Padding(px)) => self.border_width[2] = px,
            (Property::BorderLeftWidth, Value::Padding(px)) => self.border_width[3] = px,
            (Property::BorderTopStyle, Value::BorderStyle(v)) => self.border_style[0] = v,
            (Property::BorderRightStyle, Value::BorderStyle(v)) => self.border_style[1] = v,
            (Property::BorderBottomStyle, Value::BorderStyle(v)) => self.border_style[2] = v,
            (Property::BorderLeftStyle, Value::BorderStyle(v)) => self.border_style[3] = v,
            (Property::BorderTopColor, Value::BorderColor(v)) => self.border_color[0] = v,
            (Property::BorderRightColor, Value::BorderColor(v)) => self.border_color[1] = v,
            (Property::BorderBottomColor, Value::BorderColor(v)) => self.border_color[2] = v,
            (Property::BorderLeftColor, Value::BorderColor(v)) => self.border_color[3] = v,
            (Property::BackgroundClip, Value::BackgroundClips { clips, len }) => {
                self.clips = clips;
                self.clip_len = len;
            }
            (Property::BackgroundLayers, Value::BackgroundLayers(n)) => self.layers = n,
            (Property::BackgroundImageUrl, Value::BackgroundImage(id)) => self.image = id,
            (Property::BackgroundSize, Value::BackgroundSize(size)) => self.bg.size = size,
            (Property::BackgroundPosition, Value::BackgroundPosition(x, y)) => {
                self.bg.x = x;
                self.bg.y = y;
            }
            (Property::BackgroundRepeat, Value::BackgroundRepeat(x, y)) => {
                self.bg.repeat_x = x;
                self.bg.repeat_y = y;
            }
            _ => unreachable!("resolved decor value has the wrong type"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BorderColor {
    Transparent,
    CurrentColor,
    Opaque(u32),
}

/// Bounded absolute leaf layout uses the initial containing block.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Position {
    Static,
    Absolute,
    /// CANDIDATE (ext entry only): all-auto offsets, no overlap-capable feature on the page.
    Relative,
    /// CANDIDATE (FL32, ext entry only): `position:fixed`. The `BoxTree` conversion maps it to `Absolute` only when no ancestor is
    /// positioned (then the containing block is the initial containing block, as for fixed at scroll offset 0); otherwise refuses.
    Fixed,
    /// CANDIDATE (FL35, ext entry only): `position:sticky`. The `BoxTree` conversion maps it to `Relative` (all-auto offsets) only when its
    /// offsets are all auto or exactly `top:0` (a sticky box never moves at scroll offset 0 then); anything else refuses.
    Sticky,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Float {
    None,
    Left,
    Right,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Clear {
    None,
    Both,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Content {
    /// `normal`/`none`: no generated box; the only legal value on an element.
    Normal,
    /// The empty string `""`.
    Empty,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Positioned {
    pub position: Position,
    pub offsets: [Margin; 4],
    /// Float/clear are not inherited. Only `left`/`right`/`both` are ever parsed.
    pub float: Float,
    pub clear: Clear,
    /// Not inherited. Only meaningful on a pseudo-element's computed style.
    pub content: Content,
    /// CANDIDATE FL38 (ext only): computed `visibility:hidden`. INHERITED (the cascade copies the parent's value).
    pub hidden: bool,
    pub z_index: i32,
    /// CANDIDATE FL40 (ext only): `max-height` as a px length, `Auto` = none. NOT inherited. Folded into `height` by the box tree.
    pub max_height: Length,
}
impl Positioned {
    pub const INITIAL: Self = Self {
        position: Position::Static,
        offsets: [Margin::Auto; 4],
        float: Float::None,
        clear: Clear::None,
        content: Content::Normal,
        hidden: false,
        z_index: 0,
        max_height: Length::Auto,
    };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Display {
    None,
    Block,
    Inline,
    InlineBlock,
    ListItem,
    /// Scratch flex-row slice: block-level flex container.
    Flex,
    /// Inline-level flex container. The outer inline-level display is not
    /// modelled; the container itself is a flex container exactly as `Flex`
    /// is, which is what flex-item blockification keys off.
    InlineFlex,
    Grid,
    InlineGrid,
    Contents,
    InlineTable,
    Table,
    TableRowGroup,
    TableHeaderGroup,
    TableFooterGroup,
    TableRow,
    TableCell,
    TableCaption,
    TableColumn,
}

/// How a box participates in its parent's formatting context: the OUTER half of the CSS display
/// pair. `Display` stays the value the cascade parses and derives its two axes from it, so a new
/// display value declares its axes once instead of adding an arm to every consumer. The INNER axis
/// is `BoxKind`, which is what decides how a box lays out its own children.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outer {
    Block,
    Inline,
}

impl Display {
    /// The outer axis. Table roles and list items are block-level in this engine's block flow;
    /// `inline`, `inline-block` and `inline-flex` are the inline-level ones.
    #[must_use]
    /// Deliberately exhaustive: a new display value has to choose its axis HERE, at the one place
    /// the axes live, instead of inheriting a wildcard answer nobody looked at.
    pub const fn outer(self) -> Outer {
        match self {
            Self::Inline
            | Self::InlineBlock
            | Self::InlineFlex
            | Self::InlineGrid
            | Self::InlineTable => Outer::Inline,
            Self::None
            | Self::Block
            | Self::ListItem
            | Self::Flex
            | Self::Grid
            | Self::Contents
            | Self::Table
            | Self::TableRowGroup
            | Self::TableHeaderGroup
            | Self::TableFooterGroup
            | Self::TableRow
            | Self::TableCell
            | Self::TableCaption
            | Self::TableColumn => Outer::Block,
        }
    }

    /// The inner axis, for the one question every consumer of flex currently asks: is this a flex
    /// container? Spelled here so `inline-flex` does not need its own arm at each site.
    #[must_use]
    pub const fn is_flex_container(self) -> bool {
        matches!(self, Self::Flex | Self::InlineFlex)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Value {
    Display(Display),
    Position(Position),
    Float(Float),
    Clear(Clear),
    Content(Content),
    Offset(Margin),
    /// Opaque sRGB. Painting on a monochrome panel converts this later.
    Color(u32),
    Width(Length),
    Height(Length),
    BoxSizing(BoxSizing),
    /// Scratch flex slice: non-negative integer flex-grow only.
    FlexGrow(u32),
    FlexShrink(u32),
    /// Scratch: auto or px only (percent/content/keywords refuse).
    FlexBasis(Length),
    MinWidth(Length),
    MinHeight(Length),
    /// CANDIDATE FL40 (ext only).
    MaxHeight(Length),
    OverflowHidden(bool),
    /// Ext-only hard shadow (FL26): `None` is `box-shadow: none`.
    BoxShadow(Option<Shadow>),
    OutlineSolid(bool),
    OutlineWidth(u32),
    OutlineColor(Option<u32>),
    OutlineOffset(u32),
    ColumnRule(Option<GapRule>),
    PaintContainment(bool),
    Opacity(u8),
    ContentVisible(Option<bool>),
    WidthDeduction(u16),
    HeightDeduction(u16),
    RowRule(Option<GapRule>),
    RuleBreak(bool),
    RuleOverlap(bool),
    ColumnGap(Length),
    PageMarker(Option<ListMarker>),
    FlexDirection(Flow),
    FlexWrap(Wrap),
    RowGap(Length),
    GridColumns(Tracks),
    GridRows(Tracks),
    GridColumnStart(i16),
    GridColumnEnd(i16),
    GridRowStart(i16),
    GridRowEnd(i16),
    ColumnCount(u8),
    ColumnHeight(u16),
    ColumnNoWrap(bool),
    ColumnWidth(u16),
    ColumnFillAuto(bool),
    VerticalFlow(bool),
    IntrinsicWidth(bool),
    AspectRatio(u16, u16),
    Stretch(Length),
    FitWidth(Length),
    NaturalMaxWidth,
    ColumnSpan(bool),
    CloneDecoration(bool),
    BreakAfter(bool),
    BreakInside(bool),
    LastBaseline,
    SelfBaseline(bool),
    IntrinsicHeight,
    MarkerPosition(Option<bool>),
    AlignContent(Option<JustifyContent>),
    AlignSelf(Option<AlignItems>),
    PageShadow(Option<PageShadow>),
    PaddingBottomPercent(u16),

    MaxWidth(Length),
    JustifyContent(JustifyContent),
    JustifyLeft,
    AlignItems(AlignItems),
    Margin(Margin),
    /// MEASUREMENT-ONLY: signed `rem` margin in ten-thousandths of a rem. Rewritten to `Margin(Px)` by
    /// the style tree against the root font size; unresolved it computes font size 0 (refused).
    MarginRem(i32),
    /// CANDIDATE FL36 (ext only): `width:<n>rem` in ten-thousandths; the style tree rewrites it to `Width(Px)` or refuses.
    WidthRem(u32),
    /// CANDIDATE FL36 (ext only): `height:<n>rem`, same contract as `WidthRem`.
    HeightRem(u32),
    /// CANDIDATE (ext only): `max-width:<n>rem` in ten-thousandths; the style tree rewrites it to `MaxWidth(Px)` or refuses.
    MaxWidthRem(u32),
    /// CANDIDATE (ext only): `min-width:<n>rem`, same contract as `MaxWidthRem`.
    MinWidthRem(u32),
    /// CANDIDATE (ext only): `min-height:<n>rem`, same contract as `MaxWidthRem`.
    MinHeightRem(u32),
    Direction(Direction),
    UnicodeBidi(UnicodeBidi),
    CaptionBottom(bool),
    FixedTable(bool),
    BorderCollapse(bool),
    BorderSpacing(u32),
    TextTransform(TextTransform),
    TextAlign(TextAlign),
    TabularNumbers(Option<bool>),
    VerticalAlign(VerticalAlign),
    /// `true` only for an explicit `list-style-type: none`; `false` is the unmodelled default marker.
    ListStyleNone(bool),
    /// CANDIDATE FL38 (ext only): `visibility`; true means hidden.
    Visibility(bool),
    ZIndex(i32),
    /// CANDIDATE (ext entry only): `white-space: nowrap` (true) or `normal` (false).
    WhiteSpaceNowrap(bool),
    WhiteSpacePre,
    TextDecoration(TextDecoration),
    BackgroundColor(Option<u32>),
    MaskImage(bool),
    BorderColor(BorderColor),
    BorderStyle(BorderStyle),
    BackgroundCurrentColor,
    Padding(u32),
    Flag(bool),
    BackgroundClips {
        clips: [Clip; 4],
        len: u8,
    },
    BackgroundLayers(u8),
    BackgroundImage(u16),
    BackgroundSize(crate::bg_image::Size),
    BackgroundPosition(crate::bg_image::Pos, crate::bg_image::Pos),
    BackgroundRepeat(bool, bool),
    FontFamily(Option<GenericFamily>, Option<crate::font_family::FamilyKey>),
    FontSize(u32),
    FontSizePercent(u32),
    /// Page resolves larger and smaller against the parent's computed size.
    FontSizeRelative {
        larger: bool,
    },
    /// `rem` font size in ten-thousandths. Rewritten to `FontSize(px)` by the style
    /// tree against the root computed font size before cascade; if it ever reaches
    /// the cascade it computes to 0, which the style tree refuses.
    FontSizeRem(u32),
    /// Absolute weight 100..=900 in steps of 100; 400 is normal, 700 bold.
    FontWeight(u16),
    /// `bolder`/`lighter` resolve against the inherited weight at cascade.
    FontWeightRelative {
        bolder: bool,
    },
    FontStyle(FontStyle),
    LineHeight(Option<u32>),
    /// Unitless number in hundredths, inherited before multiplying font size.
    LineHeightNumber(u32),
    /// CANDIDATE (ext entry only): 3-5 decimal unitless multiplier as number * `100_000`, kept in its own domain so it never
    /// aliases `LineHeightNumber` hundredths.
    LineHeightPrecise(u32),
    /// Percentage of this element's font size, computed before inheritance.
    LineHeightPercent(u32),
    Inherit,
    Initial,
    Unset,
    Revert,
}

/// Retention only. No generic is bound to a font provider yet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GenericFamily {
    Serif,
    SansSerif,
    Monospace,
}

/// CSS width before resolving a percentage against the containing block.
/// Percent uses hundredths of one percent to avoid floats on the device.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Length {
    Auto,
    Px(u32),
    Percent(u32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoxSizing {
    ContentBox,
    BorderBox,
}

/// MEASUREMENT-ONLY padding-em carrier: high bit set, low bits are ten-thousandths of an em.
pub const PADDING_EM_FLAG: u32 = 1 << 31;
/// Inexact em padding: never a real px value; the style tree refuses it (`ComputedValue`).
/// MEASUREMENT-ONLY padding-rem carrier (bit 30): ten-thousandths of a rem, resolved by the style tree.
/// CANDIDATE FL37 (ext only): bit 31 of a `Length::Percent` payload marks `<n>em` (ten-thousandths) on width/height until the end of
/// the cascade resolves it against the element's own font size; an unresolved carrier makes the style tree refuse the page.
pub const LENGTH_EM_FLAG: u32 = 1 << 31;
pub const PADDING_REM_FLAG: u32 = 1 << 30;
pub const PADDING_UNREPRESENTABLE: u32 = u32::MAX;

/// Computed horizontal margin before resolving percentage against block width.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Margin {
    Auto,
    /// Page keeps calculated fractional margins in 1/64 CSS pixels.
    Subpixel(i32),
    Px(i32),
    Percent(i32),
    /// Ten-thousandths of one em, resolved against the element's own computed
    /// font size at the end of the cascade. Only exact integer pixels
    /// resolve; a subpixel or overflowing product stays `Em` so geometry
    /// passes refuse it instead of rounding.
    Em(i32),
}

/// Scratch flex slice: main-axis distribution of free space.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JustifyContent {
    FlexStart,
    FlexEnd,
    Center,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

/// Scratch flex slice: cross-axis alignment (baseline refused).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AlignItems {
    Stretch,
    FlexStart,
    FlexEnd,
    Center,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Ltr,
    Rtl,
}

/// CSS inline bidi control. Not inherited.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnicodeBidi {
    Normal,
    Embed,
    Override,
    Isolate,
    IsolateOverride,
    Plaintext,
}

/// Direction-relative initial value is preserved for inheritance/initial.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextAlign {
    Initial,
    Left,
    Right,
    Center,
}

/// Table-cell alignment subset. Inline vertical-align remains unmodelled.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VerticalAlign {
    Baseline,
    Top,
    Middle,
    Bottom,
}

/// EXPERIMENTAL: the parser accepts only `none` and `underline`. `Unpainted` (candidate-local pub growth, ext entry)
/// exists ONLY as the user-agent value of `s`/`strike`/`del` (line-through) and `abbr[title]`/`acronym[title]` (dotted
/// underline): nothing paints it, so any page carrying it is refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextDecoration {
    None,
    Underline,
    Unpainted,
}

/// Case mapping is applied before text measurement and wrapping.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextTransform {
    None,
    Capitalize,
    Uppercase,
    Lowercase,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FontStyle {
    Normal,
    Italic,
    Oblique,
}

/// CSS 2.1 §15.6 bolder/lighter table on hundred-step weights.
#[must_use]
pub const fn relative_weight(weight: u16, bolder: bool) -> u16 {
    if bolder {
        match weight {
            0..=300 => 400,
            400..=500 => 700,
            _ => 900,
        }
    } else {
        match weight {
            0..=500 => 100,
            600..=700 => 400,
            _ => 700,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    UserAgent,
    User,
    Author,
}

/// A selector-matched declaration, retaining cascade metadata. Layers and
/// animations are not represented here yet and must not silently enter this
/// path until their precedence rules are implemented.
#[derive(Clone, Copy, Debug)]
pub struct Declaration {
    pub property: Property,
    pub value: Value,
    pub origin: Origin,
    pub important: bool,
    /// Selector specificity is lexicographic (ID, class, type), not decimal.
    pub specificity: (u16, u16, u16),
    pub source_order: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "These CSS features vary independently."
)]
pub struct Computed {
    /// A mask image is present and cannot be evaluated, so this element's own background is
    /// suppressed: an unloadable mask makes the masked area transparent (CSS Masking).
    pub mask_image: bool,
    pub display: Display,
    pub positioned: Positioned,
    pub color: u32,
    pub width: Length,
    pub height: Length,
    pub box_sizing: BoxSizing,
    pub flex_grow: u32,
    pub flex_shrink: u32,
    pub flex_basis: Length,
    pub min_width: Length,
    pub min_height: Length,
    pub overflow_hidden: bool,
    pub box_shadow: Option<Shadow>,
    pub outline_solid: bool,
    pub outline_width: u32,
    pub outline_color: Option<u32>,
    pub outline_offset: u32,
    pub column_gap: Length,
    pub page: PageLayout,
    pub max_width: Length,
    pub justify_content: JustifyContent,
    pub align_items: AlignItems,
    pub margin_left: Margin,
    pub margin_right: Margin,
    pub margin_top: Margin,
    pub margin_bottom: Margin,
    pub direction: Direction,
    pub unicode_bidi: UnicodeBidi,
    pub caption_bottom: bool,
    pub fixed_table: bool,
    pub border_collapse: bool,
    pub border_spacing: u32,
    pub text_transform: TextTransform,
    pub text_align_last: TextAlign,
    pub tabular_numbers: Option<bool>,
    pub text_align: TextAlign,
    pub text_indent: Margin,
    pub vertical_align: VerticalAlign,
    /// Inherited. `true` only for an explicit `list-style-type: none` (no marker); `false` keeps the
    /// default marker, which no painter models, so a list-item box stays a refused `ListItem`.
    pub list_style_none: bool,
    /// CANDIDATE (ext entry only): computed `white-space: nowrap`; inherited. Admitted only for texts without a break opportunity.
    pub white_space_nowrap: bool,
    /// Page-view preserved whitespace; exact paint consumers remain unsupported.
    pub white_space_pre: bool,
    /// Not inherited; a decorating box paints its own and descendant text (restricted paths only).
    pub text_decoration: TextDecoration,
    /// Computed CSS font-size in integer pixels. Relative sizes need an explicit parent.
    pub font_size: u32,
    /// Explicit generic family, retained but not admitted for rendering.
    /// None is the existing unresolved default; it does not bind a UA face.
    pub font_family: Option<GenericFamily>,
    /// Interned declared list (retention only, inherited with `font_family`); resolves only against the owning
    /// tree's `StyleTree::families`. Nothing consumes it yet.
    pub font_family_list: Option<crate::font_family::FamilyKey>,
    /// Computed weight 100..=900; painters that lack a matching face refuse.
    pub font_weight: u16,
    /// Italic/oblique text is computed but refused by the restricted painter.
    pub font_style: FontStyle,
    /// Normal uses font metrics; explicit pixel line-height is inherited.
    pub line_height: Option<u32>,
    pub line_height_number: Option<u32>,
    /// CANDIDATE (ext entry only): see `Value::LineHeightPrecise`. Mutually exclusive with `line_height`/`line_height_number`.
    pub line_height_precise: Option<u32>,
    /// Page-view only: a percent or em line-height whose computed length is not a whole pixel, in hundredths of a
    /// pixel. `line_height` stays `Some(0)` so every exact-geometry gate still refuses it; the Basic page painter rounds
    /// this to the nearest whole pixel and counts it.
    pub line_height_centipx: Option<u32>,
    /// Transparent unless explicitly painted; unlike foreground color, not inherited.
    pub background_color: Option<u32>,
    /// Keep the computed keyword until this element's used color is known.
    pub background_current_color: bool,
    pub padding_left: u32,
    pub padding_right: u32,
    pub padding_top: u32,
    pub padding_bottom: u32,
    pub decor: Decor,
}

impl Computed {
    /// FL28: this box would draw a visible outline (solid style and a non-zero width).
    #[must_use]
    pub fn paints_outline(&self) -> bool {
        self.outline_solid && self.outline_width > 0
    }
    pub const INITIAL: Self = Self {
        mask_image: false,
        display: Display::Inline,
        positioned: Positioned::INITIAL,
        color: 0x00_00_00,
        width: Length::Auto,
        height: Length::Auto,
        box_sizing: BoxSizing::ContentBox,
        flex_grow: 0,
        flex_shrink: 1,
        flex_basis: Length::Auto,
        min_width: Length::Auto,
        min_height: Length::Auto,
        overflow_hidden: false,
        box_shadow: None,
        outline_solid: false,
        outline_width: 3,
        outline_color: None,
        outline_offset: 0,
        column_gap: Length::Auto,
        page: PageLayout::INITIAL,
        max_width: Length::Auto,
        justify_content: JustifyContent::FlexStart,
        align_items: AlignItems::Stretch,
        margin_left: Margin::Px(0),
        margin_right: Margin::Px(0),
        margin_top: Margin::Px(0),
        margin_bottom: Margin::Px(0),
        direction: Direction::Ltr,
        unicode_bidi: UnicodeBidi::Normal,
        caption_bottom: false,
        fixed_table: false,
        border_collapse: false,
        border_spacing: 2,
        text_transform: TextTransform::None,
        text_align_last: TextAlign::Initial,
        tabular_numbers: None,
        text_align: TextAlign::Initial,
        text_indent: Margin::Px(0),
        vertical_align: VerticalAlign::Baseline,
        list_style_none: false,
        white_space_nowrap: false,
        white_space_pre: false,
        text_decoration: TextDecoration::None,
        font_size: 16,
        font_family: None,
        font_family_list: None,
        font_weight: 400,
        font_style: FontStyle::Normal,
        line_height: None,
        line_height_number: None,
        line_height_precise: None,
        line_height_centipx: None,
        background_color: None,
        background_current_color: false,
        padding_left: 0,
        padding_right: 0,
        padding_top: 0,
        padding_bottom: 0,
        decor: Decor::INITIAL,
    };

    fn computed_line_height(self) -> Value {
        if let Some(precise) = self.line_height_precise {
            return Value::LineHeightPrecise(precise);
        }
        self.line_height_number
            .map_or(Value::LineHeight(self.line_height), Value::LineHeightNumber)
    }

    /// Exact used line-height. Fractional results need subpixel geometry.
    #[must_use]
    pub fn used_line_height(self, natural: u32) -> Option<u32> {
        if let Some(n) = self.line_height_precise {
            // CANDIDATE (ext): Chrome 156 resolves a unitless number through a float percent: pct = f32(n*100),
            // v = f32(pct*font-size), height = floor(f32(v/100)*64)/64 (matches 225/225 + 970 held-out samples). Only a
            // whole-pixel result is admitted, and only when exact integer arithmetic agrees too.
            // Domain grounded in Chrome 156 (actual rects): font-size clamps at 10000px, so larger fonts are refused; the
            // model was verified with fonts up to 10000px and multipliers up to 99.99999 (authored range 0 < n <= 9_999_999).
            if n == 0 || n > 9_999_999 || self.font_size == 0 || self.font_size > 10_000 {
                return None;
            }
            let n = u64::from(n);
            let exact64 = u64::from(self.font_size).checked_mul(n)?.checked_mul(64)? / 100_000;
            #[allow(
                clippy::cast_precision_loss,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss
            )]
            let chrome64 = {
                let pct = (n as f64 / 100_000.0 * 100.0) as f32;
                let v = pct * self.font_size as f32;
                ((v / 100.0) * 64.0).floor() as u64
            };
            return (exact64 == chrome64 && exact64 % 64 == 0)
                .then_some(u32::try_from(exact64 / 64).ok()?);
        }
        if let Some(number) = self.line_height_number {
            let product = self.font_size.checked_mul(number)?;
            if product % 100 != 0 {
                return None;
            }
            Some(product / 100)
        } else {
            Some(self.line_height.unwrap_or(natural))
        }
    }

    /// Resolve computed currentColor for painting on this element only.
    #[must_use]
    pub fn used_background_color(self) -> Option<u32> {
        if self.mask_image {
            // The mask decides which pixels survive; without it the honest paint is nothing,
            // not a filled box. Counted as `mask-image-suppressed`.
            return None;
        }
        if self.background_current_color {
            Some(self.color)
        } else {
            self.background_color
        }
    }

    /// Every property the cascade considers. A parsed declaration for a property NOT in this list
    /// (or in [`Property::DECOR`], which is chained in below) is silently dropped - that is how
    /// mask-image was lost after it had already reached the property match. Keep it in sync: the
    /// test `every_property_is_cascaded_or_decor` pins the union against the variant count.
    const CASCADED: [Property; 97] = [
        Property::Display,
        Property::Position,
        Property::Float,
        Property::Clear,
        Property::Content,
        Property::Top,
        Property::Right,
        Property::Bottom,
        Property::Left,
        Property::Color,
        Property::Width,
        Property::Height,
        Property::BoxSizing,
        Property::FlexGrow,
        Property::FlexShrink,
        Property::FlexBasis,
        Property::MinWidth,
        Property::MinHeight,
        Property::MaxHeight,
        Property::OverflowHidden,
        Property::BoxShadow,
        Property::OutlineSolid,
        Property::OutlineWidth,
        Property::OutlineColor,
        Property::OutlineOffset,
        Property::ColumnRule,
        Property::PaintContainment,
        Property::Opacity,
        Property::ContentVisible,
        Property::WidthDeduction,
        Property::HeightDeduction,
        Property::RowRule,
        Property::RuleBreak,
        Property::RuleOverlap,
        Property::ColumnGap,
        Property::PageMarker,
        Property::FlexDirection,
        Property::FlexWrap,
        Property::RowGap,
        Property::GridColumns,
        Property::GridRows,
        Property::GridColumnStart,
        Property::GridColumnEnd,
        Property::GridRowStart,
        Property::GridRowEnd,
        Property::ColumnCount,
        Property::ColumnHeight,
        Property::ColumnNoWrap,
        Property::ColumnWidth,
        Property::ColumnFillAuto,
        Property::VerticalFlow,
        Property::IntrinsicWidth,
        Property::ColumnSpan,
        Property::AspectRatio,
        Property::CloneDecoration,
        Property::BreakAfter,
        Property::BreakInside,
        Property::MarkerPosition,
        Property::AlignContent,
        Property::AlignSelf,
        Property::PageShadow,
        Property::PaddingBottomPercent,
        Property::MaxWidth,
        Property::JustifyContent,
        Property::AlignItems,
        Property::MarginLeft,
        Property::MarginRight,
        Property::MarginTop,
        Property::MarginBottom,
        Property::Direction,
        Property::UnicodeBidi,
        Property::CaptionSide,
        Property::TableLayout,
        Property::BorderCollapse,
        Property::BorderSpacing,
        Property::TextTransform,
        Property::TextAlignLast,
        Property::FontVariantNumeric,
        Property::TextAlign,
        Property::TextIndent,
        Property::VerticalAlign,
        Property::ListStyleType,
        Property::Visibility,
        Property::ZIndex,
        Property::WhiteSpace,
        Property::TextDecoration,
        Property::FontFamily,
        Property::FontSize,
        Property::FontWeight,
        Property::FontStyle,
        Property::LineHeight,
        Property::BackgroundColor,
        // The cascade only considers properties named in this list; a parsed declaration for a
        // property missing here is silently ignored, which is how mask-image was being lost
        // after it had already reached the property match.
        Property::MaskImage,
        Property::PaddingLeft,
        Property::PaddingRight,
        Property::PaddingTop,
        Property::PaddingBottom,
    ];

    #[must_use]
    #[allow(clippy::too_many_lines)] // Per-property cascade over a bounded declaration list.
    pub fn cascade(parent: Option<Self>, declarations: &[Declaration]) -> Self {
        let initial = Self::INITIAL;
        let mut computed = Self {
            mask_image: false,
            display: initial.display,
            positioned: Positioned {
                hidden: parent.unwrap_or(initial).positioned.hidden,
                ..initial.positioned
            },
            color: parent.unwrap_or(initial).color,
            width: initial.width,
            height: initial.height,
            box_sizing: initial.box_sizing,
            flex_grow: 0,
            flex_shrink: 1,
            flex_basis: Length::Auto,
            min_width: Length::Auto,
            min_height: Length::Auto,
            overflow_hidden: false,
            box_shadow: None,
            outline_solid: false,
            outline_width: 3,
            outline_color: None,
            outline_offset: 0,
            column_gap: Length::Auto,
            page: PageLayout {
                vertical_flow: parent.unwrap_or(initial).page.vertical_flow,
                ..PageLayout::INITIAL
            },
            max_width: Length::Auto,
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::Stretch,
            margin_left: initial.margin_left,
            margin_right: initial.margin_right,
            margin_top: initial.margin_top,
            margin_bottom: initial.margin_bottom,
            direction: parent.unwrap_or(initial).direction,
            unicode_bidi: UnicodeBidi::Normal,
            caption_bottom: parent.unwrap_or(initial).caption_bottom,
            fixed_table: false,
            border_collapse: parent.unwrap_or(initial).border_collapse,
            border_spacing: parent.unwrap_or(initial).border_spacing,
            text_transform: parent.unwrap_or(initial).text_transform,
            text_align_last: parent.unwrap_or(initial).text_align_last,
            tabular_numbers: parent.unwrap_or(initial).tabular_numbers,
            text_align: parent.unwrap_or(initial).text_align,
            text_indent: parent.unwrap_or(initial).text_indent,
            vertical_align: VerticalAlign::Baseline,
            list_style_none: parent.unwrap_or(initial).list_style_none,
            white_space_nowrap: parent.unwrap_or(initial).white_space_nowrap,
            white_space_pre: parent.unwrap_or(initial).white_space_pre,
            text_decoration: TextDecoration::None,
            font_size: parent.unwrap_or(initial).font_size,
            font_family: parent.unwrap_or(initial).font_family,
            font_family_list: parent.unwrap_or(initial).font_family_list,
            font_weight: parent.unwrap_or(initial).font_weight,
            font_style: parent.unwrap_or(initial).font_style,
            line_height: parent.unwrap_or(initial).line_height,
            line_height_number: parent.unwrap_or(initial).line_height_number,
            line_height_precise: parent.unwrap_or(initial).line_height_precise,
            line_height_centipx: parent.unwrap_or(initial).line_height_centipx,
            background_color: initial.background_color,
            background_current_color: false,
            padding_left: initial.padding_left,
            padding_right: initial.padding_right,
            padding_top: initial.padding_top,
            padding_bottom: initial.padding_bottom,
            decor: initial.decor,
        };
        for property in Self::CASCADED.into_iter().chain(Property::DECOR) {
            let chosen = declarations
                .iter()
                .filter(|decl| decl.property == property)
                .max_by_key(|decl| {
                    (
                        precedence(decl.origin, decl.important),
                        decl.specificity,
                        decl.source_order,
                    )
                });
            let fallback = match property {
                Property::Display => Value::Display(initial.display),
                Property::Position => Value::Position(initial.positioned.position),
                Property::Float => Value::Float(initial.positioned.float),
                Property::Clear => Value::Clear(initial.positioned.clear),
                Property::Content => Value::Content(initial.positioned.content),
                Property::Top => Value::Offset(initial.positioned.offsets[0]),
                Property::Right => Value::Offset(initial.positioned.offsets[1]),
                Property::Bottom => Value::Offset(initial.positioned.offsets[2]),
                Property::Left => Value::Offset(initial.positioned.offsets[3]),
                Property::Color => Value::Color(parent.unwrap_or(initial).color),
                Property::Width => Value::Width(initial.width),
                Property::Height => Value::Height(initial.height),
                Property::BoxSizing => Value::BoxSizing(initial.box_sizing),
                Property::FlexGrow => Value::FlexGrow(initial.flex_grow),
                Property::FlexShrink => Value::FlexShrink(initial.flex_shrink),
                Property::FlexBasis => Value::FlexBasis(initial.flex_basis),
                Property::MinWidth => Value::MinWidth(initial.min_width),
                Property::MinHeight => Value::MinHeight(initial.min_height),
                Property::MaxHeight => Value::MaxHeight(initial.positioned.max_height),
                Property::OverflowHidden => Value::OverflowHidden(initial.overflow_hidden),
                Property::BoxShadow => Value::BoxShadow(initial.box_shadow),
                Property::OutlineSolid => Value::OutlineSolid(initial.outline_solid),
                Property::OutlineWidth => Value::OutlineWidth(initial.outline_width),
                Property::OutlineColor => Value::OutlineColor(initial.outline_color),
                Property::OutlineOffset => Value::OutlineOffset(initial.outline_offset),
                Property::ColumnGap => Value::ColumnGap(initial.column_gap),
                Property::RuleOverlap => Value::RuleOverlap(initial.page.rule_overlap),
                Property::RuleBreak => Value::RuleBreak(initial.page.rule_break),
                Property::RowRule => Value::RowRule(initial.page.row_rule),
                Property::PageMarker => Value::PageMarker(initial.page.marker),
                Property::HeightDeduction => Value::HeightDeduction(initial.page.height_deduction),
                Property::WidthDeduction => Value::WidthDeduction(initial.page.width_deduction),
                Property::ContentVisible => Value::ContentVisible(initial.page.content_visible),
                Property::PaintContainment => Value::PaintContainment(false),
                Property::Opacity => Value::Opacity(initial.page.opacity),
                Property::ColumnRule => Value::ColumnRule(initial.page.column_rule),
                Property::FlexDirection => Value::FlexDirection(initial.page.flex_direction),
                Property::FlexWrap => Value::FlexWrap(initial.page.flex_wrap),
                Property::RowGap => Value::RowGap(initial.page.row_gap),
                Property::GridColumns => Value::GridColumns(initial.page.grid_columns),
                Property::GridRows => Value::GridRows(initial.page.grid_rows),
                Property::GridColumnStart => Value::GridColumnStart(initial.page.grid_column_start),
                Property::GridColumnEnd => Value::GridColumnEnd(initial.page.grid_column_end),
                Property::GridRowStart => Value::GridRowStart(initial.page.grid_row_start),
                Property::GridRowEnd => Value::GridRowEnd(initial.page.grid_row_end),
                Property::ColumnCount => Value::ColumnCount(initial.page.column_count),
                Property::ColumnHeight => Value::ColumnHeight(initial.page.column_height),
                Property::ColumnNoWrap => Value::ColumnNoWrap(initial.page.column_no_wrap),
                Property::ColumnWidth => Value::ColumnWidth(initial.page.column_width),
                Property::ColumnFillAuto => Value::ColumnFillAuto(initial.page.column_fill_auto),
                Property::VerticalFlow => Value::VerticalFlow(initial.page.vertical_flow),
                Property::IntrinsicWidth => Value::IntrinsicWidth(initial.page.intrinsic_width),
                Property::AspectRatio => Value::AspectRatio(0, 0),
                Property::ColumnSpan => Value::ColumnSpan(false),
                Property::CloneDecoration => Value::CloneDecoration(false),
                Property::BreakAfter => Value::BreakAfter(false),
                Property::BreakInside => Value::BreakInside(false),
                Property::MarkerPosition => {
                    Value::MarkerPosition(parent.and_then(|p| p.page.outside_marker))
                }
                Property::AlignContent => Value::AlignContent(initial.page.align_content),
                Property::AlignSelf => Value::AlignSelf(initial.page.align_self),
                Property::PageShadow => Value::PageShadow(initial.page.page_shadow),
                Property::PaddingBottomPercent => {
                    Value::PaddingBottomPercent(initial.page.padding_bottom_percent)
                }

                Property::MaxWidth => Value::MaxWidth(initial.max_width),
                Property::JustifyContent => Value::JustifyContent(initial.justify_content),
                Property::AlignItems => Value::AlignItems(initial.align_items),
                Property::MarginLeft => Value::Margin(initial.margin_left),
                Property::MarginRight => Value::Margin(initial.margin_right),
                Property::MarginTop => Value::Margin(initial.margin_top),
                Property::MarginBottom => Value::Margin(initial.margin_bottom),
                Property::UnicodeBidi => Value::UnicodeBidi(parent.unwrap_or(initial).unicode_bidi),
                Property::Direction => Value::Direction(parent.unwrap_or(initial).direction),
                Property::CaptionSide => {
                    Value::CaptionBottom(parent.unwrap_or(initial).caption_bottom)
                }
                Property::TableLayout => Value::FixedTable(false),
                Property::BorderCollapse => {
                    Value::BorderCollapse(parent.unwrap_or(initial).border_collapse)
                }
                Property::BorderSpacing => {
                    Value::BorderSpacing(parent.unwrap_or(initial).border_spacing)
                }
                Property::TextTransform => {
                    Value::TextTransform(parent.unwrap_or(initial).text_transform)
                }
                Property::FontVariantNumeric => {
                    Value::TabularNumbers(parent.unwrap_or(initial).tabular_numbers)
                }
                Property::TextAlignLast => {
                    Value::TextAlign(parent.unwrap_or(initial).text_align_last)
                }
                Property::TextAlign => Value::TextAlign(parent.unwrap_or(initial).text_align),
                Property::TextIndent => Value::Margin(parent.unwrap_or(initial).text_indent),
                Property::VerticalAlign => Value::VerticalAlign(initial.vertical_align),
                Property::ListStyleType => {
                    Value::ListStyleNone(parent.unwrap_or(initial).list_style_none)
                }
                Property::ZIndex => Value::ZIndex(0),
                Property::Visibility => {
                    Value::Visibility(parent.unwrap_or(initial).positioned.hidden)
                }
                Property::WhiteSpace => {
                    if parent.unwrap_or(initial).white_space_pre {
                        Value::WhiteSpacePre
                    } else {
                        Value::WhiteSpaceNowrap(parent.unwrap_or(initial).white_space_nowrap)
                    }
                }
                Property::TextDecoration => Value::TextDecoration(initial.text_decoration),
                Property::FontFamily => Value::FontFamily(
                    parent.unwrap_or(initial).font_family,
                    parent.unwrap_or(initial).font_family_list,
                ),
                Property::FontSize => Value::FontSize(parent.unwrap_or(initial).font_size),
                Property::FontWeight => Value::FontWeight(parent.unwrap_or(initial).font_weight),
                Property::FontStyle => Value::FontStyle(parent.unwrap_or(initial).font_style),
                Property::LineHeight => parent.unwrap_or(initial).computed_line_height(),
                Property::BackgroundColor => Value::BackgroundColor(initial.background_color),
                Property::MaskImage => Value::MaskImage(false),
                Property::PaddingLeft => Value::Padding(initial.padding_left),
                Property::PaddingRight => Value::Padding(initial.padding_right),
                Property::PaddingTop => Value::Padding(initial.padding_top),
                Property::PaddingBottom => Value::Padding(initial.padding_bottom),
                decor => initial.decor.get(decor),
            };
            let value = chosen.map_or(fallback, |decl| {
                resolve(
                    decl.value,
                    property,
                    parent,
                    initial,
                    decl.origin,
                    declarations,
                )
            });
            match value {
                Value::FontFamily(family, list) if property == Property::FontFamily => {
                    computed.font_family = family;
                    computed.font_family_list = list;
                }
                Value::Display(display) if property == Property::Display => {
                    computed.display = display;
                }
                Value::Position(position) if property == Property::Position => {
                    computed.positioned.position = position;
                }
                Value::Float(float) if property == Property::Float => {
                    computed.positioned.float = float;
                }
                Value::Clear(clear) if property == Property::Clear => {
                    computed.positioned.clear = clear;
                }
                Value::Content(content) if property == Property::Content => {
                    computed.positioned.content = content;
                }
                Value::Offset(offset) if property == Property::Top => {
                    computed.positioned.offsets[0] = offset;
                }
                Value::Offset(offset) if property == Property::Right => {
                    computed.positioned.offsets[1] = offset;
                }
                Value::Offset(offset) if property == Property::Bottom => {
                    computed.positioned.offsets[2] = offset;
                }
                Value::Offset(offset) if property == Property::Left => {
                    computed.positioned.offsets[3] = offset;
                }
                Value::Color(color) if property == Property::Color => computed.color = color,
                Value::Width(width) if property == Property::Width => computed.width = width,
                Value::AspectRatio(x, y) if property == Property::AspectRatio => {
                    computed.page.aspect_ratio = (x, y);
                }
                Value::Stretch(v) if property == Property::Width => {
                    computed.page.stretch_width = true;
                    computed.width = v;
                }
                Value::Stretch(v) if property == Property::Height => {
                    computed.page.stretch_height = true;
                    computed.height = v;
                }
                Value::FitWidth(v) if property == Property::Width => {
                    computed.page.fit_width = true;
                    computed.width = v;
                }
                Value::NaturalMaxWidth if property == Property::MaxWidth => {
                    computed.page.max_intrinsic_width = true;
                }
                Value::IntrinsicHeight
                    if matches!(property, Property::Height | Property::MaxHeight) =>
                {
                    computed.page.max_intrinsic_height = property == Property::MaxHeight;
                    computed.page.intrinsic_height = true;
                }
                Value::Height(height) if property == Property::Height => computed.height = height,
                Value::FlexGrow(grow) if property == Property::FlexGrow => {
                    computed.flex_grow = grow;
                }
                Value::FlexShrink(v) if property == Property::FlexShrink => {
                    computed.flex_shrink = v;
                }
                Value::FlexBasis(v) if property == Property::FlexBasis => computed.flex_basis = v,
                Value::MinWidth(v) if property == Property::MinWidth => computed.min_width = v,
                Value::MinHeight(v) if property == Property::MinHeight => computed.min_height = v,
                Value::MaxHeight(v) if property == Property::MaxHeight => {
                    computed.positioned.max_height = v;
                }
                Value::OverflowHidden(v) if property == Property::OverflowHidden => {
                    computed.overflow_hidden = v;
                }
                Value::BoxShadow(v) if property == Property::BoxShadow => computed.box_shadow = v,
                Value::OutlineSolid(v) if property == Property::OutlineSolid => {
                    computed.outline_solid = v;
                }
                Value::OutlineWidth(v) if property == Property::OutlineWidth => {
                    computed.outline_width = v;
                }
                Value::OutlineColor(v) if property == Property::OutlineColor => {
                    computed.outline_color = v;
                }
                Value::OutlineOffset(v) if property == Property::OutlineOffset => {
                    computed.outline_offset = v;
                }
                Value::ColumnGap(v) if property == Property::ColumnGap => computed.column_gap = v,
                Value::RuleOverlap(v) if property == Property::RuleOverlap => {
                    computed.page.rule_overlap = v;
                }
                Value::RuleBreak(v) if property == Property::RuleBreak => {
                    computed.page.rule_break = v;
                }
                Value::RowRule(v) if property == Property::RowRule => {
                    computed.page.row_rule = v;
                }
                Value::PageMarker(v) if property == Property::PageMarker => {
                    computed.page.marker = v;
                }
                Value::HeightDeduction(v) if property == Property::HeightDeduction => {
                    computed.page.height_deduction = v;
                }
                Value::WidthDeduction(v) if property == Property::WidthDeduction => {
                    computed.page.width_deduction = v;
                }
                Value::ContentVisible(v) if property == Property::ContentVisible => {
                    computed.page.content_visible = v;
                }
                Value::PaintContainment(v) if property == Property::PaintContainment => {
                    computed.page.contain_paint = v;
                }
                Value::Opacity(v) if property == Property::Opacity => computed.page.opacity = v,
                Value::ColumnRule(v) if property == Property::ColumnRule => {
                    computed.page.column_rule = v;
                }
                Value::FlexDirection(v) if property == Property::FlexDirection => {
                    computed.page.flex_direction = v;
                }
                Value::FlexWrap(v) if property == Property::FlexWrap => computed.page.flex_wrap = v,
                Value::RowGap(v) if property == Property::RowGap => computed.page.row_gap = v,
                Value::GridColumns(v) if property == Property::GridColumns => {
                    computed.page.grid_columns = v;
                }
                Value::GridRows(v) if property == Property::GridRows => computed.page.grid_rows = v,
                Value::GridColumnStart(v) if property == Property::GridColumnStart => {
                    computed.page.grid_column_start = v;
                }
                Value::GridColumnEnd(v) if property == Property::GridColumnEnd => {
                    computed.page.grid_column_end = v;
                }
                Value::GridRowStart(v) if property == Property::GridRowStart => {
                    computed.page.grid_row_start = v;
                }
                Value::GridRowEnd(v) if property == Property::GridRowEnd => {
                    computed.page.grid_row_end = v;
                }
                Value::ColumnCount(v) if property == Property::ColumnCount => {
                    computed.page.column_count = v;
                }
                Value::ColumnHeight(v) if property == Property::ColumnHeight => {
                    computed.page.column_height = v;
                }
                Value::ColumnNoWrap(v) if property == Property::ColumnNoWrap => {
                    computed.page.column_no_wrap = v;
                }
                Value::ColumnWidth(v) if property == Property::ColumnWidth => {
                    computed.page.column_width = v;
                }
                Value::ColumnFillAuto(v) if property == Property::ColumnFillAuto => {
                    computed.page.column_fill_auto = v;
                }
                Value::VerticalFlow(v) if property == Property::VerticalFlow => {
                    computed.page.vertical_flow = v;
                }
                Value::BreakInside(v) if property == Property::BreakInside => {
                    computed.page.avoid_inside = v;
                }
                Value::BreakAfter(v) if property == Property::BreakAfter => {
                    computed.page.avoid_after = v;
                }
                Value::CloneDecoration(v) if property == Property::CloneDecoration => {
                    computed.page.clone_decoration = v;
                }
                Value::ColumnSpan(v) if property == Property::ColumnSpan => {
                    computed.page.column_span = v;
                }
                Value::IntrinsicWidth(v) if property == Property::IntrinsicWidth => {
                    computed.page.intrinsic_width = v;
                }
                Value::AlignContent(v) if property == Property::AlignContent => {
                    computed.page.align_content = v;
                }
                Value::SelfBaseline(last) if property == Property::AlignSelf => {
                    computed.page.self_baseline = Some(last);
                    computed.page.align_self = Some(if last {
                        AlignItems::FlexEnd
                    } else {
                        AlignItems::FlexStart
                    });
                }
                Value::AlignSelf(v) if property == Property::AlignSelf => {
                    computed.page.align_self = v;
                }
                Value::PageShadow(v) if property == Property::PageShadow => {
                    computed.page.page_shadow = v;
                }
                Value::PaddingBottomPercent(v) if property == Property::PaddingBottomPercent => {
                    computed.page.padding_bottom_percent = v;
                }

                Value::MaxWidth(v) if property == Property::MaxWidth => computed.max_width = v,
                Value::JustifyLeft if property == Property::JustifyContent => {
                    computed.page.justify_left = true;
                }
                Value::JustifyContent(v) if property == Property::JustifyContent => {
                    computed.justify_content = v;
                }
                Value::LastBaseline if property == Property::AlignItems => {
                    computed.page.last_baseline = true;
                }
                Value::MarkerPosition(v) if property == Property::MarkerPosition => {
                    computed.page.outside_marker = v;
                }
                Value::AlignItems(v) if property == Property::AlignItems => {
                    computed.align_items = v;
                }
                Value::BoxSizing(sizing) if property == Property::BoxSizing => {
                    computed.box_sizing = sizing;
                }
                Value::Margin(margin) if property == Property::MarginLeft => {
                    computed.margin_left = margin;
                }
                Value::Margin(margin) if property == Property::MarginRight => {
                    computed.margin_right = margin;
                }
                Value::Margin(margin) if property == Property::MarginTop => {
                    computed.margin_top = margin;
                }
                Value::Margin(margin) if property == Property::MarginBottom => {
                    computed.margin_bottom = margin;
                }
                Value::VerticalAlign(align) if property == Property::VerticalAlign => {
                    computed.vertical_align = align;
                }
                Value::CaptionBottom(bottom) if property == Property::CaptionSide => {
                    computed.caption_bottom = bottom;
                }
                Value::FixedTable(fixed) if property == Property::TableLayout => {
                    computed.fixed_table = fixed;
                }
                Value::BorderCollapse(collapse) if property == Property::BorderCollapse => {
                    computed.border_collapse = collapse;
                }
                Value::BorderSpacing(spacing) if property == Property::BorderSpacing => {
                    computed.border_spacing = spacing;
                }
                Value::TextTransform(transform) if property == Property::TextTransform => {
                    computed.text_transform = transform;
                }
                Value::Margin(m) if property == Property::TextIndent => computed.text_indent = m,
                Value::TabularNumbers(on) if property == Property::FontVariantNumeric => {
                    computed.tabular_numbers = on;
                }
                Value::TextAlign(align) if property == Property::TextAlignLast => {
                    computed.text_align_last = align;
                }
                Value::TextAlign(align) if property == Property::TextAlign => {
                    computed.text_align = align;
                }
                Value::ZIndex(z) if property == Property::ZIndex => computed.positioned.z_index = z,
                Value::Visibility(hidden) if property == Property::Visibility => {
                    computed.positioned.hidden = hidden;
                }
                Value::ListStyleNone(none) if property == Property::ListStyleType => {
                    computed.list_style_none = none;
                }
                Value::WhiteSpacePre if property == Property::WhiteSpace => {
                    computed.white_space_pre = true;
                    computed.white_space_nowrap = false;
                }
                Value::WhiteSpaceNowrap(nowrap) if property == Property::WhiteSpace => {
                    computed.white_space_nowrap = nowrap;
                    computed.white_space_pre = false;
                }
                Value::TextDecoration(d) if property == Property::TextDecoration => {
                    computed.text_decoration = d;
                }
                Value::UnicodeBidi(mode) if property == Property::UnicodeBidi => {
                    computed.unicode_bidi = mode;
                }
                Value::Direction(direction) if property == Property::Direction => {
                    computed.direction = direction;
                }
                Value::FontSize(px) if property == Property::FontSize => computed.font_size = px,
                Value::FontWeight(weight) if property == Property::FontWeight => {
                    computed.font_weight = weight;
                }
                Value::FontWeightRelative { bolder } if property == Property::FontWeight => {
                    computed.font_weight =
                        relative_weight(parent.unwrap_or(initial).font_weight, bolder);
                }
                Value::FontStyle(style) if property == Property::FontStyle => {
                    computed.font_style = style;
                }
                Value::FontSizeRem(_) if property == Property::FontSize => computed.font_size = 0,
                // Unresolved rem width/height never reaches a real tree (rewritten or refused before the cascade);
                // an absurd percentage keeps any downstream use refusing instead of reading 0.
                Value::WidthRem(_) if property == Property::Width => {
                    computed.width = Length::Percent(u32::MAX);
                }
                Value::HeightRem(_) if property == Property::Height => {
                    computed.height = Length::Percent(u32::MAX);
                }
                // Unresolved rem min/max never reaches a real tree (rewritten or refused before the
                // cascade); the absurd-percentage marker is NOT width-clamp-admitted (Px only) and
                // trips the stray gates, keeping any downstream use refusing.
                Value::MaxWidthRem(_) if property == Property::MaxWidth => {
                    computed.max_width = Length::Percent(u32::MAX);
                }
                Value::MinWidthRem(_) if property == Property::MinWidth => {
                    computed.min_width = Length::Percent(u32::MAX);
                }
                Value::MinHeightRem(_) if property == Property::MinHeight => {
                    computed.min_height = Length::Percent(u32::MAX);
                }
                Value::MarginRem(_) => {
                    // Unresolved rem never reaches a real tree (the style tree rewrites or refuses it);
                    // keep the inexact-em marker so downstream geometry refuses instead of using 0.
                    match property {
                        Property::MarginTop => computed.margin_top = Margin::Em(1),
                        Property::MarginRight => computed.margin_right = Margin::Em(1),
                        Property::MarginBottom => computed.margin_bottom = Margin::Em(1),
                        Property::MarginLeft => computed.margin_left = Margin::Em(1),
                        Property::TextIndent => computed.text_indent = Margin::Em(1),
                        _ => unreachable!("rem margin on a non-margin property"),
                    }
                }
                Value::FontSizeRelative { larger } if property == Property::FontSize => {
                    // Round once to Page's integer pixels. Inheriting this value
                    // must not apply the scale factor again.
                    let px = u64::from(parent.unwrap_or(initial).font_size);
                    let (num, den) = if larger { (6, 5) } else { (5, 6) };
                    computed.font_size = u32::try_from((px * num + den / 2) / den).unwrap_or(0);
                }
                Value::FontSizePercent(percent) if property == Property::FontSize => {
                    let product = parent.unwrap_or(initial).font_size.checked_mul(percent);
                    computed.font_size = product
                        .filter(|p| p % 10_000 == 0)
                        .map_or(0, |p| p / 10_000);
                }
                Value::LineHeightPercent(percent) if property == Property::LineHeight => {
                    let product = computed.font_size.checked_mul(percent);
                    // Zero signals unrepresentable subpixel geometry to the style
                    // tree and used-height gate, never a fallback to normal.
                    computed.line_height = Some(
                        product
                            .filter(|p| p % 10_000 == 0)
                            .map_or(0, |p| p / 10_000),
                    );
                    computed.line_height_number = None;
                    computed.line_height_precise = None;
                    // fs * percent / 10_000 px, in hundredths of a pixel.
                    computed.line_height_centipx = match (product, computed.line_height) {
                        (Some(p), Some(0)) => Some(p / 100),
                        _ => None,
                    };
                }
                Value::LineHeightNumber(number) if property == Property::LineHeight => {
                    computed.line_height = None;
                    computed.line_height_number = Some(number);
                    computed.line_height_precise = None;
                    computed.line_height_centipx = None;
                }
                Value::LineHeightPrecise(number) if property == Property::LineHeight => {
                    computed.line_height = None;
                    computed.line_height_number = None;
                    computed.line_height_precise = Some(number);
                    computed.line_height_centipx = None;
                }
                Value::LineHeight(px) if property == Property::LineHeight => {
                    computed.line_height = px;
                    computed.line_height_number = None;
                    computed.line_height_precise = None;
                    // `Some(0)` only arises from inheriting an unrepresentable fractional length, whose
                    // exact size the parent carries.
                    computed.line_height_centipx = if px == Some(0) {
                        parent.unwrap_or(initial).line_height_centipx
                    } else {
                        None
                    };
                }
                Value::BackgroundCurrentColor if property == Property::BackgroundColor => {
                    computed.background_color = None;
                    computed.background_current_color = true;
                }
                Value::MaskImage(present) if property == Property::MaskImage => {
                    computed.mask_image = present;
                }
                Value::BackgroundColor(color) if property == Property::BackgroundColor => {
                    computed.background_color = color;
                    computed.background_current_color = false;
                }
                Value::Padding(px) if property == Property::PaddingLeft => {
                    computed.padding_left = px;
                }
                Value::Padding(px) if property == Property::PaddingRight => {
                    computed.padding_right = px;
                }
                Value::Padding(px) if property == Property::PaddingTop => computed.padding_top = px,
                Value::Padding(px) if property == Property::PaddingBottom => {
                    computed.padding_bottom = px;
                }
                value if Property::DECOR.contains(&property) => computed.decor.set(property, value),
                _ => unreachable!("resolved property value has the wrong type"),
            }
        }
        // Em margins resolve against this element's own computed font size,
        // which the property loop has now settled. An inexact or overflowing
        // product keeps the `Em` marker so downstream passes refuse the
        // geometry instead of painting a rounded margin.
        for margin in [
            &mut computed.text_indent,
            &mut computed.margin_top,
            &mut computed.margin_right,
            &mut computed.margin_bottom,
            &mut computed.margin_left,
        ] {
            if let Margin::Em(units) = *margin {
                let product = i64::from(computed.font_size) * i64::from(units);
                if product % 10_000 == 0 {
                    if let Ok(px) = i32::try_from(product / 10_000) {
                        *margin = Margin::Px(px);
                    }
                }
            }
        }
        for length in [&mut computed.width, &mut computed.height] {
            if let Length::Percent(v) = *length {
                if v & LENGTH_EM_FLAG != 0 {
                    let product = u64::from(computed.font_size) * u64::from(v & !LENGTH_EM_FLAG);
                    if product % 10_000 == 0 {
                        if let Ok(px) = u32::try_from(product / 10_000) {
                            *length = Length::Px(px);
                        }
                    }
                }
            }
        }
        // Positive em borders snap down at one CSS pixel per device pixel.
        for width in &mut computed.decor.border_width {
            if *width & PADDING_EM_FLAG != 0 {
                let product = u64::from(computed.font_size) * u64::from(*width & !PADDING_EM_FLAG);
                *width = u32::try_from(product / 10000)
                    .unwrap_or(0)
                    .max(u32::from(product > 0))
                    .min(1_000_000);
            }
        }
        for padding in [
            &mut computed.padding_top,
            &mut computed.padding_right,
            &mut computed.padding_bottom,
            &mut computed.padding_left,
        ] {
            if *padding != PADDING_UNREPRESENTABLE
                && *padding & PADDING_EM_FLAG == 0
                && *padding & PADDING_REM_FLAG != 0
            {
                // Unresolved rem carrier (the style tree resolves it before the cascade): never a px value.
                *padding = PADDING_UNREPRESENTABLE;
            } else if *padding != PADDING_UNREPRESENTABLE && *padding & PADDING_EM_FLAG != 0 {
                let product =
                    u64::from(computed.font_size) * u64::from(*padding & !PADDING_EM_FLAG);
                *padding = if product % 10_000 == 0 {
                    u32::try_from(product / 10_000)
                        .ok()
                        .filter(|px| *px < PADDING_EM_FLAG)
                        .unwrap_or(PADDING_UNREPRESENTABLE)
                } else {
                    PADDING_UNREPRESENTABLE
                };
            }
        }
        computed
    }
}

fn precedence(origin: Origin, important: bool) -> u8 {
    match (origin, important) {
        (Origin::UserAgent, false) => 0,
        (Origin::User, false) => 1,
        (Origin::Author, false) => 2,
        (Origin::Author, true) => 3,
        (Origin::User, true) => 4,
        (Origin::UserAgent, true) => 5,
    }
}

#[allow(clippy::too_many_lines)] // Explicit per-property initial/inherited values and origin rollback.
#[expect(
    clippy::large_types_passed_by_value,
    reason = "Keep the existing by-value computed style interface."
)]
fn resolve(
    value: Value,
    property: Property,
    parent: Option<Computed>,
    initial: Computed,
    origin: Origin,
    declarations: &[Declaration],
) -> Value {
    let initial_value = match property {
        Property::Display => Value::Display(initial.display),
        Property::Position => Value::Position(initial.positioned.position),
        Property::Float => Value::Float(initial.positioned.float),
        Property::Clear => Value::Clear(initial.positioned.clear),
        Property::Content => Value::Content(initial.positioned.content),
        Property::Top => Value::Offset(initial.positioned.offsets[0]),
        Property::Right => Value::Offset(initial.positioned.offsets[1]),
        Property::Bottom => Value::Offset(initial.positioned.offsets[2]),
        Property::Left => Value::Offset(initial.positioned.offsets[3]),
        Property::Color => Value::Color(initial.color),
        Property::Width => Value::Width(initial.width),
        Property::Height => Value::Height(initial.height),
        Property::BoxSizing => Value::BoxSizing(initial.box_sizing),
        Property::FlexGrow => Value::FlexGrow(initial.flex_grow),
        Property::FlexShrink => Value::FlexShrink(initial.flex_shrink),
        Property::FlexBasis => Value::FlexBasis(initial.flex_basis),
        Property::MinWidth => Value::MinWidth(initial.min_width),
        Property::MinHeight => Value::MinHeight(initial.min_height),
        Property::MaxHeight => Value::MaxHeight(initial.positioned.max_height),
        Property::OverflowHidden => Value::OverflowHidden(initial.overflow_hidden),
        Property::BoxShadow => Value::BoxShadow(initial.box_shadow),
        Property::OutlineSolid => Value::OutlineSolid(initial.outline_solid),
        Property::OutlineWidth => Value::OutlineWidth(initial.outline_width),
        Property::OutlineColor => Value::OutlineColor(initial.outline_color),
        Property::OutlineOffset => Value::OutlineOffset(initial.outline_offset),
        Property::ColumnGap => Value::ColumnGap(initial.column_gap),
        Property::RuleOverlap => Value::RuleOverlap(initial.page.rule_overlap),
        Property::RuleBreak => Value::RuleBreak(initial.page.rule_break),
        Property::RowRule => Value::RowRule(initial.page.row_rule),
        Property::PageMarker => Value::PageMarker(initial.page.marker),
        Property::HeightDeduction => Value::HeightDeduction(initial.page.height_deduction),
        Property::WidthDeduction => Value::WidthDeduction(initial.page.width_deduction),
        Property::ContentVisible => Value::ContentVisible(initial.page.content_visible),
        Property::PaintContainment => Value::PaintContainment(false),
        Property::Opacity => Value::Opacity(initial.page.opacity),
        Property::ColumnRule => Value::ColumnRule(initial.page.column_rule),
        Property::FlexDirection => Value::FlexDirection(initial.page.flex_direction),
        Property::FlexWrap => Value::FlexWrap(initial.page.flex_wrap),
        Property::RowGap => Value::RowGap(initial.page.row_gap),
        Property::GridColumns => Value::GridColumns(initial.page.grid_columns),
        Property::GridRows => Value::GridRows(initial.page.grid_rows),
        Property::GridColumnStart => Value::GridColumnStart(initial.page.grid_column_start),
        Property::GridColumnEnd => Value::GridColumnEnd(initial.page.grid_column_end),
        Property::GridRowStart => Value::GridRowStart(initial.page.grid_row_start),
        Property::GridRowEnd => Value::GridRowEnd(initial.page.grid_row_end),
        Property::ColumnCount => Value::ColumnCount(initial.page.column_count),
        Property::ColumnHeight => Value::ColumnHeight(initial.page.column_height),
        Property::ColumnNoWrap => Value::ColumnNoWrap(initial.page.column_no_wrap),
        Property::ColumnWidth => Value::ColumnWidth(initial.page.column_width),
        Property::ColumnFillAuto => Value::ColumnFillAuto(initial.page.column_fill_auto),
        Property::VerticalFlow => Value::VerticalFlow(initial.page.vertical_flow),
        Property::IntrinsicWidth => Value::IntrinsicWidth(initial.page.intrinsic_width),
        Property::AspectRatio => Value::AspectRatio(0, 0),
        Property::ColumnSpan => Value::ColumnSpan(false),
        Property::CloneDecoration => Value::CloneDecoration(false),
        Property::BreakAfter => Value::BreakAfter(false),
        Property::BreakInside => Value::BreakInside(false),
        Property::MarkerPosition => Value::MarkerPosition(Some(true)),
        Property::AlignContent => Value::AlignContent(initial.page.align_content),
        Property::AlignSelf => Value::AlignSelf(initial.page.align_self),
        Property::PageShadow => Value::PageShadow(initial.page.page_shadow),
        Property::PaddingBottomPercent => {
            Value::PaddingBottomPercent(initial.page.padding_bottom_percent)
        }

        Property::MaxWidth => Value::MaxWidth(initial.max_width),
        Property::JustifyContent => Value::JustifyContent(initial.justify_content),
        Property::AlignItems => Value::AlignItems(initial.align_items),
        Property::MarginLeft => Value::Margin(initial.margin_left),
        Property::MarginRight => Value::Margin(initial.margin_right),
        Property::MarginTop => Value::Margin(initial.margin_top),
        Property::MarginBottom => Value::Margin(initial.margin_bottom),
        Property::UnicodeBidi => Value::UnicodeBidi(initial.unicode_bidi),
        Property::Direction => Value::Direction(initial.direction),
        Property::CaptionSide => Value::CaptionBottom(initial.caption_bottom),
        Property::TableLayout => Value::FixedTable(initial.fixed_table),
        Property::BorderCollapse => Value::BorderCollapse(initial.border_collapse),
        Property::BorderSpacing => Value::BorderSpacing(initial.border_spacing),
        Property::TextTransform => Value::TextTransform(initial.text_transform),
        Property::FontVariantNumeric => Value::TabularNumbers(initial.tabular_numbers),
        Property::TextAlignLast => Value::TextAlign(initial.text_align_last),
        Property::TextAlign => Value::TextAlign(initial.text_align),
        Property::TextIndent => Value::Margin(initial.text_indent),
        Property::VerticalAlign => Value::VerticalAlign(initial.vertical_align),
        Property::ListStyleType => Value::ListStyleNone(initial.list_style_none),
        Property::ZIndex => Value::ZIndex(0),
        Property::Visibility => Value::Visibility(initial.positioned.hidden),
        Property::WhiteSpace => {
            if initial.white_space_pre {
                Value::WhiteSpacePre
            } else {
                Value::WhiteSpaceNowrap(initial.white_space_nowrap)
            }
        }
        Property::TextDecoration => Value::TextDecoration(initial.text_decoration),
        Property::FontFamily => Value::FontFamily(initial.font_family, initial.font_family_list),
        Property::FontSize => Value::FontSize(initial.font_size),
        Property::FontWeight => Value::FontWeight(initial.font_weight),
        Property::FontStyle => Value::FontStyle(initial.font_style),
        Property::LineHeight => Value::LineHeight(initial.line_height),
        Property::BackgroundColor => Value::BackgroundColor(initial.background_color),
        Property::PaddingLeft => Value::Padding(initial.padding_left),
        Property::PaddingRight => Value::Padding(initial.padding_right),
        Property::PaddingTop => Value::Padding(initial.padding_top),
        Property::PaddingBottom => Value::Padding(initial.padding_bottom),
        decor => initial.decor.get(decor),
    };
    let inherited = match property {
        Property::Display => Value::Display(parent.unwrap_or(initial).display),
        Property::Position => Value::Position(parent.unwrap_or(initial).positioned.position),
        Property::Float => Value::Float(parent.unwrap_or(initial).positioned.float),
        Property::Clear => Value::Clear(parent.unwrap_or(initial).positioned.clear),
        Property::Content => Value::Content(parent.unwrap_or(initial).positioned.content),
        Property::Top => Value::Offset(parent.unwrap_or(initial).positioned.offsets[0]),
        Property::Right => Value::Offset(parent.unwrap_or(initial).positioned.offsets[1]),
        Property::Bottom => Value::Offset(parent.unwrap_or(initial).positioned.offsets[2]),
        Property::Left => Value::Offset(parent.unwrap_or(initial).positioned.offsets[3]),
        Property::Color => Value::Color(parent.unwrap_or(initial).color),
        Property::Width => Value::Width(parent.unwrap_or(initial).width),
        Property::Height => Value::Height(parent.unwrap_or(initial).height),
        Property::BoxSizing => Value::BoxSizing(parent.unwrap_or(initial).box_sizing),
        Property::FlexGrow => Value::FlexGrow(parent.unwrap_or(initial).flex_grow),
        Property::FlexShrink => Value::FlexShrink(parent.unwrap_or(initial).flex_shrink),
        Property::FlexBasis => Value::FlexBasis(parent.unwrap_or(initial).flex_basis),
        Property::MinWidth => Value::MinWidth(parent.unwrap_or(initial).min_width),
        Property::MinHeight => Value::MinHeight(parent.unwrap_or(initial).min_height),
        Property::MaxHeight => Value::MaxHeight(parent.unwrap_or(initial).positioned.max_height),
        Property::OverflowHidden => {
            Value::OverflowHidden(parent.unwrap_or(initial).overflow_hidden)
        }
        Property::BoxShadow => Value::BoxShadow(parent.unwrap_or(initial).box_shadow),
        Property::OutlineSolid => Value::OutlineSolid(parent.unwrap_or(initial).outline_solid),
        Property::OutlineWidth => Value::OutlineWidth(parent.unwrap_or(initial).outline_width),
        Property::OutlineColor => Value::OutlineColor(parent.unwrap_or(initial).outline_color),
        Property::OutlineOffset => Value::OutlineOffset(parent.unwrap_or(initial).outline_offset),
        Property::ColumnGap => Value::ColumnGap(parent.unwrap_or(initial).column_gap),
        Property::RuleOverlap => Value::RuleOverlap(parent.unwrap_or(initial).page.rule_overlap),
        Property::RuleBreak => Value::RuleBreak(parent.unwrap_or(initial).page.rule_break),
        Property::RowRule => Value::RowRule(parent.unwrap_or(initial).page.row_rule),
        Property::PageMarker => Value::PageMarker(parent.unwrap_or(initial).page.marker),
        Property::HeightDeduction => {
            Value::HeightDeduction(parent.unwrap_or(initial).page.height_deduction)
        }
        Property::WidthDeduction => {
            Value::WidthDeduction(parent.unwrap_or(initial).page.width_deduction)
        }
        Property::ContentVisible => {
            Value::ContentVisible(parent.unwrap_or(initial).page.content_visible)
        }
        Property::PaintContainment => {
            Value::PaintContainment(parent.unwrap_or(initial).page.contain_paint)
        }
        Property::Opacity => Value::Opacity(parent.unwrap_or(initial).page.opacity),
        Property::ColumnRule => Value::ColumnRule(parent.unwrap_or(initial).page.column_rule),
        Property::FlexDirection => {
            Value::FlexDirection(parent.unwrap_or(initial).page.flex_direction)
        }
        Property::FlexWrap => Value::FlexWrap(parent.unwrap_or(initial).page.flex_wrap),
        Property::RowGap => Value::RowGap(parent.unwrap_or(initial).page.row_gap),
        Property::GridColumns => Value::GridColumns(parent.unwrap_or(initial).page.grid_columns),
        Property::GridRows => Value::GridRows(parent.unwrap_or(initial).page.grid_rows),
        Property::GridColumnStart => {
            Value::GridColumnStart(parent.unwrap_or(initial).page.grid_column_start)
        }
        Property::GridColumnEnd => {
            Value::GridColumnEnd(parent.unwrap_or(initial).page.grid_column_end)
        }
        Property::GridRowStart => {
            Value::GridRowStart(parent.unwrap_or(initial).page.grid_row_start)
        }
        Property::GridRowEnd => Value::GridRowEnd(parent.unwrap_or(initial).page.grid_row_end),
        Property::ColumnCount => Value::ColumnCount(parent.unwrap_or(initial).page.column_count),
        Property::ColumnHeight => Value::ColumnHeight(parent.unwrap_or(initial).page.column_height),
        Property::ColumnNoWrap => {
            Value::ColumnNoWrap(parent.unwrap_or(initial).page.column_no_wrap)
        }
        Property::ColumnWidth => Value::ColumnWidth(parent.unwrap_or(initial).page.column_width),
        Property::ColumnFillAuto => {
            Value::ColumnFillAuto(parent.unwrap_or(initial).page.column_fill_auto)
        }
        Property::VerticalFlow => Value::VerticalFlow(parent.unwrap_or(initial).page.vertical_flow),
        Property::MarkerPosition => Value::MarkerPosition(Some(
            parent.and_then(|p| p.page.outside_marker).unwrap_or(true),
        )),
        Property::BreakInside => Value::BreakInside(parent.unwrap_or(initial).page.avoid_inside),
        Property::BreakAfter => Value::BreakAfter(parent.unwrap_or(initial).page.avoid_after),
        Property::AspectRatio => {
            let (x, y) = parent.unwrap_or(initial).page.aspect_ratio;
            Value::AspectRatio(x, y)
        }
        Property::ColumnSpan => Value::ColumnSpan(parent.unwrap_or(initial).page.column_span),
        Property::CloneDecoration => {
            Value::CloneDecoration(parent.unwrap_or(initial).page.clone_decoration)
        }
        Property::IntrinsicWidth => {
            Value::IntrinsicWidth(parent.unwrap_or(initial).page.intrinsic_width)
        }
        Property::AlignContent => Value::AlignContent(parent.unwrap_or(initial).page.align_content),
        Property::AlignSelf => Value::AlignSelf(parent.unwrap_or(initial).page.align_self),
        Property::PageShadow => Value::PageShadow(parent.unwrap_or(initial).page.page_shadow),
        Property::PaddingBottomPercent => {
            Value::PaddingBottomPercent(parent.unwrap_or(initial).page.padding_bottom_percent)
        }

        Property::MaxWidth => Value::MaxWidth(parent.unwrap_or(initial).max_width),
        Property::JustifyContent => {
            Value::JustifyContent(parent.unwrap_or(initial).justify_content)
        }
        Property::AlignItems => Value::AlignItems(parent.unwrap_or(initial).align_items),
        Property::MarginLeft => Value::Margin(parent.unwrap_or(initial).margin_left),
        Property::MarginRight => Value::Margin(parent.unwrap_or(initial).margin_right),
        Property::MarginTop => Value::Margin(parent.unwrap_or(initial).margin_top),
        Property::MarginBottom => Value::Margin(parent.unwrap_or(initial).margin_bottom),
        Property::UnicodeBidi => Value::UnicodeBidi(parent.unwrap_or(initial).unicode_bidi),
        Property::Direction => Value::Direction(parent.unwrap_or(initial).direction),
        Property::CaptionSide => Value::CaptionBottom(parent.unwrap_or(initial).caption_bottom),
        Property::TableLayout => Value::FixedTable(parent.unwrap_or(initial).fixed_table),
        Property::BorderCollapse => {
            Value::BorderCollapse(parent.unwrap_or(initial).border_collapse)
        }
        Property::BorderSpacing => Value::BorderSpacing(parent.unwrap_or(initial).border_spacing),
        Property::TextTransform => Value::TextTransform(parent.unwrap_or(initial).text_transform),
        Property::FontVariantNumeric => {
            Value::TabularNumbers(parent.unwrap_or(initial).tabular_numbers)
        }
        Property::TextAlignLast => Value::TextAlign(parent.unwrap_or(initial).text_align_last),
        Property::TextAlign => Value::TextAlign(parent.unwrap_or(initial).text_align),
        Property::TextIndent => Value::Margin(parent.unwrap_or(initial).text_indent),
        Property::VerticalAlign => Value::VerticalAlign(parent.unwrap_or(initial).vertical_align),
        Property::ListStyleType => Value::ListStyleNone(parent.unwrap_or(initial).list_style_none),
        Property::ZIndex => Value::ZIndex(parent.unwrap_or(initial).positioned.z_index),
        Property::Visibility => Value::Visibility(parent.unwrap_or(initial).positioned.hidden),
        Property::WhiteSpace => {
            if parent.unwrap_or(initial).white_space_pre {
                Value::WhiteSpacePre
            } else {
                Value::WhiteSpaceNowrap(parent.unwrap_or(initial).white_space_nowrap)
            }
        }
        Property::TextDecoration => {
            Value::TextDecoration(parent.unwrap_or(initial).text_decoration)
        }
        Property::FontFamily => Value::FontFamily(
            parent.unwrap_or(initial).font_family,
            parent.unwrap_or(initial).font_family_list,
        ),
        Property::FontSize => Value::FontSize(parent.unwrap_or(initial).font_size),
        Property::FontWeight => Value::FontWeight(parent.unwrap_or(initial).font_weight),
        Property::FontStyle => Value::FontStyle(parent.unwrap_or(initial).font_style),
        Property::LineHeight => parent.unwrap_or(initial).computed_line_height(),
        Property::BackgroundColor => {
            if parent.unwrap_or(initial).background_current_color {
                Value::BackgroundCurrentColor
            } else {
                Value::BackgroundColor(parent.unwrap_or(initial).background_color)
            }
        }
        Property::PaddingLeft => Value::Padding(parent.unwrap_or(initial).padding_left),
        Property::PaddingRight => Value::Padding(parent.unwrap_or(initial).padding_right),
        Property::PaddingTop => Value::Padding(parent.unwrap_or(initial).padding_top),
        Property::PaddingBottom => Value::Padding(parent.unwrap_or(initial).padding_bottom),
        decor => parent.unwrap_or(initial).decor.get(decor),
    };
    match value {
        Value::Inherit => inherited,
        Value::Initial => initial_value,
        Value::Unset => match property {
            Property::Color
            | Property::Direction
            | Property::BorderCollapse
            | Property::CaptionSide
            | Property::BorderSpacing
            | Property::TextTransform
            | Property::TextAlignLast
            | Property::FontVariantNumeric
            | Property::TextAlign
            | Property::TextIndent
            | Property::ListStyleType
            | Property::Visibility
            | Property::WhiteSpace
            | Property::FontFamily
            | Property::FontSize
            | Property::FontWeight
            | Property::FontStyle
            | Property::LineHeight => inherited,
            _ => initial_value,
        },
        Value::Revert => {
            // Revert crosses the *origin* boundary, even for important values.
            // For author declarations the next lower origin is user or UA;
            // user declarations fall back to UA. UA revert uses initial or
            // inherited value. A layer-specific revert-layer is distinct.
            let lower = declarations
                .iter()
                .filter(|decl| {
                    decl.property == property && origin_rank(decl.origin) < origin_rank(origin)
                })
                .max_by_key(|decl| {
                    (
                        precedence(decl.origin, decl.important),
                        decl.specificity,
                        decl.source_order,
                    )
                });
            lower.map_or_else(
                || {
                    if matches!(
                        property,
                        Property::Color
                            | Property::Direction
                            | Property::BorderCollapse
                            | Property::CaptionSide
                            | Property::BorderSpacing
                            | Property::TextTransform
                            | Property::TextAlignLast
                            | Property::FontVariantNumeric
                            | Property::TextAlign
                            | Property::TextIndent
                            | Property::ListStyleType
                            | Property::Visibility
                            | Property::WhiteSpace
                            | Property::FontFamily
                            | Property::FontSize
                            | Property::FontWeight
                            | Property::FontStyle
                            | Property::LineHeight
                    ) {
                        inherited
                    } else {
                        initial_value
                    }
                },
                |decl| {
                    resolve(
                        decl.value,
                        property,
                        parent,
                        initial,
                        decl.origin,
                        declarations,
                    )
                },
            )
        }
        concrete => concrete,
    }
}

fn origin_rank(origin: Origin) -> u8 {
    match origin {
        Origin::UserAgent => 0,
        Origin::User => 1,
        Origin::Author => 2,
    }
}

/// True when a width/height still carries an unresolved em marker (inexact or overflowing product).
#[must_use]
pub fn length_em_unresolved(length: Length) -> bool {
    matches!(length, Length::Percent(v) if v & LENGTH_EM_FLAG != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declaration(property: Property, value: Value, origin: Origin, order: u32) -> Declaration {
        Declaration {
            property,
            value,
            origin,
            important: false,
            specificity: (0, 1, 0),
            source_order: order,
        }
    }

    #[test]
    #[expect(clippy::too_many_lines)]
    fn display_is_not_inherited_but_color_is() {
        let parent = Computed {
            mask_image: false,
            display: Display::Block,
            positioned: Positioned::INITIAL,
            color: 0x12_34_56,
            width: Length::Px(42),
            height: Length::Auto,
            box_sizing: BoxSizing::ContentBox,
            flex_grow: 0,
            flex_shrink: 1,
            flex_basis: Length::Auto,
            min_width: Length::Auto,
            min_height: Length::Auto,
            overflow_hidden: false,
            box_shadow: None,
            outline_solid: false,
            outline_width: 3,
            outline_color: None,
            outline_offset: 0,
            column_gap: Length::Auto,
            page: PageLayout::INITIAL,
            max_width: Length::Auto,
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::Stretch,
            margin_left: Margin::Px(0),
            margin_right: Margin::Px(0),
            margin_top: Margin::Px(0),
            margin_bottom: Margin::Px(0),
            direction: Direction::Ltr,
            unicode_bidi: UnicodeBidi::Normal,
            caption_bottom: false,
            fixed_table: false,
            border_collapse: false,
            border_spacing: 2,
            text_transform: TextTransform::None,
            text_align_last: TextAlign::Initial,
            tabular_numbers: None,
            text_align: TextAlign::Initial,
            text_indent: Margin::Px(0),
            vertical_align: VerticalAlign::Baseline,
            list_style_none: false,
            white_space_nowrap: false,
            white_space_pre: false,
            text_decoration: TextDecoration::None,
            font_weight: 400,
            font_style: FontStyle::Normal,
            font_size: 16,
            font_family: None,
            font_family_list: None,
            line_height: None,
            line_height_number: None,
            line_height_precise: None,
            line_height_centipx: None,
            background_color: None,
            background_current_color: false,
            padding_left: 0,
            padding_right: 0,
            padding_top: 0,
            padding_bottom: 0,
            decor: Decor::INITIAL,
        };
        assert_eq!(
            Computed::cascade(Some(parent), &[]),
            Computed {
                mask_image: false,
                display: Display::Inline,
                positioned: Positioned::INITIAL,
                color: parent.color,
                width: Length::Auto,
                height: Length::Auto,
                box_sizing: BoxSizing::ContentBox,
                flex_grow: 0,
                flex_shrink: 1,
                flex_basis: Length::Auto,
                min_width: Length::Auto,
                min_height: Length::Auto,
                overflow_hidden: false,
                box_shadow: None,
                outline_solid: false,
                outline_width: 3,
                outline_color: None,
                outline_offset: 0,
                column_gap: Length::Auto,
                page: PageLayout::INITIAL,
                max_width: Length::Auto,
                justify_content: JustifyContent::FlexStart,
                align_items: AlignItems::Stretch,
                margin_left: Margin::Px(0),
                margin_right: Margin::Px(0),
                margin_top: Margin::Px(0),
                margin_bottom: Margin::Px(0),
                direction: Direction::Ltr,
                unicode_bidi: UnicodeBidi::Normal,
                caption_bottom: false,
                fixed_table: false,
                border_collapse: false,
                border_spacing: 2,
                text_transform: TextTransform::None,
                text_align_last: TextAlign::Initial,
                tabular_numbers: None,
                text_align: TextAlign::Initial,
                text_indent: Margin::Px(0),
                vertical_align: VerticalAlign::Baseline,
                list_style_none: false,
                white_space_nowrap: false,
                white_space_pre: false,
                text_decoration: TextDecoration::None,
                font_weight: 400,
                font_style: FontStyle::Normal,
                font_size: 16,
                font_family: None,
                font_family_list: None,
                line_height: None,
                line_height_number: None,
                line_height_precise: None,
                line_height_centipx: None,
                background_color: None,
                background_current_color: false,
                padding_left: 0,
                padding_right: 0,
                padding_top: 0,
                padding_bottom: 0,
                decor: Decor::INITIAL,
            }
        );
    }

    #[test]
    fn font_size_inherits_and_css_wide_keywords_keep_their_scope() {
        let parent = Computed {
            font_weight: 400,
            font_style: FontStyle::Normal,
            font_size: 24,
            ..Computed::INITIAL
        };
        assert_eq!(Computed::cascade(Some(parent), &[]).font_size, 24);
        for (value, expected) in [
            (Value::Inherit, 24),
            (Value::Unset, 24),
            (Value::Initial, 16),
            (Value::FontSize(19), 19),
        ] {
            let declaration = declaration(Property::FontSize, value, Origin::Author, 0);
            assert_eq!(
                Computed::cascade(Some(parent), &[declaration]).font_size,
                expected
            );
        }
    }

    #[test]
    fn width_defaults_auto_and_inherits_only_when_requested() {
        let parent = Computed {
            width: Length::Percent(3750),
            ..Computed::INITIAL
        };
        assert_eq!(Computed::cascade(Some(parent), &[]).width, Length::Auto);
        for (value, expected) in [
            (Value::Inherit, parent.width),
            (Value::Initial, Length::Auto),
            (Value::Unset, Length::Auto),
            (Value::Width(Length::Px(180)), Length::Px(180)),
        ] {
            let got = Computed::cascade(
                Some(parent),
                &[declaration(Property::Width, value, Origin::Author, 0)],
            );
            assert_eq!(got.width, expected);
        }
    }

    #[test]
    fn height_is_not_inherited_without_a_declaration() {
        let parent = Computed {
            height: Length::Px(240),
            ..Computed::INITIAL
        };
        assert_eq!(Computed::cascade(Some(parent), &[]).height, Length::Auto);
        for (value, expected) in [
            (Value::Inherit, Length::Px(240)),
            (Value::Initial, Length::Auto),
            (Value::Unset, Length::Auto),
            (Value::Height(Length::Percent(5000)), Length::Percent(5000)),
        ] {
            assert_eq!(
                Computed::cascade(
                    Some(parent),
                    &[declaration(Property::Height, value, Origin::Author, 0)]
                )
                .height,
                expected
            );
        }
    }

    #[test]
    fn importance_origin_specificity_and_order_are_distinct() {
        let mut rules = vec![
            declaration(
                Property::Display,
                Value::Display(Display::None),
                Origin::Author,
                3,
            ),
            declaration(
                Property::Display,
                Value::Display(Display::Block),
                Origin::Author,
                4,
            ),
        ];
        assert_eq!(Computed::cascade(None, &rules).display, Display::Block);
        rules[0].specificity = (1, 0, 0);
        assert_eq!(Computed::cascade(None, &rules).display, Display::None);
        rules[1].important = true;
        assert_eq!(Computed::cascade(None, &rules).display, Display::Block);
        rules.push(Declaration {
            origin: Origin::User,
            important: true,
            ..rules[0]
        });
        assert_eq!(Computed::cascade(None, &rules).display, Display::None);
        rules.push(Declaration {
            origin: Origin::UserAgent,
            important: true,
            value: Value::Display(Display::ListItem),
            ..rules[0]
        });
        assert_eq!(Computed::cascade(None, &rules).display, Display::ListItem);
    }

    #[test]
    fn every_property_is_cascaded_or_decor() {
        // The cascade iterates a fixed list. A property in neither CASCADED nor DECOR is parsed and
        // then silently dropped, with no refusal count to show for it. This pins the union against
        // the variant count so a new variant cannot be added unwired: if you add one, this fails
        // and tells you to wire it.
        const VARIANTS: usize = 115;
        let union = Computed::CASCADED.len() + Property::DECOR.len();
        assert_eq!(
            union,
            VARIANTS,
            "CASCADED ({}) + DECOR ({}) must cover every Property variant ({VARIANTS})",
            Computed::CASCADED.len(),
            Property::DECOR.len()
        );
        // No duplicates: a property listed twice would hide a missing one.
        let mut all: Vec<Property> = Computed::CASCADED
            .iter()
            .copied()
            .chain(Property::DECOR)
            .collect();
        let total = all.len();
        all.sort_by_key(|p| format!("{p:?}"));
        all.dedup();
        assert_eq!(
            all.len(),
            total,
            "a property appears in both CASCADED and DECOR"
        );
    }

    #[test]
    fn mask_image_declaration_reaches_the_computed_style() {
        let rules = [Declaration {
            property: Property::MaskImage,
            value: Value::MaskImage(true),
            origin: Origin::Author,
            important: false,
            specificity: (0, 1, 0),
            source_order: 0,
        }];
        let computed = Computed::cascade(None, &rules);
        eprintln!(
            "CASCADE mask_image={} bg={:?}",
            computed.mask_image,
            computed.used_background_color()
        );
        assert!(
            computed.mask_image,
            "a MaskImage declaration must set the flag"
        );
    }

    #[test]
    #[expect(clippy::too_many_lines)]
    fn css_wide_keywords_resolve_per_property() {
        let parent = Computed {
            mask_image: false,
            display: Display::Block,
            positioned: Positioned::INITIAL,
            color: 0x22_33_44,
            width: Length::Px(42),
            height: Length::Auto,
            box_sizing: BoxSizing::ContentBox,
            flex_grow: 0,
            flex_shrink: 1,
            flex_basis: Length::Auto,
            min_width: Length::Auto,
            min_height: Length::Auto,
            overflow_hidden: false,
            box_shadow: None,
            outline_solid: false,
            outline_width: 3,
            outline_color: None,
            outline_offset: 0,
            column_gap: Length::Auto,
            page: PageLayout::INITIAL,
            max_width: Length::Auto,
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::Stretch,
            margin_left: Margin::Px(0),
            margin_right: Margin::Px(0),
            margin_top: Margin::Px(0),
            margin_bottom: Margin::Px(0),
            direction: Direction::Ltr,
            unicode_bidi: UnicodeBidi::Normal,
            caption_bottom: false,
            fixed_table: false,
            border_collapse: false,
            border_spacing: 2,
            text_transform: TextTransform::None,
            text_align_last: TextAlign::Initial,
            tabular_numbers: None,
            text_align: TextAlign::Initial,
            text_indent: Margin::Px(0),
            vertical_align: VerticalAlign::Baseline,
            list_style_none: false,
            white_space_nowrap: false,
            white_space_pre: false,
            text_decoration: TextDecoration::None,
            font_weight: 400,
            font_style: FontStyle::Normal,
            font_size: 16,
            font_family: None,
            font_family_list: None,
            line_height: None,
            line_height_number: None,
            line_height_precise: None,
            line_height_centipx: None,
            background_color: None,
            background_current_color: false,
            padding_left: 0,
            padding_right: 0,
            padding_top: 0,
            padding_bottom: 0,
            decor: Decor::INITIAL,
        };
        for (keyword, expected_display, expected_color) in [
            (Value::Inherit, Display::Block, parent.color),
            (Value::Initial, Display::Inline, 0),
            (Value::Unset, Display::Inline, parent.color),
        ] {
            let declarations = [
                declaration(Property::Display, keyword, Origin::Author, 0),
                declaration(Property::Color, keyword, Origin::Author, 1),
            ];
            assert_eq!(
                Computed::cascade(Some(parent), &declarations),
                Computed {
                    mask_image: false,
                    display: expected_display,
                    positioned: Positioned::INITIAL,
                    color: expected_color,
                    width: Length::Auto,
                    height: Length::Auto,
                    box_sizing: BoxSizing::ContentBox,
                    flex_grow: 0,
                    flex_shrink: 1,
                    flex_basis: Length::Auto,
                    min_width: Length::Auto,
                    min_height: Length::Auto,
                    overflow_hidden: false,
                    box_shadow: None,
                    outline_solid: false,
                    outline_width: 3,
                    outline_color: None,
                    outline_offset: 0,
                    column_gap: Length::Auto,
                    page: PageLayout::INITIAL,
                    max_width: Length::Auto,
                    justify_content: JustifyContent::FlexStart,
                    align_items: AlignItems::Stretch,
                    margin_left: Margin::Px(0),
                    margin_right: Margin::Px(0),
                    margin_top: Margin::Px(0),
                    margin_bottom: Margin::Px(0),
                    direction: Direction::Ltr,
                    unicode_bidi: UnicodeBidi::Normal,
                    caption_bottom: false,
                    fixed_table: false,
                    border_collapse: false,
                    border_spacing: 2,
                    text_transform: TextTransform::None,
                    text_align_last: TextAlign::Initial,
                    tabular_numbers: None,
                    text_align: TextAlign::Initial,
                    text_indent: Margin::Px(0),
                    vertical_align: VerticalAlign::Baseline,
                    list_style_none: false,
                    white_space_nowrap: false,
                    white_space_pre: false,
                    text_decoration: TextDecoration::None,
                    font_weight: 400,
                    font_style: FontStyle::Normal,
                    font_size: 16,
                    font_family: None,
                    font_family_list: None,
                    line_height: None,
                    line_height_number: None,
                    line_height_precise: None,
                    line_height_centipx: None,
                    background_color: None,
                    background_current_color: false,
                    padding_left: 0,
                    padding_right: 0,
                    padding_top: 0,
                    padding_bottom: 0,
                    decor: Decor::INITIAL,
                }
            );
        }
    }

    #[test]
    fn revert_uses_lower_origin_not_earlier_same_origin() {
        let rules = [
            declaration(
                Property::Color,
                Value::Color(0x11_11_11),
                Origin::UserAgent,
                0,
            ),
            declaration(Property::Color, Value::Color(0x22_22_22), Origin::User, 1),
            declaration(Property::Color, Value::Color(0x33_33_33), Origin::Author, 2),
            declaration(Property::Color, Value::Revert, Origin::Author, 3),
        ];
        assert_eq!(Computed::cascade(None, &rules).color, 0x22_22_22);
    }
}
