//! Asking the runtime who opens a tapped link before Browse follows it.
//!
//! Browse does not know which applications are installed or what they open,
//! and should not: the runtime decides. It either brings that application to
//! the panel or hands the same address straight back, which means the page is
//! Browse's to show. Only a tap on a link asks. A redirect, a form, a typed
//! address, a bookmark and Back all stay here, as they do in any browser.

use super::{downloads, sample, WebEntry};
use kobo_sdk::{Context, Task, TaskId, TaskOutcome, MAX_TASKS_IN_FLIGHT};
use kobo_web_document::Url;

/// A runtime older than this feature reads the question and says nothing.
/// Its answer otherwise takes milliseconds, so a second is long enough to be
/// sure and short enough that the tap still seems to have done something.
const ANSWER_SECONDS: u32 = 1;

#[derive(Default)]
pub struct Handoff {
    /// The address last asked about, and whether the owner has been away in
    /// another application since.
    asked: Option<(Url, bool)>,
    /// The runtime owes an answer to the address above.
    waiting: bool,
    /// Runs while it does. A page still collecting its pictures can hold
    /// every task Browse is allowed, so this may start a little after.
    clock: Option<TaskId>,
    /// The answer was that the page is Browse's, and it opens as soon as a
    /// task is free to fetch it.
    due: Option<Url>,
    /// This runtime does not answer, so it is not asked again and every link
    /// after the first opens at once.
    silent: bool,
    /// The site whose page the owner sent back here to read, and where in
    /// the history that page is. Links on it stay here until they step back
    /// out of it: somebody who asked for the page did not ask to be returned
    /// to the application by the next thing they tap.
    kept: Option<(String, WebEntry)>,
}

impl Handoff {
    /// Asks about a link tapped on `page`. False when Browse should simply
    /// follow it.
    pub fn ask(
        &mut self,
        context: &mut Context,
        page: Option<&Url>,
        position: usize,
        target: &Url,
    ) -> bool {
        if self
            .kept
            .as_ref()
            .is_some_and(|(_, entry)| !entry.reached(position))
        {
            self.kept = None;
        }
        let address = target.to_string();
        if self.silent
            || !address.starts_with("https://")
            || target.fragment().is_some()
            || downloads::supported(target)
            || sample(target).is_some()
            || page.is_some_and(|page| leads_up(page, target))
            || self
                .kept
                .as_ref()
                .is_some_and(|(site, _)| *site == target.origin())
        {
            return false;
        }
        self.stop_waiting(context);
        if !context.open_url(&address) {
            return false;
        }
        self.asked = Some((target.clone(), false));
        self.waiting = true;
        self.time(context);
        true
    }

    /// Starts timing the answer as soon as there is a task free to do it.
    /// Called again whenever one finishes, before anything else takes it.
    pub fn time(&mut self, context: &mut Context) {
        if self.waiting && self.clock.is_none() {
            self.clock = context.spawn(Task::Sleep {
                seconds: ANSWER_SECONDS,
            });
        }
    }

    /// Whether an address handed to Browse is one it asked about, coming
    /// back. It then belongs in the visit under way, one step after the page
    /// it was tapped on, and is not a visit of its own.
    pub fn returned(&mut self, context: &mut Context, target: &str) -> Option<Url> {
        let (url, away) = self.asked.take_if(|(url, _)| url.to_string() == target)?;
        self.stop_waiting(context);
        if away {
            self.kept = Some((url.origin(), WebEntry::Opening));
        }
        Some(url)
    }

    /// Browse has left the panel. True when that is the answer to a link
    /// just tapped, so the visit goes on when the owner comes back.
    pub fn left(&mut self, context: &mut Context) -> bool {
        if !self.waiting {
            self.asked = None;
            return false;
        }
        self.stop_waiting(context);
        if let Some((_, away)) = &mut self.asked {
            *away = true;
        }
        true
    }

    /// Keeps a page that is Browse's to open until there is a task to do it.
    pub fn owe(&mut self, url: Url) {
        self.due = Some(url);
    }

    /// The page kept above, once a task has finished.
    pub fn due(&mut self, context: &Context) -> Option<Url> {
        self.due
            .take_if(|_| context.tasks_in_flight() < MAX_TASKS_IN_FLIGHT)
    }

    /// Browse is going somewhere else, which settles the last question.
    pub fn moved_on(&mut self, context: &mut Context) {
        self.stop_waiting(context);
        self.asked = None;
        self.due = None;
    }

    /// The link to follow after all, when the wait for an answer ran out.
    pub fn unanswered(&mut self, task: TaskId, outcome: &TaskOutcome) -> Option<Url> {
        self.clock.take_if(|clock| *clock == task)?;
        self.waiting = false;
        let (url, _) = self.asked.take()?;
        matches!(outcome, TaskOutcome::Completed(_)).then(|| {
            self.silent = true;
            url
        })
    }

    /// Where the page the owner kept here stands, for the history to move it.
    pub fn kept_entry(&mut self) -> Option<&mut WebEntry> {
        self.kept.as_mut().map(|(_, entry)| entry)
    }

    fn stop_waiting(&mut self, context: &mut Context) {
        self.waiting = false;
        if let Some(clock) = self.clock.take() {
            context.cancel(clock);
        }
    }
}

/// Whether `target` is the page being read, or one it is part of.
///
/// "Entire work" on a chapter, or "Proceed" on a warning, leads to the page
/// the owner is already on. Taking them to another application there would
/// close what they were reading.
fn leads_up(page: &Url, target: &Url) -> bool {
    let above = target.path().trim_end_matches('/');
    !above.is_empty()
        && page.origin() == target.origin()
        && page
            .path()
            .strip_prefix(above)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::leads_up;
    use kobo_web_document::Url;

    #[test]
    fn only_the_page_being_read_and_what_holds_it_count_as_the_same_place() {
        let up = |page: &str, target: &str| {
            leads_up(&Url::parse(page).unwrap(), &Url::parse(target).unwrap())
        };
        let chapter = "https://stories.example/works/42/chapters/7";
        assert!(up(chapter, "https://stories.example/works/42?whole=true"));
        assert!(up(chapter, chapter));
        assert!(!up(chapter, "https://stories.example/works/4"));
        assert!(!up(chapter, "https://stories.example/"));
        assert!(!up(chapter, "https://other.example/works/42"));
        assert!(!up(
            "https://stories.example/collections/summer",
            "https://stories.example/collections/summer/works/42"
        ));
    }
}
