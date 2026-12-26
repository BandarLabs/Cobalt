//! Where the stars, the planets, the Sun and the Moon stand.
//!
//! The planets follow the mean elements the Jet Propulsion Laboratory
//! publishes for 1800 to 2050, the Moon the largest terms of Meeus's
//! shortened lunar theory, and the stars the J2000 catalogue turned for
//! precession. Checked against the United States Naval Observatory and the
//! observatory's rise and set tables, everything is within a sixth of a
//! degree, which is under two pixels on the largest chart drawn here.

/// A position or a direction. Unit length unless a distance is meant.
pub type Vector = [f64; 3];
/// Rows of a rotation.
pub type Turn = [Vector; 3];

/// Kilometres in the astronomical unit.
const AU_KM: f64 = 149_597_870.7;
/// The radius of the Earth, for the Moon's parallax.
const EARTH_KM: f64 = 6_378.14;
/// The tilt of the ecliptic at J2000, in degrees.
const OBLIQUITY: f64 = 23.439_28;

/// The height at which the Sun's or the Moon's upper edge touches a level
/// horizon: half the disc's width and the bending of the air.
pub const DISC_RISES: f64 = -0.833;
/// The same for a planet, which has no width to speak of.
pub const POINT_RISES: f64 = -0.567;
/// The Sun this far down leaves no light in the sky.
pub const FULL_DARK: f64 = -18.0;

/// The wanderers drawn on the chart.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Body {
    Sun,
    Moon,
    Mercury,
    Venus,
    Mars,
    Jupiter,
    Saturn,
}

impl Body {
    /// The five planets the eye sees without help, outward from the Sun.
    pub const PLANETS: [Self; 5] = [
        Self::Mercury,
        Self::Venus,
        Self::Mars,
        Self::Jupiter,
        Self::Saturn,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Sun => "Sun",
            Self::Moon => "Moon",
            Self::Mercury => "Mercury",
            Self::Venus => "Venus",
            Self::Mars => "Mars",
            Self::Jupiter => "Jupiter",
            Self::Saturn => "Saturn",
        }
    }
}

/// Semi-major axis, eccentricity, inclination, mean longitude, longitude of
/// perihelion and of the node, each with its change over a century.
struct Elements {
    at_2000: [f64; 6],
    each_century: [f64; 6],
}

const EARTH: Elements = Elements {
    at_2000: [
        1.000_002_61,
        0.016_711_23,
        -0.000_015_31,
        100.464_571_66,
        102.937_681_93,
        0.0,
    ],
    each_century: [
        0.000_005_62,
        -0.000_043_92,
        -0.012_946_68,
        35_999.372_449_81,
        0.323_273_64,
        0.0,
    ],
};

const MERCURY: Elements = Elements {
    at_2000: [
        0.387_099_27,
        0.205_635_93,
        7.004_979_02,
        252.250_323_50,
        77.457_796_28,
        48.330_765_93,
    ],
    each_century: [
        0.000_000_37,
        0.000_019_06,
        -0.005_947_49,
        149_472.674_111_75,
        0.160_476_89,
        -0.125_340_81,
    ],
};

const VENUS: Elements = Elements {
    at_2000: [
        0.723_335_66,
        0.006_776_72,
        3.394_676_05,
        181.979_099_50,
        131.602_467_18,
        76.679_842_55,
    ],
    each_century: [
        0.000_003_90,
        -0.000_041_07,
        -0.000_788_90,
        58_517.815_387_29,
        0.002_683_29,
        -0.277_694_18,
    ],
};

const MARS: Elements = Elements {
    at_2000: [
        1.523_710_34,
        0.093_394_10,
        1.849_691_42,
        -4.553_432_05,
        -23.943_629_59,
        49.559_538_91,
    ],
    each_century: [
        0.000_018_47,
        0.000_078_82,
        -0.008_131_31,
        19_140.302_684_99,
        0.444_410_88,
        -0.292_573_43,
    ],
};

