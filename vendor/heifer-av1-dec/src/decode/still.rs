//! An intra picture on several threads, in small tasks: a row of superblocks of a tile, then the
//! filters of a band of 64 rows once every tile has given its part. A tile keeps its own samples,
//! before the filters, for the prediction of its next row.

use std::sync::MutexGuard;

use super::filter::{Band, Limits, StripeEdges};
use super::*;

/// Units of 4 samples in the height of a band, and samples.
const BAND4: usize = 16;
const BAND: usize = 4 * BAND4;

/// Superblocks read of a tile from which their tile waits.
const WAIT_FROM: usize = 32;

/// Most tiles being read, for each thread: a decoder has some 200 KB, in up to 4096 tiles.
const OPEN: usize = 8;

#[derive(Clone, Copy)]
enum Task {
    /// Reads the next row of superblocks of a tile, and paints it or queues it.
    Read {
        tile: usize,
        row: usize,
        queued: bool,
    },
    /// Paints what is queued.
    Paint(usize),
    Deblock(usize),
    /// Deblocks the edge between a band and the one before, and keeps what CDEF needs of them.
    Seam(usize),
    Cdef(usize),
    /// Restores a band but for its last lines, and those of the band before.
    Restore(usize),
    /// Forgets what the filters of a finished band needed.
    Emit(usize),
}

/// How far a tile is.
struct TileProgress {
    /// The next row to read, in units of 4 samples, and the end of the tile.
    row: usize,
    end: usize,
    /// Work left: the time it takes, in no unit.
    left: usize,
    reading: bool,
    painting: bool,
    /// What is read and not painted, with the row that each ends, if it does.
    batches: VecDeque<(Batch, Option<usize>)>,
}

/// How far a band is.
#[derive(Default, Clone)]
struct BandProgress {
    /// Parts to come: the symbols and the samples of each tile.
    missing: usize,
    busy: bool,
    deblocked: bool,
    /// The edge before it is deblocked.
    seam: bool,
    cdef: bool,
    restored: bool,
    done: bool,
}

struct State {
    tiles: Vec<TileProgress>,
    /// The tiles whose first row is not read, those with the least work first.
    closed: Vec<usize>,
    /// The others that are not over. Looking for a task goes through them alone: there may be
    /// thousands of tiles.
    active: Vec<usize>,
    bands: Vec<BandProgress>,
    /// The bands before it are done.
    first: usize,
    /// Tiles that are not read, and those of them that are open.
    unread: usize,
    open: usize,
    idle: usize,
    /// Batches to use again.
    spare: Vec<Batch>,
    stop: bool,
    error: Option<Error>,
}

/// The samples of a band, and what its filters need of the symbols.
struct BandWork<'a, 'h, S: Sample> {
    f: Option<FrameState<'h, S>>,
    samples: Vec<Band<'a, S>>,
}

struct TileWork<'h, S: Sample> {
    reader: Mutex<Option<TileDecoder<'h, S>>>,
    planes: Mutex<Vec<Plane<S>>>,
    /// What it leaves, if the frame keeps it.
    f: Mutex<Option<Box<FrameState<'h, S>>>>,
}

struct Still<'a, 'h, S: Sample> {
    frame: &'a CodedFrame<'h>,
    f: &'a FrameState<'h, S>,
    threads: usize,
    /// Units of 4 samples along the side of a superblock.
    sb4: usize,
    levels: Option<[i32; 4]>,
    limits: Option<Box<[Limits<S>; 64]>>,
    cdef: bool,
    restores: bool,
    whole: bool,
    state: Mutex<State>,
    changed: Condvar,
    tiles: Vec<TileWork<'h, S>>,
    bands: Vec<Mutex<BandWork<'a, 'h, S>>>,
    /// Deblocked: the 2 rows before each band, until its CDEF takes them, and its 2 first ones,
    /// until the CDEF of the band before does.
    seams: Vec<Mutex<[Vec<Vec<S>>; 2]>>,
    /// Until the band is over, as is the restoration of the next one.
    edges: Vec<Mutex<Option<Arc<StripeEdges<S>>>>>,
    lr_units: Mutex<[Vec<LrUnit>; 3]>,
    cdfs: Mutex<Option<Box<Cdfs>>>,
}

fn lock<T>(part: &Mutex<T>) -> MutexGuard<'_, T> {
    part.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The samples of a tile: those of a row of superblocks, and the line before them. Intra block copy
