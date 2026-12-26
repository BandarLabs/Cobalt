//! Several frames of a stream at once, in small tasks that any thread takes as soon as what they
//! need is there: the threads never wait for each other while there is something to do. Reading the
//! symbols of a frame needs those of the frames it refers to, not their samples, and its samples
//! only need the rows of the others that its blocks point to.

use std::any::Any;
use std::sync::MutexGuard;

use super::*;

/// Most frames decoded at once.
const FRAMES: usize = 8;

/// The same for small frames, as long as they have at most this many pixels together: their symbols
/// are read one frame after the other, and too few of them leave threads without work.
const SMALL_FRAMES: usize = 16;
const SMALL_PIXELS: u64 = 1 << 23;

/// Most pixels of the frames decoded at once: each has its symbols in memory, and its samples.
const PIXELS: u64 = 1 << 26;

/// How many of `threads` are worth starting for an inter frame alone: the others would wait for its
/// tiles, and take the place of those that read them.
pub(super) fn threads(frame: &CodedFrame<'_>, threads: usize) -> usize {
    let fh = &frame.header;
    let area = (fh.frame_width as usize).saturating_mul(fh.frame_height as usize);
    // Fuzzers only make small pictures.
    let small = 1 + (area >> if cfg!(fuzzing) { 8 } else { 16 });
    threads
        .min((frame.tiles.len() + (area >> 19)).max(4))
        .min(small)
}

/// The picture of a frame, if it is shown.
type Decoded = Result<Option<NativePicture>, Error>;

/// Part of the decoding of a frame. The numbers are those of its rows of superblocks.
#[derive(Clone, Copy)]
enum Task {
    /// Everything before its tiles.
    Begin,
    /// Makes rows of the motion field, so that no tile has to as it is read.
    Project(usize),
    /// Reads a row of a tile.
    Read { tile: usize, row: usize },
    /// Makes the changes to a row that need no other one.
    Moves(usize),
    /// Makes the others.
    Paint(usize),
    /// Deblocks inside of a row.
    Deblock(usize),
    /// Filters what is left of a row, once those around it are deblocked, but for loop restoration.
    Finish(usize),
    /// Restores a row, and the last lines of the one before.
    Restore(usize),
    /// Filters the whole frame.
    Whole,
    /// Gives the frame, whose rows are all there.
    Show,
}

/// What a task did, but for what the frame keeps.
enum Outcome {
    Done,
    /// How the frame is filtered.
    Begun(Filters),
    /// Rows of luma that the row needs of each reference frame.
    Read([u32; 8]),
    /// The row had nothing but the moves.
    Painted,
    /// The frame is decoded.
    Decoded(Option<NativePicture>),
}

/// How the samples of a frame are filtered.
#[derive(Clone, Copy, PartialEq)]
enum Filters {
    /// All at once.
    Whole,
    /// Row by row, without loop restoration or with it.
    Rows,
    Restored,
}

/// How far a row of superblocks is.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Stage {
    Unread,
    Moved,
    Painted,
    Deblocked,
    Finished,
}

struct Row {
    /// Tiles that have not read it yet.
    unread: usize,
    needs: [u32; 8],
    stage: Stage,
    busy: bool,
}

/// The rows of a tile that are not read yet.
struct Unread {
    rows: Range<usize>,
    busy: bool,
}

/// How far a frame is.
struct Progress {
    /// The task that is alone in its frame, `Begin`, `Whole` or `Show`, runs or has run.
    alone: bool,
    begun: bool,
    /// Rows of the motion field that `Task::Project` has made or makes.
    projected: usize,
    tiles: Vec<Unread>,
    /// The tiles that nothing is read of, the one to read first at the end, and the others that are
    /// not over. Looking for a task goes through these alone: there may be thousands of tiles.
    closed: Vec<usize>,
    open: Vec<usize>,
    rows: Vec<Row>,
    /// Known from `Task::Begin`.
    filters: Option<Filters>,
    /// Rows from the top that `Task::Finish` has done, and `Task::Restore`, which may run.
    finished: usize,
    restored: usize,
    restoring: bool,
}

/// A frame being decoded, whatever its type of sample.
trait Work: Send + Sync {
    /// The next task that other frames wait for to read their symbols, if its needs are there.
    fn urgent(&self, progress: &Progress) -> Option<Task>;
    /// The next task whose needs are there, but for those.
    fn next(&self, progress: &Progress) -> Option<Task>;
    /// The task that reads the next row of `tile`, if its needs are there.
    fn read_next(&self, progress: &Progress, tile: usize) -> Option<Task>;
    /// Runs a task. `tools` is the memory of the thread.
    fn run(&self, task: Task, tools: &mut Option<Box<dyn Any>>) -> Result<Outcome, Error>;
}

struct Flight<'a> {
    work: Option<Arc<dyn Work + 'a>>,
    progress: Progress,
    current: Option<Arc<RefFrame>>,
    decoded: Option<Decoded>,
}

/// What the threads agree on.
struct State<'a> {
    /// The frames being decoded, and those decoded before their turn.
    flights: VecDeque<Flight<'a>>,
    /// Frames before the first of them.
    given: usize,
    /// The references of the frame after them.
    references: References,
    /// Threads that wait.
    idle: usize,
    stop: bool,
    /// How many of the first frames have their urgent tasks done before any other task: each keeps
    /// its symbols in memory until it is painted.
    hurried: usize,
}

