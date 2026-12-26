//! The crates, the marks and the keeper, each drawn to fill one square.
//!
//! Measures are in thousandths of a square, so that one drawing serves a
//! level six squares wide and one eleven squares wide.
use super::canvas::{Area, Canvas, FINE, INK, PAPER};
use super::levels::Way;
use Mark::{Line, Oval, Shape};

/// The planks of a crate, the boards across its front, and the joints.
const PLANK: u8 = 238;
const FRONT_BOARD: u8 = 187;
const GROOVE: u8 = 119;
/// The same three on a crate that is home. It is dark all over, so what is
/// left to do is seen at a glance without a colour to say it.
const HOME: u8 = 51;
const HOME_FRONT: u8 = 17;
const HOME_JOINT: u8 = 187;

/// How thick a black line is on squares of this size.
pub fn line(side: i32) -> i32 {
    ((side + 18) / 36).max(1)
}

/// One stroke of a drawing.
enum Mark {
    /// A line through some points with round ends, and how thick it is.
    Line(&'static [(i32, i32)], i32, u8),
    /// A filled outline.
    Shape(&'static [(i32, i32)], u8),
    /// A filled oval: its middle, then its two radii.
    Oval((i32, i32), (i32, i32), u8),
}

/// A part of a square to draw in, which may be the other way round.
#[derive(Clone, Copy)]
struct Frame {
    x: i32,
    y: i32,
    side: i32,
    mirrored: bool,
    /// How far to one side everything is moved.
    shift: i32,
}

impl Frame {
    fn at(self, (along, down): (i32, i32)) -> (i32, i32) {
        let along = along + self.shift;
        let along = if self.mirrored { 1000 - along } else { along };
        (
            self.x * FINE + along * self.side * FINE / 1000,
            self.y * FINE + down * self.side * FINE / 1000,
        )
    }

    fn length(self, length: i32) -> i32 {
        length * self.side * FINE / 1000
    }

    fn draw(self, canvas: &mut Canvas, marks: &[Mark]) {
        for mark in marks {
            match mark {
                Line(points, thick, tone) => {
                    // No line may be thinner than a pixel, or it greys away.
                    let thick = self.length(*thick).max(FINE);
                    for pair in points.windows(2) {
                        canvas.stroke(self.at(pair[0]), self.at(pair[1]), thick, *tone);
                    }
                }
                Shape(points, tone) => {
                    let points: Vec<_> = points.iter().map(|&point| self.at(point)).collect();
                    canvas.polygon(&points, *tone);
                }
                Oval(middle, (across, down), tone) => {
                    let radii = (self.length(*across), self.length(*down));
                    canvas.oval(self.at(*middle), radii, *tone);
                }
            }
        }
    }
}

/// A ring on the floor, where a crate belongs.
pub fn ring(canvas: &mut Canvas, square: Area) {
    let middle = (
        square.x * FINE + square.width * FINE / 2,
        square.y * FINE + square.height * FINE / 2,
    );
    let unit = square.width * FINE;
    let thick = (unit * 5 / 100).max(2 * FINE);
    canvas.disc(middle, unit * 27 / 100, INK);
    canvas.disc(middle, unit * 27 / 100 - thick, PAPER);
    canvas.disc(middle, unit * 5 / 100, INK);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crate {
    pub placed: bool,
    /// It can never reach a ring from here.
    pub stuck: bool,
}

/// A crate from a little above: a lid of planks in a frame, braced from corner
/// to corner, and a strip of its front. One that is stuck is braced both ways,
/// which makes a cross.
pub fn planked(side: i32, look: Crate) -> Canvas {
    let mut canvas = Canvas::new(side, side);
    let line = line(side);
    let part = |share: i32| (side * share + 50) / 100;
    let body = Area::new(part(6), part(6), side - part(6) * 2, side - part(6) * 2);
    let (plank, front, ink, front_ink) = if look.placed {
        (HOME, HOME_FRONT, HOME_JOINT, 85)
    } else {
        (PLANK, FRONT_BOARD, INK, INK)
    };
    canvas.fill(body, INK);
    let inner = body.inset(line);
    let lid = Area::new(inner.x, inner.y, inner.width, part(76) - inner.y);
    let below = lid.y + lid.height + line;
    canvas.fill(lid, plank);
    let strip = Area::new(inner.x, below, inner.width, inner.y + inner.height - below);
    canvas.fill(strip, front);
    for third in 1..3 {
        let x = body.x + body.width * third / 3;
        canvas.fill(Area::new(x, strip.y, line, strip.height), front_ink);
    }

    let rim = part(12);
    let within = lid.inset(rim);
    let groove = (line * 2 / 3).max(1);
    for board in 1..4 {
        let y = within.y + within.height * board / 4;
        let tone = if look.placed { INK } else { GROOVE };
        canvas.fill(Area::new(within.x, y, within.width, groove), tone);
    }
    let corner = |right: bool, foot: bool| {
        (
            (within.x + if right { within.width } else { 0 }) * FINE,
            (within.y + if foot { within.height } else { 0 }) * FINE,
        )
    };
    if !look.placed {
        let brace = rim * FINE;
        let up = (corner(false, true), corner(true, false));
        let down = (corner(false, false), corner(true, true));
        for (from, to) in [Some(down).filter(|_| look.stuck), Some(up)]
            .into_iter()
            .flatten()
        {
            canvas.stroke(from, to, brace + line * 2 * FINE, INK);
            let tone = if look.stuck { PAPER } else { plank };
            canvas.stroke(from, to, brace, tone);
        }
    }
    // The frame goes on last and trims the ends of the brace.
    for board in [
        Area::new(lid.x, lid.y, lid.width, rim),
        Area::new(lid.x, lid.y + lid.height - rim, lid.width, rim),
        Area::new(lid.x, lid.y, rim, lid.height),
        Area::new(lid.x + lid.width - rim, lid.y, rim, lid.height),
    ] {
        canvas.fill(board, plank);
    }
    canvas.frame(within, line, ink);
    for x in [lid.x, lid.x + lid.width - rim] {
        for y in [within.y, within.y + within.height - line] {
            canvas.fill(Area::new(x, y, rim, line), ink);
        }
    }
    if side >= 60 {
        let nail = side * FINE * 16 / 1000;
        for x in [lid.x + rim / 2, lid.x + lid.width - rim / 2] {
            for y in [lid.y + rim / 2, lid.y + lid.height - rim / 2] {
                canvas.disc((x * FINE, y * FINE), nail, ink);
            }
        }
    }
    if look.placed {
        // The ring it stands on is painted on its lid as well.
        let middle = (side * FINE / 2, (lid.y * 2 + lid.height) * FINE / 2);
        canvas.disc(middle, side * FINE * 20 / 100, PAPER);
        canvas.disc(middle, side * FINE * 13 / 100, plank);
    }
    canvas
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keeper {
    pub facing: Way,
    pub pushing: bool,
    /// Whether he is standing on a mark.
    pub marked: bool,
    /// The last crate is home, and he turns round with his arms up.
    pub done: bool,
}

/// The warehouse keeper: a flat cap, a moustache and an apron.
pub fn keeper(side: i32, look: Keeper) -> Canvas {
    let mut canvas = Canvas::new(side, side);
    let mut frame = Frame {
        x: 0,
        y: 0,
        side,
        mirrored: look.facing == Way::Left && !look.done,
        shift: 0,
    };
    if look.marked {
        // The ring is drawn wider and he a little smaller, so that he stands
        // in it whole.
        let middle = (side * FINE / 2, side * FINE / 2);
        let thick = (side * FINE * 4 / 100).max(FINE);
        canvas.disc(middle, side * FINE * 47 / 100, INK);
        canvas.disc(middle, side * FINE * 47 / 100 - thick, PAPER);
        (frame.x, frame.y) = (side * 12 / 100, side * 11 / 100);
        frame.side = side * 76 / 100;
    }
    let facing = if look.done { Way::Down } else { look.facing };
    match facing {
        Way::Up | Way::Down => {
            let away = facing == Way::Up;
            let arms = match (look.pushing, away) {
                _ if look.done => ARMS_AWAY,
                (false, _) => ARMS_DOWN,
                (true, true) => ARMS_AWAY,
                (true, false) => ARMS_TOWARDS,
            };
            let dress = if away { BACK } else { FRONT };
            for part in [LEGS, arms, COAT, dress] {
                frame.draw(&mut canvas, part);
            }
        }
        Way::Left | Way::Right => {
            let (legs, coat, arm) = if look.pushing {
                (SIDE_STRIDE, SIDE_COAT_LEANING, SIDE_ARM_OUT)
            } else {
                (SIDE_LEGS, SIDE_COAT, SIDE_ARM)
            };
            for part in [legs, coat, arm] {
                frame.draw(&mut canvas, part);
            }
            // His head goes forward with his weight.
            frame.shift = if look.pushing { 40 } else { 0 };
            frame.draw(&mut canvas, SIDE_HEAD);
        }
    }
    canvas
}

/// Both legs and both boots, seen from in front or behind.
const LEGS: &[Mark] = &[
    Line(&[(380, 910), (430, 910)], 90, INK),
    Line(&[(570, 910), (620, 910)], 90, INK),
    Shape(
        &[
            (350, 660),
            (650, 660),
            (640, 890),
            (525, 890),
            (500, 790),
            (475, 890),
            (360, 890),
        ],
        INK,
    ),
];
/// His arms by his sides.
const ARMS_DOWN: &[Mark] = &[
    Line(&[(310, 520), (240, 680)], 110, INK),
    Line(&[(690, 520), (760, 680)], 110, INK),
    Oval((235, 720), (50, 50), INK),
    Oval((765, 720), (50, 50), INK),
    Oval((235, 720), (30, 30), PAPER),
    Oval((765, 720), (30, 30), PAPER),
];
/// Pushing a crate that is nearer the reader than he is.
const ARMS_TOWARDS: &[Mark] = &[
    Line(&[(310, 520), (260, 660), (330, 800)], 100, INK),
    Line(&[(690, 520), (740, 660), (670, 800)], 100, INK),
    Oval((335, 830), (50, 50), INK),
    Oval((665, 830), (50, 50), INK),
    Oval((335, 830), (30, 30), PAPER),
    Oval((665, 830), (30, 30), PAPER),
];
/// Pushing a crate that is beyond him, or up in the air.
const ARMS_AWAY: &[Mark] = &[
    Line(&[(320, 500), (240, 340), (270, 100)], 100, INK),
    Line(&[(680, 500), (760, 340), (730, 100)], 100, INK),
    Oval((275, 70), (50, 50), INK),
    Oval((725, 70), (50, 50), INK),
    Oval((275, 70), (30, 30), PAPER),
    Oval((725, 70), (30, 30), PAPER),
];
const COAT: &[Mark] = &[
    Shape(&[(330, 450), (670, 450), (680, 740), (320, 740)], INK),
    Oval((370, 480), (60, 60), INK),
    Oval((630, 480), (60, 60), INK),
];
/// The apron, the face with its moustache, and the cap.
const FRONT: &[Mark] = &[
    Shape(&[(410, 530), (590, 530), (620, 800), (380, 800)], PAPER),
    Line(&[(415, 540), (380, 440)], 26, PAPER),
    Line(&[(585, 540), (620, 440)], 26, PAPER),
    Shape(&[(440, 640), (560, 640), (560, 664), (440, 664)], INK),
    Oval((500, 290), (170, 170), INK),
    Oval((500, 305), (138, 138), PAPER),
    Oval((445, 300), (21, 25), INK),
    Oval((555, 300), (21, 25), INK),
    Shape(
        &[
            (500, 345),
            (560, 355),
            (610, 405),
            (540, 410),
            (500, 388),
            (460, 410),
            (390, 405),
            (440, 355),
        ],
        INK,
    ),
    Shape(
        &[
            (330, 240),
            (340, 160),
            (410, 95),
            (590, 95),
            (660, 160),
            (670, 240),
        ],
        INK,
    ),
    Oval((500, 140), (140, 70), INK),
    Line(&[(325, 245), (675, 245)], 50, INK),
    Line(&[(400, 188), (600, 188)], 22, PAPER),
];
/// The apron strings, the ears, the neck and the back of the cap.
const BACK: &[Mark] = &[
    Line(&[(380, 450), (590, 660)], 28, PAPER),
    Line(&[(620, 450), (410, 660)], 28, PAPER),
    Line(&[(360, 690), (640, 690)], 28, PAPER),
    Oval((330, 300), (45, 52), INK),
    Oval((670, 300), (45, 52), INK),
    Oval((330, 300), (22, 30), PAPER),
    Oval((670, 300), (22, 30), PAPER),
    Oval((500, 290), (155, 170), INK),
    Shape(&[(425, 425), (575, 425), (565, 465), (435, 465)], PAPER),
    Oval((500, 170), (165, 100), INK),
    Line(&[(355, 245), (645, 245)], 18, PAPER),
];
/// From here on he is seen from the side, facing right.
const SIDE_LEGS: &[Mark] = &[
    Line(&[(470, 700), (420, 880)], 110, INK),
    Line(&[(410, 910), (470, 910)], 85, INK),
    Line(&[(510, 700), (560, 880)], 110, INK),
    Line(&[(550, 910), (620, 910)], 85, INK),
];
const SIDE_STRIDE: &[Mark] = &[
    Line(&[(450, 700), (330, 880)], 110, INK),
    Line(&[(310, 910), (370, 910)], 85, INK),
    Line(&[(510, 700), (570, 800), (550, 880)], 110, INK),
    Line(&[(540, 910), (620, 910)], 85, INK),
];
const SIDE_COAT: &[Mark] = &[
    Shape(&[(370, 460), (580, 460), (610, 750), (370, 750)], INK),
    Oval((430, 490), (70, 60), INK),
    Oval((540, 490), (60, 60), INK),
    Shape(&[(550, 540), (595, 540), (600, 780), (500, 780)], PAPER),
    Line(&[(560, 540), (500, 450)], 26, PAPER),
    Line(&[(595, 540), (613, 780)], 26, INK),
    Line(&[(490, 792), (610, 792)], 24, INK),
];
const SIDE_COAT_LEANING: &[Mark] = &[
    Shape(&[(410, 460), (620, 460), (610, 750), (370, 750)], INK),
    Oval((470, 490), (70, 60), INK),
    Oval((580, 490), (60, 60), INK),
    Shape(&[(590, 540), (635, 540), (600, 780), (500, 780)], PAPER),
    Line(&[(600, 540), (540, 450)], 26, PAPER),
    Line(&[(635, 540), (613, 780)], 26, INK),
    Line(&[(490, 792), (610, 792)], 24, INK),
];
const SIDE_ARM: &[Mark] = &[
    Line(&[(470, 530), (470, 640), (560, 700)], 100, INK),
    Oval((590, 705), (50, 50), INK),
    Oval((590, 705), (30, 30), PAPER),
    Line(&[(535, 570), (535, 620)], 18, PAPER),
];
const SIDE_ARM_OUT: &[Mark] = &[
    Line(&[(490, 530), (660, 600), (860, 550)], 100, INK),
    Oval((890, 540), (50, 55), INK),
    Oval((890, 540), (30, 34), PAPER),
];
const SIDE_HEAD: &[Mark] = &[
    Oval((500, 290), (165, 170), INK),
    Oval((540, 310), (118, 126), PAPER),
    Oval((665, 315), (48, 42), INK),
    Oval((658, 315), (30, 24), PAPER),
    Oval((580, 285), (20, 25), INK),
    Shape(
        &[(550, 375), (610, 356), (675, 380), (660, 415), (560, 415)],
        INK,
    ),
    Oval((435, 315), (34, 42), INK),
    Oval((435, 315), (17, 24), PAPER),
    Shape(
        &[
            (340, 270),
            (340, 170),
            (410, 95),
            (560, 95),
            (640, 160),
            (650, 240),
        ],
        INK,
    ),
    Oval((490, 145), (140, 70), INK),
    Oval((410, 240), (70, 60), INK),
    Line(&[(550, 240), (750, 255)], 50, INK),
    Line(&[(410, 188), (580, 188)], 22, PAPER),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keeper_looks_different_for_every_way_he_faces_and_for_pushing() {
        for side in [40, 97, 160] {
            let mut looks = Vec::new();
            for facing in Way::ALL {
                for pushing in [false, true] {
                    let keeper = Keeper {
                        facing,
                        pushing,
                        marked: false,
                        done: false,
                    };
                    looks.push(super::keeper(side, keeper).into_picture().2);
                }
            }
            for (index, look) in looks.iter().enumerate() {
                assert!(looks[index + 1..].iter().all(|other| other != look));
            }
        }
    }

    #[test]
    fn a_crate_at_home_is_much_darker_than_one_that_is_not() {
        let grey = |placed| {
            let look = Crate {
                placed,
                stuck: false,
            };
            let pixels = planked(97, look).into_picture().2;
            pixels
                .iter()
                .map(|&pixel| usize::from(pixel))
                .sum::<usize>()
                / pixels.len()
        };
        assert!(
            grey(true) + 60 < grey(false),
            "{} {}",
            grey(true),
            grey(false)
        );
    }
}