/// needs all of them.
fn tile_planes<S: Sample>(f: &FrameState<'_, S>, sb4: usize) -> Vec<Plane<S>> {
    let cols = f.mi_col_end - f.mi_col0;
    let planes = (0..f.num_planes).map(|plane| {
        let (sx, sy) = f.sub(plane);
        let (width, height) = if f.fh.allow_intrabc {
            let rows = f.mi_row_end - f.mi_row0;
            (
                cols.next_multiple_of(32),
                (4 * rows.next_multiple_of(32)) >> sy,
            )
        } else {
            (cols.next_multiple_of(16), ((4 * sb4) >> sy) + 1)
        };
        let stride = (4 * width) >> sx;
        Plane {
            data: vec![S::ZERO; stride * height],
            stride,
            x0: (4 * f.mi_col0) >> sx,
            y0: (4 * f.mi_row0) >> sy,
        }
    });
    planes.collect()
}

/// The work of reading `bytes` and painting `units` of 4×4 samples.
fn cost(bytes: usize, units: usize) -> usize {
    bytes + units
}

/// How many of `threads` are worth starting for `decode`: 1 if it does not take this frame.
pub(super) fn threads(frame: &CodedFrame<'_>, threads: usize) -> usize {
    let (fh, tiles) = (&frame.header, frame.tiles.len());
    if !fh.is_intra() || tiles != fh.tile_info.rows as usize * fh.tile_info.cols as usize {
        return 1;
    }
    let area = (fh.frame_width as usize).saturating_mul(fh.frame_height as usize);
    // With intra block copy, there is little to paint, and no filter.
    threads.min(if fh.allow_intrabc {
        tiles
    } else {
        // Fuzzers only make small pictures.
        1 + (area >> if cfg!(fuzzing) { 8 } else { 15 })
    })
}

