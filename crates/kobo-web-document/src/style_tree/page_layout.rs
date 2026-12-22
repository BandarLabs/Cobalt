//! Additional declarations for Page view. Keep the exact-layout parser conservative.
use super::{opaque_color, parse_em_length, parse_width};
use crate::computed_style::{
    AlignItems as A, Flow, GapRule, JustifyContent as J, Length, PageShadow, Property as P, Track,
    Tracks, Value as V, Wrap,
};

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Fractions are range checked before conversion to thousandths"
)]
fn track(v: &str) -> Option<Track> {
    if v == "auto" {
        return Some(Track::Auto);
    }
    if let Some(n) = v.strip_suffix("fr") {
        let f = n.parse::<f32>().ok()?;
        return (0.0..=65.0)
            .contains(&f)
            .then(|| Track::Fraction((f * 1000.).round() as u16));
    }
    if let Some(n) = v
        .strip_prefix("fit-content(")
        .and_then(|v| v.strip_suffix(')'))
    {
        return Some(Track::Fit(n.strip_suffix("px")?.parse().ok()?));
    }
    match parse_width(v)? {
        Length::Px(n) => Some(Track::Px(n.try_into().ok()?)),
        Length::Percent(n) => Some(Track::Percent(n.try_into().ok()?)),
        Length::Auto => None,
    }
}
fn tracks(v: &str) -> Option<Tracks> {
    let mut out = Tracks::EMPTY;
    if let Some(args) = v.strip_prefix("repeat(").and_then(|x| x.strip_suffix(')')) {
        let (n, body) = args.split_once(',')?;
        out.repeat = match n.trim() {
            "auto-fill" | "auto-fit" => 0,
            n => n.parse().ok().filter(|n| (1..=128).contains(n))?,
        };
        out.len = 1;
        out.items[0] = track(body.trim())?;
        return Some(out);
    }
    let mut parts = v.split_ascii_whitespace();
    let first = track(parts.next()?)?;
    out.items[0] = first;
    out.len = 1;
    for part in parts {
        let t = track(part)?;
        if t == first && out.len == 1 {
            out.repeat = out.repeat.checked_add(1)?.min(128);
            continue;
        }
        while out.repeat > 1 {
            *out.items.get_mut(usize::from(out.len))? = first;
            out.len += 1;
            out.repeat -= 1;
        }
        *out.items.get_mut(usize::from(out.len))? = t;
        out.len += 1;
    }
    Some(out)
}
fn line(v: &str) -> Option<i16> {
    if v == "auto" {
        return Some(0);
    }
    let n = v.parse::<i16>().ok()?;
    (n != 0 && (-128..=128).contains(&n)).then_some(n)
}
fn flow(v: &str) -> Option<Flow> {
    Some(match v {
        "row" => Flow::Row,
        "row-reverse" => Flow::RowReverse,
        "column" => Flow::Column,
        "column-reverse" => Flow::ColumnReverse,
        _ => return None,
    })
}
fn wrap(v: &str) -> Option<Wrap> {
    Some(match v {
        "nowrap" => Wrap::NoWrap,
        "wrap" => Wrap::Wrap,
        "wrap-reverse" => Wrap::Reverse,
        _ => return None,
    })
}
fn gap(v: &str) -> Option<Length> {
    parse_width(v).or_else(|| parse_em_length(v))
}
fn shadow(v: &str) -> Option<PageShadow> {
    let mut offsets = [0; 4];
    let mut count = 0;
    let mut inset = false;
    let mut color = None;
    let compact = v.replace(", ", ",");
    for token in compact.split_ascii_whitespace() {
        if token == "inset" && !inset {
            inset = true;
            continue;
        }
        if let Some(rgb) = paper_color(token) {
            if color.replace(rgb).is_some() {
                return None;
            }
            continue;
        }
        let n = if token == "0" {
            0
        } else {
            token.strip_suffix("px")?.parse::<i32>().ok()?
        };
        if n.unsigned_abs() > 10000 {
            return None;
        }
        *offsets.get_mut(count)? = n;
        count += 1;
    }
    let [dx, dy, blur, spread] = offsets;
    if count < 2 || blur != 0 {
        return None;
    }
    Some(PageShadow {
        dx,
        dy,
        spread,
        inset,
        rgb: color?,
    })
}
// Page's opaque RGB display list approximates translucency over white paper.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::many_single_char_names,
    reason = "RGBA components are bounded and rounded to 8 bits"
)]
fn paper_color(v: &str) -> Option<u32> {
    if let Some(rgb) = opaque_color(v) {
        return Some(rgb);
    }
    match v {
        "hotpink" => return Some(0xff_69_b4),
        "lightgreen" => return Some(0x90_ee_90),
        "orange" => return Some(0xff_a5_00),
        "pink" => return Some(0xff_c0_cb),
        "lightblue" => return Some(0xad_d8_e6),
        "cyan" => return Some(0x00_ff_ff),
        "magenta" => return Some(0xff_00_ff),
        "lightgray" | "lightgrey" => return Some(0xd3_d3_d3),
        "darkgreen" => return Some(0x00_64_00),
        _ => {}
    }
    let mut args = v
        .strip_prefix("rgba(")?
        .strip_suffix(')')?
        .split(',')
        .map(str::trim);
    let r = args.next()?.parse::<u8>().ok()?;
    let g = args.next()?.parse::<u8>().ok()?;
    let b = args.next()?.parse::<u8>().ok()?;
    let a = args.next()?.parse::<f32>().ok()?;
    if args.next().is_some() || !(0.0..=1.).contains(&a) || a == 0. {
        return None;
    }
    let channel = |v: u8| (255. - a * (255. - f32::from(v))).round() as u32;
    Some((channel(r) << 16) | (channel(g) << 8) | channel(b))
}
// Solid gap rules use the element foreground when the color is omitted.
// Accept the shorthand components in any order and reject duplicate parts.
fn gap_rule(value: &str) -> Option<GapRule> {
    let (mut width, mut solid, mut color) = (None, false, None);
    for token in value.split_ascii_whitespace() {
        match token {
            "solid" if !solid => solid = true,
            "currentcolor" if color.is_none() => color = Some(None),
            _ if token.ends_with("px") && width.is_none() => {
                width = Some(token.strip_suffix("px")?.parse::<u16>().ok()?);
            }
            _ if color.is_none() => color = Some(Some(paper_color(token)?)),
            _ => return None,
        }
    }
    if !solid {
        return None;
    }
    let width = width.unwrap_or(3);
    Some(match color.flatten() {
        Some(rgb) => GapRule::Opaque(width, rgb),
        None => GapRule::CurrentColor(width),
    })
}

