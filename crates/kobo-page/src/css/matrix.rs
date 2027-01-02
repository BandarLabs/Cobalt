//! The matrix a list of transform functions comes to.

use super::value::{self, number, Cur};
use kobo_dom::token::Token;

/// By columns, as `matrix3d()` writes it.
pub type M = [f64; 16];
pub const ONE: M = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];
pub fn times(a: &M, b: &M) -> M {
    let mut out = [0.0; 16];
    for col in 0..4 {
        for row in 0..4 {
            out[col * 4 + row] = (0..4).map(|i| a[i * 4 + row] * b[col * 4 + i]).sum();
        }
    }
    out
}
/// Turning by so many degrees about a line through the origin.
pub fn about(x: f64, y: f64, z: f64, angle: f64) -> M {
    let len = (x * x + y * y + z * z).sqrt();
    if len == 0.0 {
        return ONE;
    }
    let (x, y, z) = (x / len, y / len, z / len);
    // Whole quarters come out without the dust that sines leave.
    let turns = angle / 90.0;
    let (s, c) = if turns.fract() == 0.0 {
        [(0.0, 1.0), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)][turns.rem_euclid(4.0) as usize]
    } else {
        angle.to_radians().sin_cos()
    };
    let t = 1.0 - c;
    let mut m = ONE;
    m[0] = t * x * x + c;
    m[1] = t * x * y + s * z;
    m[2] = t * x * z - s * y;
    m[4] = t * x * y - s * z;
    m[5] = t * y * y + c;
    m[6] = t * y * z + s * x;
    m[8] = t * x * z + s * y;
    m[9] = t * y * z - s * x;
    m[10] = t * z * z + c;
    m
}

/// `None` when a part hangs on the size of the box.
pub fn of(text: &str) -> Option<String> {
    let (m, flat) = read(text)?;
    Some(write(&m, flat || is_flat(&m)))
}
/// Whether nothing leaves the plane, whichever functions were used.
pub fn is_flat(m: &M) -> bool {
    let of_space = [2, 3, 6, 7, 8, 9, 11, 14].iter().any(|&i| m[i] != 0.0);
    !of_space && m[10] == 1.0 && m[15] == 1.0
}
/// The matrix, and whether all of it stays in the plane.
pub fn read(text: &str) -> Option<(M, bool)> {
    let toks = value::tokens(text);
    let mut cur = Cur::new(&toks);
    let mut out = ONE;
    let mut flat = true;
    while !cur.done() {
        let name = cur.function()?;
        let mut inner = cur.enter()?;
        let mut a = Vec::new();
        while !inner.done() {
            a.push(match inner.next()? {
                Token::Number(n) => n.value,
                Token::Percent(n) if name.starts_with("scale") => n.value / 100.0,
                Token::Percent(n) if n.value == 0.0 => 0.0,
                Token::Dimension(n, _) => n.value,
                Token::Comma => continue,
                Token::Ident(_) if name == "perspective" => f64::INFINITY,
                _ => return None,
            });
        }
        let at = |i: usize, missing: f64| a.get(i).copied().unwrap_or(missing);
        let first = at(0, 0.0);
        let mut m = ONE;
        match &*name {
            "matrix" if a.len() == 6 => {
                (m[0], m[1], m[4], m[5], m[12], m[13]) = (a[0], a[1], a[2], a[3], a[4], a[5]);
            }
            "matrix3d" if a.len() == 16 => m.copy_from_slice(&a),
            "translate" => (m[12], m[13]) = (first, at(1, 0.0)),
            "translatex" => m[12] = first,
            "translatey" => m[13] = first,
            "translatez" => m[14] = first,
            "translate3d" => (m[12], m[13], m[14]) = (first, at(1, 0.0), at(2, 0.0)),
            "scale" => (m[0], m[5]) = (first, at(1, first)),
            "scalex" => m[0] = first,
            "scaley" => m[5] = first,
            "scalez" => m[10] = first,
            "scale3d" => (m[0], m[5], m[10]) = (first, at(1, 1.0), at(2, 1.0)),
            "rotate" | "rotatez" => m = about(0.0, 0.0, 1.0, first),
            "rotatex" => m = about(1.0, 0.0, 0.0, first),
            "rotatey" => m = about(0.0, 1.0, 0.0, first),
            "rotate3d" => m = about(first, at(1, 0.0), at(2, 0.0), at(3, 0.0)),
            "skew" => {
                (m[4], m[1]) = (first.to_radians().tan(), at(1, 0.0).to_radians().tan());
            }
            "skewx" => m[4] = first.to_radians().tan(),
            "skewy" => m[1] = first.to_radians().tan(),
            "perspective" if first == f64::INFINITY => {}
            // Nobody looks from nearer than one pixel.
            "perspective" => m[11] = -1.0 / first.max(1.0),
            _ => return None,
        }
        flat &= !matches!(&*name, "matrix3d" | "perspective")
            && !name.ends_with("3d")
            && !matches!(&*name, "translatez" | "scalez" | "rotatex" | "rotatey");
        out = times(&out, &m);
    }
    Some((out, flat))
}
pub fn write(m: &M, flat: bool) -> String {
    let list = |all: &[f64]| {
        let all: Vec<String> = all.iter().map(|n| number(*n)).collect();
        all.join(", ")
    };
    if flat {
        let m = [m[0], m[1], m[4], m[5], m[12], m[13]];
        format!("matrix({})", list(&m))
    } else {
        format!("matrix3d({})", list(m))
    }
}

#[cfg(test)]
mod tests {
    use super::of;

    #[test]
    fn functions_are_multiplied_from_left_to_right() {
        let m = |s: &str| of(s).unwrap_or_default();
        assert_eq!(
            m("translate(10px, 20px) scale(2)"),
            "matrix(2, 0, 0, 2, 10, 20)"
        );
        assert_eq!(
            m("scale(2) translate(10px, 20px)"),
            "matrix(2, 0, 0, 2, 20, 40)"
        );
        assert_eq!(m("rotate(90deg)"), "matrix(0, 1, -1, 0, 0, 0)");
        assert!(m("translateZ(1px)").starts_with("matrix3d(1, 0, 0, 0,"));
        assert_eq!(m("perspective(0)"), m("perspective(1px)"));
        assert_ne!(m("perspective(none)"), m("perspective(1px)"));
        assert_eq!(of("translate(50%, 0px)"), None);
    }
}