/// Decodes a frame on `threads` threads, at least 2 and as many as `threads()` gives.
pub(super) fn decode<S: Sample>(
    frame: &CodedFrame<'_>,
    slots: &[Option<Arc<RefFrame>>; 8],
    threads: usize,
    max_pixels: u64,
    out: &RefFrame,
) -> Result<NativePicture, Error> {
    let fh = &frame.header;
    let upscales = fh.upscaled_width != fh.frame_width;
    // What the tiles leave together, but for the samples.
    let whole = upscales || fh.segmentation.enabled;
    let mut f = begin::<S>(
        frame,
        slots,
        max_pixels,
        false,
        whole,
        &mut Spare::default(),
    )?;
    let limits = (fh.loop_filter.level[..2] != [0; 2])
        .then(|| Limits::table(fh.loop_filter.sharpness, f.bit_depth));
    let strengths = [
        fh.cdef.y_pri_strength,
        fh.cdef.y_sec_strength,
        fh.cdef.uv_pri_strength,
        fh.cdef.uv_sec_strength,
    ];
    let cdef = !upscales && strengths.iter().flatten().any(|&s| s != 0);
    let types = &fh.restoration.types[..f.num_planes];
    let restores = !upscales && types.iter().any(|&t| t != RestorationType::None);
    let filters = limits.is_some() || cdef || restores;

    let count = f.mi_rows.div_ceil(BAND4);
    let plane = |stride: usize, sy: usize| Plane {
        data: vec![S::ZERO; stride * ((count * BAND) >> sy)],
        stride,
        x0: 0,
        y0: 0,
    };
    let subs: Vec<_> = (0..f.num_planes).map(|plane| f.sub(plane)).collect();
    // The filters change whole blocks: the picture may be narrower.
    let coded = |&(sx, sy): &(usize, usize)| plane((f.mi_cols * 4) >> sx, sy);
    let shown = |&(sx, sy): &(usize, usize)| plane((fh.frame_width as usize + sx) >> sx, sy);
    let mut planes: Vec<_> = if filters || upscales {
        subs.iter().map(coded).collect()
    } else {
        subs.iter().map(shown).collect()
    };
    let cuts: Vec<_> = (0..count).map(|band| band * BAND).collect();
    let bands = f.bands(&mut planes, &cuts).into_iter();
    let bands = bands.map(|samples| Mutex::new(BandWork { f: None, samples }));
    let bands: Vec<_> = bands.collect();

    let sb4 = 16 << usize::from(frame.sequence.use_128x128_superblock);
    let info = &fh.tile_info;
    let tiles = frame.tiles.iter().map(|tile| {
        let (row, end) = (
            info.mi_row_starts[tile.row as usize] as usize,
            info.mi_row_starts[tile.row as usize + 1] as usize,
        );
        let col = tile.col as usize;
        let cols = info.mi_col_starts[col + 1] - info.mi_col_starts[col];
        TileProgress {
            row,
            end,
            left: cost(tile.data.len(), (end - row) * cols as usize),
            reading: false,
            painting: false,
            batches: VecDeque::new(),
        }
    });
    let tiles: Vec<_> = tiles.collect();
    let mut closed: Vec<_> = (0..tiles.len()).collect();
    closed.sort_by_key(|&num| tiles[num].left);
    let mut progress = vec![
        BandProgress {
            missing: 2 * info.cols as usize,
            ..BandProgress::default()
        };
        count
    ];
    progress[0].seam = true;
    let zeros = || -> Vec<Vec<S>> {
        let strides = subs.iter().map(|&(sx, _)| (f.mi_cols * 4) >> sx);
        strides.map(|stride| vec![S::ZERO; 2 * stride]).collect()
    };
    let mut seams: Vec<_> = (0..count + 1).map(|_| Mutex::default()).collect();
    if cdef {
        seams[0] = Mutex::new([zeros(), Vec::new()]);
        seams[count] = Mutex::new([Vec::new(), zeros()]);
    }
    let still = Still {
        frame,
        f: &f,
        threads,
        sb4,
        levels: f.deblock_uniform_levels(),
        limits,
        cdef,
        restores,
        whole,
        state: Mutex::new(State {
            tiles,
            closed,
            active: Vec::new(),
            bands: progress,
            first: 0,
            unread: frame.tiles.len(),
            open: 0,
            idle: 0,
            spare: Vec::new(),
            stop: false,
            error: None,
        }),
        changed: Condvar::new(),
        tiles: frame
            .tiles
            .iter()
            .map(|_| TileWork {
                reader: Mutex::new(None),
                planes: Mutex::new(Vec::new()),
                f: Mutex::new(None),
            })
            .collect(),
        bands,
        seams,
        edges: (0..count).map(|_| Mutex::new(None)).collect(),
        lr_units: Mutex::new(f.lr_units.clone()),
        cdfs: Mutex::new(None),
    };
    let run = || still.work();
    std::thread::scope(|scope| {
        // The first thread starts the others: this one begins at once.
        scope.spawn(|| {
            for _ in 2..threads {
                scope.spawn(run);
            }
            run();
        });
        run();
    });
    let Still {
        state,
        tiles,
        bands,
        cdfs,
        ..
    } = still;
    drop(bands);
    // With all it holds, before the upscaling.
    let error = lock(&state).error.take();
    drop(state);
    if let Some(error) = error {
        return Err(error);
    }
    if whole {
        for tile in tiles {
            let tile = lock(&tile.f).take().ok_or(MISSING)?;
            f.merge(&tile);
        }
    }
    f.save_symbols(
        out,
        cdfs.into_inner().unwrap_or_else(PoisonError::into_inner),
    );
    f.planes = planes;
    if upscales {
        f.apply_post_deblock_filters(threads);
    } else if filters {
        let size = |&(sx, sy): &(usize, usize)| {
            let (width, height) = (fh.frame_width as usize, fh.frame_height as usize);
            ((width + sx) >> sx, (height + sy) >> sy)
        };
        let sizes: Vec<_> = subs.iter().map(size).collect();
        // Half a million samples are worth a thread.
        pack(
            &mut f.planes,
            &sizes,
            threads.min(1 + ((sizes[0].0 * sizes[0].1) >> 19)),
        );
    }
    Ok(f.picture())
}

/// Some rows of a plane that `pack()` moves: they go to the start of `data`.
struct Rows<'a, S> {
    data: &'a mut [S],
    /// The samples of these rows that are after `data`.
    rest: Vec<S>,
    /// Where the first one is, in `data` and then `rest`, and how many there are.
    first: usize,
    count: usize,
    stride: usize,
    width: usize,
}

impl<S: Sample> Rows<'_, S> {
    fn pack(self) {
        let (data, width) = (self.data, self.width);
        let len = data.len();
        for row in 0..self.count {
            let (from, to) = (self.first + row * self.stride, row * width);
            let (start, end) = (from.min(len), (from + width).min(len));
            data.copy_within(start..end, to);
            let rest = (from + width - len.min(from + width)).min(width);
            if rest > 0 {
                let after = from + width - rest - len;
                data[to + width - rest..to + width]
                    .copy_from_slice(&self.rest[after..after + rest]);
            }
        }
    }
}

