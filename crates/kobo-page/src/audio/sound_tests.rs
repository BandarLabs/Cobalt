//! The part that makes sound, without any script.

use super::block::{Block, Fit};
use super::convolve::Convolver;
use super::delay::Delay;
use super::filter::{Biquad, Pass};
use super::graph::{Graph, Kind, Mode, NoScripts, Notice, Place, To, DESTINATION, MOST_NODES};
use super::pan::Panner;
use super::param::{Param, Spec, What};
use super::source::{Player, Sound};
use super::wave;
use std::rc::Rc;

const BLOCK: usize = 128;
const RATE: f64 = 48_000.0;

fn knob(default: f32) -> Param {
    let spec = Spec {
        name: "it",
        default,
        min: f32::MIN,
        max: f32::MAX,
        fine: true,
        fixed: false,
    };
    Param::new(spec, BLOCK)
}
fn graph() -> Graph {
    Graph::new(RATE, BLOCK, 1, (0..9).map(|_| knob(0.0)).collect())
}
fn wire(g: &mut Graph, from: u32, node: u32) {
    let place = Place::Input(0);
    assert!(g.link(
        from,
        To {
            out: 0,
            node,
            place
        }
    ));
}
fn render(g: &mut Graph, blocks: usize) -> Vec<f32> {
    let mut out = Vec::new();
    for _ in 0..blocks {
        g.render(&mut NoScripts);
        out.extend_from_slice(g.heard().map_or(&[][..], |b| b.channel(0)));
    }
    out
}
fn constant(g: &mut Graph, v: f32) -> u32 {
    let id = g.add(Kind::Constant, 0, 1, vec![knob(v)]).unwrap();
    g.node_mut(id).unwrap().span.start = Some(0.0);
    id
}
fn sound(all: &[f32]) -> Sound {
    Sound {
        rate: RATE,
        channels: vec![Rc::from(all)],
    }
}
fn player(g: &mut Graph, s: Sound) -> u32 {
    let mut p = Player::default();
    p.sound = Some(Rc::new(s));
    let id = g.add(Kind::Buffer(Box::new(p)), 0, 1, vec![knob(1.0), knob(0.0)]);
    let id = id.unwrap();
    g.node_mut(id).unwrap().span.start = Some(0.0);
    id
}