struct Shared<'a> {
    frames: &'a [CodedFrame<'a>],
    state: Mutex<State<'a>>,
    /// There may be a task.
    changed: Condvar,
    /// The first frame may be decoded.
    decoded: Condvar,
    /// Most frames at once.
    ahead: usize,
    /// Threads for a task that is alone.
    spare: usize,
    max_pixels: u64,
}

impl Decoder {
    /// Decodes `frames`, the next ones of the stream in order, and calls `done` after each with what
    /// [`decode_native`] would return: its picture, if it is shown. With several threads, up to 8
    /// frames, or 16 small ones, are decoded at once, which is faster and takes more memory: the
    /// more frames in a call, the better. An error is one of those of the first frame that `done` was not called for, and
    /// leaves the decoder as [`decode_native`] would.
    ///
    /// [`decode_native`]: Decoder::decode_native
    pub fn decode_ahead(
        &mut self,
        frames: &[CodedFrame<'_>],
        mut done: impl FnMut(Option<NativePicture>),
    ) -> Result<(), Error> {
        let pixels = |f: &CodedFrame<'_>| {
            u64::from(f.header.upscaled_width) * u64::from(f.header.frame_height)
        };
        let largest = frames.iter().map(pixels).max().unwrap_or(0).max(1);
        let small = SMALL_FRAMES.min((SMALL_PIXELS / largest) as usize);
        let ahead = FRAMES.min((PIXELS / largest) as usize).max(small);
        let ahead = ahead.min(frames.len());
        if ahead < 2 || self.threads < 2 {
            for frame in frames {
                done(self.decode_native(frame)?);
            }
            return Ok(());
        }
        self.decode_on(self.threads, ahead, frames, done)
    }

    /// Decodes `frames` on `threads` threads, up to `ahead` of them at once.
    pub(super) fn decode_on(
        &mut self,
        threads: usize,
        ahead: usize,
        frames: &[CodedFrame<'_>],
        mut done: impl FnMut(Option<NativePicture>),
    ) -> Result<(), Error> {
        let alone = frames.len() == 1;
        let shared = Shared {
            frames,
            state: Mutex::new(State {
                flights: VecDeque::new(),
                given: 0,
                references: self.references.clone(),
                idle: 0,
                stop: false,
                hurried: threads.saturating_sub(1),
            }),
            changed: Condvar::new(),
            decoded: Condvar::new(),
            ahead,
            spare: if alone { threads } else { 1 },
            max_pixels: self.max_pixels(),
        };
        std::thread::scope(|scope| {
            // On an error, or a panic of `done`: the threads stop.
            let _stop = Stop(&shared);
            for _ in usize::from(alone)..threads {
                scope.spawn(|| shared.work());
            }
            if alone {
                shared.work();
            }
            for frame in frames {
                let (current, decoded) = shared.take();
                self.references.enter(frame);
                let picture = decoded?;
                if let Some(current) = current {
                    self.references.refresh(frame, &current);
                }
                done(picture);
            }
            Ok(())
        })
    }
}

/// Stops the threads when dropped.
struct Stop<'a, 'b>(&'a Shared<'b>);

impl Drop for Stop<'_, '_> {
    fn drop(&mut self) {
        self.0.lock().stop = true;
        self.0.changed.notify_all();
        self.0.decoded.notify_all();
    }
}

impl<'a> Shared<'a> {
    fn lock(&self) -> MutexGuard<'_, State<'a>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The next frame, once it is decoded.
    fn take(&self) -> (Option<Arc<RefFrame>>, Decoded) {
        let mut state = self.lock();
        loop {
            let first = state.flights.front_mut();
            if let Some((decoded, current)) =
                first.and_then(|f| Some((f.decoded.take()?, f.current.take())))
            {
                state.flights.pop_front();
                state.given += 1;
                drop(state);
                // For the frame that can begin.
                self.changed.notify_one();
                return (current, decoded);
            }
            // A thread panicked: so will the scope.
            if state.stop {
                return (None, Err(MISSING));
            }
            let waited = self.decoded.wait(state);
            state = waited.unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Runs tasks until there are no more.
    fn work(&self) {
        let mut tools = None;
        let stop = Stop(self);
        let mut state = self.lock();
        // The tile read last, with its frame: its state is in the caches of this core.
        let mut last = None;
        while !state.stop {
            self.open(&mut state);
            let Some((at, task)) = state.go_on(last).or_else(|| state.next()) else {
                state.idle += 1;
                let waited = self.changed.wait(state);
                state = waited.unwrap_or_else(PoisonError::into_inner);
                state.idle -= 1;
                continue;
            };
            let num = state.given + at;
            last = match task {
                Task::Read { tile, .. } => Some((num, tile)),
                _ => None,
            };
            let flight = &mut state.flights[at];
            flight.progress.start(task);
            let work = flight.work.clone();
            if state.idle > 0 && state.next().is_some() {
                self.changed.notify_one();
            }
            drop(state);
            let outcome = work.map_or(Err(MISSING), |work| work.run(task, &mut tools));
            state = self.lock();
            // It is not there any more if it failed.
            let at = num.checked_sub(state.given);
            let Some(flight) = at.and_then(|at| state.flights.get_mut(at)) else {
                continue;
            };
            let decoded = match outcome {
                Ok(Outcome::Decoded(picture)) => Ok(picture),
                Ok(outcome) => {
                    flight.progress.end(task, &outcome);
                    continue;
                }
                Err(error) => Err(error),
            };
            flight.work = None;
            flight.decoded.get_or_insert(decoded);
            if self.frames.len() == 1 {
                state.stop = true;
                self.changed.notify_all();
            }
            if at == Some(0) {
                self.decoded.notify_one();
            }
        }
        drop(state);
        // Only a panic stops the others.
        std::mem::forget(stop);
    }

    /// Lets the next frames begin.
    fn open(&self, state: &mut State<'a>) {
        while state.flights.len() < self.ahead {
            let Some(frame) = self.frames.get(state.given + state.flights.len()) else {
                return;
            };
            state.references.enter(frame);
            let slots = state.references.slots.clone();
            let current = match frame.header.show_existing_frame {
                Some(idx) => state.references.existing(idx),
                None => {
                    let sb_log2 = 6 + u32::from(frame.sequence.use_128x128_superblock);
                    Ok(Arc::new(RefFrame::new(frame, sb_log2)))
                }
            };
            state.flights.push_back(match current {
                Ok(current) => {
                    state.references.refresh(frame, &current);
                    let out = Arc::clone(&current);
                    let work: Arc<dyn Work + 'a> = if frame.sequence.color.bit_depth == 8 {
                        Arc::new(Coded::<u8>::new(frame, slots, out, self))
                    } else {
                        Arc::new(Coded::<u16>::new(frame, slots, out, self))
                    };
                    Flight {
                        work: Some(work),
                        progress: Progress::new(frame),
                        current: Some(current),
                        decoded: None,
                    }
                }
                Err(error) => {
                    self.decoded.notify_one();
                    Flight {
                        work: None,
                        progress: Progress::new(frame),
                        current: None,
                        decoded: Some(Err(error)),
                    }
                }
            });
        }
    }
}

impl State<'_> {
    /// The next row of the tile `last`, if it can be read.
    fn go_on(&self, last: Option<(usize, usize)>) -> Option<(usize, Task)> {
        let (num, tile) = last?;
        let at = num.checked_sub(self.given)?;
        let flight = self.flights.get(at)?;
        let task = flight.work.as_ref()?.read_next(&flight.progress, tile)?;
        Some((at, task))
    }