/// Takes the columns after the width of each plane out of it, in place: a second picture would
/// double the memory. Each thread fills a part, and first copies what the part after it covers.
fn pack<S: Sample>(planes: &mut [Plane<S>], sizes: &[(usize, usize)], threads: usize) {
    let mut parts: Vec<Vec<Rows<'_, S>>> = (0..threads).map(|_| Vec::new()).collect();
    for (plane, &(width, height)) in planes.iter_mut().zip(sizes) {
        let stride = std::mem::replace(&mut plane.stride, width);
        if stride == width {
            continue;
        }
        let each = height.div_ceil(threads);
        let mut data = &mut plane.data[..stride * height];
        for (num, part) in parts.iter_mut().enumerate() {
            let rows = (num * each).min(height)..((num + 1) * each).min(height);
            // Where the part starts, and where its rows do.
            let (at, from) = (rows.start * width, rows.start * stride);
            let place = if rows.end == height {
                data.len()
            } else {
                rows.len() * width
            };
            let rest = data[place..].get(..(rows.end * stride - at).saturating_sub(place));
            let rest = rest.unwrap_or_default().to_vec();
            let (own, after) = std::mem::take(&mut data).split_at_mut(place);
            data = after;
            part.push(Rows {
                data: own,
                rest,
                first: from - at,
                count: rows.len(),
                stride,
                width,
            });
        }
    }
    std::thread::scope(|scope| {
        let mut parts = parts.into_iter();
        let own = parts.next();
        for part in parts.filter(|part| !part.is_empty()) {
            scope.spawn(|| part.into_iter().for_each(Rows::pack));
        }
        own.into_iter().flatten().for_each(Rows::pack);
    });
}

/// Stops the threads when dropped, by a panic.
struct Stop<'a, 'b, 'h, S: Sample>(&'a Still<'b, 'h, S>);

impl State {
    /// Tiles with their numbers.
    fn of<'a>(
        &'a self,
        nums: &'a [usize],
    ) -> impl Iterator<Item = (usize, &'a TileProgress)> + Clone {
        nums.iter().map(|&num| (num, &self.tiles[num]))
    }

    /// Forgets a tile once it is read and painted.
    fn retire(&mut self, num: usize) {
        let tile = &self.tiles[num];
        if tile.row == tile.end && !tile.reading && !tile.painting && tile.batches.is_empty() {
            self.active.retain(|&active| active != num);
        }
    }
}

impl<S: Sample> Drop for Stop<'_, '_, '_, S> {
    fn drop(&mut self) {
        lock(&self.0.state).stop = true;
        self.0.changed.notify_all();
    }
}

