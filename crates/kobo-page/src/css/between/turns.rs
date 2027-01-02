//! What lies between two ways to move, turn and stretch a box.
//!
//! Functions that do the same thing go over into each other as long as both
//! lists have them in the same places. What comes behind that is multiplied
//! out and taken apart into moving, turning, stretching and slanting.

use super::super::decl::words;
use super::super::matrix::{self, times, M, ONE};
use super::super::value::{self, number};
use super::{zip, Op};

/// A list of functions.
pub fn functions(a: &str, b: &str, op: Op) -> Option<String> {
    let list = |t: &str| if t == "none" { Vec::new() } else { words(t) };
    let (a, b) = (list(a), list(b));
    if a.is_empty() && b.is_empty() {
        return Some("none".into());
    }
    // A custom property may hold either such a list or something else.
    let is_list = |l: &[String]| l.iter().all(|f| parts(f).is_some());
    if !is_list(&a) || !is_list(&b) {
        return match is_list(&a) || is_list(&b) {
            true => None,
            false => zip(&a.join(" "), &b.join(" "), op, false),
        };
    }
    if op == Op::Add {
        return Some([a, b].concat().join(" "));
    }
    let long = a.len().max(b.len());
    let mut out = Vec::with_capacity(long);
    for i in 0..long {
        let made = match (a.get(i), b.get(i)) {
            (Some(x), Some(y)) => one(x, y, op),
            (Some(x), None) => one(x, &nothing(x)?, op),
            (None, Some(y)) => one(&nothing(y)?, y, op),
            (None, None) => break,
        };
        let Some(made) = made else {
            let rest = |l: &[String]| matrix::read(&l.get(i..).unwrap_or_default().join(" "));
            out.push(by_matrix(rest(&a)?, rest(&b)?, op)?);
            break;
        };
        out.push(made);
    }
    Some(out.join(" "))
}
fn by_matrix((p, flat): (M, bool), (q, other): (M, bool), op: Op) -> Option<String> {
    let flat = flat && other;
    Some(matrix::write(&matrices(&p, &q, flat, op)?, flat))
}
/// A custom property that holds one function, or several with commas between
/// them. None is put behind another there.
pub fn alone(a: &str, b: &str, op: Op) -> Option<String> {
    let (a, b) = (super::commas(a), super::commas(b));
    if a.len() != b.len() {
        return None;
    }
    let is_one = |f: &str| words(f).len() == 1;
    let all = a.iter().zip(&b).map(|(x, y)| match is_one(x) && is_one(y) {
        // Different functions can still interpolate as a single matrix.
        true if matches!(op, Op::Mix(_)) => {
            one(x, y, op).or_else(|| by_matrix(matrix::read(x)?, matrix::read(y)?, op))
        }
        true => one(x, y, op),
        false => None,
    });
    let all: Vec<String> = all.collect::<Option<_>>()?;
    Some(all.join(", "))
}
fn parts(f: &str) -> Option<(String, Vec<&str>)> {
    let (name, args) = f.split_once('(')?;
    let args = super::commas(args.strip_suffix(')')?);
    Some((name.to_ascii_lowercase(), args))
}
/// The function of this kind that leaves everything where it is.
fn nothing(f: &str) -> Option<String> {
    let (name, args) = parts(f)?;
    let same = |v: &str| vec![v; args.len()].join(", ");
    let args = match &*name {
        "matrix" => "1, 0, 0, 1, 0, 0".into(),
        "matrix3d" => ONE.map(number).join(", "),
        "perspective" => "none".into(),
        "rotate3d" => format!("{}, 0deg", args.get(..3)?.join(", ")),
        n if n.starts_with("scale") => same("1"),
        n if n.starts_with("translate") => same("0px"),
        _ => same("0deg"),
    };
    Some(format!("{name}({args})"))
}
/// One function that goes over into another, `None` where they do not do the
/// same thing.
fn one(a: &str, b: &str, op: Op) -> Option<String> {
    let ((m, x), (n, y)) = (parts(a)?, parts(b)?);
    let kind = |name: &str| {
        ["translate", "scale", "rotate"]
            .into_iter()
            .find(|k| name.starts_with(k))
    };
    match (kind(&m), kind(&n)) {
        (Some("translate"), Some("translate")) => {
            let (p, q) = (all_three(&m, &x, "0px"), all_three(&n, &y, "0px"));
            let all = p.iter().zip(&q).map(|(p, q)| zip(p, q, op, false));
            let all: Vec<String> = all.collect::<Option<_>>()?;
            // Going up or down is only spoken of where one of them does.
            let is_flat = [&m, &n]
                .iter()
                .all(|n| !matches!(&***n, "translatez" | "translate3d"));
            let side = ["translatex", "translatey", "translatez"];
            if let Some(i) = side.iter().position(|s| *s == m && m == n) {
                let name = ["translateX", "translateY", "translateZ"][i];
                return Some(format!("{name}({})", all[i]));
            }
            Some(match is_flat {
                true => format!("translate({}, {})", all[0], all[1]),
                false => format!("translate3d({})", all.join(", ")),
            })
        }
        (Some("scale"), Some("scale")) => {
            let (p, q) = (all_three(&m, &x, "1"), all_three(&n, &y, "1"));
            let (x_args, y_args) = (x.len(), y.len());
            let mut all = [0.0; 3];
            for (i, s) in all.iter_mut().enumerate() {
                *s = op.factors(plain(&p[i])?, plain(&q[i])?);
            }
            let is_flat = [&m, &n]
                .iter()
                .all(|n| !matches!(&***n, "scalez" | "scale3d"));
            let side = ["scalex", "scaley", "scalez"];
            if let Some(i) = side.iter().position(|s| *s == m && m == n) {
                let name = ["scaleX", "scaleY", "scaleZ"][i];
                return Some(format!("{name}({})", number(all[i])));
            }
            let [x, y, z] = all.map(number);
            // Two that say it once for both ways go on doing so.
            let is_short = x_args == 1 && y_args == 1 && m == "scale" && n == "scale";
            Some(match is_flat {
                true if is_short => format!("scale({x})"),
                true => format!("scale({x}, {y})"),
                false => format!("scale3d({x}, {y}, {z})"),
            })
        }
        (Some("rotate"), Some("rotate")) => {
            let is_flat = |n: &str| matches!(n, "rotate" | "rotatez");
            let (p, q) = (turn(&m, &x)?, turn(&n, &y)?);
            if is_flat(&m) && is_flat(&n) {
                return Some(format!("rotate({}deg)", number(op.numbers(p.1, q.1))));
            }
            let ([x, y, z], angle) = turns(p, q, op);
            // Of two that turn about different lines only the one that turns
            // within the plane was left.
            let is_free = m != "rotate3d" && n != "rotate3d";
            if is_free && x == 0.0 && y == 0.0 && z != 0.0 {
                return Some(format!("rotate({}deg)", number(angle * z.signum())));
            }
            let [x, y, z, angle] = [x, y, z, angle].map(precise);
            Some(format!("rotate3d({x}, {y}, {z}, {angle}deg)"))
        }
        _ if m != n => None,
        _ if m == "perspective" => {
            // What is as far away as can be is not made any smaller.
            let near = |t: &str| match t {
                "none" => Some(0.0),
                t => plain(t).map(|d| 1.0 / d.max(1.0)),
            };
            let sum = op.numbers(near(x.first()?)?, near(y.first()?)?);
            Some(match sum > 0.0 {
                true => format!("perspective({}px)", precise(1.0 / sum)),
                false => "perspective(none)".into(),
            })
        }
        _ if m.starts_with("matrix") => {
            let ((p, _), (q, _)) = (matrix::read(a)?, matrix::read(b)?);
            let flat = m == "matrix";
            Some(matrix::write(&matrices(&p, &q, flat, op)?, flat))
        }
        _ if m == "skew" => {
            let at = |l: &[&str], i: usize| l.get(i).map_or(Some(0.0), |t| plain(t));
            let [p, q] = [0, 1].map(|i| Some(op.numbers(at(&x, i)?, at(&y, i)?)));
            Some(format!("skew({}deg, {}deg)", number(p?), number(q?)))
        }
        _ => zip(a, b, op, false),
    }
}
/// More digits than a value is usually written with: what comes of the far end
/// of a view is told apart by them.
fn precise(n: f64) -> String {
    format!("{}", if n == 0.0 { 0.0 } else { n })
}
fn plain(t: &str) -> Option<f64> {
    let (n, u) = value::single(t)?;
    let (_, by) = match &*u {
        "" | "%" => ("", if u == "%" { 0.01 } else { 1.0 }),
        u => value::canonical(value::unit(u)?.0),
    };
    Some(n * by)
}
/// What a function says for each axis.
fn all_three(name: &str, args: &[&str], usual: &str) -> [String; 3] {
    let mut out = [usual; 3].map(String::from);
    let at = |i: usize| args.get(i).map_or(usual.to_string(), |t| (*t).to_string());
    match name.chars().last() {
        Some('x') => out[0] = at(0),
        Some('y') => out[1] = at(0),
        Some('z') => out[2] = at(0),
        Some('d') => out = [at(0), at(1), at(2)],
        _ => {
            out[0] = at(0);
            out[1] = match args.len() {
                1 if usual == "1" => at(0),
                _ => at(1),
            };
        }
    }
    out
}

