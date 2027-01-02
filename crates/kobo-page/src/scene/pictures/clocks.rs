//! What `image-animation` says of a picture that moves.
//!
//! All elements that show one as usual show the same picture of it at any time,
//! which is the one that goes by its address. An element for which the styles
//! say something else has a name of its own for it, and what is made of the
//! file is kept by that name too: it may stand still while the others go on, or
//! be further than they are.

use super::reels::Reel;
use super::{get, pictures, Pictures, P};
use crate::css::cascade::{self, Key};
use kobo_dom::NodeId;
use kobo_js::Vm;
use kobo_paint::scene::{Place, FIRST};
use std::collections::HashMap;
use std::rc::Rc;

/// Comes between an address and the rest of such a name. Neither an address nor
/// the name of one that a worker is asked for has this in it.
const MARK: &str = "\0\0";

/// How an element shows one.
enum Way {
    /// As all others that say nothing about it.
    Shared,
    /// The first picture, whoever shows it.
    Still,
    Own(Own),
}
#[derive(Clone)]
struct Own {
    name: Rc<str>,
    plays: bool,
    /// Where it was when it last began to go its own way, or was held.
    place: Place,
}
pub(super) struct Clock {
    way: Way,
    /// The last scene it was in.
    scene: u64,
}
pub(super) type Clocks = HashMap<(Key, Rc<str>), Clock>;

/// The address in such a name.
pub(super) fn file_of(name: &str) -> &str {
    name.split_once(MARK).map_or(name, |n| n.0)
}
/// What an element calls a picture in the scene that is being made.
pub(super) fn name_for(vm: &mut Vm, k: Key, address: &Rc<str>) -> Rc<str> {
    let p = pictures(vm);
    let moves = p.files.get(address).is_some_and(|e| e.moves);
    if !moves || p.helpers.is_none() {
        return address.clone();
    }
    let says = get(vm, k, P::ImageAnimation);
    pictures(vm).goes(k, address, &says)
}
/// A scene is there. What was in none of its elements begins anew when it is
/// shown again, unless it is only invisible.
pub fn told(vm: &mut Vm) {
    let p = pictures(vm);
    let scene = p.scene;
    let old = p.clocks.iter().filter(|c| c.1.scene != scene);
    let old: Vec<_> = old.map(|c| c.0.clone()).collect();
    for at in old {
        let k = at.0;
        if cascade::is_shown(vm, k.0) && &*get(vm, k, P::Visibility) != "visible" {
            continue;
        }
        let p = pictures(vm);
        if let Some(Way::Own(own)) = p.clocks.remove(&at).map(|c| c.way) {
            p.drops(&own.name);
        }
    }
}

impl Pictures {
    fn goes(&mut self, k: Key, address: &Rc<str>, says: &str) -> Rc<str> {
        let at = (k, address.clone());
        let was = self.clocks.remove(&at).map(|c| c.way);
        let plays = says == "running";
        let way = match (says, was) {
            ("paused" | "running", Some(Way::Own(own))) => Way::Own(self.holds(own, plays)),
            ("paused" | "running", Some(Way::Shared)) => {
                let place = self.place_of(address);
                Way::Own(self.parts(k, address, address, plays, place))
            }
            ("running", Some(Way::Still)) => {
                Way::Own(self.parts(k, address, &still(address), true, FIRST))
            }
            // Nobody has seen it here before.
            ("running", None) => Way::Own(self.parts(k, address, "", true, FIRST)),
            // One that has not begun to move has nowhere else to be held.
            ("stopped" | "paused", was) => {
                self.leaves(was);
                Way::Still
            }
            (_, was) => {
                self.leaves(was);
                Way::Shared
            }
        };
        let name = match &way {
            Way::Shared => address.clone(),
            Way::Still => still(address).into(),
            Way::Own(own) => own.name.clone(),
        };
        let scene = self.scene;
        self.clocks.insert(at, Clock { way, scene });
        name
    }
    /// From now on an element has one for itself, which goes on from what was
    /// seen there by another name.
    fn parts(&mut self, k: Key, address: &str, from: &str, plays: bool, place: Place) -> Own {
        let name: Rc<str> = format!("{address}{MARK}{}.{}", k.0.raw(), k.1).into();
        let same = self.made.iter().filter(|m| *m.0 .0 == *from);
        let same: Vec<_> = same.map(|(k, m)| (k.1, k.2, m.clone())).collect();
        for (size, greys, picture) in same {
            let key = (name.clone(), size, greys);
            self.made.insert(key.clone(), picture);
            self.opens_at(&key, place, !plays);
        }
        Own { name, plays, place }
    }
    /// Holds one where it is, or lets it go on from there.
    fn holds(&mut self, mut own: Own, plays: bool) -> Own {
        if own.plays != plays {
            own.plays = plays;
            own.place = match self.place_of(&own.name) {
                FIRST => own.place,
                place => place,
            };
            let all = self.reels.iter_mut().filter(|r| r.0 .0 == own.name);
            all.for_each(|(_, r)| r.is_held = !plays);
        }
        own
    }
    /// Which of its pictures is shown by that name.
    fn place_of(&self, name: &str) -> Place {
        let all = self.reels.iter().filter(|r| *r.0 .0 == *name);
        all.filter_map(|(_, r)| r.place).max().unwrap_or(FIRST)
    }
    fn leaves(&mut self, way: Option<Way>) {
        if let Some(Way::Own(own)) = way {
            self.drops(&own.name);
        }
    }
    fn drops(&mut self, name: &str) {
        self.made.retain(|k, _| *k.0 != *name);
        self.reels
            .retain(|k: &super::Key, _: &mut Reel| *k.0 != *name);
    }
    /// Where one begins that has just been made of its file, and whether it is
    /// held there. `None` if it never moves.
    pub(super) fn begins_at(&self, name: &str) -> Option<(Place, bool)> {
        if file_of(name).len() == name.len() {
            return Some((FIRST, false));
        }
        self.clocks.values().find_map(|c| match &c.way {
            Way::Own(own) if *own.name == *name => Some((own.place, !own.plays)),
            _ => None,
        })
    }
    pub(super) fn forget_clocks(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.clocks.retain(|k, _| !gone(k.0 .0));
    }
}
fn still(address: &str) -> String {
    format!("{address}{MARK}still")
}
