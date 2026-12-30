//! Nodes that make, change and hear sound, and who is connected to whom.
//!
//! This knows nothing of scripts. A script's object has the number of its node,
//! and what a script does in the middle of a block is done by a [`Host`]. All
//! sound is made on the page's own thread, a block at a time, and a node that
//! nothing comes into and that makes nothing itself is passed over.

use super::analyse::Analyser;
use super::block::{Block, Fit, MOST_CHANNELS};
use super::compress::Compressor;
use super::convolve::Convolver;
use super::delay::Delay;
use super::feed::{Feed, Tap};
use super::filter::{Biquad, Iir};
use super::pan::{self, Panner};
use super::param::Param;
use super::shape::Shaper;
use super::source::{self, Span};
use super::wave;
use std::cell::RefCell;
use std::rc::Rc;

/// So many nodes a context may have, and so many connections between them.
pub const MOST_NODES: usize = 10_000;
pub const MOST_LINKS: usize = 60_000;
/// The nodes that every graph has.
pub const DESTINATION: u32 = 0;
pub const LISTENER: u32 = 1;

/// When a block is.
#[derive(Clone, Copy, Debug)]
pub struct At {
    pub frame: u64,
    pub rate: f64,
    pub frames: usize,
}

/// An output of a node.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Edge {
    pub node: u32,
    pub out: u16,
}
/// Where the sound of an output goes in another node.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    Input(u16),
    Param(u16),
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct To {
    pub out: u16,
    pub node: u32,
    pub place: Place,
}

/// How many channels an input has.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// As many as the connection with the most.
    Max,
    /// The same, but no more than the node says.
    Clamped,
    /// As many as the node says.
    Explicit,
}

pub struct Input {
    from: Vec<Edge>,
    pub block: Block,
}
pub enum Kind {
    Destination,
    Listener,
    Gain,
    Splitter,
    Merger,
    StereoPan,
    Panner(Panner),
    Constant,
    Tone(Box<wave::Player>),
    Buffer(Box<source::Player>),
    Biquad(Box<Biquad>),
    Iir(Box<Iir>),
    Delay(Box<Delay>),
    Convolver(Box<Convolver>),
    Compressor(Box<Compressor>),
    Shaper(Box<Shaper>),
    Analyser(Box<Analyser>),
    /// Hands its input to the page in large pieces.
    Script(Box<Pieces>),
    /// Whatever comes in goes to whoever hears its stream.
    Out(Rc<RefCell<Feed>>),
    Tap(Box<Tap>),
    /// A script makes every block.
    Worklet(Turner),
    /// Gives nothing.
    Mute,
}
pub struct Node {
    pub kind: Kind,
    pub inputs: Vec<Input>,
    pub outs: Vec<Block>,
    pub params: Vec<Param>,
    pub to: Vec<To>,
    pub span: Span,
    pub count: usize,
    pub mode: Mode,
    pub fit: Fit,
    /// A script can still get at it.
    pub held: bool,
}
/// What a graph knows of a processor that a script has written.
pub struct Turner {
    /// How many channels each output has, if the page has said so.
    pub counts: Option<Vec<usize>>,
    /// Its script is there.
    pub ready: bool,
    /// It has said that it goes on without any input.
    pub goes_on: bool,
}
/// Large pieces of sound on their way to a page and back.
pub struct Pieces {
    pub size: usize,
    /// What is being filled, and how far.
    input: Vec<Vec<f32>>,
    filled: usize,
    /// What is heard, and what is heard after that.
    now: Vec<Vec<f32>>,
    pub next: Vec<Vec<f32>>,
    outs: usize,
}
impl Pieces {
    pub fn new(size: usize, ins: usize, outs: usize) -> Pieces {
        Pieces {
            size,
            input: vec![vec![0.0; size]; ins],
            filled: 0,
            now: Vec::new(),
            next: Vec::new(),
            outs,
        }
    }
    pub fn outs(&self) -> usize {
        self.outs
    }
    /// The piece that is complete. Another one is begun with it.
    pub fn take(&mut self) -> Vec<Vec<f32>> {
        let new = vec![vec![0.0; self.size]; self.input.len()];
        std::mem::replace(&mut self.input, new)
    }
    /// True when a piece is complete.
    fn render(&mut self, from: Option<&Block>, out: Option<&mut Block>, frames: usize) -> bool {
        let at = self.filled..self.filled + frames;
        if let Some(from) = from {
            for (i, to) in self.input.iter_mut().enumerate() {
                let to = to.get_mut(at.clone()).unwrap_or(&mut []);
                match from.channel(i) {
                    [] => to.fill(0.0),
                    from => to.copy_from_slice(from),
                }
            }
        }
        if let Some(out) = out {
            if self.now.is_empty() {
                out.be_silent(self.outs);
            } else {
                out.begin(self.outs);
                for (to, now) in out.channels_mut().zip(&self.now) {
                    let now = now.get(at.clone()).unwrap_or(&[]);
                    to.iter_mut().zip(now).for_each(|(t, v)| *t = *v);
                }
            }
        }
        self.filled += frames;
        if self.filled < self.size {
            return false;
        }
        self.filled = 0;
        self.now = std::mem::take(&mut self.next);
        true
    }
}

