#![forbid(unsafe_code)]

//! Panel update planning shared by the device runtime and simulator.
//!
//! One crate rather than one source file compiled twice, so the two cannot
//! drift on which region is refreshed with which waveform: the simulator's
//! answer is the runtime's answer because it is the same code.

use kobo_ui::{tone, Rect, Surface};

pub const PANEL_CLEAN_INTERVAL: u32 = 8;

/// The physical update strategy selected from a frame's changed pixels.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PanelWaveform {
    /// Fast, two-level feedback for changes containing only black and white.
    Du,
    /// Sixteen-level partial refresh for text and images containing grey.
    Gl16,
    /// Full sixteen-level refresh that clears accumulated residue.
    Gc16,
    /// A region whose pixels carry colour, on a panel that can show it.
    ///
    /// Runs the same sixteen-level waveform as [`Self::Gc16`]. The
    /// controller's colour-specific waveforms are not present in every
    /// firmware's waveform table, and a missing one fails after the ioctl has
    /// returned success, so the difference is carried in the update flags
    /// instead. A greyscale panel downgrades this to a quality update.
    Colour,
}

impl PanelWaveform {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Du => "DU",
            Self::Gl16 => "GL16",
            Self::Gc16 => "GC16",
            Self::Colour => "COLOUR",
        }
    }

    /// Whether the runtime should write the region's colour plane rather than
    /// its grey one.
    #[must_use]
    pub const fn writes_colour(self) -> bool {
        matches!(self, Self::Colour)
    }
}

/// One region the runtime will ask the panel controller to update.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameRegion {
    pub region: Rect,
    pub waveform: PanelWaveform,
}

/// One logical frame, which may use several panel regions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrameTransition {
    /// The box containing every region, retained for diagnostics.
    pub region: Rect,
    /// The slowest waveform used by any region, retained for diagnostics.
    pub waveform: PanelWaveform,
    pub regions: Vec<FrameRegion>,
    pub full: bool,
    /// One-based number of the refresh in this session.
    pub refresh: u64,
    /// Pixels that will have been repainted since the last cleaning refresh,
    /// once this transition has been applied. Zero directly after a clean.
    pub dirty: u64,
}

/// How many pixels are compared at once: two of the processor's vector
/// registers.
const BLOCK: usize = 32;

/// Nearby changes are cheaper as one panel update than as many tiny updates.
const DAMAGE_JOIN_GAP: i32 = 8;
/// Prevents one frame from exhausting either the runtime or controller queue.
const MAX_FRAME_REGIONS: usize = 8;
/// Shortest side of one partial panel update.
///
/// Update regions a single pixel wide or tall have been observed to upset
/// e-ink controller drivers, up to soft-locking some of them. Every planned
/// region keeps both sides at least this long, growing over neighbouring
/// unchanged pixels when the damage itself is thinner.
const MIN_REGION_SIDE: i32 = 2;
/// Every planned region starts and ends on this pixel grid.
///
/// Panel controllers work on pixel groups rather than single pixels, and a
/// region whose edge falls inside a group has been seen to come up one pixel
/// short of the requested edge, leaving a stale seam. Snapping both axes to
/// the grid removes the seam whichever way the panel is rotated, and makes
/// neighbouring regions overlap so they merge into one update instead of two
/// updates the controller has to serialise.
const REGION_ALIGNMENT: i32 = 8;

/// Shared state machine for choosing Kobo panel transitions.
///
/// The device runtime and simulator both use this exact planner. Physics such
/// as visible residue remains a simulator approximation, but the changed
/// rectangle, waveform and cleaning cadence cannot drift from the device.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FramePlanner {
    width: usize,
    height: usize,
    previous: Vec<u8>,
    dirty: u64,
    refreshes: u64,
    started: bool,
}