impl<'h, S: Sample> Still<'_, 'h, S> {
    /// Runs tasks until there are no more.
    fn work(&self) {
        let mut painter = None;
        let stop = Stop(self);
        let mut state = lock(&self.state);
        // The tile of the last task: its state is in the caches of this core.
        let mut last = None;
        while !state.stop {
            let Some(task) = self.next(&state, last) else {
                state.idle += 1;
                let waited = self.changed.wait(state);
                state = waited.unwrap_or_else(PoisonError::into_inner);
                state.idle -= 1;
                continue;
            };
            self.start(&mut state, task);
            if let Task::Read { tile, .. } | Task::Paint(tile) = task {
                last = Some(tile);
            }
            self.wake(&state);
            drop(state);
            let result = self.run(task, &mut painter);
            state = lock(&self.state);
            match result {
                Ok(left) => {
                    if let Task::Read { tile, .. } = task {
                        state.tiles[tile].left = left;
                    }
                    self.end(&mut state, task);
                }
                Err(error) => {
                    state.error.get_or_insert(error);
                    state.stop = true;
                }
            }
            if state.stop {
                self.changed.notify_all();
            }
        }
        drop(state);
        std::mem::forget(stop);
    }

    /// Superblocks read of a tile from which a thread paints them. What waits takes memory, but many
    /// threads lose time over a few superblocks at once.
    fn paint_from(&self) -> usize {
        (self.threads / 2).max(2)
    }

    /// Wakes a thread up if there is a task for it, which wakes the next one.
    fn wake(&self, state: &State) {
        if state.idle > 0 && self.next(state, None).is_some() {
            self.changed.notify_one();
        }
    }

    /// The next task. The tile with the most work left decides when the picture ends: it is first.
    fn next(&self, state: &State, last: Option<usize>) -> Option<Task> {
        let tiles = state.of(&state.active);
        let more = state.open < OPEN * self.threads;
        let closed = &state.closed[if more {
            state.closed.len().saturating_sub(1)
        } else {
            state.closed.len()
        }..];
        let readable = |tile: &TileProgress| {
            !tile.reading && tile.row < tile.end && tile.batches.len() < WAIT_FROM
        };
        // The state of the last tile is in the caches of this core.
        let left = |&(num, tile): &(usize, &TileProgress)| match last {
            Some(last) if last == num => tile.left + tile.left / 8,
            _ => tile.left,
        };
        let next = (tiles.clone().filter(|(_, tile)| readable(tile))).chain(state.of(closed));
        if let Some((num, _)) = next.max_by_key(left) {
            return Some(self.read_next(state, num));
        }
        let ready = |tile: &TileProgress| {
            let count = tile.batches.len();
            !tile.painting && count > 0 && (count >= self.paint_from() || !tile.reading)
        };
        let next = tiles.filter(|(_, tile)| ready(tile));
        if let Some((num, _)) = next.max_by_key(left) {
            return Some(Task::Paint(num));
        }
        self.next_filter(state)
    }

    /// Reads the next row of a tile.
    fn read_next(&self, state: &State, num: usize) -> Task {
        let tile = &state.tiles[num];
        // The threads without a tile paint what is read of the tiles with the most work left.
        // Block copies are painted as they are read.
        let spare = self.threads.saturating_sub(state.unread);
        let more =
            |(_, other): &(usize, &TileProgress)| other.row < other.end && other.left > tile.left;
        let queued = !self.f.fh.allow_intrabc
            && (tile.painting
                || !tile.batches.is_empty()
                || spare > 0
                    && (state.of(&state.active).chain(state.of(&state.closed)))
                        .filter(more)
                        .count()
                        < spare);
        Task::Read {
            tile: num,
            row: tile.row,
            queued,
        }
    }

    fn next_filter(&self, state: &State) -> Option<Task> {
        let bands = &state.bands;
        // CDEF is over in every band so far.
        let mut over = true;
        for (num, band) in bands.iter().enumerate().skip(state.first) {
            over &= band.cdef;
            if band.missing > 0 {
                // The next ones may only be of the next row of tiles.
                continue;
            }
            if band.busy || band.done {
                continue;
            }
            let after = bands.get(num + 1);
            let before = num.checked_sub(1).map(|num| &bands[num]);
            if self.limits.is_none() && !self.cdef && !self.restores {
                return Some(Task::Emit(num));
            }
            if !band.deblocked {
                return Some(Task::Deblock(num));
            }
            if !band.seam {
                if before.is_some_and(|b| b.deblocked && !b.busy) {
                    return Some(Task::Seam(num));
                }
                continue;
            }
            if !after.is_none_or(|b| b.seam) {
                continue;
            }
            if !band.cdef {
                return Some(Task::Cdef(num));
            }
            if self.restores {
                if !band.restored {
                    if over && before.is_none_or(|b| !b.busy) {
                        return Some(Task::Restore(num));
                    }
                    continue;
                }
                if !after.is_none_or(|b| b.restored) {
                    continue;
                }
            }
            return Some(Task::Emit(num));
        }
        None
    }

    /// Notes that `task` runs.
    fn start(&self, state: &mut State, task: Task) {
        match task {
            Task::Read { tile: num, .. } => {
                state.tiles[num].reading = true;
                if state.closed.last() == Some(&num) {
                    state.closed.pop();
                    state.active.push(num);
                    state.open += 1;
                }
                debug_assert!(state.open <= OPEN * self.threads);
            }
            Task::Paint(tile) => state.tiles[tile].painting = true,
            Task::Seam(band) | Task::Restore(band) => {
                state.bands[band].busy = true;
                if band > 0 {
                    state.bands[band - 1].busy = true;
                }
            }
            Task::Deblock(band) | Task::Cdef(band) | Task::Emit(band) => {
                state.bands[band].busy = true;
            }
        }
    }

    /// Notes that `task` has run.
    fn end(&self, state: &mut State, task: Task) {
        match task {
            Task::Read {
                tile: num,
                row,
                queued,
            } => {
                let tile = &mut state.tiles[num];
                tile.reading = false;
                tile.row = (row + self.sb4).min(tile.end);
                if tile.row == tile.end {
                    state.unread -= 1;
                    state.open -= 1;
                }
                state.retire(num);
                self.fill(state, row, if queued { 1 } else { 2 });
            }
            // It noted its rows.
            Task::Paint(_) => {}
            Task::Deblock(band) => {
                state.bands[band].busy = false;
                state.bands[band].deblocked = true;
            }
            Task::Seam(band) => {
                state.bands[band - 1].busy = false;
                state.bands[band].busy = false;
                state.bands[band].seam = true;
            }
            Task::Cdef(band) => {
                state.bands[band].busy = false;
                state.bands[band].cdef = true;
            }
            Task::Restore(band) => {
                if band > 0 {
                    state.bands[band - 1].busy = false;
                }
                state.bands[band].busy = false;
                state.bands[band].restored = true;
            }
            Task::Emit(band) => {
                state.bands[band].busy = false;
                state.bands[band].done = true;
                while state.bands.get(state.first).is_some_and(|b| b.done) {
                    state.first += 1;
                }
                state.stop |= state.first == state.bands.len();
            }
        }
    }

    /// The bands of the row of superblocks that starts at `row`.
    fn bands_of(&self, row: usize) -> Range<usize> {
        row / BAND4..((row + self.sb4) / BAND4).min(self.bands.len())
    }

    /// Notes that a tile gave `parts` parts of a row of superblocks.
    fn fill(&self, state: &mut State, row: usize, parts: usize) {
        for band in self.bands_of(row) {
            state.bands[band].missing -= parts;
        }
    }

    /// Runs a task, and returns the work left in the tile that it read.
    fn run(&self, task: Task, painter: &mut Option<Painter<S>>) -> Result<usize, Error> {
        match task {
            Task::Read { tile, row, queued } => return self.read(tile, row, queued),
            Task::Paint(tile) => {
                let new = || Painter::new(self.f.bit_depth, (self.f.sub_x, self.f.sub_y));
                self.paint(tile, painter.get_or_insert_with(new));
            }
            Task::Deblock(band) => {
                if let Some(limits) = &self.limits {
                    let band = &mut *lock(&self.bands[band]);
                    let samples = &mut band.samples;
                    let f = band.f.as_ref().ok_or(MISSING)?;
                    f.deblock_band(samples, &self.levels, limits);
                }
            }
            Task::Seam(band) => self.seam(band)?,
            Task::Cdef(band) => self.cdef(band)?,
            Task::Restore(band) => self.restore(band)?,
            Task::Emit(num) => {
                lock(&self.bands[num]).f = None;
                *lock(&self.edges[num]) = None;
            }
        }
        Ok(0)
    }

    fn read(&self, num: usize, row: usize, queued: bool) -> Result<usize, Error> {
        let mut slot = lock(&self.tiles[num].reader);
        let mut tile = match slot.take() {
            Some(tile) => tile,
            None => {
                let tile = &self.frame.tiles[num];
                let f = Box::new(self.f.tile_state(tile, !self.whole));
                *lock(&self.tiles[num].planes) = tile_planes(&f, self.sb4);
                let painter = Painter::new(f.bit_depth, (f.sub_x, f.sub_y));
                TileDecoder::new(f, tile, painter)?
            }
        };
        if queued {
            let mut queue = Queue::default();
            queue.row.batch = lock(&self.state).spare.pop().unwrap_or_default();
            tile.queue = Some(queue);
            let mut left = (tile.col_end - tile.col_start).div_ceil(self.sb4);
            tile.decode_row_with(row, self.sb4, |tile| {
                left -= 1;
                let queue = tile.queue.get_or_insert_default();
                let batch = std::mem::take(&mut queue.row.batch);
                let mut state = lock(&self.state);
                if left > 0 {
                    // A batch that grows leaves memory behind, which costs as much as itself.
                    let spare = state.spare.pop();
                    queue.row.batch = spare.unwrap_or_else(|| batch.like());
                }
                let progress = &mut state.tiles[num];
                progress
                    .batches
                    .push_back((batch, (left == 0).then_some(row)));
                let ready = !progress.painting && progress.batches.len() >= self.paint_from();
                if ready && state.idle > 0 {
                    self.changed.notify_one();
                }
            })?;
        } else {
            tile.queue = None;
            let mut planes = lock(&self.tiles[num].planes);
            tile.f.planes = std::mem::take(&mut planes);
            let read = tile.decode_row(row, self.sb4);
            *planes = std::mem::take(&mut tile.f.planes);
            read?;
            self.give(num, row, &mut planes);
        }
        for band in self.bands_of(row) {
            let new = || {
                let rows = band * BAND4..((band + 1) * BAND4).min(self.f.mi_rows);
                FrameState::for_row_merge(
                    self.f.seq,
                    self.f.fh,
                    self.f.cdfs.clone(),
                    rows,
                    0..self.f.mi_cols,
                )
            };
            let f = &mut lock(&self.bands[band]).f;
            f.get_or_insert_with(new).merge_filter_only(&tile.f);
        }
        if self.restores {
            let mut units = lock(&self.lr_units);
            for (plane, index, unit) in tile.f.lr_written.drain(..) {
                units[plane][index] = unit;
            }
        }
        if row + self.sb4 < tile.row_end {
            let units = (tile.row_end - row - self.sb4) * (tile.col_end - tile.col_start);
            let left = cost(tile.sd.left(), units);
            *slot = Some(tile);
            return Ok(left);
        }
        tile.sd.finish()?;
        if keeps_cdfs(self.f.fh, num) {
            *lock(&self.cdfs) = Some(tile.cdf);
        }
        if self.whole {
            *lock(&self.tiles[num].f) = Some(tile.f);
        }
        Ok(0)
    }

    /// Paints what is queued of a tile until there is no more.
    fn paint(&self, num: usize, painter: &mut Painter<S>) {
        let mut planes = lock(&self.tiles[num].planes);
        loop {
            let mut state = lock(&self.state);
            let tile = &mut state.tiles[num];
            let Some((mut batch, ends)) = tile.batches.pop_front() else {
                tile.painting = false;
                state.retire(num);
                return;
            };
            drop(state);
            painter.batch(&mut planes, &mc::Refs::default(), &batch);
            batch.ops.clear();
            batch.coefs.clear();
            batch.indices.clear();
            if let Some(row) = ends {
                self.give(num, row, &mut planes);
            }
            let mut state = lock(&self.state);
            state.spare.push(batch);
            if let Some(row) = ends {
                self.fill(&mut state, row, 1);
                self.wake(&state);
            }
        }
    }

    /// Copies the row of superblocks that starts at `row` from the planes of a tile to the bands,
    /// and makes the planes ready for the next one.
    fn give(&self, num: usize, row: usize, planes: &mut Vec<Plane<S>>) {
        let info = &self.frame.header.tile_info;
        let col = self.frame.tiles[num].col as usize;
        let cols = info.mi_col_starts[col] as usize..info.mi_col_starts[col + 1] as usize;
        for band in self.bands_of(row) {
            let mut band = lock(&self.bands[band]);
            for (num, (to, from)) in band.samples.iter_mut().zip(&*planes).enumerate() {
                let sx = self.f.sub(num).0;
                let end = ((cols.end * 4) >> sx).min(to.stride);
                copy_rect(
                    to.data,
                    (to.stride, to.first, 0),
                    &from.data,
                    (from.stride, from.y0, from.x0),
                    &(to.first..to.first + to.rows()),
                    &((cols.start * 4) >> sx..end),
                );
            }
        }
        let tile_row = self.frame.tiles[num].row as usize;
        if row + self.sb4 >= info.mi_row_starts[tile_row + 1] as usize {
            *planes = Vec::new();
        }
        if self.f.fh.allow_intrabc {
            return;
        }
        for (num, plane) in planes.iter_mut().enumerate() {
            let last = (((row + self.sb4) * 4) >> self.f.sub(num).1) - 1;
            let at = (last - plane.y0) * plane.stride;
            plane.data.copy_within(at..at + plane.stride, 0);
            plane.y0 = last;
        }
    }

    fn seam(&self, num: usize) -> Result<(), Error> {
        let above = &mut *lock(&self.bands[num - 1]);
        let below = &mut *lock(&self.bands[num]);
        let (samples, after) = (&mut above.samples, &mut below.samples);
        if let Some(limits) = &self.limits {
            let (before, f) = (above.f.as_ref(), below.f.as_ref());
            let (before, f) = (before.ok_or(MISSING)?, f.ok_or(MISSING)?);
            f.deblock_seam(before, samples, after, &self.levels, limits);
        }
        if self.cdef {
            let last = |band: &Band<'_, S>| band.data[band.data.len() - 2 * band.stride..].to_vec();
            let first = |band: &Band<'_, S>| band.data[..2 * band.stride].to_vec();
            *lock(&self.seams[num]) = [
                samples.iter().map(last).collect(),
                after.iter().map(first).collect(),
            ];
        }
        Ok(())
    }

    fn cdef(&self, num: usize) -> Result<(), Error> {
        let band = &mut *lock(&self.bands[num]);
        let f = band.f.as_ref().ok_or(MISSING)?;
        let samples = &mut band.samples;
        if self.restores {
            *lock(&self.edges[num]) = Some(Arc::new(f.row_edges(samples)));
        }
        if self.cdef {
            let before = std::mem::take(&mut lock(&self.seams[num])[0]);
            let after = std::mem::take(&mut lock(&self.seams[num + 1])[1]);
            let (before, after): (Vec<_>, Vec<_>) = (
                before.iter().map(|e| &e[..]).collect(),
                after.iter().map(|e| &e[..]).collect(),
            );
            f.cdef_band_with_edges(samples, &before, &after);
        }
        Ok(())
    }

    fn restore(&self, num: usize) -> Result<(), Error> {
        let edges = |num: usize| lock(&self.edges[num]).clone().ok_or(MISSING);
        let before = num.checked_sub(1);
        let mut above = before.map(|num| lock(&self.bands[num]));
        let mut band = lock(&self.bands[num]);
        let units = lock(&self.lr_units).clone();
        self.f.restore_row(
            &units,
            above.as_mut().map(|above| &mut above.samples[..]),
            &mut band.samples,
            before.map(edges).transpose()?.as_deref(),
            &*edges(num)?,
            num + 1 == self.bands.len(),
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_in_place() {
        for (width, height, more) in [(1, 1, 7), (5, 3, 3), (9, 64, 7), (100, 37, 4), (8, 8, 0)] {
            for threads in [1, 2, 3, 10, 70] {
                let stride = width + more;
                let data: Vec<u16> = (0..(stride * (height + 2)) as u16).collect();
                let shown = data.chunks(stride).take(height);
                let expected: Vec<_> = shown.flat_map(|row| &row[..width]).copied().collect();
                let plane = Plane {
                    data,
                    stride,
                    x0: 0,
                    y0: 0,
                };
                let mut planes = [plane];
                pack(&mut planes, &[(width, height)], threads);
                assert_eq!(planes[0].stride, width);
                assert!(planes[0].data[..width * height] == expected);
            }
        }
    }

    /// The streams of `tests/streams`, whole and damaged, give on threads what they give on one.
    #[test]
    fn threads_change_nothing() {
        let on = |frame: &CodedFrame<'_>, threads: usize| {
            let (slots, out) = (Default::default(), RefFrame::new(frame, WHOLE));
            if threads == 1 {
                decode_coded(
                    frame,
                    &slots,
                    1,
                    DEFAULT_MAX_PIXELS,
                    Less::default(),
                    &out,
                    &mut Spare::default(),
                )
            } else if frame.sequence.color.bit_depth == 8 {
                decode::<u8>(frame, &slots, threads, DEFAULT_MAX_PIXELS, &out)
            } else {
                decode::<u16>(frame, &slots, threads, DEFAULT_MAX_PIXELS, &out)
            }
        };
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/streams");
        let mut damaged = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "obu") {
                continue;
            }
            let data = std::fs::read(&path).unwrap();
            let mut frame = crate::frames(&data, &[]).unwrap().swap_remove(0);
            assert!(frame.header.is_intra(), "{path:?}");
            let last = frame.tiles.len() - 1;
            let bytes = frame.tiles[last].data;
            let mut noise = bytes.to_vec();
            for byte in noise.iter_mut().skip(bytes.len() / 2).step_by(3) {
                *byte ^= 0x5a;
            }
            for data in [bytes, &noise, &bytes[..bytes.len() / 2], &bytes[..1]] {
                frame.tiles[last].data = data;
                let expected = on(&frame, 1).ok();
                damaged += usize::from(expected.is_none());
                for threads in [2, 5, 16] {
                    let got = on(&frame, threads).ok();
                    assert!(got == expected, "{path:?}, {threads} threads");
                }
            }
        }
        assert!(damaged > 0);
    }
}