/// Runs the scripts that make sound.
pub trait Host {
    /// Fills the outputs, which have their channels and are silent. Gives
    /// whether the processor goes on without any input.
    fn turn(
        &mut self,
        at: &At,
        node: u32,
        ins: &[Input],
        outs: &mut [Block],
        params: &[Param],
    ) -> bool;
}
/// For when no script may run: those nodes are silent then.
pub struct NoScripts;
impl Host for NoScripts {
    fn turn(&mut self, _: &At, _: u32, _: &[Input], _: &mut [Block], _: &[Param]) -> bool {
        true
    }
}

/// What the page is to be told after a block.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Notice {
    /// A source has come to its end.
    Ended(u32),
    /// A piece of input is there for a script.
    Piece(u32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Whole,
    /// A delay that hears itself gives first what it has.
    Read,
    Write,
    /// It would have to be ready before itself.
    Mute,
}
#[derive(Clone, Copy)]
struct Step {
    node: u32,
    part: Part,
}

pub struct Graph {
    nodes: Vec<Option<Box<Node>>>,
    free: Vec<u32>,
    order: Vec<Step>,
    /// The order is to be worked out again.
    stale: bool,
    pub frame: u64,
    pub rate: f64,
    /// The frames of a block.
    pub frames: usize,
    /// What is added to a parameter.
    scratch: Block,
    links: usize,
    pub notices: Vec<Notice>,
    /// Something was heard in the last block or worked on.
    pub active: bool,
    /// So many bytes more it may need for what is in the middle of it.
    pub room: usize,
    /// Roughly how many nanoseconds all blocks have taken, by what was done.
    pub work: u64,
    panners: usize,
}
impl Graph {
    /// One with a destination of so many channels.
    pub fn new(rate: f64, frames: usize, channels: usize, listener: Vec<Param>) -> Graph {
        let mut g = Graph {
            nodes: Vec::new(),
            free: Vec::new(),
            order: Vec::new(),
            stale: true,
            frame: 0,
            rate,
            frames,
            scratch: Block::new(frames),
            links: 0,
            notices: Vec::new(),
            active: false,
            room: usize::MAX,
            work: 0,
            panners: 0,
        };
        g.add(Kind::Destination, 1, 1, Vec::new());
        g.add(Kind::Listener, 0, 0, listener);
        if let Some(d) = g.node_mut(DESTINATION) {
            (d.count, d.mode) = (channels, Mode::Explicit);
        }
        g
    }
    pub fn at(&self) -> At {
        At {
            frame: self.frame,
            rate: self.rate,
            frames: self.frames,
        }
    }
    pub fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.get(id as usize)?.as_deref()
    }
    pub fn node_mut(&mut self, id: u32) -> Option<&mut Node> {
        self.nodes.get_mut(id as usize)?.as_deref_mut()
    }
    /// How many nodes there are.
    pub fn len(&self) -> usize {
        self.nodes.len() - self.free.len()
    }
    pub fn weigh(&self) -> usize {
        self.nodes.iter().flatten().map(|n| n.weigh()).sum()
    }
    /// The bytes of the samples that its sources play.
    pub fn weigh_sounds(&self) -> usize {
        let all = self.nodes.iter().flatten().map(|n| match &n.kind {
            Kind::Buffer(b) => b.sound.as_ref().map_or(0, |s| s.weigh()),
            _ => 0,
        });
        all.sum()
    }
    /// `None` when there are too many already.
    pub fn add(&mut self, kind: Kind, ins: usize, outs: usize, params: Vec<Param>) -> Option<u32> {
        if self.len() >= MOST_NODES {
            return None;
        }
        self.stale = true;
        self.panners += usize::from(matches!(kind, Kind::Panner(_)));
        let block = || Block::new(self.frames);
        let input = || Input {
            from: Vec::new(),
            block: block(),
        };
        let node = Box::new(Node {
            kind,
            inputs: (0..ins).map(|_| input()).collect(),
            outs: (0..outs).map(|_| block()).collect(),
            params,
            to: Vec::new(),
            span: Span::default(),
            count: 2,
            mode: Mode::Max,
            fit: Fit::Speakers,
            held: true,
        });
        Some(match self.free.pop() {
            Some(id) => {
                self.nodes[id as usize] = Some(node);
                id
            }
            None => {
                self.nodes.push(Some(node));
                self.nodes.len() as u32 - 1
            }
        })
    }
    /// Where a connection is written down on the side that hears it.
    fn heard_from(&mut self, node: u32, place: Place) -> Option<&mut Vec<Edge>> {
        let n = self.node_mut(node)?;
        match place {
            Place::Input(i) => n.inputs.get_mut(usize::from(i)).map(|i| &mut i.from),
            Place::Param(i) => n.params.get_mut(usize::from(i)).map(|p| &mut p.from),
        }
    }
    /// Connects an output. False when there are too many connections. One that
    /// is there already is not made again.
    pub fn link(&mut self, from: u32, to: To) -> bool {
        let edge = Edge {
            node: from,
            out: to.out,
        };
        let Some(n) = self.node_mut(from) else {
            return true;
        };
        if n.to.contains(&to) {
            return true;
        }
        if self.links >= MOST_LINKS {
            return false;
        }
        let Some(list) = self.heard_from(to.node, to.place) else {
            return true;
        };
        list.push(edge);
        if let Some(n) = self.node_mut(from) {
            n.to.push(to);
        }
        self.links += 1;
        self.stale = true;
        true
    }
    /// Takes out the connections of a node that this says yes to, and gives how
    /// many there were.
    pub fn unlink(&mut self, from: u32, is_one: impl Fn(&To) -> bool) -> usize {
        let Some(n) = self.node_mut(from) else {
            return 0;
        };
        let (gone, kept): (Vec<To>, Vec<To>) = n.to.iter().partition(|t| is_one(t));
        n.to = kept;
        for t in &gone {
            if let Some(list) = self.heard_from(t.node, t.place) {
                list.retain(|e| e.node != from || e.out != t.out);
            }
        }
        self.links = self.links.saturating_sub(gone.len());
        self.stale |= !gone.is_empty();
        gone.len()
    }
    /// Lets go of the nodes that no script has and that nothing is heard of any
    /// more.
    pub fn tidy(&mut self) {
        let at = self.at();
        let mut kept = vec![false; self.nodes.len()];
        let mut next: Vec<u32> = Vec::new();
        for (id, n) in self.nodes.iter().enumerate() {
            let Some(n) = n else { continue };
            let waits = n.span.start.is_some() && !n.span.over;
            if id < 2 || n.held || waits || n.sounds(&at) {
                kept[id] = true;
                next.push(id as u32);
            }
        }
        while let Some(id) = next.pop() {
            let Some(n) = self.node(id) else { continue };
            for t in &n.to {
                if !std::mem::replace(&mut kept[t.node as usize], true) {
                    next.push(t.node);
                }
            }
        }
        for (id, kept) in kept.iter().enumerate() {
            if *kept || self.nodes[id].is_none() {
                continue;
            }
            // Whatever it hears is let go as well, or its connection with it
            // would end at another node one day.
            let id = id as u32;
            self.unlink(id, |_| true);
            let heard: Vec<u32> = self.node(id).map_or(Vec::new(), |n| {
                let ins = n.inputs.iter().flat_map(|i| &i.from);
                let all = ins.chain(n.params.iter().flat_map(|p| &p.from));
                all.map(|e| e.node).collect()
            });
            for from in heard {
                self.unlink(from, |t| t.node == id);
            }
            if let Some(n) = self.nodes[id as usize].take() {
                self.panners -= usize::from(matches!(n.kind, Kind::Panner(_)));
            }
            self.free.push(id);
            self.stale = true;
        }
    }
    /// The first frame at which something begins that has not begun yet.
    /// `None` when nothing will.
    pub fn wakes(&self) -> Option<u64> {
        let all = self.nodes.iter().flatten();
        all.filter_map(|n| n.span.begins(self.rate)).min()
    }
    /// Whether anything is heard in the block that comes next, or worked on.
    pub fn is_awake(&self) -> bool {
        let at = self.at();
        self.nodes.iter().flatten().any(|n| n.sounds(&at))
    }

    /// Makes one block. What is heard is in the input of the destination.
    pub fn render(&mut self, host: &mut dyn Host) {
        if std::mem::take(&mut self.stale) {
            self.sort();
        }
        self.active = false;
        let at = self.at();
        for i in 0..self.order.len() {
            let step = self.order[i];
            self.step(step, &at, host);
        }
        self.frame += self.frames as u64;
    }
    /// The block that was made last.
    pub fn heard(&self) -> Option<&Block> {
        self.node(DESTINATION)?.inputs.first().map(|i| &i.block)
    }
    fn step(&mut self, s: Step, at: &At, host: &mut dyn Host) {
        let id = s.node as usize;
        if s.part != Part::Read && s.part != Part::Mute {
            let ins = self.node(s.node).map_or(0, |n| n.inputs.len());
            for i in 0..ins {
                self.gather(id, i);
            }
        }
        let panners = self.panners > 0;
        let Some(node) = self.node_mut(s.node) else {
            return;
        };
        let is_listener = panners && s.node == LISTENER;
        let fed = node.inputs.iter().any(|i| i.block.active);
        let on = s.part != Part::Mute && (fed || node.sounds(at) || s.part == Part::Read);
        if !on && !is_listener {
            node.outs.iter_mut().for_each(Block::rest);
            return;
        }
        let params = node.params.len();
        if s.part != Part::Write {
            for i in 0..params {
                self.tune(id, i, at);
            }
        }
        let room = self.room;
        let Some(mut node) = self.nodes[id].take() else {
            return;
        };
        let listener = self.node(LISTENER).map_or(&[][..], |l| &l.params);
        let was_over = node.span.over;
        let before = node.blocks();
        let (awake, work) = match room > 0 {
            true => node.run(s, at, listener, room, host),
            false => {
                // There is no memory for more, and it is silent.
                node.outs.iter_mut().for_each(Block::rest);
                (false, 0)
            }
        };
        let more = node.blocks().saturating_sub(before);
        self.room = self.room.saturating_sub(more);
        if node.span.over && !was_over {
            self.notices.push(Notice::Ended(s.node));
        }
        if let Kind::Script(p) = &node.kind {
            if p.filled == 0 {
                self.notices.push(Notice::Piece(s.node));
            }
        }
        self.nodes[id] = Some(node);
        self.active |= awake;
        self.work += work * at.frames as u64;
    }
    /// Adds up what comes into an input.
    fn gather(&mut self, id: usize, i: usize) {
        let Some(node) = self.nodes[id].as_deref_mut() else {
            return;
        };
        let (count, mode, fit) = (node.count, node.mode, node.fit);
        let Some(input) = node.inputs.get_mut(i) else {
            return;
        };
        let mut block = std::mem::take(&mut input.block);
        let from = std::mem::take(&mut input.from);
        let sound = |e: &Edge| self.node(e.node)?.outs.get(usize::from(e.out));
        let most = from.iter().filter_map(sound).map(Block::count).max();
        let most = most.unwrap_or(1);
        block.be_silent(match mode {
            Mode::Max => most,
            Mode::Clamped => most.min(count),
            Mode::Explicit => count,
        });
        block.active = false;
        for b in from.iter().filter_map(sound) {
            block.add(b, fit);
        }
        if let Some(input) = self.nodes[id].as_deref_mut().map(|n| &mut n.inputs[i]) {
            (input.block, input.from) = (block, from);
        }
    }
    /// Works out the values of a parameter.
    fn tune(&mut self, id: usize, i: usize, at: &At) {
        let Some(p) = self.nodes[id].as_deref_mut().map(|n| &mut n.params[i]) else {
            return;
        };
        if p.from.is_empty() {
            return p.render(at.frame, at.rate, None);
        }
        let from = std::mem::take(&mut p.from);
        let mut sum = std::mem::take(&mut self.scratch);
        sum.rest();
        for e in &from {
            if let Some(b) = self
                .node(e.node)
                .and_then(|n| n.outs.get(usize::from(e.out)))
            {
                sum.add(b, Fit::Speakers);
            }
        }
        if let Some(p) = self.nodes[id].as_deref_mut().map(|n| &mut n.params[i]) {
            p.render(at.frame, at.rate, Some(&sum));
            p.from = from;
        }
        self.scratch = sum;
    }

    // ---- In which order ----

    /// Every node comes after those it hears. Where that is not possible, as
    /// they hear each other, a delay among them is taken apart: what it gives
    /// was there before. Without one they are silent.
    fn sort(&mut self) {
        let n = self.nodes.len();
        for d in self.nodes.iter_mut().flatten() {
            if let Kind::Delay(d) = &mut d.kind {
                d.looped = false;
            }
        }
        let groups = rings(n, |v, out| self.needs(v as u32, true, true, out));
        let mut has_rings = false;
        for g in groups.iter().filter(|g| g.is_ring) {
            for &v in &g.all {
                if let Some(Kind::Delay(d)) = self.node_mut(v as u32).map(|n| &mut n.kind) {
                    d.looped = true;
                }
            }
            has_rings = true;
        }
        let groups = if has_rings {
            // What a delay takes in is a thing of its own behind the others.
            rings(n * 2, |v, out| {
                let id = (v % n) as u32;
                let looped = self.node(id).is_some_and(Node::is_looped);
                match (looped, v >= n) {
                    (false, false) => self.needs(id, true, true, out),
                    (true, false) => self.needs(id, false, true, out),
                    (true, true) => {
                        self.needs(id, true, false, out);
                        out.push(id);
                    }
                    (false, true) => {}
                }
            })
        } else {
            groups
        };
        self.order.clear();
        for g in &groups {
            for &v in &g.all {
                let id = v % n;
                let Some(node) = self.nodes[id].as_deref() else {
                    continue;
                };
                let part = match (g.is_ring, node.is_looped(), v >= n) {
                    (false, false, true) => continue,
                    (true, ..) => Part::Mute,
                    (_, false, _) => Part::Whole,
                    (_, true, false) => Part::Read,
                    (_, true, true) => Part::Write,
                };
                self.order.push(Step {
                    node: id as u32,
                    part,
                });
            }
        }
    }
    /// The nodes that have to be ready before this one.
    fn needs(&self, id: u32, inputs: bool, params: bool, out: &mut Vec<u32>) {
        let Some(n) = self.node(id) else { return };
        if inputs {
            let all = n.inputs.iter().flat_map(|i| &i.from);
            out.extend(all.map(|e| e.node));
        }
        if params {
            let all = n.params.iter().flat_map(|p| &p.from);
            out.extend(all.map(|e| e.node));
        }
        if matches!(n.kind, Kind::Panner(_)) {
            out.push(LISTENER);
        }
    }
}
impl Node {
    fn is_looped(&self) -> bool {
        matches!(&self.kind, Kind::Delay(d) if d.looped)
    }
    /// The bytes of what goes in and out and of what it still has to give.
    fn blocks(&self) -> usize {
        let blocks = self.inputs.iter().map(|i| &i.block).chain(&self.outs);
        let own = match &self.kind {
            Kind::Delay(d) => d.weigh(),
            Kind::Compressor(c) => c.weigh(),
            Kind::Convolver(c) => c.weigh(),
            Kind::Panner(p) => p.head.as_ref().map_or(0, |h| h.weigh()),
            _ => 0,
        };
        own + blocks.map(Block::weigh).sum::<usize>()
    }
    fn weigh(&self) -> usize {
        let own = match &self.kind {
            Kind::Analyser(a) => a.weigh(),
            Kind::Script(p) => p.size * 4 * (p.input.len() + p.outs * 2),
            Kind::Out(f) => f.borrow().weigh(),
            _ => 0,
        };
        let params: usize = self.params.iter().map(Param::weigh).sum();
        400 + own + params + self.blocks()
    }
    /// Whether it does something in a block though nothing comes into it.
    fn sounds(&self, at: &At) -> bool {
        match &self.kind {
            Kind::Buffer(b) if b.sound.is_none() => self.span.begins(at.rate).is_some(),
            Kind::Constant | Kind::Tone(_) | Kind::Buffer(_) => self
                .span
                .begins(at.rate)
                .is_some_and(|f| f < at.frame + at.frames as u64),
            Kind::Biquad(b) => b.rings(),
            Kind::Iir(i) => i.rings(),
            Kind::Delay(d) => d.holds(),
            Kind::Convolver(c) => c.rings(),
            Kind::Panner(p) => p.rings(),
            Kind::Compressor(c) => c.rings(),
            Kind::Shaper(s) => s.rings(),
            Kind::Analyser(a) => a.rings(),
            Kind::Script(_) => !self.to.is_empty() || self.is_fed(),
            Kind::Tap(t) => t.is_fed(),
            Kind::Worklet(w) => w.ready && w.goes_on,
            _ => false,
        }
    }
    /// Whether something may still happen to it that its object is told of.
    pub fn may_act(&self) -> bool {
        match &self.kind {
            Kind::Constant | Kind::Tone(_) | Kind::Buffer(_) => {
                self.span.start.is_some() && !self.span.over
            }
            Kind::Script(_) => !self.to.is_empty() || self.is_fed(),
            Kind::Worklet(w) => w.goes_on || self.is_fed(),
            _ => false,
        }
    }
    fn is_fed(&self) -> bool {
        self.inputs.iter().any(|i| !i.from.is_empty())
    }
    /// Makes its part of a block. Gives whether it has done anything that counts
    /// as sound, and about how many nanoseconds a frame of it takes.
    fn run(
        &mut self,
        s: Step,
        at: &At,
        listener: &[Param],
        room: usize,
        host: &mut dyn Host,
    ) -> (bool, u64) {
        let Node {
            kind,
            inputs,
            outs,
            params,
            span,
            to,
            fit,
            ..
        } = self;
        let input = inputs.first().map(|i| &i.block);
        let count = input.map_or(1, Block::count) as u64;
        // Those with a single output and at most one input.
        let mut one = |run: &mut dyn FnMut(&Block, &mut Block)| {
            if let (Some(from), Some(out)) = (input, outs.first_mut()) {
                run(from, out);
            }
        };
        let work = match kind {
            Kind::Destination => {
                if !to.is_empty() {
                    one(&mut |from, out| out.copy_from(from));
                }
                0
            }
            Kind::Listener | Kind::Mute => 0,
            Kind::Out(feed) => {
                if let Some(from) = input {
                    feed.borrow_mut().add(from);
                }
                count
            }
            Kind::Tap(tap) => {
                if let Some(out) = outs.first_mut() {
                    tap.render(at, out);
                }
                8
            }
            Kind::Gain => {
                one(&mut |from, out| louder(from, params, out));
                count
            }
            Kind::Splitter => {
                let from = input;
                for (i, out) in outs.iter_mut().enumerate() {
                    match from.map(|f| (f, f.channel(i))) {
                        Some((f, c)) if !f.silent && !c.is_empty() => {
                            out.open(1);
                            out.channel_mut(0).copy_from_slice(c);
                        }
                        Some(_) => out.be_silent(1),
                        None => out.rest(),
                    }
                }
                count
            }
            Kind::Merger => {
                if let Some(out) = outs.first_mut() {
                    if inputs.iter().all(|i| i.block.silent) {
                        out.be_silent(inputs.len());
                    } else {
                        out.begin(inputs.len());
                        for (to, i) in out.channels_mut().zip(inputs.iter()) {
                            to.copy_from_slice(i.block.channel(0));
                        }
                    }
                }
                inputs.len() as u64
            }
            Kind::StereoPan => {
                one(&mut |from, out| {
                    if let Some(p) = params.first() {
                        pan::stereo(from, p, out);
                    }
                });
                4
            }
            Kind::Panner(p) => {
                one(&mut |from, out| p.render(at, from, params, listener, out));
                if p.by_head {
                    150
                } else {
                    60
                }
            }
            Kind::Constant => {
                if let (Some(p), Some(out)) = (params.first(), outs.first_mut()) {
                    source::constant(at, span, p, out);
                }
                1
            }
            Kind::Tone(t) => {
                if let Some(out) = outs.first_mut() {
                    t.render(at, span, params, !to.is_empty(), out);
                }
                15
            }
            Kind::Buffer(b) => {
                if let Some(out) = outs.first_mut() {
                    b.render(at, span, params, out);
                    3 * out.count() as u64
                } else {
                    0
                }
            }
            Kind::Biquad(b) => {
                one(&mut |from, out| b.render(at, from, params, out));
                5 * count
            }
            Kind::Iir(f) => {
                one(&mut |from, out| f.render(from, out));
                30 * count
            }
            Kind::Delay(d) => {
                let fed = input.is_some_and(|i| i.active);
                if let Some(from) = input.filter(|_| s.part != Part::Read) {
                    d.write(at, from, *fit, room);
                }
                if let Some(out) = outs.first_mut().filter(|_| s.part != Part::Write) {
                    if let Some(time) = params.first() {
                        d.read(at, time, fed && !d.looped, out);
                    }
                }
                4 * count
            }
            Kind::Convolver(c) => {
                one(&mut |from, out| c.render(from, *fit, out));
                60 + c.weigh() as u64 / 40_000
            }
            Kind::Compressor(c) => {
                one(&mut |from, out| c.render(at, from, params, out));
                60
            }
            Kind::Shaper(c) => {
                one(&mut |from, out| c.render(from, out));
                (2 + 100 * c.doubled as u64) * count
            }
            Kind::Analyser(a) => {
                one(&mut |from, out| {
                    a.hear(from);
                    out.copy_from(from);
                });
                2 * count
            }
            Kind::Script(p) => {
                p.render(input, outs.first_mut(), at.frames);
                2 * count
            }
            Kind::Worklet(w) => {
                let single = inputs.len() == 1 && outs.len() == 1;
                for (i, out) in outs.iter_mut().enumerate() {
                    let given = w.counts.as_ref().and_then(|c| c.get(i)).copied();
                    let own = if single { count as usize } else { 1 };
                    out.be_silent(given.unwrap_or(own));
                }
                if w.ready {
                    w.goes_on = host.turn(at, s.node, inputs, outs, params);
                }
                100
            }
        };
        let is_source = matches!(kind, Kind::Constant | Kind::Tone(_) | Kind::Buffer(_));
        let counts = !matches!(kind, Kind::Destination | Kind::Listener | Kind::Mute);
        (counts && (!is_source || !span.over), work)
    }
}
fn louder(from: &Block, params: &[Param], out: &mut Block) {
    let Some(gain) = params.first() else {
        return;
    };
    let still = gain.constant();
    if from.silent || still == Some(0.0) {
        out.be_silent(from.count());
        return;
    }
    if still == Some(1.0) {
        return out.copy_from(from);
    }
    out.open(from.count());
    for (to, from) in out.channels_mut().zip(from.channels()) {
        let all = to.iter_mut().zip(from);
        match still {
            Some(g) => all.for_each(|(t, v)| *t = v * g),
            None => {
                let gains = gain.values();
                all.zip(gains).for_each(|((t, v), g)| *t = v * g);
            }
        }
    }
}

