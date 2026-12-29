//! The steps of a path as objects: `getPathData`, `setPathData` and
//! `getPathSegmentAtLength`. They go by the attribute itself, whatever a style
//! or an animation makes of it.

use super::shape::{self, Outline, Step, P};
use super::{this, write, written};
use crate::conv;
use crate::idl::{need, op, Method};
use crate::page::page;
use kobo_dom::{LocalName, NodeId};
use kobo_js::{Call, Res, Value, Vm};

pub const METHODS: &[Method] = &[
    op("getPathData", 0, |vm, c| {
        let n = this(vm, c)?;
        let v = c.arg(vm, 0);
        let is_plain = conv::member_bool(vm, v, "normalize", false)?;
        let mut all = own(vm, n);
        if is_plain {
            all = plain(&all).into_iter().flatten().collect();
        }
        let all = all.iter().map(|s| object(vm, s)).collect();
        Ok(vm.new_array(all).into())
    }),
    op("setPathData", 1, |vm, c| {
        let n = this(vm, c)?;
        need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        let mut all: Vec<Step> = Vec::new();
        // All of it is read before any of it is looked at.
        let mut is_right = true;
        conv::each(vm, v, |vm, v| {
            let one = read(vm, v)?;
            is_right &= one.is_some_and(|s| !all.is_empty() || matches!(s.0, 'M' | 'm'));
            all.extend(one.filter(|_| is_right));
            Ok(())
        })?;
        if all.is_empty() {
            let name = LocalName::from("d");
            page(vm).dom.remove_attr(n, &name);
            crate::changes::settle(vm)?;
            return Ok(Value::UNDEFINED);
        }
        write(vm, n, "d", &text(&all))?;
        Ok(Value::UNDEFINED)
    }),
    op("getPathSegmentAtLength", 1, |vm, c| {
        let n = this(vm, c)?;
        need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        let far = conv::float(vm, v)?.max(0.0);
        let all = own(vm, n);
        let ends = ends(&all);
        let at = ends.iter().position(|&end| end >= far);
        let one = at.map_or(all.last(), |i| all.get(i));
        Ok(one.map_or(Value::NULL, |s| object(vm, s)))
    }),
];

/// The steps that the attribute of a path has, up to where it goes wrong.
fn own(vm: &mut Vm, n: NodeId) -> Vec<Step> {
    let d = written(&page(vm).dom, n, "d").unwrap_or_default();
    let mut all = shape::steps(&d).0;
    // They are told in less room than they were read in.
    let is_near = |s: &Step| s.1.iter().all(|x| (*x as f32).is_finite());
    let right = all.iter().take_while(|s| is_near(s)).count();
    all.truncate(right);
    all
}
/// A step as scripts see it. Closing a path is the same in both letters.
fn object(vm: &mut Vm, (letter, n): &Step) -> Value {
    let many = shape::many(*letter).unwrap_or(0);
    let numbers = n.iter().take(many);
    let numbers = numbers.map(|&x| Value::num(f64::from(x as f32))).collect();
    let numbers: Value = vm.new_array(numbers).into();
    vm.root(numbers);
    let letter = if *letter == 'z' { 'Z' } else { *letter };
    let name = vm.new_str(&letter.to_string());
    vm.root(name);
    let one: Value = conv::dict(vm, &[("type", name), ("values", numbers)]).into();
    vm.root(one);
    one
}
/// The step that an object of a script says, `None` if there is no such one.
fn read(vm: &mut Vm, v: Value) -> Res<Option<Step>> {
    let missing = "A path segment needs a type and values.";
    let Some(name) = conv::member(vm, v, "type")? else {
        return Err(vm.type_error(missing));
    };
    let name = conv::text(vm, name)?.to_str().to_string();
    let Some(numbers) = conv::member(vm, v, "values")? else {
        return Err(vm.type_error(missing));
    };
    let mut n = [0.0f64; 7];
    let mut given = 0;
    conv::each(vm, numbers, |vm, x| {
        let x = vm.to_number(x)? as f32;
        if let Some(n) = n.get_mut(given) {
            // Nobody writes a zero with a sign.
            *n = f64::from(x) + 0.0;
        }
        given += 1;
        Ok(())
    })?;
    let mut letters = name.chars();
    let (Some(letter), None) = (letters.next(), letters.next()) else {
        return Ok(None);
    };
    let is_letter = letter.is_ascii_alphabetic();
    let is_flag = |x: f64| x == 0.0 || x == 1.0;
    let is_right = is_letter
        && shape::many(letter) == Some(given)
        && n.iter().all(|x| x.is_finite())
        && (!matches!(letter, 'A' | 'a') || (is_flag(n[3]) && is_flag(n[4])));
    Ok(is_right.then_some((letter, n)))
}
/// The attribute that says these steps, with numbers as short as they can be
/// without being others.
fn text(all: &[Step]) -> String {
    let mut out = String::new();
    for (letter, n) in all {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push(if *letter == 'z' { 'Z' } else { *letter });
        for x in n.iter().take(shape::many(*letter).unwrap_or(0)) {
            out.push(' ');
            out += &(*x as f32).to_string();
        }
    }
    out
}