    /// The next task: the urgent ones of the first frames, then of the first frame that has one.
    fn next(&self) -> Option<(usize, Task)> {
        let flights = || self.flights.iter().enumerate();
        let urgent = |(at, f): (_, &Flight)| Some((at, f.work.as_ref()?.urgent(&f.progress)?));
        let next = |(at, f): (_, &Flight)| Some((at, f.work.as_ref()?.next(&f.progress)?));
        flights()
            .take(self.hurried)
            .find_map(urgent)
            .or_else(|| flights().find_map(|flight| next(flight).or_else(|| urgent(flight))))
    }
}

/// Units of 4 samples along the side of a superblock.
fn superblock(frame: &CodedFrame<'_>) -> usize {
    16 << usize::from(frame.sequence.use_128x128_superblock)
}

/// The tile to read before the others has the highest: the one whose CDFs let other frames begin, then
/// the one with the most rows left.
fn first(fh: &FrameHeader, tiles: &[Unread], tile: usize) -> (bool, usize) {
    (keeps_cdfs(fh, tile), tiles[tile].rows.len())
}

impl Progress {
    fn new(frame: &CodedFrame<'_>) -> Self {
        let (fh, sb4) = (&frame.header, superblock(frame));
        let tiles = frame.tiles.iter().map(|tile| {
            let (starts, row) = (&fh.tile_info.mi_row_starts, tile.row as usize);
            let rows = starts[row] as usize / sb4..(starts[row + 1] as usize).div_ceil(sb4);
            Unread { rows, busy: false }
        });
        let tiles: Vec<_> = tiles.collect();
        let mut closed: Vec<_> = (0..tiles.len()).collect();
        closed.sort_by_key(|&tile| first(fh, &tiles, tile));
        let rows = (0..(fh.mi_rows as usize).div_ceil(sb4)).map(|row| Row {
            unread: tiles.iter().filter(|t| t.rows.contains(&row)).count(),
            needs: [0; 8],
            stage: Stage::Unread,
            busy: false,
        });
        Self {
            alone: false,
            begun: false,
            projected: 0,
            rows: rows.collect(),
            tiles,
            closed,
            open: Vec::new(),
            filters: None,
            finished: 0,
            restored: 0,
            restoring: false,
        }
    }

    /// Notes that `task` runs.
    fn start(&mut self, task: Task) {
        match task {
            Task::Begin | Task::Whole | Task::Show => self.alone = true,
            Task::Project(at) => self.projected = at + 1,
            Task::Read { tile, .. } => {
                self.tiles[tile].busy = true;
                if !self.open.contains(&tile) {
                    self.closed.retain(|&closed| closed != tile);
                    self.open.push(tile);
                }
            }
            Task::Moves(row) | Task::Paint(row) | Task::Deblock(row) | Task::Finish(row) => {
                self.rows[row].busy = true;
            }
            Task::Restore(_) => self.restoring = true,
        }
    }

