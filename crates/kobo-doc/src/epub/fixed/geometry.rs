//! Resolve page-local lengths against the containing box, then transform
//! the painted box as a group. Never pass raw CSS through to the SVG.
use super::{length, Frame};
use std::fmt::Write as _;

struct Units {
    em: f32,
    view: (f32, f32),
}

impl Units {
    fn pixels(&self, input: &str, basis: f32) -> Option<f32> {
        let value = input.trim();
        if let Some(expr) = value
            .strip_prefix("calc(")
            .and_then(|v| v.strip_suffix(')'))
        {
            if expr.contains('(') {
                return None;
            }
            let mut parts = expr.split_whitespace();
            let mut sum = self.pixels(parts.next()?, basis)?;
            while let Some(op) = parts.next() {
                let v = self.pixels(parts.next()?, basis)?;
                sum = match op {
                    "+" => sum + v,
                    "-" => sum - v,
                    _ => return None,
                };
            }
            return bounded(sum);
        }
        for (unit, scale) in [
            ("rem", 16.),
            ("em", self.em),
            ("pt", 96. / 72.),
            ("vw", self.view.0 / 100.),
            ("vh", self.view.1 / 100.),
        ] {
            if let Some(n) = value.strip_suffix(unit) {
                return bounded(n.trim().parse::<f32>().ok()? * scale);
            }
        }
        length(value, basis)
    }
}

fn bounded(n: f32) -> Option<f32> {
    (-32768.0..=32768.).contains(&n).then_some(n)
}

fn declarations(css: &str) -> impl Iterator<Item = (&str, &str)> {
    css.split(';')
        .filter_map(|d| d.split_once(':'))
        .map(|(k, v)| (k.trim(), v.trim()))
}

fn edges<'a>(value: &'a str, sides: &mut [&'a str; 4]) {
    let mut parts = value.split_whitespace();
    let Some(top) = parts.next() else {
        return;
    };
    let right = parts.next().unwrap_or(top);
    let bottom = parts.next().unwrap_or(top);
    let left = parts.next().unwrap_or(right);
    if parts.next().is_none() {
        *sides = [top, right, bottom, left];
    }
}

#[derive(Default)]
struct Axis {
    start: Option<f32>,
    end: Option<f32>,
    size: Option<f32>,
    minimum: Option<f32>,
    maximum: Option<f32>,
}

impl Axis {
    fn resolve(&self, basis: f32, relative: bool) -> (f32, f32) {
        let auto = if relative {
            basis
        } else {
            basis - self.start.unwrap_or(0.) - self.end.unwrap_or(0.)
        };
        let size = self
            .size
            .unwrap_or(auto)
            .min(self.maximum.unwrap_or(32768.))
            .max(self.minimum.unwrap_or(0.))
            .clamp(0., 32768.);
        let pos = self.start.unwrap_or_else(|| {
            self.end
                .map_or(0., |end| if relative { -end } else { basis - size - end })
        });
        (pos, size)
    }
}