// ---- Turning ----

type Turn = ([f64; 3], f64);
fn turn(name: &str, args: &[&str]) -> Option<Turn> {
    let angle = plain(args.last()?)?;
    Some(match name {
        "rotatex" => ([1.0, 0.0, 0.0], angle),
        "rotatey" => ([0.0, 1.0, 0.0], angle),
        "rotate3d" => {
            let at = |i: usize| plain(args.get(i)?);
            ([at(0)?, at(1)?, at(2)?], angle)
        }
        _ => ([0.0, 0.0, 1.0], angle),
    })
}
fn long(v: &[f64]) -> f64 {
    v.iter().map(|x| x * x).sum::<f64>().sqrt()
}
fn unit([x, y, z]: [f64; 3]) -> [f64; 3] {
    match long(&[x, y, z]) {
        0.0 => [0.0, 0.0, 0.0],
        l => [x / l, y / l, z / l],
    }
}
fn turns(a: Turn, b: Turn, op: Op) -> Turn {
    let (mut u, mut v) = (unit(a.0), unit(b.0));
    // One that does not turn does so about any line.
    if a.1 == 0.0 || u == [0.0; 3] {
        u = v;
    }
    if b.1 == 0.0 || v == [0.0; 3] {
        v = u;
    }
    if u.iter().zip(v).all(|(p, q)| (p - q).abs() < 1e-6) {
        return (u, op.numbers(a.1, b.1));
    }
    // Neither does one that goes all the way round.
    if let Op::Mix(_) = op {
        let is_whole = |angle: f64| angle % 360.0 == 0.0;
        if is_whole(a.1) {
            // With different axes two full turns both give the identity.
            // On the same axis the number of turns matters, as above.
            if is_whole(b.1) {
                return ([0.0, 0.0, 1.0], 0.0);
            }
            return (v, op.numbers(0.0, b.1));
        }
        if is_whole(b.1) {
            return (u, op.numbers(a.1, 0.0));
        }
    }
    let of = |axis: [f64; 3], angle: f64| -> Q {
        let (s, c) = (angle.to_radians() / 2.0).sin_cos();
        [axis[0] * s, axis[1] * s, axis[2] * s, c]
    };
    let (p, q) = (of(u, a.1), of(v, b.1));
    let [x, y, z, w] = match op {
        Op::Mix(t) => slerp(p, q, t),
        _ => product(p, q),
    };
    let s = long(&[x, y, z]);
    let angle = 2.0 * s.atan2(w).to_degrees();
    match s {
        0.0 => ([0.0, 0.0, 1.0], 0.0),
        s => ([x / s, y / s, z / s], angle),
    }
}
type Q = [f64; 4];
fn product([ax, ay, az, aw]: Q, [bx, by, bz, bw]: Q) -> Q {
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}
fn slerp(a: Q, mut b: Q, t: f64) -> Q {
    let mut dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    if dot < 0.0 {
        b = b.map(|x| -x);
        dot = -dot;
    }
    let dot = dot.clamp(-1.0, 1.0);
    if dot > 1.0 - 1e-12 {
        return a;
    }
    let angle = dot.acos();
    let s = angle.sin();
    let (x, y) = (((1.0 - t) * angle).sin() / s, (t * angle).sin() / s);
    [0, 1, 2, 3].map(|i| a[i] * x + b[i] * y)
}
/// The `rotate` property, which has a line and an angle or the angle alone.
pub fn rotate(a: &str, b: &str, op: Op) -> Option<String> {
    if a == "none" && b == "none" {
        return Some("none".into());
    }
    let read = |t: &str| -> Option<Turn> {
        let all = words(t);
        let mut axis = None;
        let mut numbers = Vec::new();
        for w in all.iter().filter(|w| *w != "none") {
            match &**w {
                "x" => axis = Some([1.0, 0.0, 0.0]),
                "y" => axis = Some([0.0, 1.0, 0.0]),
                "z" => axis = Some([0.0, 0.0, 1.0]),
                w => numbers.push(plain(w)?),
            }
        }
        Some(match numbers[..] {
            [] => ([0.0, 0.0, 1.0], 0.0),
            [angle] => (axis.unwrap_or([0.0, 0.0, 1.0]), angle),
            // The angle may stand before the line or behind it.
            [x, y, z, w] => match all.first().and_then(|w| value::single(w)) {
                Some((_, u)) if !u.is_empty() => ([y, z, w], x),
                _ => ([x, y, z], w),
            },
            _ => return None,
        })
    };
    let ([x, y, z], angle) = turns(read(a)?, read(b)?, op);
    let angle = number(angle);
    if x.abs() < 1e-9 && y.abs() < 1e-9 && z > 0.0 {
        return Some(format!("{angle}deg"));
    }
    let [x, y, z] = [x, y, z].map(number);
    Some(format!("{x} {y} {z} {angle}deg"))
}

