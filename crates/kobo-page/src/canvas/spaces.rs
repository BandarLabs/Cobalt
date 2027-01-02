//! What a canvas is made with, and the spaces its colors may be numbers in.
//!
//! Nearly all canvases hold the colors that screens have shown for ever. One
//! that is made for a wider space holds its numbers in that one, and they are
//! turned into others where something comes in or goes out.

use crate::conv;
use crate::css::color::{Rgba, Space};
use kobo_js::data::ElemKind;
use kobo_js::{Res, Value, Vm};
use kobo_paint::scene::Color;

const SPACES: [(&str, Space); 4] = [
    ("srgb", Space::Srgb),
    ("srgb-linear", Space::SrgbLinear),
    ("display-p3", Space::DisplayP3),
    ("display-p3-linear", Space::DisplayP3Linear),
];
pub fn name_of(space: Space) -> &'static str {
    SPACES.iter().find(|s| s.1 == space).map_or("srgb", |s| s.0)
}
/// The space that a member of this name asks for, if there is one.
pub fn member(vm: &mut Vm, dict: Value, name: &str) -> Res<Option<Space>> {
    let Some(v) = conv::member(vm, dict, name)? else {
        return Ok(None);
    };
    let text = vm.to_text(v)?;
    match SPACES.iter().find(|s| *s.0 == *text) {
        Some(s) => Ok(Some(s.1)),
        None => Err(vm.type_error("This is no space for colors.")),
    }
}

/// How the points of an `ImageData` are told.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Numbers {
    pub space: Space,
    /// As fractions of two bytes each, and not as whole numbers up to 255.
    pub half: bool,
}
impl Numbers {
    /// What the settings say, in the usual space if they name none.
    pub fn read(vm: &mut Vm, how: Value, usual: Space) -> Res<Numbers> {
        let space = member(vm, how, "colorSpace")?.unwrap_or(usual);
        let kind = conv::member(vm, how, "pixelFormat")?;
        let kind = kind.map(|v| vm.to_text(v)).transpose()?;
        let half = match kind.as_deref() {
            None | Some("rgba-unorm8") => false,
            Some("rgba-float16") => true,
            _ => return Err(vm.type_error("This is no kind of numbers for points.")),
        };
        Ok(Numbers { space, half })
    }
    pub fn name(self) -> &'static str {
        match self.half {
            true => "rgba-float16",
            false => "rgba-unorm8",
        }
    }
    pub fn kind(self) -> ElemKind {
        match self.half {
            true => ElemKind::F16,
            false => ElemKind::U8Clamped,
        }
    }
    /// How many of them one point takes.
    pub fn bytes(self) -> usize {
        match self.half {
            true => 8,
            false => 4,
        }
    }
    /// Such points as the whole numbers that a canvas keeps.
    pub fn whole(self, bytes: &[u8]) -> Vec<u8> {
        if !self.half {
            return bytes.to_vec();
        }
        let one = |b: &[u8]| {
            let n = from_half(u16::from_ne_bytes([b[0], b[1]]));
            // What is no number becomes 0.
            (n.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
        };
        bytes.chunks_exact(2).map(one).collect()
    }
    /// Whole numbers as they are told here.
    pub fn told(self, whole: Vec<u8>) -> Vec<u8> {
        if !self.half {
            return whole;
        }
        let all: Vec<[u8; 2]> = (0..=255u8).map(|n| part_of_255(n).to_ne_bytes()).collect();
        whole.iter().flat_map(|&n| all[usize::from(n)]).collect()
    }
}
fn from_half(n: u16) -> f32 {
    let sign = if n & 0x8000 == 0 { 1.0 } else { -1.0 };
    let (power, part) = (i32::from(n >> 10 & 31), f32::from(n & 0x3ff));
    sign * match power {
        0 => part * 2f32.powi(-24),
        31 if part == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        _ => (part + 1024.0) * 2f32.powi(power - 25),
    }
}
/// So many of 255 as a fraction of two bytes. None of them is so small that it
/// would lose any of its digits.
fn part_of_255(n: u8) -> u16 {
    if n == 0 {
        return 0;
    }
    let bits = (f32::from(n) / 255.0).to_bits() + 0x1000;
    ((bits >> 13) - (112 << 10)) as u16
}