const JUPITER: Elements = Elements {
    at_2000: [
        5.202_887_00,
        0.048_386_24,
        1.304_396_95,
        34.396_440_51,
        14.728_479_83,
        100.473_909_09,
    ],
    each_century: [
        -0.000_116_07,
        -0.000_132_53,
        -0.001_837_14,
        3_034.746_127_75,
        0.212_526_68,
        0.204_691_06,
    ],
};

const SATURN: Elements = Elements {
    at_2000: [
        9.536_675_94,
        0.053_861_79,
        2.485_991_87,
        49.954_244_23,
        92.598_878_31,
        113.662_424_48,
    ],
    each_century: [
        -0.001_250_60,
        -0.000_509_91,
        0.001_936_09,
        1_222.493_622_01,
        -0.418_972_16,
        -0.288_677_94,
    ],
};

/// One term of the Moon's longitude and distance: multiples of the four
/// arguments, then millionths of a degree and metres.
type LongTerm = (f64, f64, f64, f64, f64, f64);

const MOON_LONGITUDE: [LongTerm; 21] = [
    (0.0, 0.0, 1.0, 0.0, 6_288_774.0, -20_905_355.0),
    (2.0, 0.0, -1.0, 0.0, 1_274_027.0, -3_699_111.0),
    (2.0, 0.0, 0.0, 0.0, 658_314.0, -2_955_968.0),
    (0.0, 0.0, 2.0, 0.0, 213_618.0, -569_925.0),
    (0.0, 1.0, 0.0, 0.0, -185_116.0, 48_888.0),
    (0.0, 0.0, 0.0, 2.0, -114_332.0, -3_149.0),
    (2.0, 0.0, -2.0, 0.0, 58_793.0, 246_158.0),
    (2.0, -1.0, -1.0, 0.0, 57_066.0, -152_138.0),
    (2.0, 0.0, 1.0, 0.0, 53_322.0, -170_733.0),
    (2.0, -1.0, 0.0, 0.0, 45_758.0, -204_586.0),
    (0.0, 1.0, -1.0, 0.0, -40_923.0, -129_620.0),
    (1.0, 0.0, 0.0, 0.0, -34_720.0, 108_743.0),
    (0.0, 1.0, 1.0, 0.0, -30_383.0, 104_755.0),
    (2.0, 0.0, 0.0, -2.0, 15_327.0, 10_321.0),
    (0.0, 0.0, 1.0, 2.0, -12_528.0, 0.0),
    (0.0, 0.0, 1.0, -2.0, 10_980.0, 79_661.0),
    (4.0, 0.0, -1.0, 0.0, 10_675.0, -34_782.0),
    (0.0, 0.0, 3.0, 0.0, 10_034.0, -23_210.0),
    (4.0, 0.0, -2.0, 0.0, 8_548.0, -21_636.0),
    (2.0, 1.0, -1.0, 0.0, -7_888.0, 24_208.0),
    (2.0, 1.0, 0.0, 0.0, -6_766.0, 30_824.0),
];

const MOON_LATITUDE: [(f64, f64, f64, f64, f64); 13] = [
    (0.0, 0.0, 0.0, 1.0, 5_128_122.0),
    (0.0, 0.0, 1.0, 1.0, 280_602.0),
    (0.0, 0.0, 1.0, -1.0, 277_693.0),
    (2.0, 0.0, 0.0, -1.0, 173_237.0),
    (2.0, 0.0, -1.0, 1.0, 55_413.0),
    (2.0, 0.0, -1.0, -1.0, 46_271.0),
    (2.0, 0.0, 0.0, 1.0, 32_573.0),
    (0.0, 0.0, 2.0, 1.0, 17_198.0),
    (2.0, 0.0, 1.0, -1.0, 9_266.0),
    (0.0, 0.0, 2.0, -1.0, 8_822.0),
    (2.0, -1.0, 0.0, -1.0, 8_216.0),
    (2.0, 0.0, -2.0, -1.0, 4_324.0),
    (2.0, 0.0, 1.0, 1.0, 4_200.0),
];

