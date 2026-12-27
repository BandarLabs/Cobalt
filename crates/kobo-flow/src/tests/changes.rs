use super::*;

/// What a page is made of: what each is in, by its number in this list, and
/// a text or how a box looks.
type Plan = Vec<(usize, Result<Style, String>)>;

fn make(plan: &Plan, view: [f32; 2]) -> (Page, Vec<Id>) {
    let mut p = Page::new(plan[0].1.clone().expect("a box"));
    let mut ids = vec![p.root];
    for (into, what) in &plan[1..] {
        let into = ids[*into];
        ids.push(match what {
            Ok(style) => p.add(into, style.clone()),
            Err(text) => p.text(into, text),
        });
    }
    p.flow.set_view(view);
    (p, ids)
}
/// Where a box is, or where the pieces are of what is in lines.
fn place(p: &mut Page, id: Id) -> Vec<[f32; 4]> {
    p.flow.lay_out();
    match p.flow.is_in_lines(id) {
        true => p.lines(id),
        false => vec![p.at(id)],
    }
}
fn dice(seed: u32) -> impl FnMut(u32) -> u32 {
    let mut state = seed.wrapping_mul(0x9E37_79B9) | 1;
    move |n| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state % n
    }
}
fn words(dice: &mut impl FnMut(u32) -> u32) -> String {
    let all = (0..dice(20)).map(|w| ["ab ", "cde ", "f "][w as usize % 3]);
    all.collect()
}
fn look(dice: &mut impl FnMut(u32) -> u32) -> Style {
    let mut s = block();
    s.display = [Display::Block, Display::Block, Display::Inline][dice(3) as usize];
    if s.display == Display::Block {
        match dice(6) {
            0 => s.columns = Some((Some(3), None)),
            1 => s.size[1] = Len::Px(dice(5) as f32 * 9.0),
            2 => s.size[0] = [Len::Px(30.0), Len::Part(0.5), Len::MinContent][dice(3) as usize],
            3 => s.position = Position::Relative,
            _ => {}
        }
        s.margin[0] = Len::Px(dice(3) as f32 * 4.0);
    }
    s
}

#[test]
fn a_page_with_columns_that_has_changed_is_the_same_as_one_made_anew() {
    for seed in 1..6000 {
        let mut dice = dice(seed);
        let many = 3 + dice(9) as usize;
        let mut plan: Plan = vec![(0, Ok(block()))];
        for _ in 0..many {
            let boxes: Vec<usize> = (0..plan.len()).filter(|i| plan[*i].1.is_ok()).collect();
            let into = boxes[dice(boxes.len() as u32) as usize];
            let what = match dice(3) {
                0 => Err(words(&mut dice)),
                _ => Ok(look(&mut dice)),
            };
            plan.push((into, what));
        }
        let mut view = [100.0, 100.0];
        let (mut old, ids) = make(&plan, view);
        old.flow.lay_out();
        for change in 0..4 {
            match dice(3) {
                0 => {
                    view = [[100.0, 60.0, 200.0][dice(3) as usize], 100.0];
                    old.flow.set_view(view);
                }
                _ => {
                    let i = 1 + dice(many as u32) as usize;
                    if plan[i].1.is_ok() {
                        let new = look(&mut dice);
                        old.flow.set_look(ids[i], Look::new(new.clone()));
                        plan[i].1 = Ok(new);
                    } else {
                        let new = words(&mut dice);
                        old.flow.set_kind(ids[i], Kind::Text(new.as_str().into()));
                        plan[i].1 = Err(new);
                    }
                }
            }
            let (mut new, others) = make(&plan, view);
            for (i, (a, b)) in ids.iter().zip(&others).enumerate() {
                let [was, is] = [place(&mut old, *a), place(&mut new, *b)];
                assert_eq!(was, is, "page {seed}, change {change}, {i} of {plan:#?}");
            }
        }
    }
}
