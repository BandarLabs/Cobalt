//! The ways a layer can be mixed with what is behind it.

use super::cover::of;
use super::surface::light;

/// The names are those that CSS gives them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
    PlusLighter,
    /// What is behind it is taken away where the layer covers it. This and the
    /// next ones put masks together.
    Erase,
    /// Of what is behind it only that stays which the layer covers.
    Keep,
    /// Only the layer is left, and that where nothing is behind it.
    Beyond,
    /// What is there of one of the two and not of the other.
    Either,
}
impl Blend {
    pub fn named(name: &str) -> Option<Blend> {
        use Blend::*;
        Some(match name {
            "normal" => Normal,
            "multiply" => Multiply,
            "screen" => Screen,
            "overlay" => Overlay,
            "darken" => Darken,
            "lighten" => Lighten,
            "color-dodge" => ColorDodge,
            "color-burn" => ColorBurn,
            "hard-light" => HardLight,
            "soft-light" => SoftLight,
            "difference" => Difference,
            "exclusion" => Exclusion,
            "hue" => Hue,
            "saturation" => Saturation,
            "color" => Color,
            "luminosity" => Luminosity,
            "plus-lighter" => PlusLighter,
            _ => return None,
        })
    }
    /// Whether it says how much is seen and not in which color.
    pub fn is_of_masks(self) -> bool {
        matches!(
            self,
            Blend::Erase | Blend::Keep | Blend::Beyond | Blend::Either
        )
    }
    /// How much of what is behind it stays, and how much of the layer is added,
    /// where each covers so much.
    pub fn shares(self, alpha: u8, back: u8) -> [u8; 2] {
        match self {
            Blend::Erase => [255 - alpha, 0],
            Blend::Keep => [alpha, 0],
            Blend::Beyond => [0, 255 - back],
            Blend::Either => [255 - alpha, 255 - back],
            _ => [255 - alpha, 255],
        }
    }
    /// What is to be laid over a pixel, from what the layer has there. Colors
    /// are multiplied with their alpha, before and after. Where nothing is
    /// behind it stays as it is.
    #[inline]
    pub fn over<const N: usize>(
        self,
        top: [u8; N],
        alpha: u8,
        behind: [u8; N],
        back: u8,
    ) -> [u8; N] {
        if alpha == 0 || back == 0 {
            return top;
        }
        match self {
            Blend::Normal => top,
            Blend::Multiply => std::array::from_fn(|k| {
                of(top[k], 255 - back).saturating_add(of(top[k], behind[k]))
            }),
            // It is laid over what is there, which takes some of that away. How
            // much is covered in the end is added up too, see `Surface::add`.
            Blend::PlusLighter => std::array::from_fn(|k| {
                let under = behind[k] - of(behind[k], 255 - alpha).min(behind[k]);
                top[k].saturating_add(under)
            }),
            _ => {
                let [a, b] = [alpha, back].map(|x| f32::from(x) / 255.0);
                let plain = |c: [u8; N], a: f32| c.map(|c| (f32::from(c) / 255.0 / a).min(1.0));
                let mixed = self.mixed(plain(behind, b), plain(top, a));
                std::array::from_fn(|k| {
                    let c = f32::from(top[k]) * (1.0 - b) + mixed[k] * a * b * 255.0;
                    (c + 0.5) as u8
                })
            }
        }
    }
    /// The color of the two where both cover all.
    fn mixed<const N: usize>(self, b: [f32; N], s: [f32; N]) -> [f32; N] {
        match self {
            Blend::Hue => with_light(with_spread(s, spread(b)), bright(b)),
            Blend::Saturation => with_light(with_spread(b, spread(s)), bright(b)),
            Blend::Color => with_light(s, bright(b)),
            Blend::Luminosity => with_light(b, bright(s)),
            _ => std::array::from_fn(|k| self.each(b[k], s[k])),
        }
    }
    fn each(self, b: f32, s: f32) -> f32 {
        let screen = |b: f32, s: f32| b + s - b * s;
        let hard = |b: f32, s: f32| match s <= 0.5 {
            true => b * 2.0 * s,
            false => screen(b, 2.0 * s - 1.0),
        };
        match self {
            Blend::Screen => screen(b, s),
            Blend::Overlay => hard(s, b),
            Blend::HardLight => hard(b, s),
            Blend::Darken => b.min(s),
            Blend::Lighten => b.max(s),
            Blend::ColorDodge if b == 0.0 => 0.0,
            Blend::ColorDodge if s >= 1.0 => 1.0,
            Blend::ColorDodge => (b / (1.0 - s)).min(1.0),
            Blend::ColorBurn if b >= 1.0 => 1.0,
            Blend::ColorBurn if s <= 0.0 => 0.0,
            Blend::ColorBurn => 1.0 - ((1.0 - b) / s).min(1.0),
            Blend::SoftLight if s <= 0.5 => b - (1.0 - 2.0 * s) * b * (1.0 - b),
            Blend::SoftLight => {
                let d = match b <= 0.25 {
                    true => ((16.0 * b - 12.0) * b + 4.0) * b,
                    false => b.sqrt(),
                };
                b + (2.0 * s - 1.0) * (d - b)
            }
            Blend::Difference => (b - s).abs(),
            Blend::Exclusion => b + s - 2.0 * b * s,
            _ => s,
        }
    }
}