#[test]
fn a_chain_of_nodes_is_done_in_order_however_it_was_built() {
    let mut g = graph();
    let last = g.add(Kind::Gain, 1, 1, vec![knob(2.0)]).unwrap();
    let first = g.add(Kind::Gain, 1, 1, vec![knob(3.0)]).unwrap();
    let c = constant(&mut g, 1.0);
    wire(&mut g, last, DESTINATION);
    wire(&mut g, first, last);
    wire(&mut g, c, first);
    assert_eq!(render(&mut g, 1), vec![6.0; BLOCK]);
}
#[test]
fn a_very_long_chain_needs_no_stack() {
    let mut g = graph();
    let c = constant(&mut g, 1.0);
    let mut last = c;
    while g.len() < MOST_NODES {
        let id = g.add(Kind::Gain, 1, 1, vec![knob(1.0)]).unwrap();
        wire(&mut g, last, id);
        last = id;
    }
    assert!(g.add(Kind::Gain, 1, 1, vec![knob(1.0)]).is_none());
    wire(&mut g, last, DESTINATION);
    assert_eq!(render(&mut g, 1), vec![1.0; BLOCK]);
}
#[test]
fn nodes_that_hear_themselves_are_silent_without_a_delay_and_echo_with_one() {
    let mut g = graph();
    let p = player(&mut g, sound(&[1.0]));
    let half = g.add(Kind::Gain, 1, 1, vec![knob(0.5)]).unwrap();
    wire(&mut g, p, half);
    wire(&mut g, half, half);
    wire(&mut g, half, DESTINATION);
    assert_eq!(render(&mut g, 2), vec![0.0; BLOCK * 2]);

    let mut g = graph();
    let p = player(&mut g, sound(&[1.0]));
    let d = Kind::Delay(Box::new(Delay::new(1.0, BLOCK)));
    let d = g.add(d, 1, 1, vec![knob(200.0 / 48_000.0)]).unwrap();
    let half = g.add(Kind::Gain, 1, 1, vec![knob(0.5)]).unwrap();
    wire(&mut g, p, d);
    wire(&mut g, d, half);
    wire(&mut g, half, d);
    wire(&mut g, d, DESTINATION);
    let out = render(&mut g, 8);
    for (i, v) in out.iter().enumerate() {
        let want = match i {
            200 => 1.0,
            400 => 0.5,
            600 => 0.25,
            800 => 0.125,
            1000 => 0.0625,
            _ => 0.0,
        };
        assert!((v - want).abs() < 1e-4, "{i}: {v}");
    }
}
#[test]
fn an_echo_ends_and_then_nothing_is_done_any_more() {
    let mut g = graph();
    let p = player(&mut g, sound(&[1.0, 1.0]));
    let d = Kind::Delay(Box::new(Delay::new(0.01, BLOCK)));
    let d = g.add(d, 1, 1, vec![knob(0.01)]).unwrap();
    wire(&mut g, p, d);
    wire(&mut g, d, DESTINATION);
    assert!(g.is_awake());
    let out = render(&mut g, 20);
    assert_eq!(out.iter().filter(|v| **v == 1.0).count(), 2);
    assert_eq!(out[480], 1.0);
    assert_eq!(g.notices, [Notice::Ended(p)]);
    assert!(!g.is_awake());
}
#[test]
fn a_source_tells_when_it_will_begin() {
    let mut g = graph();
    let c = constant(&mut g, 1.0);
    g.node_mut(c).unwrap().span.start = Some(1.0);
    assert!(!g.is_awake());
    assert_eq!(g.wakes(), Some(48_000));
}
#[test]
fn nodes_that_nobody_has_go_when_nothing_is_heard_of_them() {
    let mut g = graph();
    let p = player(&mut g, sound(&[1.0; 300]));
    let gain = g.add(Kind::Gain, 1, 1, vec![knob(1.0)]).unwrap();
    wire(&mut g, p, gain);
    wire(&mut g, gain, DESTINATION);
    for id in [p, gain] {
        g.node_mut(id).unwrap().held = false;
    }
    render(&mut g, 1);
    g.tidy();
    assert_eq!(g.len(), 4);
    render(&mut g, 3);
    g.tidy();
    assert_eq!(g.len(), 2);
    assert_eq!(render(&mut g, 1), vec![0.0; BLOCK]);
}
#[test]
fn a_parameter_can_be_moved_by_a_sound() {
    let mut g = graph();
    let (a, b) = (constant(&mut g, 0.5), constant(&mut g, 2.0));
    let gain = g.add(Kind::Gain, 1, 1, vec![knob(1.0)]).unwrap();
    wire(&mut g, b, gain);
    wire(&mut g, gain, DESTINATION);
    let place = Place::Param(0);
    g.link(
        a,
        To {
            out: 0,
            node: gain,
            place,
        },
    );
    assert_eq!(render(&mut g, 1), vec![3.0; BLOCK]);
    assert_eq!(g.unlink(a, |_| true), 1);
    assert_eq!(render(&mut g, 1), vec![2.0; BLOCK]);
}
#[test]
fn a_line_reaches_its_end_and_stays_there() {
    let mut p = knob(0.0);
    p.add(0.0, What::Set(0.0), 0, RATE).unwrap();
    p.add(BLOCK as f64 / RATE, What::Line(1.0), 0, RATE)
        .unwrap();
    p.render(0, RATE, None);
    for (i, v) in p.each().take(BLOCK).enumerate() {
        assert!((v - i as f32 / 128.0).abs() < 1e-6, "{i}: {v}");
    }
    p.render(128, RATE, None);
    assert_eq!(p.constant(), Some(1.0));
}
#[test]
fn a_room_answers_as_if_every_sample_had_been_added_one_by_one() {
    // Some noise that is the same every time.
    let mut seed = 1_u32;
    let mut noise = |n: usize| -> Vec<f32> {
        let next = |_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / 8_388_608.0 - 1.0
        };
        (0..n).map(next).collect()
    };
    let (room, x) = (noise(9_001), noise(BLOCK * 90));
    let mut c = Convolver::default();
    c.set(Some(&sound(&room)));
    let (mut from, mut out) = (Block::new(BLOCK), Block::new(BLOCK));
    let mut heard = Vec::new();
    for part in x.chunks_exact(BLOCK) {
        from.open(1);
        from.channel_mut(0).copy_from_slice(part);
        c.render(&from, Fit::Speakers, &mut out);
        heard.extend_from_slice(out.channel(0));
    }
    for i in (0..x.len()).step_by(97) {
        let all = room.iter().enumerate().take(i + 1);
        let want: f64 = all.map(|(k, h)| f64::from(*h) * f64::from(x[i - k])).sum();
        assert!((f64::from(heard[i]) - want).abs() < 2e-3, "{i}");
    }
}
#[test]
fn a_room_is_heard_after_its_source_and_then_no_more() {
    let mut c = Convolver::default();
    c.set(Some(&sound(&[1.0; 700])));
    let (mut from, mut out) = (Block::new(BLOCK), Block::new(BLOCK));
    from.begin(1);
    from.channel_mut(0)[0] = 1.0;
    c.render(&from, Fit::Speakers, &mut out);
    let mut sum: f32 = out.channel(0).iter().sum();
    from.rest();
    let mut blocks = 0;
    while c.rings() {
        c.render(&from, Fit::Speakers, &mut out);
        sum += out.channel(0).iter().sum::<f32>();
        blocks += 1;
    }
    assert!((sum - 700.0).abs() < 1e-2);
    assert!(blocks < 9);
}
#[test]
fn channels_are_mixed_as_loudspeakers_or_left_as_they_are() {
    let (mut two, mut six) = (Block::new(2), Block::new(2));
    two.open(2);
    two.channel_mut(0).copy_from_slice(&[1.0, 2.0]);
    two.channel_mut(1).copy_from_slice(&[3.0, 4.0]);
    six.be_silent(6);
    six.add(&two, Fit::Speakers);
    assert_eq!(six.channel(1), [3.0, 4.0]);
    assert_eq!(six.channel(2), [0.0, 0.0]);
    let mut one = Block::new(2);
    one.be_silent(1);
    one.add(&two, Fit::Speakers);
    assert_eq!(one.channel(0), [2.0, 3.0]);
    one.be_silent(1);
    one.add(&two, Fit::Discrete);
    assert_eq!(one.channel(0), [1.0, 2.0]);
}
#[test]
fn a_filter_lets_through_what_is_low_and_rings_until_it_is_silent() {
    let b = Biquad::new();
    let f = b.factors([1000.0, 0.0, 0.0, 0.0], RATE);
    assert!((f.answer(0.0).0 - 1.0).abs() < 1e-5);
    assert!(f.answer(0.5).0 < 0.01);
    assert!(f.answer(1.5).0.is_nan());
    let peak = super::filter::factors(Pass::Peak, 0.25, 1.0, 6.0);
    assert!((peak.answer(0.25).0 - 10.0_f32.powf(0.3)).abs() < 1e-4);
    let mut g = graph();
    let p = player(&mut g, sound(&[1.0]));
    let knobs = vec![knob(1000.0), knob(0.0), knob(1.0), knob(0.0)];
    let b = g.add(Kind::Biquad(Box::new(b)), 1, 1, knobs).unwrap();
    wire(&mut g, p, b);
    wire(&mut g, b, DESTINATION);
    let out = render(&mut g, 40);
    assert!((out.iter().sum::<f32>() - 1.0).abs() < 1e-3);
    assert!(!g.is_awake());
}
#[test]
fn a_tone_has_the_pitch_that_it_is_given() {
    let mut g = graph();
    let t = wave::Player::default();
    let id = g.add(Kind::Tone(Box::new(t)), 0, 1, vec![knob(480.0), knob(0.0)]);
    let id = id.unwrap();
    g.node_mut(id).unwrap().span.start = Some(0.0);
    wire(&mut g, id, DESTINATION);
    let out = render(&mut g, 4);
    for (i, v) in out.iter().enumerate() {
        let want = (i as f64 / 100.0 * std::f64::consts::TAU).sin() as f32;
        assert!((v - want).abs() < 1e-4, "{i}: {v} {want}");
    }
}
#[test]
fn an_input_has_the_channels_that_its_node_allows() {
    let mut g = graph();
    let mut s = sound(&[1.0; 400]);
    s.channels = vec![s.channels[0].clone(); 4];
    let p = player(&mut g, s);
    let gain = g.add(Kind::Gain, 1, 1, vec![knob(1.0)]).unwrap();
    wire(&mut g, p, gain);
    render(&mut g, 1);
    let count = |g: &Graph| g.node(gain).unwrap().inputs[0].block.count();
    assert_eq!(count(&g), 4);
    g.node_mut(gain).unwrap().mode = Mode::Clamped;
    render(&mut g, 1);
    assert_eq!(count(&g), 2);
    let n = g.node_mut(gain).unwrap();
    (n.mode, n.count) = (Mode::Explicit, 7);
    render(&mut g, 1);
    assert_eq!(count(&g), 7);
}
fn file(kind: u16, bits: u16, channels: u16, data: &[u8]) -> Vec<u8> {
    let mut b = b"RIFF\0\0\0\0WAVELIST\x03\0\0\0abc\0fmt \x10\0\0\0".to_vec();
    b.extend(kind.to_le_bytes());
    b.extend(channels.to_le_bytes());
    b.extend(8000_u32.to_le_bytes());
    b.extend([0; 6]);
    b.extend(bits.to_le_bytes());
    b.extend(b"data");
    b.extend((data.len() as u32).to_le_bytes());
    b.extend(data);
    b
}
#[test]
fn a_file_of_samples_is_read_in_every_width() {
    let read = |b: &[u8]| {
        let s = super::wav::read(b).unwrap();
        s.channels.iter().map(|c| c.to_vec()).collect::<Vec<_>>()
    };
    assert_eq!(read(&file(1, 8, 1, &[0, 128, 192])), [[-1.0, 0.0, 0.5]]);
    let two = read(&file(1, 16, 2, &[0, 0x40, 0, 0x80, 0, 0, 0, 0x20]));
    assert_eq!(two, [[0.5, 0.0], [-1.0, 0.25]]);
    assert_eq!(read(&file(1, 24, 1, &[0, 0, 0xc0])), [[-0.5]]);
    assert_eq!(read(&file(1, 32, 1, &[0, 0, 0, 0x40])), [[0.5]]);
    assert_eq!(read(&file(3, 32, 1, &0.3_f32.to_le_bytes())), [[0.3]]);
    assert_eq!(read(&file(3, 64, 1, &0.75_f64.to_le_bytes())), [[0.75]]);
}
#[test]
fn a_broken_file_is_no_sound_and_no_panic() {
    let whole = file(1, 16, 2, &[1; 64]);
    for n in 0..whole.len() {
        let _ = super::wav::read(&whole[..n]);
        for v in [0, 1, 255] {
            let mut b = whole.clone();
            b[n] = v;
            let _ = super::wav::read(&b);
        }
    }
    assert!(super::wav::read(b"RIFF").is_none());
}
#[test]
fn a_sound_keeps_its_pitch_at_another_rate() {
    let wave = |rate: f64, n: usize| -> Vec<f32> {
        let of = |i| (i as f64 / rate * 500.0 * std::f64::consts::TAU).sin() as f32;
        (0..n).map(of).collect()
    };
    for (from, to) in [(8000.0, 48_000.0), (48_000.0, 8000.0), (44_100.0, 48_000.0)] {
        let n = from as usize / 10;
        let s = Sound {
            rate: from,
            channels: vec![wave(from, n).into()],
        };
        let new = super::resample::whole(s, to);
        assert_eq!(new.len(), to as usize / 10);
        let want = wave(to, new.len());
        let middle = new.len() / 4..new.len() * 3 / 4;
        for i in middle {
            assert!((new.channels[0][i] - want[i]).abs() < 2e-3, "{from} {i}");
        }
        let mut s = super::resample::Stream::new(from, to, 1);
        let all = wave(from, n);
        let mut all = all.iter().copied();
        for i in 0..to as usize / 20 {
            let mut one = [0.0];
            s.add_frame(&mut one, |_| all.next().unwrap());
            // It is behind by the samples that it has to know beforehand.
            let at = (i as f64 / to - 2.0 / from) * 500.0;
            let want = (at * std::f64::consts::TAU).sin() as f32;
            assert!(at < 1.0 || (one[0] - want).abs() < 0.02, "{from} {i}");
        }
    }
}