/// What a script said when it first asked for the context.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Settings {
    /// Whether anything shines through. Else it begins black and stays opaque.
    pub alpha: bool,
    pub space: Space,
    /// Whether its numbers are to be as exact as fractions are.
    pub exact: bool,
    pub hasty: bool,
    pub often_read: bool,
}
impl Default for Settings {
    fn default() -> Settings {
        Settings {
            alpha: true,
            space: Space::Srgb,
            exact: false,
            hasty: false,
            often_read: false,
        }
    }
}
impl Settings {
    /// Asks for all of them in the order of their names, as scripts can tell.
    pub fn read(vm: &mut Vm, options: Value) -> Res<Settings> {
        if !options.is_object() {
            return Ok(Settings::default());
        }
        let alpha = conv::member_bool(vm, options, "alpha", true)?;
        let space = member(vm, options, "colorSpace")?.unwrap_or(Space::Srgb);
        let kind = conv::member(vm, options, "colorType")?;
        let kind = kind.map(|v| vm.to_text(v)).transpose()?;
        let exact = match kind.as_deref() {
            None | Some("unorm8") => false,
            Some("float16") => true,
            _ => return Err(vm.type_error("This is no kind of numbers for colors.")),
        };
        Ok(Settings {
            alpha,
            space,
            exact,
            hasty: conv::member_bool(vm, options, "desynchronized", false)?,
            often_read: conv::member_bool(vm, options, "willReadFrequently", false)?,
        })
    }
    /// What the numbers that are kept are numbers of. Those that are asked to be
    /// exact reach beyond their space, and the dark ones are not to fall
    /// together. Whole numbers of the widest space, which has a curve, are
    /// close to that without taking twice the room.
    pub fn held(self) -> Space {
        if self.exact {
            Space::DisplayP3
        } else {
            self.space
        }
    }
    pub fn object(self, vm: &mut Vm) -> Value {
        let all = [
            ("alpha", Value::bool(self.alpha)),
            ("colorSpace", vm.new_str(name_of(self.space))),
            ("colorType", {
                let name = if self.exact { "float16" } else { "unorm8" };
                vm.new_str(name)
            }),
            ("desynchronized", Value::bool(self.hasty)),
            ("willReadFrequently", Value::bool(self.often_read)),
        ];
        conv::dict(vm, &all).into()
    }
}

/// Turns the colors of pixels, four numbers each and not multiplied with their
/// alpha, from one space into another.
pub fn turn(rgba: &mut [u8], from: Space, to: Space) {
    if from == to {
        return;
    }
    let linear = |s: Space| match s {
        Space::DisplayP3 | Space::DisplayP3Linear => Space::DisplayP3Linear,
        _ => Space::SrgbLinear,
    };
    let color = |space: Space, parts: [f64; 3]| Rgba {
        space,
        parts: parts.map(Some),
        alpha: Some(1.0),
    };
    // Both have the same curve, so one table of each kind will do.
    let light: Vec<f32> = (0..=255u8)
        .map(|n| {
            let n = f64::from(n) / 255.0;
            let c = color(from, [n; 3]).to(linear(from));
            c.parts[0].unwrap_or(0.0) as f32
        })
        .collect();
    let sides = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|side| {
        let c = color(linear(from), side).to(linear(to));
        c.parts.map(|p| p.unwrap_or(0.0) as f32)
    });
    const STEPS: f32 = 4096.0;
    let numbers: Vec<u8> = (0..=STEPS as u32)
        .map(|n| {
            let n = f64::from(n) / f64::from(STEPS);
            let c = color(linear(to), [n; 3]).to(to);
            (c.parts[0].unwrap_or(0.0) * 255.0).round() as u8
        })
        .collect();
    for p in rgba.chunks_exact_mut(4) {
        let l = [p[0], p[1], p[2]].map(|n| light[usize::from(n)]);
        for (i, to) in p[..3].iter_mut().enumerate() {
            let sum = l[0] * sides[0][i] + l[1] * sides[1][i] + l[2] * sides[2][i];
            *to = numbers[(sum.clamp(0.0, 1.0) * STEPS).round() as usize];
        }
    }
}
/// A color of CSS as numbers of a space.
pub fn numbers(c: &Rgba, space: Space) -> Color {
    let c = c.to(space);
    let byte = |x: Option<f64>| (x.unwrap_or(0.0) * 255.0).round().clamp(0.0, 255.0) as u8;
    let [r, g, b] = c.parts.map(byte);
    Color([r, g, b, byte(c.alpha)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_the_same_in_every_space_and_only_their_numbers_differ() {
        let mut p = [5, 250, 128, 255, 255, 0, 0, 9];
        turn(&mut p, Space::Srgb, Space::DisplayP3);
        assert!(p[0].abs_diff(115) < 3 && p[1].abs_diff(246) < 3, "{p:?}");
        assert_eq!(p[4..], [234, 51, 35, 9]);
        turn(&mut p, Space::DisplayP3, Space::Srgb);
        assert!(p[0].abs_diff(5) < 6 && p[1].abs_diff(250) < 2, "{p:?}");
        turn(&mut p, Space::Srgb, Space::SrgbLinear);
        assert_eq!(p[4], 255);
        assert!(p[2].abs_diff(55) < 2, "{p:?}");
    }
}