/// How bright a color is, by the weights that a panel of greys has.
fn bright<const N: usize>(c: [f32; N]) -> f32 {
    f32::from(light(c.map(|c| (c * 255.0 + 0.5) as u8))) / 255.0
}
/// How far its parts are from each other.
fn spread<const N: usize>(c: [f32; N]) -> f32 {
    let most = c.into_iter().fold(0.0, f32::max);
    most - c.into_iter().fold(1.0, f32::min)
}
fn with_spread<const N: usize>(c: [f32; N], to: f32) -> [f32; N] {
    let least = c.into_iter().fold(1.0, f32::min);
    let has = spread(c);
    match has > 0.0 {
        true => c.map(|c| (c - least) * to / has),
        false => [0.0; N],
    }
}
/// The same color as bright as that, with less of it where it has no room.
fn with_light<const N: usize>(c: [f32; N], to: f32) -> [f32; N] {
    let by = to - bright(c);
    let c = c.map(|c| c + by);
    let least = c.into_iter().fold(1.0, f32::min);
    let most = c.into_iter().fold(0.0, f32::max);
    let mut fits = 1.0f32;
    if least < 0.0 {
        fits = fits.min(to / (to - least));
    }
    if most > 1.0 {
        fits = fits.min((1.0 - to) / (most - to));
    }
    c.map(|c| (to + (c - to) * fits).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_way_of_mixing_two_colors_gives_what_it_is_defined_as() {
        let is = |name: &str, b: u8, s: u8, want: u8| {
            let m = Blend::named(name).expect("it is one of them");
            let [got] = m.over([s], 255, [b], 255);
            assert!(got.abs_diff(want) <= 1, "{name}: {got}, not {want}");
        };
        is("multiply", 128, 128, 64);
        is("screen", 128, 128, 192);
        is("overlay", 64, 128, 64);
        is("overlay", 200, 200, 231);
        is("darken", 10, 20, 10);
        is("lighten", 10, 20, 20);
        is("color-dodge", 100, 255, 255);
        is("color-dodge", 0, 255, 0);
        is("color-burn", 100, 0, 0);
        is("color-burn", 255, 0, 255);
        is("hard-light", 128, 0, 0);
        is("soft-light", 128, 128, 128);
        is("difference", 200, 255, 55);
        is("exclusion", 255, 255, 0);
        is("luminosity", 200, 50, 50);
        is("color", 200, 50, 200);
        is("plus-lighter", 100, 100, 200);
    }
    #[test]
    fn where_nothing_is_behind_a_layer_it_stays_as_it_is() {
        let m = Blend::Difference;
        assert_eq!(m.over([90, 10, 0], 128, [0; 3], 0), [90, 10, 0]);
        // What is there only by half counts by half.
        let [c] = m.over([255], 255, [128], 128);
        assert!(c.abs_diff(127) <= 1, "{c}");
    }
    #[test]
    fn a_hue_is_taken_over_without_a_change_in_brightness() {
        let red = [200, 40, 40];
        let c = Blend::Color.over([0, 0, 255], 255, red, 255);
        assert!(c[2] > c[0], "{c:?}");
        assert!(light(c).abs_diff(light(red)) <= 2, "{c:?}");
    }
}