fn start(g: &mut Graph, id: u32, set: impl Fn(&mut Player), step: f32) {
    let n = g.node_mut(id).unwrap();
    n.params[0] = knob(step);
    if let Kind::Buffer(p) = &mut n.kind {
        set(p);
    }
}
#[test]
fn a_loop_that_is_played_backwards_is_entered_from_behind() {
    let of = |first: f64, last: f64, start_at: f64| {
        let mut g = graph();
        let p = player(&mut g, sound(&[1.0, 2.0, 3.0, 4.0]));
        let set = |p: &mut Player| {
            (p.looped, p.offset) = (true, start_at / RATE);
            (p.loop_start, p.loop_end) = (first / RATE, last / RATE);
        };
        start(&mut g, p, set, -1.0);
        wire(&mut g, p, DESTINATION);
        render(&mut g, 1)[..8].to_vec()
    };
    assert_eq!(of(1.0, 3.0, 3.0), [4.0, 3.0, 2.0, 3.0, 2.0, 3.0, 2.0, 3.0]);
    // One that begins before the sound does begins with it.
    assert_eq!(of(-1.0, 2.0, 3.0), [4.0, 3.0, 2.0, 1.0, 2.0, 1.0, 2.0, 1.0]);
}
#[test]
fn a_ramp_goes_to_the_first_value_of_a_time_and_on_from_the_last() {
    let mut p = knob(0.0);
    let mut add = |frame: f64, what: What| assert!(p.add(frame / RATE, what, 0, RATE).is_ok());
    add(0.0, What::Set(0.0));
    add(64.0, What::Line(1.0));
    for v in 0..1000 {
        add(64.0, What::Set(v as f32));
    }
    add(64.0, What::Set(3.0));
    add(128.0, What::Line(4.0));
    p.render(0, RATE, None);
    let all = p.values();
    assert!((all[32] - 0.5).abs() < 1e-4 && (all[63] - 0.984).abs() < 1e-3);
    assert!((all[64] - 3.0).abs() < 1e-4 && (all[96] - 3.5).abs() < 1e-4);
    assert!(p.weigh() < 4000, "{}", p.weigh());
}
#[test]
fn a_room_hears_two_channels_apart_when_they_are_no_loudspeakers() {
    let of = |fit: Fit| {
        let mut c = Convolver::default();
        let mut room = vec![0.0; 300];
        (room[0], room[299]) = (1.0, 1.0);
        c.set(Some(&sound(&room)));
        let (mut from, mut out) = (Block::new(BLOCK), Block::new(BLOCK));
        from.begin(1);
        from.channel_mut(0)[0] = 1.0;
        c.render(&from, fit, &mut out);
        from.be_silent(2);
        c.render(&from, fit, &mut out);
        c.render(&from, fit, &mut out);
        [0, 1].map(|i| (out.channel(i)[299 - 256] * 100.0).round() / 100.0)
    };
    assert_eq!(of(Fit::Speakers), [1.0, 1.0]);
    assert_eq!(of(Fit::Discrete), [1.0, 0.0]);
}
#[test]
fn a_wave_keeps_the_last_of_its_partials() {
    let mut imag = vec![0.0; 100];
    imag[99] = 1.0;
    let w = wave::Wave::new(vec![0.0; 100], imag, false);
    let mut g = graph();
    let mut t = wave::Player::default();
    t.tone = wave::Tone::Wave(Rc::new(w));
    let id = g.add(Kind::Tone(Box::new(t)), 0, 1, vec![knob(10.0), knob(0.0)]);
    let id = id.unwrap();
    g.node_mut(id).unwrap().span.start = Some(0.0);
    wire(&mut g, id, DESTINATION);
    let loud = render(&mut g, 4)
        .iter()
        .fold(0.0_f32, |a, v| a.max(v.abs()));
    assert!((loud - 1.0).abs() < 0.01, "{loud}");
}

