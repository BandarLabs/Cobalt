//! Pictures that move, one after another.
//!
//! Each is laid over what the ones before it have left, so they can only be had
//! in their order. All of them at once would take hundreds of times the memory
//! of one: here the picture as it is now is kept, and the next is made of it
//! when somebody asks.

use super::shrink::Shrink;
use super::Order;
use crate::scene::{Frames, Loose, Place};
use image_webp::{LoopCount, WebPDecoder};
use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

/// One has no more pixels than this, as it is there at its full size.
const MOST: usize = 8 << 20;
/// What says that it is shown for less than this was made for programs that
/// could not do that, and is shown for so long everywhere.
const TOO_SHORT: Duration = Duration::from_millis(10);
const INSTEAD: Duration = Duration::from_millis(100);

/// A file that is not copied for each time it begins again.
struct Whole(Arc<Vec<u8>>);
impl AsRef<[u8]> for Whole {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}
type Bytes = Cursor<Whole>;

enum Kind {
    Gif(Box<gif::Decoder<Bytes>>),
    Png(Box<png::Reader<Bytes>>),
    Webp(Box<WebPDecoder<Bytes>>),
}
/// What becomes of a picture before the next one is laid over it.
#[derive(Clone, Copy, PartialEq)]
enum After {
    Stays,
    Goes,
    /// What was there before it is there again.
    Before,
}
struct Moving {
    file: Arc<Vec<u8>>,
    order: Order,
    size: [usize; 2],
    kind: Kind,
    /// Four bytes for each pixel, as it is now.
    now: Vec<u8>,
    /// Where the last one was, and what becomes of it.
    last: Option<([usize; 4], After)>,
    before: Vec<u8>,
    /// What a file gives, before it is laid over the others.
    own: Vec<u8>,
    /// How many there were since it began, and how often it has begun.
    count: usize,
    rounds: u64,
}

/// The pictures of a file that has more than one.
pub fn frames(file: Arc<Vec<u8>>, need: [u32; 2], greys: bool) -> Option<Box<dyn Frames>> {
    let (kind, size) = open(&file)?;
    if size.contains(&0) || size[0].checked_mul(size[1])? > MOST {
        return None;
    }
    let order = Order {
        need: need.map(|n| n.max(1) as usize),
        greys,
        paper: false,
        room: super::ROOM,
        avif: 0,
    };
    Some(Box::new(Moving {
        file,
        order,
        size,
        kind,
        now: vec![0; size[0] * size[1] * 4],
        last: None,
        before: Vec::new(),
        own: Vec::new(),
        count: 0,
        rounds: 1,
    }))
}
/// A file from its beginning, if it has more than one picture.
fn open(file: &Arc<Vec<u8>>) -> Option<(Kind, [usize; 2])> {
    let bytes = || Cursor::new(Whole(file.clone()));
    if file.starts_with(b"GIF8") {
        let gif = |skips: bool| {
            let mut o = gif::DecodeOptions::new();
            o.set_color_output(gif::ColorOutput::Indexed);
            o.skip_frame_decoding(skips);
            let most = std::num::NonZeroU64::new(MOST as u64)?;
            o.set_memory_limit(gif::MemoryLimit::Bytes(most));
            o.read_info(bytes()).ok()
        };
        let mut looks = gif(true)?;
        (0..2).try_for_each(|_| looks.next_frame_info().ok()?.map(|_| ()))?;
        let d = gif(false)?;
        let size = [d.width(), d.height()].map(usize::from);
        return Some((Kind::Gif(Box::new(d)), size));
    }
    if file.starts_with(crate::turn::PNG) {
        let mut d = png::Decoder::new(bytes());
        d.set_transformations(png::Transformations::normalize_to_color8());
        let d = d.read_info().ok()?;
        let info = d.info();
        // The picture before the first of those that move may not be one of
        // them. Then even a single one takes its place.
        let is_apart = info.frame_control.is_none();
        info.animation_control
            .filter(|a| a.num_frames > 1 || is_apart && a.num_frames == 1)?;
        let size = [info.width, info.height].map(|n| n as usize);
        return Some((Kind::Png(Box::new(d)), size));
    }
    if file.starts_with(b"RIFF") && file.get(8..12) == Some(b"WEBP") {
        let mut d = WebPDecoder::new(bytes()).ok()?;
        if !d.is_animated() || d.num_frames() < 2 {
            return None;
        }
        // What was behind the first one is not painted by anybody else either.
        _ = d.set_background_color([0; 4]);
        d.set_memory_limit(MOST * 4);
        let size = [d.dimensions().0, d.dimensions().1].map(|n| n as usize);
        return Some((Kind::Webp(Box::new(d)), size));
    }
    None
}