/// Things that all need each other, or one that does not.
struct Group {
    all: Vec<usize>,
    is_ring: bool,
}
/// Puts things in an order in which each comes after what it needs, with those
/// together that need each other. It goes from one to the next without calling
/// itself, however long the chain is.
fn rings(n: usize, needs: impl Fn(usize, &mut Vec<u32>)) -> Vec<Group> {
    const NEW: u32 = u32::MAX;
    let mut out = Vec::new();
    let mut number = vec![NEW; n];
    let mut lowest = vec![0_u32; n];
    let mut is_open = vec![false; n];
    let mut open: Vec<usize> = Vec::new();
    // What each needs, all in one list: where its part begins and ends.
    let mut all: Vec<u32> = Vec::new();
    let mut place = Vec::with_capacity(n + 1);
    for v in 0..n {
        place.push(all.len());
        needs(v, &mut all);
    }
    place.push(all.len());
    let mut count = 0;
    let mut path: Vec<(usize, usize)> = Vec::new();
    for start in 0..n {
        if number[start] != NEW {
            continue;
        }
        path.push((start, place[start]));
        while let Some(&mut (v, ref mut next)) = path.last_mut() {
            if number[v] == NEW {
                (number[v], lowest[v]) = (count, count);
                count += 1;
                open.push(v);
                is_open[v] = true;
            }
            if *next < place[v + 1] {
                let w = all[*next] as usize;
                *next += 1;
                if w >= n {
                    continue;
                }
                if number[w] == NEW {
                    path.push((w, place[w]));
                } else if is_open[w] {
                    lowest[v] = lowest[v].min(number[w]);
                }
                continue;
            }
            path.pop();
            if let Some(&(up, _)) = path.last() {
                lowest[up] = lowest[up].min(lowest[v]);
            }
            if lowest[v] != number[v] {
                continue;
            }
            let from = open.iter().rposition(|&x| x == v).unwrap_or(0);
            let group = open.split_off(from);
            group.iter().for_each(|&x| is_open[x] = false);
            let own = &all[place[v]..place[v + 1]];
            let is_ring = group.len() > 1 || own.contains(&(v as u32));
            out.push(Group {
                all: group,
                is_ring,
            });
        }
    }
    out
}

/// So many channels, if that is a number a node can have.
pub fn channels(n: u32) -> Option<usize> {
    let n = n as usize;
    (1..=MOST_CHANNELS).contains(&n).then_some(n)
}