    /// Notes that `task` has run.
    fn end(&mut self, task: Task, outcome: &Outcome) {
        let mut reach = |row: usize, stage| {
            self.rows[row].stage = stage;
            self.rows[row].busy = false;
        };
        match task {
            Task::Begin | Task::Whole | Task::Show => {
                self.alone = false;
                self.begun = true;
                if let Outcome::Begun(filters) = outcome {
                    self.filters = Some(*filters);
                }
            }
            Task::Read { tile, row } => {
                self.tiles[tile].busy = false;
                self.tiles[tile].rows.start = row + 1;
                if self.tiles[tile].rows.is_empty() {
                    self.open.retain(|&open| open != tile);
                }
                self.rows[row].unread -= 1;
                if let Outcome::Read(needs) = outcome {
                    for (all, needs) in self.rows[row].needs.iter_mut().zip(needs) {
                        *all = (*all).max(*needs);
                    }
                }
            }
            Task::Project(_) => {}
            Task::Moves(row) => match outcome {
                Outcome::Painted => reach(row, Stage::Painted),
                _ => reach(row, Stage::Moved),
            },
            Task::Paint(row) => reach(row, Stage::Painted),
            Task::Deblock(row) => reach(row, Stage::Deblocked),
            Task::Finish(row) => {
                reach(row, Stage::Finished);
                let rows = self.rows[self.finished..].iter();
                self.finished += rows.take_while(|row| row.stage == Stage::Finished).count();
            }
            Task::Restore(row) => {
                self.restoring = false;
                self.restored = row + 1;
            }
        }
    }
}

/// A frame being decoded, or shown again.
struct Coded<'a, S: Sample> {
    frame: &'a CodedFrame<'a>,
    slots: [Option<Arc<RefFrame>>; 8],
    out: Arc<RefFrame>,
    max_pixels: u64,
    /// Threads for a task that is alone.
    spare: usize,
    /// What `Task::Begin` finds out: the reference frames, and the motion field.
    begun: OnceLock<(mc::Refs, Arc<MotionField>)>,
    tiles: Vec<Mutex<Option<TileDecoder<'a, S>>>>,
    reading: Mutex<Reading<'a, S>>,
    /// If the rows are filtered one by one. The state has nothing of the blocks.
    filters: OnceLock<(FrameState<'a, S>, filter::RowFilters<S>)>,
    rows: Vec<Mutex<RowSamples<S>>>,
    /// What the filters need of the blocks of each row, and of those just above it.
    blocks: Vec<Mutex<Option<FrameState<'a, S>>>>,
    /// The loop restoration units read.
    lr_units: Mutex<[Vec<LrUnit>; 3]>,
    /// The last lines of the planes of each row, before the filters: the next row is predicted from
    /// them.
    last_lines: Vec<OnceLock<Vec<Vec<S>>>>,
    /// The seam after each row: the first of the two rows to finish makes it. `None` on an error.
    seams: Vec<OnceLock<Option<Option<filter::Seam<S>>>>>,
    /// What loop restoration needs of each row.
    edges: Vec<OnceLock<filter::StripeEdges<S>>>,
}

/// What the tiles read so far give.
struct Reading<'a, S: Sample> {
    state: Option<Box<FrameState<'a, S>>>,
    /// Tiles that are not read.
    left: usize,
}

/// A row of superblocks.
struct RowSamples<S: Sample> {
    /// The changes to make, of each tile.
    read: Vec<paint::Row>,
    /// `RefFrame::saved_mvs` of the tiles read: which one, and the motion vectors of each
    /// tile.
    mvs: Vec<(usize, Vec<SavedMvs>)>,
    /// All but the first row start with a line for the last one of the row before.
    planes: Vec<Plane<S>>,
}

impl<S: Sample> RowSamples<S> {
    /// The planes, without the line before them.
    fn bands(&mut self, row: usize) -> Vec<filter::Band<'_, S>> {
        let before = usize::from(row > 0);
        let bands = self.planes.iter_mut().map(|p| filter::Band {
            data: &mut p.data[before * p.stride..],
            first: p.y0 + before,
            stride: p.stride,
        });
        bands.collect()
    }
}