// ---- Matrices ----

/// What a matrix does, one thing after the other.
struct Apart {
    perspective: [f64; 4],
    moved: [f64; 3],
    turned: Q,
    /// Of x against y, x against z and y against z.
    slanted: [f64; 3],
    stretched: [f64; 3],
}
fn matrices(a: &M, b: &M, flat: bool, op: Op) -> Option<M> {
    if flat {
        return flat_ones(a, b, op);
    }
    let (p, q) = (apart(a)?, apart(b)?);
    let mix = |x: f64, y: f64| op.numbers(x, y);
    let much = |x: f64, y: f64| match op {
        Op::Mix(_) => op.numbers(x, y),
        _ => x + y - 1.0,
    };
    let three = |x: [f64; 3], y: [f64; 3]| [0, 1, 2].map(|i| mix(x[i], y[i]));
    let mut perspective = [0, 1, 2, 3].map(|i| mix(p.perspective[i], q.perspective[i]));
    if !matches!(op, Op::Mix(_)) {
        perspective[3] = much(p.perspective[3], q.perspective[3]);
    }
    let all = Apart {
        perspective,
        moved: three(p.moved, q.moved),
        turned: match op {
            Op::Mix(t) => slerp(p.turned, q.turned, t),
            _ => product(p.turned, q.turned),
        },
        slanted: three(p.slanted, q.slanted),
        stretched: [0, 1, 2].map(|i| much(p.stretched[i], q.stretched[i])),
    };
    Some(together(&all))
}
fn flat_ones(a: &M, b: &M, op: Op) -> Option<M> {
    /// It is stretched first, then slanted along x, turned and moved.
    struct Flat {
        moved: [f64; 2],
        scale: [f64; 2],
        slant: f64,
        angle: f64,
    }
    let read = |m: &M| -> Option<Flat> {
        let [a, b, c, d] = [m[0], m[1], m[4], m[5]];
        let det = a * d - b * c;
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        // It is turned over along the axis that is further from its place.
        let wide = match det < 0.0 && a < d {
            true => -a.hypot(b),
            false => a.hypot(b),
        };
        let (cs, sn) = (a / wide, b / wide);
        // The other axis turned back, so that only the slant is left.
        let (along, high) = (cs * c + sn * d, cs * d - sn * c);
        Some(Flat {
            moved: [m[12], m[13]],
            scale: [wide, high],
            slant: along / high,
            angle: sn.atan2(cs).to_degrees(),
        })
    };
    let (mut p, mut q) = (read(a)?, read(b)?);
    if let Op::Mix(_) = op {
        // Turned over along one axis in one and the other in the other, one of
        // them is turned halfway round.
        if (p.scale[0] < 0.0 && q.scale[1] < 0.0) || (p.scale[1] < 0.0 && q.scale[0] < 0.0) {
            // What is slanted stays so: both of its sides change.
            p.scale = p.scale.map(|s| -s);
            p.angle += if p.angle < 0.0 { 180.0 } else { -180.0 };
        }
        if p.angle == 0.0 {
            p.angle = 360.0;
        }
        if q.angle == 0.0 {
            q.angle = 360.0;
        }
        if (p.angle - q.angle).abs() > 180.0 {
            if p.angle > q.angle {
                p.angle -= 360.0;
            } else {
                q.angle -= 360.0;
            }
        }
    }
    let mut slant = ONE;
    slant[4] = op.numbers(p.slant, q.slant);
    let scale = [0, 1].map(|i| match op {
        Op::Mix(_) => op.numbers(p.scale[i], q.scale[i]),
        _ => p.scale[i] + q.scale[i] - 1.0,
    });
    let mut stretch = ONE;
    (stretch[0], stretch[5]) = (scale[0], scale[1]);
    let mut moved = ONE;
    moved[12] = op.numbers(p.moved[0], q.moved[0]);
    moved[13] = op.numbers(p.moved[1], q.moved[1]);
    let turned = matrix::about(0.0, 0.0, 1.0, op.numbers(p.angle, q.angle));
    Some(
        [turned, slant, stretch]
            .iter()
            .fold(moved, |m, n| times(&m, n)),
    )
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn cross([a, b, c]: [f64; 3], [x, y, z]: [f64; 3]) -> [f64; 3] {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}
fn less(a: [f64; 3], b: [f64; 3], much: f64) -> [f64; 3] {
    [0, 1, 2].map(|i| a[i] - b[i] * much)
}
fn apart(m: &M) -> Option<Apart> {
    let w = m[15];
    if w == 0.0 || m.iter().any(|x| !x.is_finite()) {
        return None;
    }
    let m = m.map(|x| x / w);
    let rows = [0, 1, 2].map(|i| [m[i * 4], m[i * 4 + 1], m[i * 4 + 2]]);
    let [a, b, c] = rows;
    let det = dot(a, cross(b, c));
    if det == 0.0 {
        return None;
    }
    // The matrix without the view from a distance, turned round, tells how much
    // of that there is.
    let sides = [cross(b, c), cross(c, a), cross(a, b)];
    let moved = [m[12], m[13], m[14]];
    let far = [m[3], m[7], m[11]];
    let near = [0, 1, 2].map(|i| (0..3).map(|k| sides[k][i] * far[k]).sum::<f64>() / det);
    let perspective = match far {
        [x, y, z] if x == 0.0 && y == 0.0 && z == 0.0 => [0.0, 0.0, 0.0, 1.0],
        _ => [near[0], near[1], near[2], 1.0 - dot(near, moved)],
    };
    let mut rows = rows;
    let mut stretched = [0.0; 3];
    let mut slanted = [0.0; 3];
    stretched[0] = long(&rows[0]);
    rows[0] = unit(rows[0]);
    slanted[0] = dot(rows[0], rows[1]);
    rows[1] = less(rows[1], rows[0], slanted[0]);
    stretched[1] = long(&rows[1]);
    rows[1] = unit(rows[1]);
    slanted[0] /= stretched[1];
    slanted[1] = dot(rows[0], rows[2]);
    rows[2] = less(rows[2], rows[0], slanted[1]);
    slanted[2] = dot(rows[1], rows[2]);
    rows[2] = less(rows[2], rows[1], slanted[2]);
    stretched[2] = long(&rows[2]);
    rows[2] = unit(rows[2]);
    slanted[1] /= stretched[2];
    slanted[2] /= stretched[2];
    if dot(rows[0], cross(rows[1], rows[2])) < 0.0 {
        stretched = stretched.map(|x| -x);
        rows = rows.map(|r| r.map(|x| -x));
    }
    let r = |i: usize, k: usize| rows[i][k];
    let part = |x: f64| 0.5 * x.max(0.0).sqrt();
    let mut turned = [
        part(1.0 + r(0, 0) - r(1, 1) - r(2, 2)),
        part(1.0 - r(0, 0) + r(1, 1) - r(2, 2)),
        part(1.0 - r(0, 0) - r(1, 1) + r(2, 2)),
        part(1.0 + r(0, 0) + r(1, 1) + r(2, 2)),
    ];
    if r(1, 2) < r(2, 1) {
        turned[0] = -turned[0];
    }
    if r(2, 0) < r(0, 2) {
        turned[1] = -turned[1];
    }
    if r(0, 1) < r(1, 0) {
        turned[2] = -turned[2];
    }
    Some(Apart {
        perspective,
        moved,
        turned,
        slanted,
        stretched,
    })
}
fn together(a: &Apart) -> M {
    let mut out = ONE;
    for (i, p) in a.perspective.iter().enumerate() {
        out[i * 4 + 3] = *p;
    }
    let mut moved = ONE;
    moved[12..15].copy_from_slice(&a.moved);
    out = times(&out, &moved);
    let [x, y, z, w] = a.turned;
    let mut turned = ONE;
    turned[0] = 1.0 - 2.0 * (y * y + z * z);
    turned[1] = 2.0 * (x * y + z * w);
    turned[2] = 2.0 * (x * z - y * w);
    turned[4] = 2.0 * (x * y - z * w);
    turned[5] = 1.0 - 2.0 * (x * x + z * z);
    turned[6] = 2.0 * (y * z + x * w);
    turned[8] = 2.0 * (x * z + y * w);
    turned[9] = 2.0 * (y * z - x * w);
    turned[10] = 1.0 - 2.0 * (x * x + y * y);
    out = times(&out, &turned);
    let [xy, xz, yz] = a.slanted;
    for (at, by) in [(9, yz), (8, xz), (4, xy)] {
        if by != 0.0 {
            let mut m = ONE;
            m[at] = by;
            out = times(&out, &m);
        }
    }
    let mut stretch = ONE;
    (stretch[0], stretch[5], stretch[10]) = (a.stretched[0], a.stretched[1], a.stretched[2]);
    times(&out, &stretch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mix(a: &str, b: &str, t: f64) -> String {
        let f = functions(a, b, Op::Mix(t)).unwrap_or_else(|| "nothing".into());
        matrix::of(&f).unwrap_or(f)
    }
    #[test]
    fn functions_that_do_the_same_go_over_into_each_other() {
        let f = |a: &str, b: &str| functions(a, b, Op::Mix(0.5)).expect("a value");
        assert_eq!(
            f("none", "translateX(10px) rotate(90deg)"),
            "translateX(5px) rotate(45deg)"
        );
        assert_eq!(
            f("translate(10px)", "translateZ(20px)"),
            "translate3d(5px, 0px, 10px)"
        );
        assert_eq!(f("scale(2)", "scaleX(4)"), "scale(3, 1.5)");
        assert_eq!(f("perspective(400px)", "none"), "perspective(800px)");
        assert_eq!(
            f("translate(50%)", "translate(10px)"),
            "translate(calc(25% + 5px), 0px)"
        );
    }
    #[test]
    fn matrices_are_taken_apart_and_put_together_again() {
        let a = "matrix(0, 1, -1, 0, 10, 20)";
        assert_eq!(
            mix(a, "matrix(0, 2, -2, 0, 20, 20)", 0.5),
            "matrix(0, 1.5, -1.5, 0, 15, 20)"
        );
        assert_eq!(mix(a, "matrix(1, 1, 1, 1, 0, 0)", 0.5), "nothing");
        // Any matrix is itself at the start.
        let b = "matrix3d(1, 0.5, 0, 0, 0, 2, 0.25, 0, 0.5, 0, 1, 0.01, 5, 6, 7, 1)";
        let near = |a: &str, b: &str| {
            let read = |t: &str| matrix::read(t).expect("a matrix").0;
            read(a)
                .iter()
                .zip(read(b))
                .all(|(x, y)| (x - y).abs() < 1e-5)
        };
        assert!(near(
            &mix(b, "matrix3d(1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1)", 0.0),
            b
        ));
        assert!(near(&mix(a, "rotateY(10deg)", 0.0), a));
    }
    #[test]
    fn full_turns_keep_their_count_only_on_a_common_axis() {
        assert_eq!(
            mix(
                "rotateX(360deg) translateX(100px)",
                "rotateY(-720deg) translateY(200px)",
                0.25
            ),
            "matrix(1, 0, 0, 1, 75, 50)"
        );
        assert_eq!(
            mix("rotateY(-720deg)", "rotateX(360deg)", 0.75),
            "matrix(1, 0, 0, 1, 0, 0)"
        );
        assert_eq!(
            turns(([1., 0., 0.], 360.), ([2., 0., 0.], -720.), Op::Mix(0.25)),
            ([1., 0., 0.], 90.)
        );
    }
    #[test]
    fn single_transform_functions_can_mix_as_one_matrix() {
        let halfway = Op::Mix(0.5);
        assert_eq!(
            alone("translateZ(100px)", "scale(4)", halfway).as_deref(),
            Some("matrix3d(2.5, 0, 0, 0, 0, 2.5, 0, 0, 0, 0, 1, 0, 0, 0, 50, 1)")
        );
        assert_eq!(alone("none", "scale(4)", halfway), None);
        assert_eq!(alone("translateX(50%)", "scale(4)", halfway), None);
        assert_eq!(
            alone("translateZ(100px)", "scale(4) scale(2)", halfway),
            None
        );
        assert_eq!(
            alone("translateX(20px), scale(2)", "scale(3), scale(4)", halfway).as_deref(),
            Some("matrix(2, 0, 0, 2, 10, 0), scale(3)")
        );
    }
    #[test]
    fn turning_goes_the_shortest_way_from_one_line_to_another() {
        let r = |a: &str, b: &str, t: f64| rotate(a, b, Op::Mix(t)).expect("a value");
        assert_eq!(r("100deg", "180deg", 0.125), "110deg");
        assert_eq!(
            r("45deg", "-1 1 0 60deg", 0.875),
            "-0.70246 0.70246 0.114452 53.199384deg"
        );
        assert_eq!(r("none", "x 90deg", 0.5), "1 0 0 45deg");
        assert_eq!(rotate("10deg", "20deg", Op::Add).as_deref(), Some("30deg"));
    }
}