pub fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn length(v: Vector) -> f64 {
    dot(v, v).sqrt()
}

/// The same direction at length one. A vector with no length has no
/// direction, and comes back as it was.
pub fn unit(v: Vector) -> Vector {
    let size = length(v);
    if size == 0.0 {
        v
    } else {
        [v[0] / size, v[1] / size, v[2] / size]
    }
}

pub fn cross(a: Vector, b: Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn minus(a: Vector, b: Vector) -> Vector {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn turned(turn: &Turn, v: Vector) -> Vector {
    [dot(turn[0], v), dot(turn[1], v), dot(turn[2], v)]
}

/// Undoes a rotation, whose inverse is its transpose.
pub fn turned_back(turn: &Turn, v: Vector) -> Vector {
    [
        turn[0][0] * v[0] + turn[1][0] * v[1] + turn[2][0] * v[2],
        turn[0][1] * v[0] + turn[1][1] * v[1] + turn[2][1] * v[2],
        turn[0][2] * v[0] + turn[1][2] * v[1] + turn[2][2] * v[2],
    ]
}

/// The turn that applies `first` and then `second`.
fn composed(second: &Turn, first: &Turn) -> Turn {
    let mut both = [[0.0; 3]; 3];
    for (row, out) in both.iter_mut().enumerate() {
        for (column, cell) in out.iter_mut().enumerate() {
            *cell = (0..3)
                .map(|step| second[row][step] * first[step][column])
                .sum();
        }
    }
    both
}

/// A direction from right ascension and declination in degrees.
pub fn direction(ascension: f64, declination: f64) -> Vector {
    let (ascension, declination) = (ascension.to_radians(), declination.to_radians());
    [
        declination.cos() * ascension.cos(),
        declination.cos() * ascension.sin(),
        declination.sin(),
    ]
}

/// Right ascension and declination in degrees of a direction.
pub fn ascension_declination(v: Vector) -> (f64, f64) {
    let v = unit(v);
    (
        v[1].atan2(v[0]).to_degrees().rem_euclid(360.0),
        v[2].clamp(-1.0, 1.0).asin().to_degrees(),
    )
}

/// Centuries of dynamical time since the start of 2000.
///
/// Seventy seconds stand between the clock on the wall and the even time the
/// orbits keep. It was half a minute in 1960 and will be about ninety seconds
/// in 2050, and twenty seconds move the Moon a hundredth of a degree.
fn centuries(julian_day: f64) -> f64 {
    (julian_day + 70.0 / 86_400.0 - 2_451_545.0) / 36_525.0
}

/// Where a planet is around the Sun, on the ecliptic of J2000, in
/// astronomical units.
fn around_the_sun(planet: &Elements, century: f64) -> Vector {
    let mut now = planet.at_2000;
    for (value, change) in now.iter_mut().zip(planet.each_century) {
        *value += change * century;
    }
    let [axis, eccentricity, inclination, longitude, perihelion, node] = now;
    let mean = ((longitude - perihelion + 180.0).rem_euclid(360.0) - 180.0).to_radians();
    let mut anomaly = mean + eccentricity * mean.sin();
    // Newton's method on Kepler's equation. Mercury, the most eccentric of
    // these, has settled to the last figure by the fourth step.
    for _ in 0..6 {
        anomaly -=
            (anomaly - eccentricity * anomaly.sin() - mean) / (1.0 - eccentricity * anomaly.cos());
    }
    let along = axis * (anomaly.cos() - eccentricity);
    let across = axis * (1.0 - eccentricity * eccentricity).sqrt() * anomaly.sin();
    let (so, co) = (perihelion - node).to_radians().sin_cos();
    let (sn, cn) = node.to_radians().sin_cos();
    let (si, ci) = inclination.to_radians().sin_cos();
    [
        (co * cn - so * sn * ci) * along + (-so * cn - co * sn * ci) * across,
        (co * sn + so * cn * ci) * along + (-so * sn + co * cn * ci) * across,
        so * si * along + co * si * across,
    ]
}

fn ecliptic_to_equator(v: Vector, tilt: f64) -> Vector {
    let (s, c) = tilt.to_radians().sin_cos();
    [v[0], v[1] * c - v[2] * s, v[1] * s + v[2] * c]
}

/// The turn from the equator and equinox of J2000 to those of the date.
fn precession(century: f64) -> Turn {
    let (t, t2, t3) = (century, century * century, century.powi(3));
    let seconds = |value: f64| (value / 3_600.0).to_radians();
    let (sin_zeta, cos_zeta) = seconds(2_306.218_1 * t + 0.301_88 * t2 + 0.017_998 * t3).sin_cos();
    let (sin_z, cos_z) = seconds(2_306.218_1 * t + 1.094_68 * t2 + 0.018_203 * t3).sin_cos();
    let (sin_theta, cos_theta) =
        seconds(2_004.310_9 * t - 0.426_65 * t2 - 0.041_833 * t3).sin_cos();
    [
        [
            cos_zeta * cos_theta * cos_z - sin_zeta * sin_z,
            -sin_zeta * cos_theta * cos_z - cos_zeta * sin_z,
            -sin_theta * cos_z,
        ],
        [
            cos_zeta * cos_theta * sin_z + sin_zeta * cos_z,
            -sin_zeta * cos_theta * sin_z + cos_zeta * cos_z,
            -sin_theta * sin_z,
        ],
        [cos_zeta * sin_theta, -sin_zeta * sin_theta, cos_theta],
    ]
}

/// The Moon from the centre of the Earth, on the ecliptic of the date, in
/// kilometres.
fn moon(century: f64) -> Vector {
    let t = century;
    let mean = 218.316_447_7 + 481_267.881_234_21 * t;
    let elongation = 297.850_192_1 + 445_267.111_403_4 * t;
    let sun = 357.529_109_2 + 35_999.050_290_9 * t;
    let anomaly = 134.963_396_4 + 477_198.867_505_5 * t;
    let node = 93.272_095_0 + 483_202.017_523_3 * t;
    let angle = |a: f64, b: f64, c: f64, d: f64| {
        (a * elongation + b * sun + c * anomaly + d * node)
            .rem_euclid(360.0)
            .to_radians()
    };
    let (mut longitude, mut latitude, mut distance) = (0.0, 0.0, 0.0);
    for (a, b, c, d, degrees, metres) in MOON_LONGITUDE {
        let argument = angle(a, b, c, d);
        longitude += degrees * argument.sin();
        distance += metres * argument.cos();
    }
    for (a, b, c, d, degrees) in MOON_LATITUDE {
        latitude += degrees * angle(a, b, c, d).sin();
    }
    let longitude = (mean + longitude / 1e6).to_radians();
    let latitude = (latitude / 1e6).to_radians();
    let distance = 385_000.56 + distance / 1_000.0;
    [
        distance * latitude.cos() * longitude.cos(),
        distance * latitude.cos() * longitude.sin(),
        distance * latitude.sin(),
    ]
}

const fn elements(body: Body) -> &'static Elements {
    match body {
        Body::Mercury => &MERCURY,
        Body::Venus => &VENUS,
        Body::Mars => &MARS,
        Body::Jupiter => &JUPITER,
        Body::Saturn => &SATURN,
        // Neither is a planet. The Sun is drawn by turning the Earth's own
        // place round, and the Moon has a theory of its own.
        Body::Sun | Body::Moon => &EARTH,
    }
}

/// A body from the centre of the Earth, on the equator of the date: in
/// kilometres for the Moon and astronomical units for everything else.
pub fn from_earth(body: Body, julian_day: f64) -> Vector {
    let century = centuries(julian_day);
    if body == Body::Moon {
        return ecliptic_to_equator(moon(century), OBLIQUITY - 0.013_004_2 * century);
    }
    let earth = around_the_sun(&EARTH, century);
    let seen = if body == Body::Sun {
        [-earth[0], -earth[1], -earth[2]]
    } else {
        let now = around_the_sun(elements(body), century);
        // Light takes 499 seconds to cross one astronomical unit, so a planet
        // is seen where it was when the light left it.
        let late = length(minus(now, earth)) * 0.005_775_518_3 / 36_525.0;
        minus(around_the_sun(elements(body), century - late), earth)
    };
    turned(&precession(century), ecliptic_to_equator(seen, OBLIQUITY))
}

/// A planet's magnitude: lower is brighter.
pub fn magnitude(planet: Body, julian_day: f64) -> f64 {
    let century = centuries(julian_day);
    let earth = around_the_sun(&EARTH, century);
    let place = around_the_sun(elements(planet), century);
    let sight = minus(place, earth);
    let (from_sun, from_earth, base) = (length(place), length(sight), length(earth));
    let phase = ((from_sun * from_sun + from_earth * from_earth - base * base)
        / (2.0 * from_sun * from_earth))
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees();
    let distance = 5.0 * (from_sun * from_earth).log10();
    match planet {
        Body::Mercury => {
            -0.42 + distance + 0.038 * phase - 0.000_273 * phase * phase + 0.000_002 * phase.powi(3)
        }
        Body::Venus => {
            -4.40 + distance + 0.000_9 * phase + 0.000_239 * phase * phase
                - 0.000_000_65 * phase.powi(3)
        }
        Body::Mars => -1.52 + distance + 0.016 * phase,
        Body::Jupiter => -9.40 + distance + 0.005 * phase,
        Body::Saturn => {
            // The rings throw back more light than the ball does, and how
            // much depends on how far they are tipped towards the Earth.
            let longitude = sight[1].atan2(sight[0]);
            let latitude = (sight[2] / from_earth).asin();
            let (sin_tilt, cos_tilt) = 28.075_f64.to_radians().sin_cos();
            let node = 169.51_f64.to_radians();
            let open = (sin_tilt * latitude.cos() * (longitude - node).sin()
                - cos_tilt * latitude.sin())
            .abs();
            -8.88 + distance + 0.044 * phase - 2.60 * open + 1.25 * open * open
        }
        Body::Sun => -26.7,
        Body::Moon => -12.7,
    }
}

/// The share of the Moon's disc that is lit, from 0 to 1.
pub fn moon_lit(julian_day: f64) -> f64 {
    let moon = from_earth(Body::Moon, julian_day);
    let sun = from_earth(Body::Sun, julian_day);
    let apart = dot(unit(moon), unit(sun)).clamp(-1.0, 1.0).acos();
    let sun_km = length(sun) * AU_KM;
    let phase = (sun_km * apart.sin()).atan2(length(moon) - sun_km * apart.cos());
    (1.0 + phase.cos()) / 2.0
}

/// A person at a place at a moment, and the sky turned to stand over them.
pub struct Observer {
    pub julian_day: f64,
    /// From the equator of the date to east, north and up.
    from_date: Turn,
    /// From the star catalogue's equator of J2000 to east, north and up.
    from_catalogue: Turn,
}

impl Observer {
    pub fn new(julian_day: f64, latitude: f64, longitude: f64) -> Self {
        let days = julian_day - 2_451_545.0;
        let century = days / 36_525.0;
        let greenwich =
            280.460_618_37 + 360.985_647_366_29 * days + 0.000_387_933 * century * century;
        let (st, ct) = (greenwich + longitude)
            .rem_euclid(360.0)
            .to_radians()
            .sin_cos();
        let (sp, cp) = latitude.to_radians().sin_cos();
        let from_date = [
            [-st, ct, 0.0],
            [-sp * ct, -sp * st, cp],
            [cp * ct, cp * st, sp],
        ];
        Self {
            julian_day,
            from_date,
            from_catalogue: composed(&from_date, &precession(centuries(julian_day))),
        }
    }

    /// A catalogue direction as east, north and up.
    pub fn star(&self, direction: Vector) -> Vector {
        turned(&self.from_catalogue, direction)
    }

    /// The catalogue direction that stands at an east, north and up.
    pub fn catalogue(&self, over: Vector) -> Vector {
        turned_back(&self.from_catalogue, over)
    }

    /// A body of the solar system as east, north and up.
    pub fn body(&self, body: Body) -> Vector {
        let place = from_earth(body, self.julian_day);
        let over = turned(&self.from_date, place);
        let far = length(over);
        let over = unit(over);
        if body != Body::Moon {
            return over;
        }
        // The Moon is near enough that a person on the surface sees it up to
        // a degree lower than the Earth's centre would.
        let altitude = over[2].clamp(-1.0, 1.0).asin();
        let seen = altitude - (EARTH_KM / far * altitude.cos()).asin();
        let level = over[0].hypot(over[1]).max(1e-12);
        [
            over[0] / level * seen.cos(),
            over[1] / level * seen.cos(),
            seen.sin(),
        ]
    }

    /// Height above the horizon in degrees.
    pub fn altitude(&self, body: Body) -> f64 {
        self.body(body)[2].clamp(-1.0, 1.0).asin().to_degrees()
    }
}

/// Which way along the horizon, in degrees from north through east.
pub fn bearing(over: Vector) -> f64 {
    over[0].atan2(over[1]).to_degrees().rem_euclid(360.0)
}

/// The compass word nearest a bearing.
pub fn compass_word(bearing: f64) -> &'static str {
    const WORDS: [&str; 8] = [
        "north",
        "northeast",
        "east",
        "southeast",
        "south",
        "southwest",
        "west",
        "northwest",
    ];
    let slot = ((bearing + 22.5).rem_euclid(360.0) / 45.0) as usize;
    WORDS[slot.min(7)]
}