/// Only one task at a time uses what it locks: this never waits long.
fn lock<T>(part: &Mutex<T>) -> MutexGuard<'_, T> {
    part.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<'a, S: Sample + 'static> Coded<'a, S> {
    fn new(
        frame: &'a CodedFrame<'a>,
        slots: [Option<Arc<RefFrame>>; 8],
        out: Arc<RefFrame>,
        shared: &Shared<'_>,
    ) -> Self {
        let rows = (frame.header.mi_rows as usize).div_ceil(superblock(frame));
        let empty = || RowSamples {
            read: Vec::new(),
            mvs: Vec::new(),
            planes: Vec::new(),
        };
        Self {
            frame,
            slots,
            out,
            max_pixels: shared.max_pixels,
            spare: shared.spare,
            begun: OnceLock::new(),
            tiles: frame.tiles.iter().map(|_| Mutex::new(None)).collect(),
            reading: Mutex::new(Reading {
                state: None,
                left: frame.tiles.len(),
            }),
            filters: OnceLock::new(),
            rows: (0..rows).map(|_| Mutex::new(empty())).collect(),
            blocks: (0..rows).map(|_| Mutex::new(None)).collect(),
            lr_units: Mutex::default(),
            last_lines: (0..rows).map(|_| OnceLock::new()).collect(),
            seams: (0..rows).map(|_| OnceLock::new()).collect(),
            edges: (0..rows).map(|_| OnceLock::new()).collect(),
        }
    }

    fn sub(&self) -> (usize, usize) {
        let color = &self.frame.sequence.color;
        (color.subsampling_x.into(), color.subsampling_y.into())
    }

    /// If a row is the first of its tiles: it is not predicted from the row above.
    fn starts_tiles(&self, row: usize) -> bool {
        let starts = &self.frame.header.tile_info.mi_row_starts;
        starts.contains(&((row * superblock(self.frame)) as u32))
    }

    /// The painter of the thread.
    fn painter<'t>(&self, tools: &'t mut Option<Box<dyn Any>>) -> &'t mut Painter<S> {
        let (bit_depth, sub) = (self.frame.sequence.color.bit_depth.into(), self.sub());
        let painter = tools.as_ref().and_then(|t| t.downcast_ref::<Painter<S>>());
        if painter.is_none_or(|p| (p.bit_depth, p.sub) != (bit_depth, sub)) {
            *tools = Some(Box::new(Painter::<S>::new(bit_depth, sub)));
        }
        let painter = tools.as_mut().and_then(|t| t.downcast_mut());
        painter.expect("the painter just checked")
    }

    fn begin(&self) -> Result<Outcome, Error> {
        let (frame, info) = (self.frame, &self.frame.header.tile_info);
        // Block copies are predicted as they are read.
        if frame.header.allow_intrabc
            || frame.tiles.len() != info.rows as usize * info.cols as usize
        {
            let picture = decode_coded(
                frame,
                &self.slots,
                1,
                self.max_pixels,
                Less::default(),
                &self.out,
                &mut Spare::default(),
            )?;
            return Ok(self.publish(picture));
        }
        let fh = &frame.header;
        // What the filters read of the blocks is put together row by row, unless the frame is upscaled.
        let by_rows = fh.upscaled_width == fh.frame_width;
        let whole = frame.tiles.len() == 1 || !by_rows || fh.segmentation.enabled;
        let mut state = begin::<S>(
            frame,
            &self.slots,
            self.max_pixels,
            false,
            whole,
            &mut Spare::default(),
        )?;
        if frame.header.disable_frame_end_update_cdf {
            let _ = self.out.cdfs.set(Box::new(Cdfs::clone(&state.cdfs)));
        }
        let _ = self
            .begun
            .set((state.refs.clone(), Arc::clone(&state.motion_field)));
        let how = if let Some(filters) = Self::row_filters(&state) {
            // The tiles log their units instead.
            *lock(&self.lr_units) = std::mem::take(&mut state.lr_units);
            let restores = filters.1.restores;
            let _ = self.filters.set(filters);
            if restores {
                Filters::Restored
            } else {
                Filters::Rows
            }
        } else {
            Filters::Whole
        };
        lock(&self.reading).state = Some(state);
        Ok(Outcome::Begun(how))
    }

    /// The filters of the rows, with a state that has nothing of the blocks: none is read yet, and
    /// the header tells what they may need.
    fn row_filters(f: &FrameState<'a, S>) -> Option<(FrameState<'a, S>, filter::RowFilters<S>)> {
        let (fh, cdef) = (f.fh, &f.fh.cdef);
        let mut state = FrameState::for_row_merge(f.seq, fh, Arc::clone(&f.cdfs), 0..0, 0..0);
        let strengths = [
            cdef.y_pri_strength,
            cdef.y_sec_strength,
            cdef.uv_pri_strength,
            cdef.uv_sec_strength,
        ];
        // As if one block used each filter.
        if strengths.iter().flatten().any(|&s| s != 0) {
            state.cdef_idx = vec![0];
        }
        let types = &fh.restoration.types[..f.num_planes];
        if types.iter().any(|&t| t != RestorationType::None) {
            state.lr_units[0] = vec![LrUnit {
                kind: 1,
                ..LrUnit::default()
            }];
        }
        let filters = filter::RowFilters::new(&state)?;
        Some((state, filters))
    }

    /// Keeps what the filters need of the blocks of `row` that `tile` has just read.
    fn keep_blocks(&self, tile: &mut FrameState<'a, S>, row: usize) {
        let sb4 = superblock(self.frame);
        // Those above come from the same tile, but for its last row: the next one is in another.
        let last = (row + 1) * sb4 >= tile.mi_row_end;
        for row in (row..self.rows.len()).take(1 + usize::from(last)) {
            // With the 64 rows of samples above, that the first edge needs.
            let rows = (row * sb4).saturating_sub(16)..(row + 1) * sb4;
            let mut blocks = lock(&self.blocks[row]);
            let state = blocks.get_or_insert_with(|| {
                let cols = 0..tile.mi_cols;
                FrameState::for_row_merge(tile.seq, tile.fh, tile.cdfs.clone(), rows, cols)
            });
            state.merge_filter_only(tile);
        }
        if !tile.lr_written.is_empty() {
            let mut units = lock(&self.lr_units);
            for (plane, index, unit) in tile.lr_written.drain(..) {
                units[plane][index] = unit;
            }
        }
    }

    /// The decoder of a tile that nothing is read of.
    fn tile(&self, num: usize) -> Result<TileDecoder<'a, S>, Error> {
        let tile = &self.frame.tiles[num];
        let mut reading = lock(&self.reading);
        let state = if self.tiles.len() == 1 {
            reading.state.take()
        } else {
            let state = reading.state.as_ref();
            state.map(|state| Box::new(state.tile_state(tile, false)))
        };
        drop(reading);
        let painter = Painter::new(self.frame.sequence.color.bit_depth.into(), self.sub());
        TileDecoder::new(state.ok_or(MISSING)?, tile, painter)
    }

    fn read(&self, num: usize, row: usize) -> Result<Outcome, Error> {
        let mut slot = lock(&self.tiles[num]);
        let mut tile = match slot.take() {
            Some(tile) => tile,
            None => self.tile(num)?,
        };
        let sb4 = superblock(self.frame);
        let end = (row + 1) * sb4;
        tile.queue.get_or_insert_default();
        tile.decode_row(row * sb4, sb4)?;
        let read = tile.queue.take().unwrap_or_default().row;
        let (needs, moves) = (read.needs, read.moves.ops.len());
        if self.filters.get().is_some() {
            self.keep_blocks(&mut tile.f, row);
        }
        let ats = (row * sb4 / 16..end.min(tile.f.mi_rows).div_ceil(16)).map(|at| {
            let mvs = tile.f.mvs_to_save(at)?;
            Some((at, mvs))
        });
        let mvs: Vec<_> = ats.flatten().collect();
        let mut samples = lock(&self.rows[row]);
        samples.read.push(read);
        samples.mvs.extend(mvs);
        if samples.read.len() == self.frame.header.tile_info.cols as usize {
            // Other frames may need them before the other rows are read.
            self.give_mvs(std::mem::take(&mut samples.mvs));
        }
        drop(samples);
        if end < tile.row_end {
            // The next row has about as many: growing would copy them.
            let mut queue = Queue::default();
            queue.row.moves.ops.reserve(moves);
            tile.queue = Some(queue);
            *slot = Some(tile);
            return Ok(Outcome::Read(needs));
        }
        tile.sd.finish()?;
        if keeps_cdfs(&self.frame.header, num) {
            let _ = self.out.cdfs.set(tile.cdf);
        }
        let mut reading = lock(&self.reading);
        if let Some(state) = &mut reading.state {
            if !state.skips.is_empty() {
                state.merge(&tile.f);
            }
        } else {
            reading.state = Some(tile.f);
        }
        reading.left -= 1;
        if reading.left == 0 {
            let state = reading.state.as_ref().ok_or(MISSING)?;
            state.save_symbols(&self.out, None);
            if self.filters.get().is_some() {
                reading.state = None;
            }
        }
        Ok(Outcome::Read(needs))
    }

    /// Puts together the motion vectors that all the tiles of a row of superblocks keep.
    fn give_mvs(&self, mut mvs: Vec<(usize, Vec<SavedMvs>)>) {
        mvs.sort_unstable_by_key(|&(at, _)| at);
        for tiles in mvs.chunk_by_mut(|a, b| a.0 == b.0) {
            let saved = &self.out.saved_mvs[tiles[0].0];
            let mut all = std::mem::take(&mut tiles[0].1);
            for (_, mvs) in &mut tiles[1..] {
                all.append(mvs);
            }
            if tiles.len() > 1 {
                // The order in which they are projected matters.
                all.sort_by_key(|mvs| (mvs.row, mvs.start));
            }
            let _ = saved.set(all);
        }
    }

    fn moves(&self, row: usize, painter: &mut Painter<S>) -> Result<Outcome, Error> {
        let (refs, _) = self.begun.get().ok_or(MISSING)?;
        let mut samples = lock(&self.rows[row]);
        let mono = self.frame.sequence.color.monochrome;
        let width = 4 * (self.frame.header.mi_cols as usize).next_multiple_of(32);
        let before = usize::from(row > 0);
        let planes = (0..if mono { 1 } else { 3 }).map(|plane| {
            let (sx, sy) = if plane > 0 { self.sub() } else { (0, 0) };
            let (stride, rows) = (width >> sx, (4 * superblock(self.frame)) >> sy);
            Plane {
                data: vec![S::ZERO; stride * (rows + before)],
                stride,
                x0: 0,
                y0: row * rows - before,
            }
        });
        samples.planes = planes.collect();
        for mut read in std::mem::take(&mut samples.read) {
            painter.moves(&mut samples.bands(row), &[0; 3], refs, &read.moves);
            read.moves = paint::Moves::default();
            samples.read.push(read);
        }
        if samples.read.iter().any(|tile| !tile.batch.ops.is_empty()) {
            return Ok(Outcome::Done);
        }
        self.painted(row, &mut samples);
        Ok(Outcome::Painted)
    }

    fn paint(&self, row: usize, painter: &mut Painter<S>) -> Result<Outcome, Error> {
        let (refs, _) = self.begun.get().ok_or(MISSING)?;
        let mut samples = lock(&self.rows[row]);
        let above = row.checked_sub(1).filter(|_| !self.starts_tiles(row));
        if let Some(lines) = above.and_then(|above| self.last_lines[above].get()) {
            for (plane, line) in samples.planes.iter_mut().zip(lines) {
                plane.data[..line.len()].copy_from_slice(line);
            }
        }
        for tile in std::mem::take(&mut samples.read) {
            painter.batch(&mut samples.planes, refs, &tile.batch);
        }
        self.painted(row, &mut samples);
        Ok(Outcome::Done)
    }

    /// Lets the next row be predicted from `row`.
    fn painted(&self, row: usize, samples: &mut RowSamples<S>) {
        samples.read = Vec::new();
        let planes = samples.planes.iter();
        let lines = planes.map(|p| p.data[p.data.len() - p.stride..].to_vec());
        let _ = self.last_lines[row].set(lines.collect());
    }

    fn deblock(&self, row: usize) -> Result<Outcome, Error> {
        let (_, filters) = self.filters.get().ok_or(MISSING)?;
        // In the same order as `finish()`.
        let mut samples = lock(&self.rows[row]);
        let blocks = lock(&self.blocks[row]);
        let blocks = blocks.as_ref().ok_or(MISSING)?;
        filters.deblock(blocks, &mut samples.bands(row));
        Ok(Outcome::Done)
    }

    /// Deblocks the edge between two rows, if that is not done. Locks them, in order.
    fn seam(&self, above: usize) -> Result<Option<&filter::Seam<S>>, Error> {
        let (_, filters) = self.filters.get().ok_or(MISSING)?;
        let seam = self.seams[above].get_or_init(|| {
            let mut samples = lock(&self.rows[above]);
            let mut next = lock(&self.rows[above + 1]);
            let below = lock(&self.blocks[above + 1]);
            let mut next = next.bands(above + 1);
            Some(filters.seam(below.as_ref()?, &mut samples.bands(above), &mut next))
        });
        Ok(seam.as_ref().ok_or(MISSING)?.as_ref())
    }

    fn finish(&self, row: usize) -> Result<Outcome, Error> {
        let (state, filters) = self.filters.get().ok_or(MISSING)?;
        // Both before the locks: the rows around this one may finish now.
        let before = match row.checked_sub(1) {
            Some(above) => self.seam(above)?,
            None => None,
        };
        let after = match row + 1 < self.rows.len() {
            true => self.seam(row)?,
            false => None,
        };
        let mut samples = lock(&self.rows[row]);
        let blocks = lock(&self.blocks[row]).take().ok_or(MISSING)?;
        let mut bands = samples.bands(row);
        if filters.restores {
            let _ = self.edges[row].set(state.row_edges(&bands));
        }
        filters.cdef(&blocks, &mut bands, before, after);
        if !filters.restores {
            self.give(row, &mut samples);
        }
        Ok(Outcome::Done)
    }

    fn restore(&self, row: usize) -> Result<Outcome, Error> {
        let (state, _) = self.filters.get().ok_or(MISSING)?;
        let edges = |row: usize| self.edges[row].get().ok_or(MISSING);
        let before = row.checked_sub(1);
        let mut above = before.map(|before| lock(&self.rows[before]));
        let mut samples = lock(&self.rows[row]);
        // A copy: other rows may be read meanwhile.
        let units = lock(&self.lr_units).clone();
        state.restore_row(
            &units,
            above.as_mut().map(|s| s.bands(row - 1)).as_deref_mut(),
            &mut samples.bands(row),
            before.map(edges).transpose()?,
            edges(row)?,
            row + 1 == self.rows.len(),
        );
        if let Some(mut above) = above {
            self.give(row - 1, &mut above);
        }
        if row + 1 == self.rows.len() {
            self.give(row, &mut samples);
        }
        Ok(Outcome::Done)
    }

    /// Gives the samples of a row, finished, to the frames that refer to them.
    fn give(&self, row: usize, samples: &mut RowSamples<S>) {
        let planes = samples.planes.drain(..).map(|plane| plane.data);
        let _ = self.out.bands[row].set(S::into_sample_planes(planes.collect()));
    }

    fn show(&self) -> Result<Outcome, Error> {
        if !self.frame.header.show_frame {
            return Ok(Outcome::Decoded(None));
        }
        let picture = RefFrame::picture(Arc::clone(&self.out)).ok_or(MISSING)?;
        let picture = with_grain(picture, self.frame, self.spare);
        Ok(Outcome::Decoded(Some(picture)))
    }

    /// The filters of the whole frame.
    fn whole(&self) -> Result<Outcome, Error> {
        let mut state = lock(&self.reading).state.take().ok_or(MISSING)?;
        state.allocate_planes();
        for (row, samples) in self.rows.iter().enumerate() {
            let mut samples = lock(samples);
            for (band, out) in samples.bands(row).iter().zip(&mut state.planes) {
                let rows = out.data.chunks_mut(out.stride).skip(band.first);
                for (out, line) in rows.zip(band.data.chunks(band.stride)) {
                    out.copy_from_slice(&line[..out.len()]);
                }
            }
            samples.planes = Vec::new();
        }
        state.apply_filters(self.spare);
        Ok(self.publish(state.picture()))
    }

    /// Gives the frame, decoded whole.
    fn publish(&self, picture: NativePicture) -> Outcome {
        if self.frame.header.refresh_frame_flags != 0 {
            self.out.publish(&picture);
        }
        let show = self.frame.header.show_frame;
        Outcome::Decoded(show.then(|| with_grain(picture, self.frame, self.spare)))
    }
}