impl Frame {
    pub(super) fn place(&mut self, css: &str, view: (f32, f32)) {
        let u = Units {
            em: self.size,
            view,
        };
        let (mut x, mut y) = (Axis::default(), Axis::default());
        let mut inset = ["auto"; 4];
        let mut padding = ["0"; 4];
        let mut relative = false;
        let mut border_box = false;
        let mut transform = "none";
        let mut origin = "50% 50%";
        let mut z = 0;
        let [bs, be, is, ie] = match self.vertical {
            Some(true) => [1, 3, 0, 2],
            Some(false) => [3, 1, 0, 2],
            None => [0, 2, 3, 1],
        };
        for (key, v) in declarations(css) {
            match key {
                "inset" => edges(v, &mut inset),
                "left" => inset[3] = v,
                "right" => inset[1] = v,
                "top" => inset[0] = v,
                "bottom" => inset[2] = v,
                "inset-block-start" => inset[bs] = v,
                "inset-block-end" => inset[be] = v,
                "inset-inline-start" => inset[is] = v,
                "inset-inline-end" => inset[ie] = v,
                "padding" => edges(v, &mut padding),
                "padding-top" => padding[0] = v,
                "padding-right" => padding[1] = v,
                "padding-bottom" => padding[2] = v,
                "padding-left" => padding[3] = v,
                "width" => x.size = u.pixels(v, self.width),
                "height" => y.size = u.pixels(v, self.height),
                "min-width" => x.minimum = u.pixels(v, self.width),
                "max-width" => x.maximum = u.pixels(v, self.width),
                "min-height" => y.minimum = u.pixels(v, self.height),
                "max-height" => y.maximum = u.pixels(v, self.height),
                "box-sizing" => border_box = v == "border-box",
                "transform" | "-webkit-transform" => transform = v,
                "transform-origin" | "-webkit-transform-origin" => origin = v,
                "position" => relative = v == "relative",
                "z-index" => z = v.parse().unwrap_or(0),
                _ => {}
            }
        }
        x.start = u.pixels(inset[3], self.width);
        x.end = u.pixels(inset[1], self.width);
        y.start = u.pixels(inset[0], self.height);
        y.end = u.pixels(inset[2], self.height);
        self.positioned |= !relative && (y.start.is_some() || y.end.is_some());
        self.padding = padding.map(|v| u.pixels(v, self.width).unwrap_or(0.).max(0.));
        if !border_box {
            if let Some(width) = &mut x.size {
                *width += self.padding[1] + self.padding[3];
            }
            if let Some(height) = &mut y.size {
                *height += self.padding[0] + self.padding[2];
            }
        }
        let (dx, width) = x.resolve(self.width, relative);
        let (dy, height) = y.resolve(self.height, relative);
        self.x += dx;
        self.y += dy;
        self.width = width;
        self.height = height;
        self.z = z;
        self.transform = self
            .transform_list(&u, transform, origin)
            .unwrap_or_default();
    }

    pub(super) fn inset(&mut self) {
        let [t, r, b, l] = self.padding;
        self.x += l;
        self.y += t;
        self.width = (self.width - l - r).max(1.);
        self.height = (self.height - t - b).max(1.);
    }

    fn transform_list(&self, units: &Units, value: &str, origin: &str) -> Option<String> {
        if value == "none" {
            return None;
        }
        let (mut horizontal, mut vertical) = (
            origin.split_whitespace().next()?,
            origin.split_whitespace().nth(1).unwrap_or("center"),
        );
        if matches!(horizontal, "top" | "bottom") || matches!(vertical, "left" | "right") {
            std::mem::swap(&mut horizontal, &mut vertical);
        }
        let offset = |dy: &str, n: f32| match dy {
            "left" | "top" => Some(0.),
            "center" => Some(n / 2.),
            "right" | "bottom" => Some(n),
            _ => units.pixels(dy, n),
        };
        let x = self.x + offset(horizontal, self.width)?;
        let y = self.y + offset(vertical, self.height)?;
        let mut out = format!("translate({x} {y}) ");
        let mut rest = value.trim();
        for _ in 0..8 {
            let (name, args) = rest.split_once('(')?;
            let (args, after) = args.split_once(')')?;
            let mut parts = args
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|s| !s.is_empty());
            let first = parts.next()?;
            let second = parts.next();
            if parts.next().is_some() {
                return None;
            }
            match name.trim() {
                "translate" | "translateX" | "translateY" => {
                    let (dx, dy) = if name.trim() == "translateY" {
                        ("0", first)
                    } else {
                        (first, second.unwrap_or("0"))
                    };
                    write!(
                        out,
                        "translate({} {}) ",
                        units.pixels(dx, self.width)?,
                        units.pixels(dy, self.height)?
                    )
                    .ok()?;
                }
                "rotate" => {
                    let angle = if let Some(n) = first.strip_suffix("rad") {
                        n.parse::<f32>().ok()?.to_degrees()
                    } else {
                        first.strip_suffix("deg")?.parse().ok()?
                    };
                    write!(out, "rotate({}) ", bounded(angle)?).ok()?;
                }
                "scale" | "scaleX" | "scaleY" => {
                    let scale = |dy: &str| dy.parse::<f32>().ok().filter(|n| n.abs() <= 32.);
                    let dx = if name.trim() == "scaleY" {
                        1.
                    } else {
                        scale(first)?
                    };
                    let dy = if name.trim() == "scaleX" {
                        1.
                    } else {
                        scale(second.unwrap_or(first))?
                    };
                    write!(out, "scale({dx} {dy}) ").ok()?;
                }
                _ => return None,
            }
            rest = after.trim();
            if rest.is_empty() {
                write!(out, "translate({} {})", -x, -y).ok()?;
                return Some(out);
            }
        }
        None
    }
}