#[allow(
    clippy::too_many_lines,
    reason = "Each match arm expands a CSS property into longhands"
)]
pub(super) fn declarations(name: &str, v: &str) -> Option<Vec<(P, V)>> {
    let item = match name {
        "aspect-ratio" => {
            let (width, height) = v.split_once('/').unwrap_or((v, "1"));
            let (x, y) = (width.trim().parse().ok()?, height.trim().parse().ok()?);
            if x == 0 || y == 0 {
                return None;
            }
            (P::AspectRatio, V::AspectRatio(x, y))
        }
        "width" | "height" if v.ends_with("px") && v.contains('.') => {
            let (whole, fraction) = v.strip_suffix("px")?.split_once('.')?;
            if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let n = if whole.is_empty() {
                0
            } else {
                whole.parse::<u32>().ok()?
            };
            let n = Length::Px(n.checked_add(u32::from(fraction.as_bytes()[0] >= b'5'))?);
            if name == "width" {
                (P::Width, V::Width(n))
            } else {
                (P::Height, V::Height(n))
            }
        }
        "width" | "height" if v.starts_with("stretch(") => {
            let len = parse_width(v.strip_prefix("stretch(")?.strip_suffix(')')?.trim())?;
            if len == Length::Auto {
                return None;
            }
            (
                if name == "width" { P::Width } else { P::Height },
                V::Stretch(len),
            )
        }
        "width" if v.starts_with("fit-content(") => {
            let len = parse_width(v.strip_prefix("fit-content(")?.strip_suffix(')')?.trim())?;
            if len == Length::Auto {
                return None;
            }
            (P::Width, V::FitWidth(len))
        }
        "max-width" if matches!(v, "max-content" | "min-content") => {
            (P::MaxWidth, V::NaturalMaxWidth)
        }
        "max-width" if v.ends_with('%') => (P::MaxWidth, V::MaxWidth(parse_width(v)?)),

        "box-decoration-break" | "-webkit-box-decoration-break"
            if matches!(v, "slice" | "clone") =>
        {
            (P::CloneDecoration, V::CloneDecoration(v == "clone"))
        }
        "column-span" if matches!(v, "all" | "none") => (P::ColumnSpan, V::ColumnSpan(v == "all")),
        "height" | "max-height" if matches!(v, "max-content" | "min-content" | "fit-content") => (
            if name == "height" {
                P::Height
            } else {
                P::MaxHeight
            },
            V::IntrinsicHeight,
        ),
        "break-inside" | "break-after" if matches!(v, "avoid" | "avoid-column" | "auto") => {
            if name == "break-inside" {
                (P::BreakInside, V::BreakInside(v != "auto"))
            } else {
                (P::BreakAfter, V::BreakAfter(v != "auto"))
            }
        }
        "align-items" if v == "last baseline" => (P::AlignItems, V::LastBaseline),
        "list-style-position" => (
            P::MarkerPosition,
            match v {
                "outside" | "initial" => V::MarkerPosition(Some(true)),
                "inside" => V::MarkerPosition(Some(false)),
                "inherit" | "unset" => V::Inherit,
                "revert" | "revert-layer" => V::MarkerPosition(None),
                _ => return None,
            },
        ),
        "list-style-type" if v != "none" => {
            use crate::computed_style::ListMarker as M;
            let kind = match v {
                "decimal" => M::Decimal,
                "disc" => M::Disc,
                "square" => M::Square,
                "circle" => M::Circle,
                "lower-alpha" | "lower-latin" => M::LowerAlpha,
                "upper-alpha" | "upper-latin" => M::UpperAlpha,
                "lower-roman" => M::LowerRoman,
                "upper-roman" => M::UpperRoman,
                "disclosure-open" => M::Open,
                "disclosure-closed" => M::Closed,
                _ => return None,
            };
            return Some(vec![
                (P::PageMarker, V::PageMarker(Some(kind))),
                (P::ListStyleType, V::ListStyleNone(false)),
            ]);
        }
        "text-decoration" | "text-decoration-line" if v == "underline" => (
            P::TextDecoration,
            V::TextDecoration(crate::computed_style::TextDecoration::Underline),
        ),
        "contain" if matches!(v, "paint" | "strict" | "content" | "none") => {
            (P::PaintContainment, V::PaintContainment(v != "none"))
        }
        "opacity" => {
            let value = if let Some(n) = v.strip_suffix('%') {
                n.parse::<f32>().ok()? / 100.0
            } else {
                v.parse::<f32>().ok()?
            };
            if !value.is_finite() {
                return None;
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let alpha = (value.clamp(0., 1.) * 255.).round() as u8;
            (P::Opacity, V::Opacity(alpha))
        }
        "content-visibility" => (
            P::ContentVisible,
            V::ContentVisible(match v {
                "visible" => Some(true),
                "hidden" => Some(false),
                "auto" => None,
                _ => return None,
            }),
        ),
        "width" | "height" if v.starts_with("calc(") => {
            let amount = v
                .strip_prefix("calc(")?
                .strip_suffix(')')?
                .strip_prefix("100%")?
                .trim()
                .strip_prefix('-')?
                .trim()
                .strip_suffix("px")?
                .parse::<u16>()
                .ok()?;
            return Some(if name == "width" {
                vec![
                    (P::Width, V::Width(Length::Percent(10000))),
                    (P::WidthDeduction, V::WidthDeduction(amount)),
                ]
            } else {
                vec![
                    (P::Height, V::Height(Length::Percent(10000))),
                    (P::HeightDeduction, V::HeightDeduction(amount)),
                ]
            });
        }
        "inline-size" => (P::Width, V::Width(parse_width(v)?)),
        "block-size" => (P::Height, V::Height(parse_width(v)?)),
        "background-color" | "background" if opaque_color(v).is_none() && v != "transparent" => (
            P::BackgroundColor,
            V::BackgroundColor(Some(paper_color(v)?)),
        ),
        "color" if opaque_color(v).is_none() => (P::Color, V::Color(paper_color(v)?)),
        "box-shadow" => (
            P::PageShadow,
            V::PageShadow(if v == "none" { None } else { Some(shadow(v)?) }),
        ),
        "padding-bottom" if v.ends_with('%') => {
            let Length::Percent(n) = parse_width(v)? else {
                return None;
            };
            (
                P::PaddingBottomPercent,
                V::PaddingBottomPercent(n.try_into().ok()?),
            )
        }
        "flex-direction" => (P::FlexDirection, V::FlexDirection(flow(v)?)),
        "flex-wrap" => (P::FlexWrap, V::FlexWrap(wrap(v)?)),
        "flex-flow" => {
            let mut dir = None;
            let mut wrapping = None;
            for word in v.split_ascii_whitespace() {
                if let Some(d) = flow(word) {
                    dir = Some(d);
                } else {
                    wrapping = Some(wrap(word)?);
                }
            }
            return Some(vec![
                (P::FlexDirection, V::FlexDirection(dir.unwrap_or(Flow::Row))),
                (P::FlexWrap, V::FlexWrap(wrapping.unwrap_or(Wrap::NoWrap))),
            ]);
        }
        "flex" if v.ends_with('%') => {
            let mut parts = v.split_ascii_whitespace();
            let grow = parts.next()?.parse().ok()?;
            let shrink = parts.next()?.parse().ok()?;
            let basis = parse_width(parts.next()?)?;
            if parts.next().is_some() {
                return None;
            }
            return Some(vec![
                (P::FlexGrow, V::FlexGrow(grow)),
                (P::FlexShrink, V::FlexShrink(shrink)),
                (P::FlexBasis, V::FlexBasis(basis)),
            ]);
        }
        "align-content" => (
            P::AlignContent,
            V::AlignContent(match v {
                "stretch" | "normal" => None,
                "center" => Some(J::Center),
                "start" | "flex-start" => Some(J::FlexStart),
                "end" | "flex-end" => Some(J::FlexEnd),
                "space-between" => Some(J::SpaceBetween),
                "space-around" => Some(J::SpaceAround),
                "space-evenly" => Some(J::SpaceEvenly),
                _ => return None,
            }),
        ),
        "align-self" if matches!(v, "baseline" | "first baseline" | "last baseline") => {
            (P::AlignSelf, V::SelfBaseline(v == "last baseline"))
        }
        "align-self" => (
            P::AlignSelf,
            V::AlignSelf(match v {
                "auto" => None,
                "stretch" => Some(A::Stretch),
                "center" => Some(A::Center),
                "start" | "flex-start" => Some(A::FlexStart),
                "end" | "flex-end" => Some(A::FlexEnd),
                _ => return None,
            }),
        ),
        "width" if matches!(v, "max-content" | "fit-content" | "min-content") => {
            (P::IntrinsicWidth, V::IntrinsicWidth(true))
        }
        "writing-mode" => (
            P::VerticalFlow,
            V::VerticalFlow(match v {
                "vertical-rl" | "vertical-lr" => true,
                "horizontal-tb" => false,
                _ => return None,
            }),
        ),
        "row-gap" => (P::RowGap, V::RowGap(gap(v)?)),
        "column-gap" => (P::ColumnGap, V::ColumnGap(gap(v)?)),
        "gap" | "grid-gap" => {
            let mut parts = v.split_ascii_whitespace();
            let r = gap(parts.next()?)?;
            let c = if let Some(x) = parts.next() {
                gap(x)?
            } else {
                r
            };
            if parts.next().is_some() {
                return None;
            }
            return Some(vec![
                (P::ColumnGap, V::ColumnGap(c)),
                (P::RowGap, V::RowGap(r)),
            ]);
        }
        "column-height" => (
            P::ColumnHeight,
            V::ColumnHeight(if v == "auto" {
                0
            } else {
                v.strip_suffix("px")?.parse::<u16>().ok()?.max(1)
            }),
        ),
        "column-wrap" if matches!(v, "auto" | "wrap" | "nowrap") => {
            (P::ColumnNoWrap, V::ColumnNoWrap(v == "nowrap"))
        }
        "columns" | "column-count" | "column-width" => {
            let mut output = Vec::new();
            if name == "columns" {
                output.push((P::ColumnHeight, V::ColumnHeight(0)));
                output.push((P::ColumnNoWrap, V::ColumnNoWrap(false)));
            }
            for token in v.split_ascii_whitespace().take(2) {
                if let Some(px) = token.strip_suffix("px") {
                    output.push((P::ColumnWidth, V::ColumnWidth(px.parse().ok()?)));
                } else {
                    output.push((
                        P::ColumnCount,
                        V::ColumnCount(token.parse::<u8>().ok()?.clamp(1, 64)),
                    ));
                }
            }
            return Some(output);
        }
        "rule-overlap" => (
            P::RuleOverlap,
            V::RuleOverlap(match v {
                "column-over-row" => true,
                "row-over-column" => false,
                _ => return None,
            }),
        ),
        "rule-break" => (
            P::RuleBreak,
            V::RuleBreak(match v {
                "intersection" => true,
                "none" | "normal" => false,
                _ => return None,
            }),
        ),
        "column-rule" | "row-rule" => {
            let rule = gap_rule(v)?;
            if name == "column-rule" {
                (P::ColumnRule, V::ColumnRule(Some(rule)))
            } else {
                (P::RowRule, V::RowRule(Some(rule)))
            }
        }
        "column-fill" => (
            P::ColumnFillAuto,
            V::ColumnFillAuto(match v {
                "auto" => true,
                "balance" | "balance-all" => false,
                _ => return None,
            }),
        ),
        "grid-auto-flow" if v == "column" => (
            P::GridColumns,
            V::GridColumns(Tracks {
                repeat: 0,
                ..Tracks::EMPTY
            }),
        ),
        "grid" | "grid-template" => {
            let (rows, columns) = v.split_once('/')?;
            return Some(vec![
                (P::GridRows, V::GridRows(tracks(rows.trim())?)),
                (P::GridColumns, V::GridColumns(tracks(columns.trim())?)),
            ]);
        }
        "grid-area" => {
            let mut parts = v.split('/').map(str::trim);
            let mut next = || line(parts.next().unwrap_or("auto"));
            let area = vec![
                (P::GridRowStart, V::GridRowStart(next()?)),
                (P::GridColumnStart, V::GridColumnStart(next()?)),
                (P::GridRowEnd, V::GridRowEnd(next()?)),
                (P::GridColumnEnd, V::GridColumnEnd(next()?)),
            ];
            return parts.next().is_none().then_some(area);
        }
        "grid-template-columns" => (P::GridColumns, V::GridColumns(tracks(v)?)),
        "grid-template-rows" | "grid-auto-rows" => (P::GridRows, V::GridRows(tracks(v)?)),
        "grid-column-start" => (P::GridColumnStart, V::GridColumnStart(line(v)?)),
        "grid-column-end" => (P::GridColumnEnd, V::GridColumnEnd(line(v)?)),
        "grid-row-start" => (P::GridRowStart, V::GridRowStart(line(v)?)),
        "grid-row-end" => (P::GridRowEnd, V::GridRowEnd(line(v)?)),
        "grid-column" | "grid-row" => {
            let (start, end) = v.split_once('/').unwrap_or((v, "auto"));
            let a = line(start.trim())?;
            let b = if let Some(span) = end.trim().strip_prefix("span ") {
                let count = line(span.trim())?;
                if a <= 0 || count <= 0 {
                    return None;
                }
                a.checked_add(count)?
            } else {
                line(end.trim())?
            };
            return Some(if name == "grid-column" {
                vec![
                    (P::GridColumnStart, V::GridColumnStart(a)),
                    (P::GridColumnEnd, V::GridColumnEnd(b)),
                ]
            } else {
                vec![
                    (P::GridRowStart, V::GridRowStart(a)),
                    (P::GridRowEnd, V::GridRowEnd(b)),
                ]
            });
        }
        _ => return None,
    };
    Some(vec![item])
}

#[cfg(test)]
mod tests {
    use super::{gap_rule, tracks};

    #[test]
    fn solid_rules_use_the_final_foreground_and_accept_permuted_parts() {
        for value in [
            "6px solid",
            "solid currentcolor 6px",
            "6px currentcolor solid",
        ] {
            let rule = gap_rule(value).unwrap();
            assert_eq!(rule.resolve(0x12_34_56), (6, 0x12_34_56));
            assert_eq!(rule.resolve(0), (6, 0));
        }
        assert_eq!(
            gap_rule("red solid 4px").unwrap().resolve(0),
            (4, 0xff_00_00)
        );
        assert_eq!(gap_rule("solid").unwrap().resolve(0), (3, 0));
        for bad in [
            "solid solid",
            "solid 1px 2px",
            "3px",
            "solid red currentcolor",
            "bogus solid",
            "65536px solid",
        ] {
            assert!(gap_rule(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn authored_track_counts_stay_bounded() {
        assert_eq!(tracks("repeat(128, 1fr)").unwrap().repeat, 128);
        assert!(tracks("repeat(129, 1fr)").is_none());
        assert!(tracks("repeat(0, 20px)").is_none());
        assert!(tracks("repeat(999999999999, 1px)").is_none());
        assert!(tracks("repeat(64, repeat(64, 10px))").is_none());
    }
}