impl<S: Sample + 'static> Work for Coded<'_, S> {
    fn urgent(&self, progress: &Progress) -> Option<Task> {
        let fh = &self.frame.header;
        if progress.alone || fh.show_existing_frame.is_some() {
            return None;
        }
        if !progress.begun {
            let primary = fh
                .primary_ref_frame
                .map(|p| fh.ref_frame_idx[usize::from(p)]);
            let primary = primary.and_then(|idx| self.slots[usize::from(idx)].as_ref());
            // As `begin()` reads them.
            let ready = primary.is_none_or(|rf| {
                let segments = !fh.segmentation.enabled || rf.segment_ids.get().is_some();
                segments && rf.cdfs.get().is_some()
            });
            return ready.then_some(Task::Begin);
        }
        let tile = fh.tile_info.context_update_tile_id as usize;
        if fh.disable_frame_end_update_cdf {
            return None;
        }
        self.read_next(progress, tile)
    }

    fn next(&self, progress: &Progress) -> Option<Task> {
        let fh = &self.frame.header;
        if progress.alone {
            return None;
        }
        if fh.show_existing_frame.is_some() {
            let decoded = self.out.bands.iter().all(|band| band.get().is_some());
            return decoded.then_some(Task::Show);
        }
        if !progress.begun {
            return None;
        }
        let (refs, field) = self.begun.get()?;
        let mut unmade = field.rows.iter().enumerate().skip(progress.projected);
        let next = unmade.find(|(_, rows)| rows.get().is_none());
        if let Some((at, _)) = next.filter(|(at, _)| field.ready(16 * at..16 * (at + 1))) {
            return Some(Task::Project(at));
        }
        let read = |&tile: &usize| {
            let read = self.read_next(progress, tile)?;
            Some((first(fh, &progress.tiles, tile), read))
        };
        let open = progress.open.iter().filter_map(read);
        let tiles = open.chain(progress.closed.iter().rev().find_map(read));
        if let Some((_, read)) = tiles.max_by_key(|&(first, _)| first) {
            return Some(read);
        }
        let (rows, finished) = (&progress.rows, progress.finished);
        let by_rows = matches!(progress.filters, Some(Filters::Rows | Filters::Restored));
        let deblocked = |row: &Row| row.stage >= Stage::Deblocked;
        let finish = |&row: &usize| {
            let around = &rows[row.saturating_sub(1)..rows.len().min(row + 2)];
            let left = rows[row].stage == Stage::Deblocked && !rows[row].busy;
            left && around.iter().all(deblocked)
        };
        if by_rows {
            if let Some(row) = (finished..rows.len()).find(finish) {
                return Some(Task::Finish(row));
            }
        }
        let restored = progress.restored;
        let restores = progress.filters == Some(Filters::Restored);
        if restores && !progress.restoring && restored < finished {
            return Some(Task::Restore(restored));
        }
        if by_rows && (if restores { restored } else { finished }) == rows.len() {
            return Some(Task::Show);
        }
        if progress.filters == Some(Filters::Whole)
            && rows.iter().all(|row| row.stage == Stage::Painted)
        {
            return Some(Task::Whole);
        }
        let there = |needs: &[u32; 8]| {
            needs.iter().zip(refs).all(|(needs, rf)| {
                let (Some(last), Some(rf)) = (needs.checked_sub(1), rf) else {
                    return true;
                };
                let bands = &rf.bands[..=(last >> rf.band_log2) as usize];
                bands.iter().rev().all(|band| band.get().is_some())
            })
        };
        let mut above = Stage::Finished;
        for (num, row) in rows.iter().enumerate().skip(finished) {
            let above = std::mem::replace(&mut above, row.stage);
            if row.busy {
                continue;
            }
            match row.stage {
                Stage::Unread if row.unread == 0 && there(&row.needs) => {
                    return Some(Task::Moves(num));
                }
                Stage::Moved if self.starts_tiles(num) || above >= Stage::Painted => {
                    return Some(Task::Paint(num));
                }
                Stage::Painted if by_rows => return Some(Task::Deblock(num)),
                _ => {}
            }
        }
        None
    }