impl FramePlanner {
    #[must_use]
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            previous: vec![tone::INK; width.saturating_mul(height)],
            dirty: 0,
            refreshes: 0,
            started: false,
        }
    }

    /// A failed submission leaves physical contents uncertain. Preserve the
    /// sequence number but require a whole-panel cleaning update next time.
    pub fn invalidate(&mut self) {
        self.started = false;
    }

    /// Plans the next update without changing planner state.
    ///
    /// Returning `None` means the surface is the wrong size or no pixel has
    /// changed. Call [`Self::commit`] only after the update succeeds.
    #[must_use]
    pub fn plan(&self, surface: &Surface) -> Option<FrameTransition> {
        if !self.matches(surface) {
            return None;
        }
        let whole = self.whole()?;
        let (regions, dirty, cleaning) = if self.started {
            let (changed, flipped) = self.changed_regions(surface)?;
            // The budget is checked before this update is added to it, so that
            // a full panel's worth of repainting still buys exactly
            // PANEL_CLEAN_INTERVAL updates before anything flashes, as it did
            // when updates rather than pixels were being counted.
            if self.dirty >= self.clean_after() {
                (
                    vec![FrameRegion {
                        region: whole,
                        waveform: Self::clean_waveform(surface),
                    }],
                    0,
                    true,
                )
            } else {
                (
                    changed
                        .into_iter()
                        .map(|region| FrameRegion {
                            region,
                            waveform: if surface.region_has_colour(region) {
                                PanelWaveform::Colour
                            } else if self.two_level_transition(surface, region) {
                                PanelWaveform::Du
                            } else {
                                PanelWaveform::Gl16
                            },
                        })
                        .collect(),
                    self.dirty.saturating_add(flipped),
                    false,
                )
            }
        } else {
            (
                vec![FrameRegion {
                    region: whole,
                    waveform: Self::clean_waveform(surface),
                }],
                0,
                true,
            )
        };
        self.transition(regions, dirty, cleaning)
    }

    /// Plans the next update as [`Self::plan`] does, cleaning every region
    /// it repaints.
    ///
    /// For taking away something that lay over the page, such as the
    /// runtime's notice card. A partial waveform over a rectangle that was a
    /// card a moment ago leaves its outline on the panel; the full waveform
    /// on just that rectangle costs one short flash where the card was and
    /// leaves nothing behind.
    #[must_use]
    pub fn plan_clean(&self, surface: &Surface) -> Option<FrameTransition> {
        let mut transition = self.plan(surface)?;
        for update in &mut transition.regions {
            if update.waveform != PanelWaveform::Colour {
                update.waveform = PanelWaveform::Gc16;
            }
        }
        if transition.waveform != PanelWaveform::Colour {
            transition.waveform = PanelWaveform::Gc16;
        }
        Some(transition)
    }

    /// Plans an update for a region whose pixels and waveform are already
    /// known by the caller.
    ///
    /// This path does not compare the full surface. It is intended for direct
    /// interaction feedback where the renderer has just changed one known
    /// rectangle. The ordinary planner remains responsible for application
    /// frames whose damage is not known in advance.
    #[must_use]
    pub fn plan_damage(
        &self,
        surface: &Surface,
        damage: Rect,
        waveform: PanelWaveform,
    ) -> Option<FrameTransition> {
        if !self.matches(surface) {
            return None;
        }
        let whole = self.whole()?;
        if !self.started || self.dirty >= self.clean_after() {
            return self.transition(
                vec![FrameRegion {
                    region: whole,
                    waveform: Self::clean_waveform(surface),
                }],
                0,
                true,
            );
        }
        let region = Self::align_to_panel(damage.intersection(whole)?, whole);
        // The waveform still follows the pixels themselves. A two-level
        // waveform over antialiased grey would crush edges that no later
        // frame comparison could repair, because committing this update
        // marks the rectangle current. The same holds for colour: a grey
        // write over a tinted control would commit its luminance as current,
        // and repainting the identical screen afterwards would find nothing
        // to redraw, leaving a grey rectangle in the bar until something else
        // repainted it. So a region holding colour is written in colour,
        // whatever feedback asked for.
        let waveform = if surface.region_has_colour(region) {
            PanelWaveform::Colour
        } else if waveform == PanelWaveform::Du && !self.two_level_transition(surface, region) {
            PanelWaveform::Gl16
        } else {
            waveform
        };
        let area = u64::try_from(region.width)
            .ok()?
            .saturating_mul(u64::try_from(region.height).ok()?);
        self.transition(
            vec![FrameRegion { region, waveform }],
            self.dirty.saturating_add(area),
            false,
        )
    }

    /// The waveform for a refresh that repaints the whole panel.
    ///
    /// A whole panel carrying a colour picture has to be repainted in colour
    /// or the picture comes back grey.
    fn clean_waveform(surface: &Surface) -> PanelWaveform {
        if surface.has_colour() {
            PanelWaveform::Colour
        } else {
            PanelWaveform::Gc16
        }
    }

    /// Records a successfully applied transition.
    pub fn commit(&mut self, surface: &Surface, transition: &FrameTransition) -> bool {
        if !self.matches(surface) || transition.refresh != self.refreshes.saturating_add(1) {
            return false;
        }
        // Everything that differs is inside the regions, whether they were
        // named by the caller or found by comparing, so they are all that has
        // to be remembered.
        if transition.full {
            self.previous.copy_from_slice(&surface.pixels);
        } else {
            for update in &transition.regions {
                if !Self::copy_region(
                    self.width,
                    self.height,
                    &mut self.previous,
                    &surface.pixels,
                    update.region,
                ) {
                    return false;
                }
            }
        }
        self.dirty = transition.dirty;
        self.refreshes = transition.refresh;
        self.started = true;
        true
    }

    /// Records the part of a transition that was applied, when the panel was
    /// still busy where the rest of it goes.
    ///
    /// Only `applied` is remembered as shown, so planning the same surface
    /// again finds exactly what is still owed. Only its changed pixels count
    /// towards the next clean for the same reason: the rest are counted when
    /// they are shown, and counting them twice would bring the flash forward.
    pub fn commit_part(
        &mut self,
        surface: &Surface,
        transition: &FrameTransition,
        applied: &[FrameRegion],
    ) -> bool {
        if applied.len() == transition.regions.len() {
            return self.commit(surface, transition);
        }
        if applied.is_empty() || transition.full || !self.matches(surface) {
            return false;
        }
        let flipped = applied
            .iter()
            .filter_map(|update| self.rows(update.region))
            .flatten()
            .map(|row| Self::count_changes(&surface.pixels[row.clone()], &self.previous[row]))
            .sum();
        self.commit(
            surface,
            &FrameTransition {
                regions: applied.to_vec(),
                dirty: self.dirty.saturating_add(flipped),
                ..transition.clone()
            },
        )
    }

    /// Whether the panel already shows `region` as `surface` has it.
    #[must_use]
    pub fn shows(&self, surface: &Surface, region: Rect) -> bool {
        self.started
            && self.matches(surface)
            && self.rows(region).is_some_and(|mut rows| {
                rows.all(|row| Self::same(&surface.pixels[row.clone()], &self.previous[row]))
            })
    }

    /// The pixels of each row of `region` that is on the panel, as ranges
    /// into a frame.
    fn rows(&self, region: Rect) -> Option<impl Iterator<Item = std::ops::Range<usize>>> {
        let region = region.intersection(self.whole()?)?;
        let left = usize::try_from(region.x).ok()?;
        let top = usize::try_from(region.y).ok()?;
        let across = usize::try_from(region.width).ok()?;
        let down = usize::try_from(region.height).ok()?;
        let width = self.width;
        Some((top..top + down).map(move |y| y * width + left..y * width + left + across))
    }

    #[must_use]
    pub const fn refreshes(&self) -> u64 {
        self.refreshes
    }

    #[must_use]
    /// Pixels repainted since the last cleaning refresh.
    pub const fn dirty(&self) -> u64 {
        self.dirty
    }

    /// Whether this planner can plan updates for `surface` at all.
    ///
    /// A planner handed from one owner of the panel to another is only useful
    /// if it was built for the same surface. One that is not plans nothing,
    /// ever, so the receiver checks before keeping it.
    #[must_use]
    pub fn fits(&self, surface: &Surface) -> bool {
        self.matches(surface)
    }

    fn matches(&self, surface: &Surface) -> bool {
        surface.width == self.width
            && surface.height == self.height
            && surface.pixels.len() == self.previous.len()
    }

    fn whole(&self) -> Option<Rect> {
        Some(Rect {
            x: 0,
            y: 0,
            width: i32::try_from(self.width).ok()?,
            height: i32::try_from(self.height).ok()?,
        })
    }

    // `cleaning` is passed rather than read back off the waveform: a colour
    // region is planned both for a whole-panel cleaning refresh and for a
    // partial one, so the waveform alone no longer says which this is, and
    // sending UPDATE_MODE_FULL for a partial region would flash the panel on
    // every colour change.
    fn transition(
        &self,
        regions: Vec<FrameRegion>,
        dirty: u64,
        cleaning: bool,
    ) -> Option<FrameTransition> {
        let region = Self::bounding_region(&regions)?;
        let waveform = regions
            .iter()
            .map(|update| update.waveform)
            .max_by_key(|waveform| match waveform {
                PanelWaveform::Du => 0,
                PanelWaveform::Gl16 => 1,
                PanelWaveform::Gc16 => 2,
                PanelWaveform::Colour => 3,
            })?;
        Some(FrameTransition {
            region,
            waveform,
            full: cleaning,
            regions,
            refresh: self.refreshes.saturating_add(1),
            dirty,
        })
    }

    /// Changed regions and the exact number of pixels that changed.
    ///
    /// Whole-row slice comparisons find the vertical bounds using the library
    /// comparison path. Pixel scanning then runs only on rows that differ.
    fn changed_regions(&self, surface: &Surface) -> Option<(Vec<Rect>, u64)> {
        let current_rows = surface.pixels.chunks_exact(self.width);
        let previous_rows = self.previous.chunks_exact(self.width);
        let top = current_rows
            .clone()
            .zip(previous_rows.clone())
            .position(|(current, previous)| !Self::same(current, previous))?;
        let bottom = current_rows
            .clone()
            .zip(previous_rows.clone())
            .rposition(|(current, previous)| !Self::same(current, previous))?;
        let mut regions = Vec::new();
        let mut flipped = 0_u64;
        for y in top..=bottom {
            let current = surface.pixels.get(y * self.width..(y + 1) * self.width)?;
            let previous = self.previous.get(y * self.width..(y + 1) * self.width)?;
            if Self::same(current, previous) {
                continue;
            }
            let mut x = 0;
            while let Some(start) = Self::next_change(current, previous, x) {
                let last_changed = Self::last_change_near(current, previous, start);
                flipped += Self::count_changes(
                    &current[start..=last_changed],
                    &previous[start..=last_changed],
                );
                Self::merge_row_span(
                    &mut regions,
                    Rect {
                        x: i32::try_from(start).ok()?,
                        y: i32::try_from(y).ok()?,
                        width: i32::try_from(last_changed - start + 1).ok()?,
                        height: 1,
                    },
                );
                x = last_changed + 1;
            }
        }
        Self::limit_regions(&mut regions);
        let whole = self.whole()?;
        // Snapping to the grid can make regions touch that were apart before,
        // so they are merged once more rather than submitted overlapping.
        let mut aligned = Vec::with_capacity(regions.len());
        for region in regions {
            Self::merge_region(&mut aligned, Self::align_to_panel(region, whole));
        }
        aligned.sort_by_key(|region| (region.y, region.x));
        Some((aligned, flipped))
    }

    /// Whether two rows hold the same pixels.
    ///
    /// Written out rather than left to `==`, which on a reader goes through a
    /// comparison of one byte at a time: two identical frames took nine
    /// milliseconds to be found identical.
    fn same(current: &[u8], previous: &[u8]) -> bool {
        let (now, before) = (current.chunks_exact(BLOCK), previous.chunks_exact(BLOCK));
        current.len() == previous.len()
            && now.remainder() == before.remainder()
            && now
                .zip(before)
                .all(|(now, before)| Self::same_block(now, before))
    }

    /// Whether two blocks of [`BLOCK`] pixels are the same, without stopping
    /// at the first difference, so the compiler can compare them whole.
    #[inline]
    fn same_block(now: &[u8], before: &[u8]) -> bool {
        now.iter()
            .zip(before)
            .fold(0, |apart, (now, before)| apart | (now ^ before))
            == 0
    }

    /// The first pixel from `x` on that differs between two rows.
    ///
    /// Most of a changed row is paper in both frames, so it is passed over a
    /// block at a time and only the block holding a change is looked into.
    fn next_change(current: &[u8], previous: &[u8], mut x: usize) -> Option<usize> {
        let (now, before) = (current.get(x..)?, previous.get(x..)?);
        for (now, before) in now.chunks_exact(BLOCK).zip(before.chunks_exact(BLOCK)) {
            if !Self::same_block(now, before) {
                break;
            }
            x += BLOCK;
        }
        current[x..]
            .iter()
            .zip(&previous[x..])
            .position(|(now, before)| now != before)
            .map(|offset| x + offset)
    }

    /// The end of the run of changes that starts at `start`: the last change
    /// with no gap before it wide enough to be cheaper sent as two regions.
    ///
    /// Looks at everything within reach at once and moves to the furthest
    /// change in it, rather than from each changed pixel to the next.
    fn last_change_near(current: &[u8], previous: &[u8], start: usize) -> usize {
        const REACH: usize = DAMAGE_JOIN_GAP as usize + 1;
        let mut last = start;
        loop {
            let from = last + 1;
            let to = (from + REACH).min(current.len());
            let Some(offset) = current[from..to]
                .iter()
                .zip(&previous[from..to])
                .rposition(|(now, before)| now != before)
            else {
                return last;
            };
            last = from + offset;
        }
    }

    fn count_changes(current: &[u8], previous: &[u8]) -> u64 {
        // Counted in bytes a stretch at a time, which the compiler can do
        // several pixels at once.
        const STRETCH: usize = u8::MAX as usize;
        current
            .chunks(STRETCH)
            .zip(previous.chunks(STRETCH))
            .map(|(now, before)| {
                u64::from(
                    now.iter()
                        .zip(before)
                        .fold(0_u8, |count, (now, before)| count + u8::from(now != before)),
                )
            })
            .sum()
    }

    /// Snaps a region's edges outward to the [`REGION_ALIGNMENT`] grid and
    /// grows it to [`MIN_REGION_SIDE`], staying inside `whole`. The extra
    /// pixels are unchanged and merely repainted.
    fn align_to_panel(region: Rect, whole: Rect) -> Rect {
        let far_x = whole.x.saturating_add(whole.width);
        let far_y = whole.y.saturating_add(whole.height);
        let left = Self::snap_down(region.x).max(whole.x);
        let top = Self::snap_down(region.y).max(whole.y);
        let right = Self::snap_up(region.x.saturating_add(region.width)).min(far_x);
        let bottom = Self::snap_up(region.y.saturating_add(region.height)).min(far_y);
        Self::widen_to_minimum(
            Rect {
                x: left,
                y: top,
                width: right.saturating_sub(left),
                height: bottom.saturating_sub(top),
            },
            whole,
        )
    }

    fn snap_down(edge: i32) -> i32 {
        edge.saturating_sub(edge.rem_euclid(REGION_ALIGNMENT))
    }

    fn snap_up(edge: i32) -> i32 {
        let over = edge.rem_euclid(REGION_ALIGNMENT);
        if over == 0 {
            edge
        } else {
            edge.saturating_add(REGION_ALIGNMENT - over)
        }
    }

    /// Grows a thin region to [`MIN_REGION_SIDE`] on each side, staying
    /// inside `whole`. The extra pixels are unchanged and merely repainted.
    fn widen_to_minimum(region: Rect, whole: Rect) -> Rect {
        let mut region = region;
        if region.width < MIN_REGION_SIDE && whole.width >= MIN_REGION_SIDE {
            region.width = MIN_REGION_SIDE;
            region.x = region
                .x
                .min(whole.x.saturating_add(whole.width) - MIN_REGION_SIDE);
        }
        if region.height < MIN_REGION_SIDE && whole.height >= MIN_REGION_SIDE {
            region.height = MIN_REGION_SIDE;
            region.y = region
                .y
                .min(whole.y.saturating_add(whole.height) - MIN_REGION_SIDE);
        }
        region
    }

    fn merge_region(regions: &mut Vec<Rect>, incoming: Rect) {
        // Regions already held are never near one another, so a box that did
        // not grow has nothing further to join.
        Self::join(regions, incoming, |found, joined| found == joined);
    }

    /// [`Self::merge_region`] for a span one row tall, when spans arrive from
    /// the top row down.
    ///
    /// Everything held reaches no lower than this row, so a box that only
    /// grew taller is still no nearer to anything than it was before. That is
    /// nearly every span of a page of text: the next row of the same word.
    fn merge_row_span(regions: &mut Vec<Rect>, span: Rect) {
        Self::join(regions, span, |found, joined| {
            found.x == joined.x && found.width == joined.width
        });
    }

    fn join(regions: &mut Vec<Rect>, mut incoming: Rect, settled: impl Fn(Rect, Rect) -> bool) {
        let mut index = 0;
        while index < regions.len() {
            if Self::regions_are_near(regions[index], incoming) {
                let found = regions.swap_remove(index);
                incoming = Self::union(found, incoming);
                if settled(found, incoming) {
                    break;
                }
                index = 0;
            } else {
                index += 1;
            }
        }
        regions.push(incoming);
    }

    fn regions_are_near(left: Rect, right: Rect) -> bool {
        // Rows first: spans arrive from the top of the panel down, so most
        // regions are out of reach above and one comparison says so.
        let reach = |region: Rect| {
            (
                region
                    .x
                    .saturating_add(region.width)
                    .saturating_add(DAMAGE_JOIN_GAP),
                region
                    .y
                    .saturating_add(region.height)
                    .saturating_add(DAMAGE_JOIN_GAP),
            )
        };
        let (left_x, left_y) = reach(left);
        if left_y < right.y {
            return false;
        }
        let (right_x, right_y) = reach(right);
        right_y >= left.y && left_x >= right.x && right_x >= left.x
    }

    fn union(left: Rect, right: Rect) -> Rect {
        let x = left.x.min(right.x);
        let y = left.y.min(right.y);
        let far_x = left
            .x
            .saturating_add(left.width)
            .max(right.x.saturating_add(right.width));
        let far_y = left
            .y
            .saturating_add(left.height)
            .max(right.y.saturating_add(right.height));
        Rect {
            x,
            y,
            width: far_x.saturating_sub(x),
            height: far_y.saturating_sub(y),
        }
    }

    fn bounding_region(regions: &[FrameRegion]) -> Option<Rect> {
        regions
            .iter()
            .map(|update| update.region)
            .reduce(Self::union)
    }

    fn limit_regions(regions: &mut Vec<Rect>) {
        while regions.len() > MAX_FRAME_REGIONS {
            let mut best = None;
            for left in 0..regions.len() {
                for right in left + 1..regions.len() {
                    let union = Self::union(regions[left], regions[right]);
                    let cost = Self::area(union)
                        .saturating_sub(Self::area(regions[left]))
                        .saturating_sub(Self::area(regions[right]));
                    if best.is_none_or(|(_, _, best_cost)| cost < best_cost) {
                        best = Some((left, right, cost));
                    }
                }
            }
            let Some((left, right, _)) = best else {
                break;
            };
            let combined = Self::union(regions[left], regions[right]);
            regions.swap_remove(right);
            regions.swap_remove(left);
            regions.push(combined);
        }
    }

    fn area(region: Rect) -> u64 {
        u64::try_from(region.width)
            .unwrap_or(0)
            .saturating_mul(u64::try_from(region.height).unwrap_or(0))
    }

    fn copy_region(
        width: usize,
        height: usize,
        destination: &mut [u8],
        source: &[u8],
        region: Rect,
    ) -> bool {
        let Some(region) = region.intersection(Rect {
            x: 0,
            y: 0,
            width: i32::try_from(width).unwrap_or(i32::MAX),
            height: i32::try_from(height).unwrap_or(i32::MAX),
        }) else {
            return false;
        };
        let (Ok(x), Ok(y), Ok(region_width), Ok(region_height)) = (
            usize::try_from(region.x),
            usize::try_from(region.y),
            usize::try_from(region.width),
            usize::try_from(region.height),
        ) else {
            return false;
        };
        for row in y..y.saturating_add(region_height) {
            let start = row.saturating_mul(width).saturating_add(x);
            let end = start.saturating_add(region_width);
            let (Some(to), Some(from)) = (destination.get_mut(start..end), source.get(start..end))
            else {
                return false;
            };
            to.copy_from_slice(from);
        }
        true
    }

    /// Changed pixels that may accumulate before the panel is cleaned.
    fn clean_after(&self) -> u64 {
        (self.width as u64)
            .saturating_mul(self.height as u64)
            .saturating_mul(u64::from(PANEL_CLEAN_INTERVAL))
    }

    /// Whether every pixel in `region` is black or white both before and
    /// after this frame.
    ///
    /// A two-level waveform is only clean for a two-level transition. Its
    /// drive is tuned for black-to-white and white-to-black; started from a
    /// grey it stops short and leaves the grey's outline behind, which is how
    /// erased antialiased text reads as a faint copy of the old screen.
    /// Checking only the new pixels missed exactly that case.
    fn two_level_transition(&self, surface: &Surface, region: Rect) -> bool {
        !Self::has_grey_in(&self.previous, self.width, region)
            && !Self::has_grey_in(&surface.pixels, surface.width, region)
    }

    fn has_grey_in(pixels: &[u8], width: usize, region: Rect) -> bool {
        let Ok(left) = usize::try_from(region.x) else {
            return false;
        };
        let Ok(top) = usize::try_from(region.y) else {
            return false;
        };
        let Ok(region_width) = usize::try_from(region.width) else {
            return false;
        };
        let Ok(height) = usize::try_from(region.height) else {
            return false;
        };
        (top..top.saturating_add(height)).any(|y| {
            let start = y.saturating_mul(width).saturating_add(left);
            let end = start.saturating_add(region_width);
            pixels
                .get(start..end)
                .unwrap_or(&[])
                .iter()
                .any(|tone| *tone != tone::INK && *tone != tone::PAPER)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{FramePlanner, PanelWaveform, MAX_FRAME_REGIONS, MIN_REGION_SIDE};
    use kobo_ui::{tone, Rect, Surface};

    fn started(width: usize, height: usize) -> (FramePlanner, Surface) {
        let mut planner = FramePlanner::new(width, height);
        let frame = Surface::new(width, height);
        let first = planner.plan(&frame).expect("first frame");
        assert!(first.full);
        assert!(planner.commit(&frame, &first));
        (planner, frame)
    }

    // kobo-ui keeps a parallel planner that nothing drives any more, and the
    // colour tests live over there. This is the planner the runtime actually
    // calls, so colour has to be proved here or it is proved nowhere.
    #[test]
    fn a_planner_handed_on_after_the_splash_plans_the_next_screen_as_a_change() {
        // The splash is the panel's one cleaning flash. The planner that drew
        // it goes on to plan the launcher, which then needs no second flash.
        let (planner, mut launcher) = started(64, 64);
        for y in 10..20 {
            for x in 8..40 {
                launcher.pixels[y * 64 + x] = tone::INK;
            }
        }
        let next = planner.plan(&launcher).expect("the launcher differs");
        assert!(!next.full, "the second screen must not flash the panel");
        assert!(planner.fits(&launcher));
        assert!(!planner.fits(&Surface::new(32, 64)));
    }

    #[test]
    fn taking_a_card_away_cleans_only_where_it_was() {
        let (mut planner, page) = started(64, 64);
        let mut covered = page.clone();
        for y in 4..20 {
            for x in 8..56 {
                covered.pixels[y * 64 + x] = if y == 4 { tone::INK } else { 170 };
            }
        }
        let shown = planner.plan(&covered).expect("the card is a change");
        assert!(!shown.full);
        assert!(shown
            .regions
            .iter()
            .all(|update| update.waveform != PanelWaveform::Gc16));
        assert!(planner.commit(&covered, &shown));
        let gone = planner
            .plan_clean(&page)
            .expect("the card going is a change");
        assert!(!gone.full, "only the card's rectangle flashes");
        assert!(gone
            .regions
            .iter()
            .all(|update| update.waveform == PanelWaveform::Gc16
                && update.region.y <= 4
                && update.region.y + update.region.height >= 20));
        assert!(planner.commit(&page, &gone));
        assert!(planner.plan_clean(&page).is_none(), "nothing left to clean");
    }

    #[test]
    fn uncertain_panel_requires_cleaning_without_resetting_sequence() {
        let (mut planner, frame) = started(32, 32);
        let before = planner.refreshes();
        planner.invalidate();
        let retry = planner
            .plan(&frame)
            .expect("even identical desired pixels need cleaning");
        assert!(retry.full);
        assert_eq!(retry.refresh, before + 1);
        assert!(planner.commit(&frame, &retry));
        assert!(planner.plan(&frame).is_none());
    }

    #[test]
    fn a_colour_region_is_planned_in_colour_and_stays_partial() {
        let (mut planner, mut frame) = started(8, 4);
        frame.blend_colour(3, 2, [200, 20, 20], 255);

        let colour = planner.plan(&frame).expect("colour changed");
        assert_eq!(colour.regions[0].waveform, PanelWaveform::Colour);
        assert!(
            !colour.full,
            "a partial colour update must not flash the whole panel"
        );
        assert!(planner.commit(&frame, &colour));
    }

    // Pressing a control on a tinted bar inverts its rectangle and asks for
    // the fast two-level waveform; releasing it paints the rectangle back. If
    // either write went out as grey the planner would commit that grey as
    // what the panel shows, and the repaint of the unchanged screen would
    // find no difference and leave the hole.
    #[test]
    fn feedback_over_a_tinted_control_is_written_in_colour_and_restored_in_colour() {
        // Large enough that the two rectangles stay apart once each is
        // aligned to the panel's update grid.
        let (mut planner, mut frame) = started(64, 64);
        let bar = Rect {
            x: 0,
            y: 0,
            width: 64,
            height: 16,
        };
        for y in 0..16 {
            for x in 0..64 {
                frame.blend_colour(x, y, [0xFF, 0x88, 0x33], 255);
            }
        }
        let shown = planner.plan(&frame).expect("the bar appears");
        assert!(planner.commit(&frame, &shown));

        let mut pressed = frame.clone();
        pressed.invert_rect(bar);
        let down = planner
            .plan_damage(&pressed, bar, PanelWaveform::Du)
            .expect("press feedback");
        assert_eq!(down.regions[0].waveform, PanelWaveform::Colour);
        assert!(planner.commit(&pressed, &down));

        let up = planner
            .plan_damage(&frame, bar, PanelWaveform::Du)
            .expect("release feedback");
        assert_eq!(up.regions[0].waveform, PanelWaveform::Colour);
        assert!(planner.commit(&frame, &up));
        assert!(
            planner.plan(&frame).is_none(),
            "the restored bar is what the panel shows"
        );

        // A grey control on the same panel keeps the fast waveform.
        let grey = Rect {
            x: 0,
            y: 40,
            width: 64,
            height: 16,
        };
        let mut pressed = frame.clone();
        pressed.invert_rect(grey);
        let down = planner
            .plan_damage(&pressed, grey, PanelWaveform::Du)
            .expect("press feedback");
        assert_eq!(down.regions[0].waveform, PanelWaveform::Du);
    }

    // The reason the grey path is worth a test of its own: a Clara BW has no
    // colour plane, and nothing about it should have moved.
    #[test]
    fn a_grey_frame_is_planned_exactly_as_it_was_before_colour() {
        let (planner, mut frame) = started(32, 32);
        for x in 4..12 {
            frame.pixels[8 * 32 + x] = 128;
        }

        let grey = planner.plan(&frame).expect("grey changed");
        assert!(frame.chroma.is_none(), "a grey frame has no colour plane");
        assert_eq!(grey.regions[0].waveform, PanelWaveform::Gl16);
        assert!(
            grey.regions
                .iter()
                .all(|update| update.waveform != PanelWaveform::Colour),
            "a frame without colour must never plan a colour update"
        );
    }

    // A cleaning refresh repaints the whole panel, and a panel carrying a
    // colour picture has to be repainted in colour or the picture comes back
    // grey.
    #[test]
    fn a_cleaning_refresh_over_colour_is_planned_in_colour() {
        let (mut planner, mut frame) = started(8, 4);
        let mut cleaning = None;
        for step in 0..64 {
            // Both shades are chromatic: a grey triple would leave the frame
            // with no colour at all and prove nothing about the clean.
            let shade = if step % 2 == 0 {
                [200, 20, 20]
            } else {
                [20, 200, 20]
            };
            for y in 0..4 {
                for x in 0..8 {
                    frame.blend_colour(x, y, shade, 255);
                }
            }
            let update = planner.plan(&frame).expect("the panel changed");
            let full = update.full;
            assert!(planner.commit(&frame, &update));
            if full {
                cleaning = Some(update);
                break;
            }
        }
        let cleaning = cleaning.expect("the planner owed the panel a cleaning refresh");
        assert_eq!(cleaning.regions[0].waveform, PanelWaveform::Colour);
    }

    #[test]
    fn erasing_grey_is_not_driven_two_level() {
        // Antialiased text on the panel, then the same area cleared to paper.
        // The new pixels are pure paper, but the transition starts from grey,
        // and a two-level waveform from grey leaves the old text behind.
        let (mut planner, mut frame) = started(32, 32);
        for x in 4..12 {
            frame.pixels[8 * 32 + x] = 128;
        }
        let text = planner.plan(&frame).expect("text appears");
        assert_eq!(text.regions[0].waveform, PanelWaveform::Gl16);
        assert!(planner.commit(&frame, &text));

        for x in 4..12 {
            frame.pixels[8 * 32 + x] = tone::PAPER;
        }
        let erased = planner.plan(&frame).expect("text erased");
        assert_eq!(erased.regions.len(), 1);
        assert_eq!(
            erased.regions[0].waveform,
            PanelWaveform::Gl16,
            "clearing grey must use a sixteen-level waveform"
        );

        // Known damage takes the same rule: an inverted control whose old
        // pixels held grey is not driven two-level on release.
        let feedback = planner
            .plan_damage(
                &frame,
                Rect {
                    x: 4,
                    y: 8,
                    width: 8,
                    height: 1,
                },
                PanelWaveform::Du,
            )
            .expect("feedback over previously grey pixels");
        assert_eq!(feedback.regions[0].waveform, PanelWaveform::Gl16);
    }

    #[test]
    fn a_black_and_white_transition_stays_two_level() {
        let (mut planner, mut frame) = started(32, 32);
        frame.pixels[8 * 32 + 8] = tone::INK;
        let drawn = planner.plan(&frame).expect("ink appears");
        assert_eq!(drawn.regions[0].waveform, PanelWaveform::Du);
        assert!(planner.commit(&frame, &drawn));
        frame.pixels[8 * 32 + 8] = tone::PAPER;
        let cleared = planner.plan(&frame).expect("ink erased");
        assert_eq!(cleared.regions[0].waveform, PanelWaveform::Du);
    }

    #[test]
    fn distant_changes_remain_separate_regions() {
        let (planner, mut frame) = started(32, 32);
        frame.pixels[0] = tone::INK;
        frame.pixels[32 * 32 - 1] = tone::INK;
        let update = planner.plan(&frame).expect("two corners");
        assert_eq!(update.regions.len(), 2);
        assert_eq!(update.region.width, 32);
        assert_eq!(update.region.height, 32);
        assert_eq!(update.dirty, 2);
    }

    #[test]
    fn known_damage_does_not_hide_changes_elsewhere() {
        let (mut planner, mut frame) = started(32, 32);
        frame.pixels[4 * 32 + 4] = tone::INK;
        frame.pixels[28 * 32 + 28] = tone::INK;
        let feedback = planner
            .plan_damage(
                &frame,
                Rect {
                    x: 2,
                    y: 2,
                    width: 6,
                    height: 6,
                },
                PanelWaveform::Du,
            )
            .expect("feedback");
        assert!(planner.commit(&frame, &feedback));
        assert_eq!(planner.plan(&frame).expect("remaining").region.x, 24);
    }

    #[test]
    fn known_damage_containing_grey_is_not_driven_two_level() {
        let (planner, mut frame) = started(32, 32);
        frame.pixels[4 * 32 + 4] = tone::INK;
        frame.pixels[4 * 32 + 5] = 128;
        let damage = Rect {
            x: 2,
            y: 2,
            width: 6,
            height: 6,
        };
        let feedback = planner
            .plan_damage(&frame, damage, PanelWaveform::Du)
            .expect("feedback");
        assert_eq!(feedback.regions[0].waveform, PanelWaveform::Gl16);
        assert_eq!(feedback.waveform, PanelWaveform::Gl16);
        assert!(!feedback.full);

        frame.pixels[4 * 32 + 5] = tone::PAPER;
        let pure = planner
            .plan_damage(&frame, damage, PanelWaveform::Du)
            .expect("feedback");
        assert_eq!(pure.regions[0].waveform, PanelWaveform::Du);
    }

    #[test]
    fn one_frame_has_a_bounded_number_of_regions() {
        let (planner, mut frame) = started(256, 32);
        for index in 0..16 {
            frame.pixels[index * 16] = tone::INK;
        }
        let update = planner.plan(&frame).expect("separated changes");
        assert!(update.regions.len() <= MAX_FRAME_REGIONS);
        assert_eq!(update.dirty, 16);
    }

    #[test]
    fn no_region_is_a_single_pixel_wide_or_tall() {
        let (planner, mut frame) = started(32, 32);
        frame.pixels[16 * 32 + 16] = tone::INK;
        let update = planner.plan(&frame).expect("one pixel");
        let region = update.regions[0].region;
        assert!(region.width >= MIN_REGION_SIDE);
        assert!(region.height >= MIN_REGION_SIDE);
        assert!(region.x <= 16 && 16 < region.x + region.width);
        assert!(region.y <= 16 && 16 < region.y + region.height);

        let feedback = planner
            .plan_damage(
                &frame,
                Rect {
                    x: 8,
                    y: 8,
                    width: 1,
                    height: 1,
                },
                PanelWaveform::Du,
            )
            .expect("thin damage");
        let region = feedback.regions[0].region;
        assert!(region.width >= MIN_REGION_SIDE);
        assert!(region.height >= MIN_REGION_SIDE);
    }

    #[test]
    fn an_aligned_region_stays_inside_the_screen() {
        let (planner, mut frame) = started(32, 32);
        frame.pixels[32 * 32 - 1] = tone::INK;
        let update = planner.plan(&frame).expect("corner pixel");
        let region = update.regions[0].region;
        assert_eq!(
            region,
            Rect {
                x: 24,
                y: 24,
                width: 8,
                height: 8,
            }
        );

        // A panel whose size is not a grid multiple clamps the last region
        // to the edge instead of running past it.
        let (planner, mut frame) = started(30, 30);
        frame.pixels[30 * 30 - 1] = tone::INK;
        let update = planner.plan(&frame).expect("corner pixel");
        let region = update.regions[0].region;
        assert_eq!(
            region,
            Rect {
                x: 24,
                y: 24,
                width: 6,
                height: 6,
            }
        );
    }

    #[test]
    fn regions_start_and_end_on_the_panel_grid() {
        let (planner, mut frame) = started(64, 64);
        frame.pixels[21 * 64 + 13] = tone::INK;
        let update = planner.plan(&frame).expect("one pixel");
        assert_eq!(
            update.regions[0].region,
            Rect {
                x: 8,
                y: 16,
                width: 8,
                height: 8,
            }
        );

        let feedback = planner
            .plan_damage(
                &frame,
                Rect {
                    x: 3,
                    y: 5,
                    width: 10,
                    height: 20,
                },
                PanelWaveform::Du,
            )
            .expect("known damage");
        assert_eq!(
            feedback.regions[0].region,
            Rect {
                x: 0,
                y: 0,
                width: 16,
                height: 32,
            }
        );
    }

    #[test]
    fn regions_that_touch_after_alignment_become_one_update() {
        // Two changes a little over the join gap apart stay separate as raw
        // damage, but snapping each to the grid makes them meet.
        let (planner, mut frame) = started(64, 16);
        frame.pixels[4 * 64 + 7] = tone::INK;
        frame.pixels[4 * 64 + 17] = tone::INK;
        let update = planner.plan(&frame).expect("two pixels");
        assert_eq!(update.regions.len(), 1);
        assert_eq!(update.regions[0].region.x, 0);
        assert_eq!(update.regions[0].region.width, 24);
        assert_eq!(update.dirty, 2);
    }

    #[test]
    fn what_the_panel_could_not_take_is_still_owed_and_counted_once() {
        let (mut planner, mut frame) = started(64, 64);
        frame.pixels[0] = tone::INK;
        frame.pixels[40 * 64 + 40] = tone::INK;
        frame.pixels[40 * 64 + 41] = tone::INK;
        let update = planner.plan(&frame).expect("two changes");
        assert_eq!(update.regions.len(), 2);
        assert_eq!(update.dirty, 3);
        let (first, second) = (update.regions[0], update.regions[1]);
        assert!(planner.commit_part(&frame, &update, &[first]));
        assert_eq!(planner.dirty(), 1);
        assert!(planner.shows(&frame, first.region));
        assert!(!planner.shows(&frame, second.region));

        let owed = planner.plan(&frame).expect("the second change");
        assert_eq!(owed.regions, vec![second]);
        assert_eq!(owed.dirty, 3);
        assert!(planner.commit_part(&frame, &owed, &owed.regions));
        assert_eq!(planner.dirty(), 3);
        assert!(planner.plan(&frame).is_none());
    }

    #[test]
    fn a_whole_panel_refresh_is_never_recorded_in_part() {
        let frame = Surface::new(64, 64);
        let mut planner = FramePlanner::new(64, 64);
        let update = planner.plan(&frame).expect("the first frame");
        assert!(!planner.commit_part(&frame, &update, &[]));
        assert!(!planner.shows(&frame, update.region));
        assert_eq!(planner.plan(&frame), Some(update));
    }
}
