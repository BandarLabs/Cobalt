//! Colours as the eye compares them, and plain names for them.

/// A colour in CIE Lab, where the distance between two colours is close to
/// how different they look. Averaging and comparing in sRGB instead gives
/// muddy threads and spends half a palette on shades of shadow.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Lab {
    pub l: f32,
    pub a: f32,
    pub b: f32,
}

const WHITE_X: f32 = 0.950_47;
const WHITE_Z: f32 = 1.088_83;

impl Lab {
    pub(crate) fn from_rgb(rgb: [u8; 3]) -> Self {
        let [red, green, blue] = rgb.map(|channel| {
            let value = f32::from(channel) / 255.0;
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        });
        let bend = |value: f32| {
            if value > 0.008_856 {
                value.cbrt()
            } else {
                7.787 * value + 16.0 / 116.0
            }
        };
        let x = bend((0.412_456 * red + 0.357_576 * green + 0.180_438 * blue) / WHITE_X);
        let y = bend(0.212_673 * red + 0.715_152 * green + 0.072_175 * blue);
        let z = bend((0.019_334 * red + 0.119_192 * green + 0.950_304 * blue) / WHITE_Z);
        Self {
            l: 116.0 * y - 16.0,
            a: 500.0 * (x - y),
            b: 200.0 * (y - z),
        }
    }

    pub(crate) fn to_rgb(self) -> [u8; 3] {
        let y = (self.l + 16.0) / 116.0;
        let straighten = |value: f32| {
            let cube = value * value * value;
            if cube > 0.008_856 {
                cube
            } else {
                (value - 16.0 / 116.0) / 7.787
            }
        };
        let x = straighten(y + self.a / 500.0) * WHITE_X;
        let z = straighten(y - self.b / 200.0) * WHITE_Z;
        let y = straighten(y);
        [
            3.240_454 * x - 1.537_139 * y - 0.498_531 * z,
            -0.969_266 * x + 1.876_011 * y + 0.041_556 * z,
            0.055_643 * x - 0.204_026 * y + 1.057_225 * z,
        ]
        .map(|linear| {
            let value = if linear <= 0.003_130_8 {
                12.92 * linear
            } else {
                1.055 * linear.powf(1.0 / 2.4) - 0.055
            };
            // Clamped to the range of a byte before the cast, so nothing is
            // lost by it but the fraction.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let byte = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
            byte
        })
    }

    pub(crate) fn distance_squared(self, other: Self) -> f32 {
        let (l, a, b) = (self.l - other.l, self.a - other.a, self.b - other.b);
        l * l + a * a + b * b
    }

    /// What somebody would call this colour across a table.
    ///
    /// Thread makers' numbers are not used: no table of them is free to
    /// redistribute, and a number that is close but wrong buys the wrong
    /// thread. A plain name says what to look for in the shop or the box.
    pub(crate) fn name(self) -> String {
        let chroma = self.a.hypot(self.b);
        if chroma < 9.0 {
            return if self.l > 93.0 {
                "White"
            } else if self.l > 72.0 {
                "Pale grey"
            } else if self.l > 42.0 {
                "Grey"
            } else if self.l > 18.0 {
                "Dark grey"
            } else {
                "Black"
            }
            .to_owned();
        }
        let hue = self.b.atan2(self.a).to_degrees().rem_euclid(360.0);
        let family = match hue {
            hue if hue < 18.0 && self.l > 55.0 => "pink",
            hue if hue < 38.0 && self.l > 68.0 => "pink",
            hue if hue < 45.0 && !(chroma < 35.0 && self.l < 45.0) => "red",
            hue if hue < 92.0 && chroma < 24.0 && self.l > 62.0 => "beige",
            hue if hue < 85.0 && self.l < 58.0 => "brown",
            hue if hue < 72.0 => "orange",
            hue if hue < 104.0 => "yellow",
            hue if hue < 122.0 => "yellow green",
            hue if hue < 172.0 => "green",
            hue if hue < 222.0 => "blue green",
            hue if hue < 308.0 => "blue",
            hue if hue < 336.0 => "purple",
            _ if self.l > 45.0 => "pink",
            _ => "red",
        };
        let shade = if self.l < 26.0 {
            "Dark "
        } else if self.l > 80.0 && family != "yellow" {
            "Pale "
        } else {
            ""
        };
        let mut name = format!("{shade}{family}");
        if let Some(first) = name.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_survives_the_trip_through_lab() {
        for rgb in [
            [0, 0, 0],
            [255, 255, 255],
            [200, 30, 40],
            [12, 90, 160],
            [240, 220, 130],
        ] {
            let back = Lab::from_rgb(rgb).to_rgb();
            for (before, after) in rgb.iter().zip(back) {
                assert!(before.abs_diff(after) <= 1, "{rgb:?} came back as {back:?}");
            }
        }
    }

    #[test]
    fn colours_get_the_names_people_use() {
        for (rgb, name) in [
            ([0, 0, 0], "Black"),
            ([255, 255, 255], "White"),
            ([128, 128, 128], "Grey"),
            ([220, 20, 30], "Red"),
            ([0, 128, 0], "Green"),
            ([20, 40, 200], "Blue"),
            ([10, 20, 80], "Dark blue"),
            ([250, 230, 40], "Yellow"),
            ([110, 65, 30], "Brown"),
            ([255, 180, 200], "Pale pink"),
        ] {
            assert_eq!(Lab::from_rgb(rgb).name(), name, "{rgb:?}");
        }
    }
}
