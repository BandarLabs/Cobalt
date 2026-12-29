//! How large the tracks of lanes want to be that come as often as there is room
//! for them and are as large as what is in them. How many there are hangs on
//! that, so it is worked out before anything stands in one of them.

use super::lanes::PLACES;
use crate::places::span_of;
use crate::style::{Ident, Len, Look, Most, Template, Track};
use crate::{Flow, Id};

/// Items over more tracks than this ask as if they were over so many. Each of
/// those gets next to nothing.
const LONGEST: usize = 256;

/// What an item asks of the tracks it stands in.
#[derive(Clone, Debug)]
struct Wanted {
    /// Its first track, if its style says that.
    at: Option<usize>,
    len: usize,
    /// The least and the most it takes, with its margins.
    by: [f32; 2],
}

impl Flow {
    /// The least and the most that items want of a track which comes as often as
    /// there is room and is as large as what is in it. Only lanes have those.
    pub(crate) fn wants_of_lanes(
        &mut self,
        look: &Look,
        items: &[Id],
        tracks: &Template,
        i: usize,
        gap: f32,
    ) -> [f32; 2] {
        let mut wants = [0.0f32; 2];
        let Some(again) = &tracks.again else {
            return wants;
        };
        let is_open = |l: Len| !l.is_number();
        let by_contents = again.list.tracks.iter().any(|t| match t.most {
            Most::Is(l) => is_open(l) && is_open(t.least),
            Most::Fit(_) => true,
            Most::Part(_) => is_open(t.least),
        });
        if !by_contents || Self::stacks(look) != Some(1 - i) {
            return wants;
        }
        let mut list = tracks.before.clone();
        list.join(&again.list);
        list.join(&tracks.after);
        let asked = self.asks_of_lanes(look, items, &list.names, i);
        // An item may come to stand anywhere. So the tracks are looked at in as
        // many turns as the longest one goes over, and one more.
        let longest = asked.iter().map(|a| a.len).max().unwrap_or(1);
        let turns = longest.div_ceil(again.list.tracks.len()) + 1;
        let size = |t: &Track| {
            let least = self.len(t.least, None);
            let most = match t.most {
                Most::Is(l) => self.len(l, None),
                Most::Fit(_) | Most::Part(_) => None,
            };
            Some(most.or(least)?.max(least.unwrap_or(0.0)).max(0.0))
        };
        // How much there is before each line, and how many tracks that go by
        // their contents.
        let mut lines = vec![(0.0f32, 0usize)];
        let mut add = |tracks: &[Track]| {
            for t in tracks {
                let (known, open) = lines.last().copied().unwrap_or_default();
                lines.push(match size(t) {
                    Some(x) => (known + x, open),
                    None => (known, open + 1),
                });
            }
        };
        add(&tracks.before.tracks);
        (0..turns).for_each(|_| add(&again.list.tracks));
        add(&tracks.after.tracks);
        let most = PLACES.div_ceil(asked.len().max(1));
        for a in &asked {
            let Some(last) = lines.len().checked_sub(a.len + 1) else {
                continue;
            };
            let starts = match a.at {
                // Before those that are repeated it is known what it stands in.
                Some(at) if at < tracks.before.tracks.len() => at.min(last)..at.min(last) + 1,
                _ => 0..last + 1,
            };
            for at in starts.take(most) {
                let (from, to) = (lines[at], lines[at + a.len]);
                let open = to.1 - from.1;
                if open > 0 {
                    let known = to.0 - from.0 + gap * (a.len - 1) as f32;
                    let one = |n: usize| (a.by[n] - known) / open as f32;
                    wants = [0, 1].map(|n| wants[n].max(one(n)));
                }
            }
        }
        wants
    }
    /// What items ask of the lanes of a grid, those included that stand in grids
    /// which have its lanes as well.
    fn asks_of_lanes(
        &mut self,
        look: &Look,
        items: &[Id],
        names: &[Vec<Ident>],
        i: usize,
    ) -> Vec<Wanted> {
        let ways = Self::ways(look);
        let mut out = Vec::with_capacity(items.len());
        for &id in items {
            let own = self.node(id).look.clone();
            let spots = own.tracks.as_ref().map(|t| [&t.column, &t.row][i]);
            let (at, len) = spots.map_or((None, 1), |s| span_of(s, names));
            let at = at.and_then(|a| usize::try_from(a).ok());
            let len = len.clamp(1, LONGEST);
            if self.follows_around(id)[i] {
                let e = self.edges(id, None);
                let [before, after] = self.ends(look, &e, ways[i]);
                let by = [before + after; 2];
                out.push(Wanted { at, len, by });
                let kids = self.track_items(id);
                let (k, is_back) = Self::facing(&own, look)[i];
                let names = vec![Vec::new(); len + 1];
                let within = self.deeper(4, |flow| flow.asks_of_lanes(&own, &kids, &names, k));
                for mut w in within {
                    w.len = w.len.min(len);
                    if is_back {
                        w.at = w.at.and_then(|a| len.checked_sub(a + w.len));
                    }
                    let is_whole = w.len == len;
                    let mut edge = 0.0;
                    if is_whole || w.at == Some(0) {
                        edge += before;
                    }
                    if is_whole || w.at.is_some_and(|a| a + w.len == len) {
                        edge += after;
                    }
                    w.by = w.by.map(|x| x + edge);
                    w.at = at.zip(w.at).map(|(a, b)| a + b);
                    out.push(w);
                }
                continue;
            }
            let by = if own.mode.line() == ways[i] {
                self.wide_outside(id, ways[i])
            } else {
                let ask = self.item_ask(id, [None; 2], ways[1]);
                let margin = self.edges(id, None).margin_along(ways[i]);
                [self.size_of(id, ask).size[ways[i]] + margin; 2]
            };
            out.push(Wanted { at, len, by });
        }
        out
    }
}