    fn read_next(&self, progress: &Progress, tile: usize) -> Option<Task> {
        let (_, field) = self.begun.get()?;
        let (unread, sb4) = (&progress.tiles[tile], superblock(self.frame));
        let row = unread.rows.start;
        let ready = !unread.busy && row < unread.rows.end;
        (ready && field.ready(row * sb4..(row + 1) * sb4)).then_some(Task::Read { tile, row })
    }

    fn run(&self, task: Task, tools: &mut Option<Box<dyn Any>>) -> Result<Outcome, Error> {
        match task {
            Task::Begin => self.begin(),
            Task::Project(at) => {
                let (_, field) = self.begun.get().ok_or(MISSING)?;
                field.make(at, &self.frame.header);
                Ok(Outcome::Done)
            }
            Task::Read { tile, row } => self.read(tile, row),
            Task::Moves(row) => self.moves(row, self.painter(tools)),
            Task::Paint(row) => self.paint(row, self.painter(tools)),
            Task::Deblock(row) => self.deblock(row),
            Task::Finish(row) => self.finish(row),
            Task::Restore(row) => self.restore(row),
            Task::Whole => self.whole(),
            Task::Show => self.show(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame has up to 4096 tiles: those that are over are not gone through for each task.
    #[test]
    fn only_tiles_to_read_are_looked_at() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/streams/tiles_many.obu");
        let data = std::fs::read(path).unwrap();
        let frames = crate::frames(&data, &[]).unwrap();
        let mut progress = Progress::new(&frames[0]);
        let count = progress.tiles.len();
        assert!(count > 1);
        for done in 0..count {
            assert_eq!(
                (progress.closed.len(), progress.open.len()),
                (count - done, 0)
            );
            let tile = *progress.closed.last().unwrap();
            let first = |&tile: &usize| first(&frames[0].header, &progress.tiles, tile);
            assert_eq!(progress.closed.iter().map(first).max(), Some(first(&tile)));
            for row in progress.tiles[tile].rows.clone() {
                progress.start(Task::Read { tile, row });
                assert_eq!(progress.open, [tile]);
                progress.end(Task::Read { tile, row }, &Outcome::Read([0; 8]));
            }
        }
        assert!(progress.closed.is_empty() && progress.open.is_empty());
    }
}