/// Every step as moves, lines, curves and ends of a path alone, each from where
/// the path begins to count.
pub fn plain(all: &[Step]) -> Vec<Vec<Step>> {
    let (mut at, mut start): (P, P) = Default::default();
    // The last control point, for the curves that go on from it.
    let mut hinge: Option<(P, bool)> = None;
    let mut out = Vec::with_capacity(all.len());
    for (letter, n) in shape::absolute(all) {
        let p = |i: usize| (n[i], n[i + 1]);
        let mirrored = |cubic: bool| match hinge {
            Some((h, c)) if c == cubic => (2.0 * at.0 - h.0, 2.0 * at.1 - h.1),
            _ => at,
        };
        let one = |letter: char, to: P| (letter, [to.0, to.1, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let curve = |a: P, b: P, to: P| ('C', [a.0, a.1, b.0, b.1, to.0, to.1, 0.0]);
        let third = |a: P, b: P| (a.0 + (b.0 - a.0) * 2.0 / 3.0, a.1 + (b.1 - a.1) * 2.0 / 3.0);
        let mut next = None;
        let (to, steps) = match letter {
            'M' => {
                start = p(0);
                (start, vec![one('M', start)])
            }
            'L' => (p(0), vec![one('L', p(0))]),
            'H' => ((n[0], at.1), vec![one('L', (n[0], at.1))]),
            'V' => ((at.0, n[0]), vec![one('L', (at.0, n[0]))]),
            'C' => {
                next = Some((p(2), true));
                (p(4), vec![curve(p(0), p(2), p(4))])
            }
            'S' => {
                next = Some((p(0), true));
                (p(2), vec![curve(mirrored(true), p(0), p(2))])
            }
            'Q' | 'T' => {
                let is_short = letter == 'T';
                let a = if is_short { mirrored(false) } else { p(0) };
                let to = if is_short { p(0) } else { p(2) };
                next = Some((a, false));
                (to, vec![curve(third(at, a), third(to, a), to)])
            }
            'A' => {
                let to = p(5);
                let how = (n[3] != 0.0, n[4] != 0.0);
                let round = shape::round(at, (n[0], n[1]), n[2], how, to);
                let curves = round.map(|r| r.curves(to));
                let curves = curves.map(|all| all.into_iter().map(|[a, b, c]| curve(a, b, c)));
                (
                    to,
                    curves.map_or_else(|| vec![one('L', to)], Iterator::collect),
                )
            }
            _ => (start, vec![('Z', [0.0; 7])]),
        };
        (at, hinge) = (to, next);
        out.push(steps);
    }
    out
}
/// How long the path is up to the end of each step.
fn ends(all: &[Step]) -> Vec<f64> {
    let (mut at, mut start): (P, P) = Default::default();
    let mut long = 0.0;
    let mut out = Vec::with_capacity(all.len());
    for steps in plain(all) {
        for (letter, n) in steps {
            let mut line = Outline(vec![vec![at]]);
            match letter {
                'M' => {
                    at = (n[0], n[1]);
                    start = at;
                    continue;
                }
                'L' => {
                    at = (n[0], n[1]);
                    line.line(at);
                }
                'C' => {
                    let to = (n[4], n[5]);
                    line.curve(at, (n[0], n[1]), (n[2], n[3]), to);
                    at = to;
                }
                _ => {
                    at = start;
                    line.line(at);
                }
            }
            long += line.length();
        }
        out.push(long);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::tests::page;

    /// The segments a script gets, one after another.
    const SAY: &str =
        "const say=a=>a.map(s=>s.type+s.values.map(x=>+x.toFixed(2)).join()).join(' ');
        const path=d=>{const p=document.createElementNS('http://www.w3.org/2000/svg','path');
        if(d!=null)p.setAttribute('d',d);return p};";

    #[test]
    fn a_path_tells_its_steps_as_they_are_written_or_as_lines_and_curves() {
        let mut p = page("");
        let said = format!(
            "{SAY}[path('m10 20 5 5h-3z').getPathData(),path('M1 2L').getPathData(),
             path().getPathData(),path('m10 20 5 5h-3zl1 1').getPathData({{normalize:true}}),
             path('M0 0Q30 30 30 60t30 0').getPathData({{normalize:true}}),
             path('M0 0A0 5 0 0 1 9 9').getPathData({{normalize:true}})].map(say).join('|')"
        );
        assert_eq!(
            p.eval(&said).as_deref(),
            Ok("m10,20 l5,5 h-3 Z|M1,2||M10,20 L15,25 L12,25 Z L11,21|\
                M0,0 C20,20,30,40,30,60 C30,80,40,80,60,60|M0,0 L9,9")
        );
    }
    #[test]
    fn an_arc_is_told_as_curves_of_no_more_than_a_quarter_of_it() {
        let mut p = page("");
        let said = format!(
            "{SAY}[path('M6 10A10 10 10 0 0 15 10'),path('M0 0A10 10 0 1 0 20 0')]
             .map(p=>say(p.getPathData({{normalize:true}}))).join('|')"
        );
        assert_eq!(
            p.eval(&said).as_deref(),
            Ok("M6,10 C8.83,11.43,12.17,11.43,15,10|\
                M0,0 C0,5.52,4.48,10,10,10 C15.52,10,20,5.52,20,0")
        );
    }
    #[test]
    fn steps_from_a_script_are_written_up_to_the_first_that_is_wrong() {
        let mut p = page("");
        let said = format!(
            "{SAY}const set=a=>{{const p=path('M9 9');p.setPathData(a);return p.getAttribute('d')}};
             const M={{type:'M',values:[0.1,-0]}};
             [set([M,{{type:'l',values:['3',4]}},{{type:'z',values:[]}}]),
             set([M,{{type:'L',values:[1]}},M]),set([M,{{type:'A',values:[1,1,0,2,0,5,5]}}]),
             set([M,{{type:'L',values:[1e39,0]}}]),set([{{type:'L',values:[1,2]}},M]),set([])].join()"
        );
        assert_eq!(
            p.eval(&said).as_deref(),
            Ok("M 0.1 0 l 3 4 Z,M 0.1 0,M 0.1 0,M 0.1 0,,")
        );
        let said =
            "(()=>{const p=path('M9 9');try{p.setPathData([{type:'M',values:[0,0]},{type:'X'}])}
                    catch(e){return e.name+p.getAttribute('d')}})()";
        assert_eq!(p.eval(said).as_deref(), Ok("TypeErrorM9 9"));
    }
    #[test]
    fn a_path_knows_which_step_is_so_far_along() {
        let mut p = page("");
        let said = format!(
            "{SAY}const p=path('M0 0h100zM200 0L300 0');
             [-1,0,50,100,150,250,900].map(x=>say([p.getPathSegmentAtLength(x)])).join('|')
             +path().getPathSegmentAtLength(1)"
        );
        assert_eq!(
            p.eval(&said).as_deref(),
            Ok("M0,0|M0,0|h100|h100|Z|L300,0|L300,0null")
        );
    }
}
