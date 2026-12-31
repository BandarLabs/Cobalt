//! Screens of a painted page that nobody has to wait for: those that somebody
//! has already turned away from again are not painted, and the one that is
//! likely to be next is painted while nobody wants anything.

use super::{scripted, Browser};
use kobo_sdk::{Context, Task, TaskId};

impl Browser {
    /// Shows the page, unless its owner has already done the next thing. Three
    /// quick turns come to the third screen then, and the two between are not
    /// painted for nobody, one after the other.
    pub(super) fn show_unless_wanted(&mut self, context: &mut Context) {
        if scripted::owner_is_waiting() && self.comes_back(context) {
            self.owes_screen = true;
        } else {
            self.show(context);
        }
    }

    /// Has Browse called again after everything that waits already. False when
    /// there is no place for a task.
    fn comes_back(&mut self, context: &mut Context) -> bool {
        if self.later.is_none() {
            self.later = context.spawn(Task::Sleep { seconds: 0 });
        }
        self.later.is_some()
    }

    /// Whether the task was that call. It shows the screen that was left out,
    /// whatever became of what was waited for, or paints the next one.
    pub(super) fn has_come_back(&mut self, context: &mut Context, task: TaskId) -> bool {
        if self.later != Some(task) {
            return false;
        }
        self.later = None;
        if self.owes_screen {
            self.show_unless_wanted(context);
        } else if self.may_paint_ahead() {
            let color = self.pictures.colour();
            if let (Some(page), Some(glass)) = (&mut self.scripted, &mut self.glass) {
                page.paint_ahead(glass, color);
            }
        }
        true
    }

    /// Gets the next screen painted once Browse has done all that it was asked
    /// for, if the page is at rest.
    pub(super) fn look_ahead(&mut self, context: &mut Context) {
        let (Some(page), Some(glass)) = (&mut self.scripted, &self.glass) else {
            return;
        };
        if page.was_short() {
            glass.drop_ahead();
            glass.refuse_ahead();
        }
        if self.later.is_none() && self.may_paint_ahead() {
            self.comes_back(context);
        }
    }
    fn may_paint_ahead(&mut self) -> bool {
        let is_in_front = self.on_glass()
            && !self.menu_open
            && !self.zoom_panel
            && !self.address.is_open()
            && self.pending.is_none();
        let color = self.pictures.colour();
        let (Some(page), Some(glass)) = (&mut self.scripted, &self.glass) else {
            return false;
        };
        is_in_front
            && glass.wants_ahead(color).is_some()
            && !scripted::owner_is_waiting()
            && page.rests()
    }
}