// ---- A head ----

/// What the left and the right ear hear of a click from a place.
fn ears(place: [f32; 3]) -> [Vec<f32>; 2] {
    let listener = [0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0].map(knob);
    let mut g = Graph::new(RATE, BLOCK, 2, Vec::from(listener));
    let p = player(&mut g, sound(&[1.0]));
    let head = Panner {
        by_head: true,
        ..Panner::default()
    };
    let params = [place[0], place[1], place[2], 1.0, 0.0, 0.0].map(knob);
    let id = g.add(Kind::Panner(head), 1, 1, Vec::from(params)).unwrap();
    wire(&mut g, p, id);
    wire(&mut g, id, DESTINATION);
    let mut all = [Vec::new(), Vec::new()];
    for _ in 0..4 {
        g.render(&mut NoScripts);
        for (i, a) in all.iter_mut().enumerate() {
            a.extend_from_slice(g.heard().unwrap().channel(i));
        }
    }
    assert!(!g.active, "nothing is done once the click is over");
    all
}
#[test]
fn a_sound_from_one_side_comes_to_that_ear_first_and_louder() {
    let [left, right] = ears([-1.0, 0.0, 0.0]);
    let first = |a: &[f32]| a.iter().position(|v| v.abs() > 0.01).unwrap();
    assert!(first(&right) > first(&left) + 20);
    let peak = |a: &[f32]| a.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    assert!(peak(&left) > peak(&right) * 2.0);
    let [l, r] = ears([1.0, 0.0, 0.0]);
    assert_eq!((l, r), (right, left), "both sides are alike");
}
#[test]
fn a_head_tells_above_from_below_and_before_from_behind() {
    let of = |p| ears(p)[0].clone();
    let front = of([0.0, 0.0, -1.0]);
    let differs = |other: Vec<f32>| {
        let all = front.iter().zip(&other).map(|(a, b)| (a - b).abs());
        all.fold(0.0, f32::max) > 0.05
    };
    assert!(differs(of([0.0, 1.0, 0.0])));
    assert!(differs(of([0.0, -0.7, -0.7])));
    assert!(differs(of([0.0, 0.0, 1.0])));
    // As loud as it came, all in all.
    assert!((front.iter().sum::<f32>() - 1.0).abs() < 0.01);
}