impl Moving {
    /// Makes the picture that is next. `None` after the last one, and where the
    /// file ends early.
    fn step(&mut self) -> Option<Duration> {
        if let Kind::Webp(d) = &mut self.kind {
            // This lays them over each other itself.
            let took = match d.has_alpha() {
                true => d.read_frame(&mut self.now).ok()?,
                false => {
                    self.own.resize(d.output_buffer_size()?, 0);
                    let took = d.read_frame(&mut self.own).ok()?;
                    let all = self.now.chunks_exact_mut(4).zip(self.own.chunks_exact(3));
                    all.for_each(|(to, p)| to.copy_from_slice(&[p[0], p[1], p[2], 255]));
                    took
                }
            };
            return Some(Duration::from_millis(took.into()));
        }
        self.clears();
        let wide = self.size[0];
        match &mut self.kind {
            Kind::Gif(d) => {
                let common = d.global_palette().map(<[u8]>::to_vec);
                let frame = d.read_next_frame().ok()??;
                let colors = frame.palette.as_ref().or(common.as_ref())?;
                let at = [frame.left, frame.top, frame.width, frame.height].map(usize::from);
                let after = match frame.dispose {
                    gif::DisposalMethod::Background => After::Goes,
                    gif::DisposalMethod::Previous => After::Before,
                    _ => After::Stays,
                };
                begin(&mut self.before, &self.now, after);
                self.last = Some((at, after));
                let rows = frame.buffer.chunks_exact(at[2].max(1));
                for (to, row) in places(&mut self.now, wide, at).zip(rows) {
                    for (to, &i) in to.chunks_exact_mut(4).zip(row) {
                        let from = usize::from(i) * 3;
                        let color = colors.get(from..from + 3);
                        if let Some(c) = color.filter(|_| frame.transparent != Some(i)) {
                            to.copy_from_slice(&[c[0], c[1], c[2], 255]);
                        }
                    }
                }
                Some(Duration::from_millis(u64::from(frame.delay) * 10))
            }
            Kind::Png(d) => {
                self.own.resize(d.output_buffer_size()?, 0);
                let mut is = d.next_frame(&mut self.own).ok()?;
                if d.info().frame_control.is_none() {
                    // That one is for programs that show only one.
                    is = d.next_frame(&mut self.own).ok()?;
                }
                let c = *d.info().frame_control.as_ref()?;
                let at = [c.x_offset, c.y_offset, c.width, c.height].map(|n| n as usize);
                let after = match c.dispose_op {
                    png::DisposeOp::None => After::Stays,
                    png::DisposeOp::Background => After::Goes,
                    // There is nothing before the first one.
                    png::DisposeOp::Previous if self.count == 0 => After::Goes,
                    png::DisposeOp::Previous => After::Before,
                };
                begin(&mut self.before, &self.now, after);
                self.last = Some((at, after));
                let each = is.color_type.samples();
                let is_over = c.blend_op == png::BlendOp::Over;
                let rows = self.own.chunks_exact(is.line_size.max(1));
                for (to, row) in places(&mut self.now, wide, at).zip(rows) {
                    for (to, p) in to.chunks_exact_mut(4).zip(row.chunks_exact(each)) {
                        let p = match each {
                            1 => [p[0], p[0], p[0], 255],
                            2 => [p[0], p[0], p[0], p[1]],
                            3 => [p[0], p[1], p[2], 255],
                            _ => [p[0], p[1], p[2], p[3]],
                        };
                        lay(to, p, is_over);
                    }
                }
                let of = match c.delay_den {
                    0 => 100,
                    d => u64::from(d),
                };
                Some(Duration::from_millis(u64::from(c.delay_num) * 1000 / of))
            }
            Kind::Webp(_) => None,
        }
    }
    /// Takes away what the last one does not leave there.
    fn clears(&mut self) {
        match self.last.take() {
            Some((at, After::Goes)) => {
                places(&mut self.now, self.size[0], at).for_each(|row| row.fill(0));
            }
            Some((_, After::Before)) => self.now.copy_from_slice(&self.before),
            _ => {}
        }
    }
    /// From the first one once more, unless it has been there often enough.
    fn begins_again(&mut self) -> Option<()> {
        let most = match &self.kind {
            Kind::Gif(d) => match d.repeat() {
                gif::Repeat::Infinite => None,
                gif::Repeat::Finite(n) => Some(u64::from(n) + 1),
            },
            Kind::Png(d) => {
                let plays = d.info().animation_control?.num_plays;
                (plays > 0).then_some(plays.into())
            }
            Kind::Webp(d) => match d.loop_count() {
                LoopCount::Forever => None,
                LoopCount::Times(n) => Some(u64::from(n.get())),
            },
        };
        if self.count < 2 || most.is_some_and(|m| self.rounds >= m) {
            return None;
        }
        self.rounds += 1;
        self.count = 0;
        self.last = None;
        self.now.fill(0);
        self.kind = open(&self.file)?.0;
        Some(())
    }
}
impl Frames for Moving {
    fn next(&mut self) -> Option<(Loose, Duration)> {
        let stays = match self.step() {
            Some(d) => d,
            None => {
                self.begins_again()?;
                self.step()?
            }
        };
        self.count += 1;
        let mut out = Shrink::new(self.size, self.order)?;
        let rows = self.now.chunks_exact(self.size[0] * 4);
        rows.for_each(|row| out.row::<4>(row));
        let stays = match stays <= TOO_SHORT {
            true => INSTEAD,
            false => stays,
        };
        Some((out.finish()?, stays))
    }
    fn bytes(&self) -> usize {
        self.now.len() + self.before.capacity() + self.own.capacity()
    }
    fn place(&self) -> Place {
        (self.rounds, self.count)
    }
    fn go_to(&mut self, (rounds, count): Place) {
        self.rounds = rounds;
        while self.count + 1 < count && self.step().is_some() {
            self.count += 1;
        }
    }
}
fn begin(before: &mut Vec<u8>, now: &[u8], after: After) {
    if after == After::Before {
        before.clear();
        before.extend_from_slice(now);
    }
}
/// The rows of a part, as far as that is within the picture.
fn places(
    all: &mut [u8],
    wide: usize,
    [left, top, w, h]: [usize; 4],
) -> impl Iterator<Item = &mut [u8]> {
    let (from, to) = (left.min(wide) * 4, (left + w).min(wide) * 4);
    let rows = all.chunks_exact_mut(wide * 4).skip(top).take(h);
    rows.map(move |row| &mut row[from..to])
}
fn lay(to: &mut [u8], p: [u8; 4], is_over: bool) {
    let a = u32::from(p[3]);
    if !is_over || a == 255 {
        to.copy_from_slice(&p);
    } else if a > 0 {
        let behind = u32::from(to[3]) * (255 - a) / 255;
        let all = a + behind;
        for i in 0..3 {
            to[i] = ((u32::from(p[i]) * a + u32::from(to[i]) * behind + all / 2) / all) as u8;
        }
        to[3] = all as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    const COLORS: &[u8] = &[255, 0, 0, 0, 255, 0, 0, 0, 255, 9, 9, 9];
    /// Two pixels of a picture four wide and one high, from `left` on.
    fn part(
        left: u16,
        colors: [u8; 2],
        delay: u16,
        dispose: gif::DisposalMethod,
    ) -> gif::Frame<'static> {
        gif::Frame {
            left,
            width: 2,
            height: 1,
            delay,
            dispose,
            transparent: Some(3),
            buffer: Cow::Owned(colors.to_vec()),
            ..gif::Frame::default()
        }
    }
    fn file(all: &[gif::Frame<'static>], repeat: Option<gif::Repeat>) -> Arc<Vec<u8>> {
        let mut out = Vec::new();
        let mut e = gif::Encoder::new(&mut out, 4, 1, COLORS).unwrap();
        if let Some(r) = repeat {
            e.set_repeat(r).unwrap();
        }
        all.iter().for_each(|f| e.write_frame(f).unwrap());
        drop(e);
        Arc::new(out)
    }
    /// Which color each pixel has, or a point where one sees through.
    fn colors(i: &Loose) -> String {
        let all = i.rgba.chunks_exact(4).map(|p| match p {
            [_, _, _, 0] => '.',
            [255, 0, 0, _] => 'r',
            [0, 255, 0, _] => 'g',
            [0, 0, 255, _] => 'b',
            _ => '?',
        });
        all.collect()
    }
    fn seen(f: Arc<Vec<u8>>, count: usize) -> Vec<(String, u64)> {
        let mut all = frames(f, [4, 1], false).expect("it moves");
        let next = |_| all.next().map(|(i, d)| (colors(&i), d.as_millis() as u64));
        (0..count).map_while(next).collect()
    }
    fn said(all: &[(&str, u64)]) -> Vec<(String, u64)> {
        all.iter().map(|(s, d)| ((*s).into(), *d)).collect()
    }

    #[test]
    fn each_picture_is_laid_over_what_the_one_before_it_has_left() {
        use gif::DisposalMethod::{Background, Keep, Previous};
        let all = [
            part(0, [0, 0], 5, Keep),
            part(1, [1, 1], 7, Previous),
            part(2, [2, 3], 5, Background),
            part(0, [3, 1], 5, Keep),
        ];
        let is = seen(file(&all, Some(gif::Repeat::Infinite)), 5);
        let want = [
            ("rr..", 50),
            ("rgg.", 70),
            ("rrb.", 50),
            ("rg..", 50),
            ("rr..", 50),
        ];
        assert_eq!(is, said(&want));
    }
    #[test]
    fn one_that_says_nothing_about_it_is_shown_once_and_others_as_often_as_they_say() {
        let all = [0, 1].map(|c| part(0, [c, c], 0, gif::DisposalMethod::Keep));
        assert_eq!(
            seen(file(&all, None), 9),
            said(&[("rr..", 100), ("gg..", 100)])
        );
        assert_eq!(seen(file(&all, Some(gif::Repeat::Finite(2))), 9).len(), 6);
    }
    #[test]
    fn one_may_go_on_from_where_another_one_is() {
        let all = [0, 1, 2].map(|c| part(c, [c as u8; 2], 5, gif::DisposalMethod::Keep));
        let file = file(&all, Some(gif::Repeat::Finite(1)));
        let whole = seen(file.clone(), 9);
        assert_eq!(whole.len(), 6);
        let mut first = frames(file.clone(), [4, 1], false).unwrap();
        for i in 0..whole.len() {
            first.next().expect("another one");
            let mut other = frames(file.clone(), [4, 1], false).unwrap();
            other.go_to(first.place());
            let rest: Vec<_> = std::iter::from_fn(|| other.next())
                .map(|(i, d)| (colors(&i), d.as_millis() as u64))
                .collect();
            assert_eq!(rest, whole[i..], "from {i}");
        }
    }
    #[test]
    fn a_picture_that_stands_still_has_no_others() {
        let one = [part(0, [0, 0], 5, gif::DisposalMethod::Keep)];
        assert!(frames(file(&one, None), [4, 1], false).is_none());
        assert!(frames(Arc::new(b"GIF89a".to_vec()), [4, 1], false).is_none());
    }
    #[test]
    fn one_that_was_cut_off_shows_what_has_come_of_it() {
        let all = [0, 1, 2].map(|c| part(0, [c, c], 5, gif::DisposalMethod::Keep));
        let whole = file(&all, Some(gif::Repeat::Infinite));
        let cut = Arc::new(whole[..whole.len() - 12].to_vec());
        let is = seen(cut, 3);
        assert_eq!(is.len(), 3);
        assert_eq!((&is[0], &is[1].0[..]), (&is[2], "gg.."));
    }
    #[test]
    fn one_that_is_drawn_smaller_comes_as_large_as_it_is_drawn() {
        let all = [0, 1].map(|c| part(0, [c, c], 5, gif::DisposalMethod::Keep));
        let mut f = frames(file(&all, None), [2, 1], false).unwrap();
        let (i, _) = f.next().unwrap();
        assert_eq!((i.size, &colors(&i)[..]), ([2, 1], "r."));
    }
    #[test]
    fn the_pictures_of_a_png_are_mixed_with_those_below_if_they_say_so() {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, 4, 1);
        e.set_color(png::ColorType::Rgba);
        e.set_animated(3, 0).unwrap();
        e.set_frame_delay(1, 25).unwrap();
        let mut w = e.write_header().unwrap();
        w.write_image_data(&[255, 0, 0, 255].repeat(4)).unwrap();
        w.set_frame_dimension(2, 1).unwrap();
        w.set_frame_position(1, 0).unwrap();
        w.set_blend_op(png::BlendOp::Over).unwrap();
        w.set_dispose_op(png::DisposeOp::Background).unwrap();
        w.write_image_data(&[0, 0, 255, 255, 0, 0, 0, 0]).unwrap();
        w.set_blend_op(png::BlendOp::Source).unwrap();
        w.write_image_data(&[0, 255, 0, 255, 0, 0, 0, 0]).unwrap();
        w.finish().unwrap();
        let want = [("rrrr", 40), ("rbrr", 40), ("rg.r", 40), ("rrrr", 40)];
        assert_eq!(seen(Arc::new(out), 4), said(&want));
    }
    #[test]
    fn the_only_picture_that_moves_takes_the_place_of_one_that_does_not() {
        let png = |is_apart: bool| {
            let mut out = Vec::new();
            let mut e = png::Encoder::new(&mut out, 4, 1);
            e.set_color(png::ColorType::Rgba);
            e.set_animated(1, 0).unwrap();
            e.set_sep_def_img(is_apart).unwrap();
            let mut w = e.write_header().unwrap();
            w.write_image_data(&[255, 0, 0, 255].repeat(4)).unwrap();
            if is_apart {
                w.write_image_data(&[0, 255, 0, 255].repeat(4)).unwrap();
            }
            w.finish().unwrap();
            Arc::new(out)
        };
        let is = seen(png(true), 3);
        assert_eq!(is.len(), 1, "it is shown once and stays");
        assert_eq!(is[0].0, "gggg");
        assert!(frames(png(false), [4, 1], false).is_none());
    }
    #[test]
    fn a_webp_that_moves_has_more_than_its_first_picture() {
        let f = Arc::new(include_bytes!("samples/moves.webp").to_vec());
        let mut all = frames(f, [64, 64], false).expect("it moves");
        let (a, _) = all.next().unwrap();
        let (b, stays) = all.next().unwrap();
        assert!(a.size == b.size && a.rgba != b.rgba && stays > TOO_SHORT);
    }
}