/// The times a body climbs through a height and sinks through it, as shares
/// of a day after `start`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Crossings {
    pub up: Vec<f64>,
    pub down: Vec<f64>,
}

/// How many steps a day is cut into. Five minutes with a straight line drawn
/// between them agrees with the published tables to the minute.
const STEPS: u32 = 288;

/// Every rise and set through `height` in the day after `start`.
pub fn crossings(body: Body, height: f64, start: f64, latitude: f64, longitude: f64) -> Crossings {
    let mut found = Crossings::default();
    let above =
        |share: f64| Observer::new(start + share, latitude, longitude).altitude(body) - height;
    let mut before = above(0.0);
    for step in 1..=STEPS {
        let now = above(f64::from(step) / f64::from(STEPS));
        if (before < 0.0) != (now < 0.0) {
            let share = (f64::from(step - 1) + before / (before - now)) / f64::from(STEPS);
            if before < 0.0 {
                found.up.push(share);
            } else {
                found.down.push(share);
            }
        }
        before = now;
    }
    found
}

/// The direction on the sky from the Moon's middle towards the Sun, as a
/// second point a little way along it. Projecting both gives the way the lit
/// edge faces on the page.
pub fn towards_the_sun(observer: &Observer) -> (Vector, Vector) {
    let moon = observer.body(Body::Moon);
    let sun = observer.body(Body::Sun);
    let share = dot(moon, sun);
    let along = unit([
        sun[0] - moon[0] * share,
        sun[1] - moon[1] * share,
        sun[2] - moon[2] * share,
    ]);
    let near = [
        moon[0] + 0.02 * along[0],
        moon[1] + 0.02 * along[1],
        moon[2] + 0.02 * along[2],
    ];
    (moon, near)
}

#[cfg(test)]
#[path = "sky_tests.rs"]
mod tests;
