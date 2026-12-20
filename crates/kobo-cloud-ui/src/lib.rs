//! A paged book inbox. Credentials, network requests and publication to
//! Books stay in the runtime. The app receives titles and local status.
use kobo_sdk::{
    action_id, ActionId, Context, Glyph, KoboApp, ScreenBuilder, Task, TaskError, TaskId,
    TaskOutcome,
};

const PAGE: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Request {
    Status,
    Refresh,
    Page,
    Save(usize),
    Sync(usize),
    Disconnect,
}
impl Request {
    fn body(self, offset: usize) -> String {
        match self {
            Self::Status => "status".into(),
            Self::Refresh => "refresh".into(),
            Self::Page => format!("page {offset}"),
            Self::Save(i) | Self::Sync(i) => format!("save {i}"),
            Self::Disconnect => "disconnect".into(),
        }
    }
}

struct Inbox {
    app: &'static str,
    title: &'static str,
    folder: &'static str,
    connected: bool,
    confirming: bool,
    pending: Option<(TaskId, Request)>,
    total: usize,
    offset: usize,
    rows: Vec<(String, bool)>,
    note: String,
}

impl Inbox {
    fn new(app: &'static str, title: &'static str, folder: &'static str) -> Self {
        Self {
            app,
            title,
            folder,
            connected: false,
            confirming: false,
            pending: None,
            total: 0,
            offset: 0,
            rows: Vec::new(),
            note: String::new(),
        }
    }

    fn request(&mut self, c: &mut Context, request: Request) {
        let task = Task::Post {
            url: "https://books.cobalt.invalid/v1".into(),
            body: request.body(self.offset),
            content_type: "text/plain".into(),
            credential: None,
            headers: vec![],
            max_bytes: 16384,
        };
        self.pending = c.spawn(task).map(|id| (id, request));
        if self.pending.is_none() {
            self.note = "Busy. Try again.".into();
        }
        self.show(c);
    }

    fn show(&self, c: &mut Context) {
        let mut screen = ScreenBuilder::new("book-inbox").top_bar(self.title);
        if let Some((_, request)) = self.pending {
            let label = match request {
                Request::Save(i) => format!("Saving book {} of {}", i + 1, self.total),
                Request::Sync(i) => format!("Syncing book {} of {}", i + 1, self.total),
                Request::Disconnect => "Disconnecting".into(),
                _ => "Checking for books".into(),
            };
            screen = screen.activity(label, None).button("cancel", "Cancel");
        } else if self.confirming {
            screen = screen
                .section("Disconnect this reader?")
                .text("Saved books will stay in Books. You can reconnect from your computer.")
                .button("keep", "Keep connected")
                .button("forget", "Disconnect");
        } else if !self.connected {
            screen = screen.section("Connect from your computer")
                .text(format!("Choose Connect in the Mac app or run kobo connect {}. Finish in your browser, then check again.", self.app));
            if !self.note.is_empty() {
                screen = screen.text(&self.note);
            }
            screen = screen
                .primary_button("refresh", "Check again")
                .bottom_action("books", "Open Books");
        } else {
            screen = screen.top_bar_action("refresh", "Refresh");
            if !self.note.is_empty() {
                screen = screen.text(&self.note);
            }
            if self.rows.is_empty() {
                screen =
                    screen.empty_state(format!("Add books to {} and tap Refresh.", self.folder));
            } else {
                screen = screen
                    .section(format!(
                        "{}–{} of {}",
                        self.offset + 1,
                        self.offset + self.rows.len(),
                        self.total
                    ))
                    .rows(self.rows.iter().enumerate().map(|(i, (title, saved))| {
                        (
                            format!("book-{i}"),
                            title.clone(),
                            if *saved { "In Books" } else { "Download" },
                            Glyph::Book,
                        )
                    }));
                if self.offset > 0 {
                    screen = screen.button("previous", "Previous");
                }
                if self.offset + PAGE < self.total {
                    screen = screen.button("next", "Next");
                }
                screen = screen.bottom_action("sync", "Sync all");
            }
            screen = screen
                .bottom_action("books", "Open Books")
                .bottom_action("unlink", "Disconnect");
        }
        c.set_screen(screen.build());
    }

    fn completed(&mut self, c: &mut Context, request: Request, bytes: &[u8]) {
        match request {
            Request::Status => {
                self.connected = true;
                self.request(c, Request::Refresh);
            }
            Request::Refresh => {
                let Some(total) = std::str::from_utf8(bytes)
                    .ok()
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|n| *n <= 2000)
                else {
                    self.note = "Cannot read this list. Try Refresh.".into();
                    self.show(c);
                    return;
                };
                self.total = total;
                self.offset = 0;
                self.rows.clear();
                self.note.clear();
                self.request(c, Request::Page);
            }
            Request::Page => {
                if let Ok(rows) = serde_json::from_slice::<Vec<(String, bool)>>(bytes) {
                    self.rows = rows;
                } else {
                    self.note = "Cannot read this page. Try Refresh.".into();
                }
                self.show(c);
            }
            Request::Sync(i) if i + 1 < self.total => self.request(c, Request::Sync(i + 1)),
            Request::Save(_) | Request::Sync(_) => {
                self.note = if matches!(request, Request::Save(_)) {
                    "Saved to Books."
                } else {
                    "All books saved."
                }
                .into();
                self.request(c, Request::Page);
            }
            Request::Disconnect => {
                *self = Self::new(self.app, self.title, self.folder);
                self.note = "Disconnected. Saved books are still available.".into();
                self.show(c);
            }
        }
    }
}

impl KoboApp for Inbox {
    fn on_start(&mut self, c: &mut Context) {
        self.request(c, Request::Status);
    }
    fn on_action(&mut self, c: &mut Context, id: ActionId) {
        let tap = |name: &str| id == action_id(name);
        if let Some((task, _)) = self.pending {
            if tap("cancel") {
                c.cancel(task);
                self.pending = None;
                self.note = "Cancelled. Saved books are unchanged.".into();
                self.show(c);
            }
            return;
        }
        self.note.clear();
        if tap("books") {
            c.launch("books");
        } else if tap("refresh") {
            self.request(c, Request::Status);
        } else if tap("unlink") || tap("keep") {
            self.confirming = tap("unlink");
            self.show(c);
        } else if self.confirming && tap("forget") {
            self.confirming = false;
            self.request(c, Request::Disconnect);
        } else if tap("sync") && self.total > 0 {
            self.request(c, Request::Sync(0));
        } else if tap("previous") && self.offset > 0 {
            self.offset -= PAGE;
            self.request(c, Request::Page);
        } else if tap("next") && self.offset + PAGE < self.total {
            self.offset += PAGE;
            self.request(c, Request::Page);
        } else if let Some(i) = (0..self.rows.len()).find(|i| tap(&format!("book-{i}"))) {
            if self.rows[i].1 {
                c.launch("books");
            } else {
                self.request(c, Request::Save(self.offset + i));
            }
        }
    }

    fn on_task(&mut self, c: &mut Context, id: TaskId, result: TaskOutcome) {
        let Some((current, request)) = self.pending else {
            return;
        };
        if current != id {
            return;
        }
        self.pending = None;
        self.note = match result {
            TaskOutcome::Completed(bytes) => {
                self.completed(c, request, &bytes);
                return;
            }
            TaskOutcome::Failed(TaskError::NoCredential | TaskError::Unauthorized) => {
                self.connected = false;
                self.rows.clear();
                self.total = 0;
                self.offset = 0;
                if request == Request::Status {
                    ""
                } else {
                    "Reconnect your account to continue."
                }
            }
            TaskOutcome::Failed(TaskError::NotFound)
                if self.app == "google-drive" && request == Request::Refresh =>
            {
                self.rows.clear();
                self.total = 0;
                "Keep exactly one folder named Cobalt at the top of My Drive."
            }
            TaskOutcome::Failed(TaskError::Offline) => "Join Wi-Fi and try again.",
            TaskOutcome::Failed(TaskError::TooLarge) => "This folder or book is too large.",
            TaskOutcome::Failed(TaskError::Denied) => "Check free space and the file format.",
            TaskOutcome::Failed(TaskError::RateLimited(_)) => "Too many requests. Try again later.",
            _ => "Couldn't finish. Try Refresh. Saved copies are safe.",
        }
        .into();
        self.show(c);
    }
}

#[must_use]
pub fn inbox(app: &'static str, title: &'static str, folder: &'static str) -> impl KoboApp {
    Inbox::new(app, title, folder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::AppRunner;

    fn finish(r: &mut AppRunner<Inbox>, data: &[u8]) {
        let task = r.app().pending.unwrap().0;
        r.task_outcome(task, TaskOutcome::Completed(data.to_vec()));
    }

    #[test]
    fn setup_sync_cancel_and_disconnect() {
        let mut r = AppRunner::new(Inbox::new("dropbox", "Dropbox", "your app folder"));
        r.start();
        r.task_outcome(
            r.app().pending.unwrap().0,
            TaskOutcome::Failed(TaskError::NoCredential),
        );
        assert!(!r.app().connected);
        r.action(action_id("refresh"));
        finish(&mut r, b"");
        finish(&mut r, b"2");
        finish(&mut r, br#"[["a.txt",false],["b.pdf",false]]"#);
        assert_eq!(r.app().rows.len(), 2);
        r.action(action_id("sync"));
        finish(&mut r, b"");
        let (task, request) = r.app().pending.unwrap();
        assert_eq!(request, Request::Sync(1));
        r.action(action_id("cancel"));
        r.task_outcome(task, TaskOutcome::Completed(vec![]));
        assert!(r.app().pending.is_none());
        r.action(action_id("book-1"));
        assert_eq!(r.app().pending.unwrap().1, Request::Save(1));
        finish(&mut r, b"");
        finish(&mut r, br#"[["a.txt",true],["b.pdf",true]]"#);
        assert!(r.app().rows[1].1);
        r.action(action_id("unlink"));
        assert!(r.app().confirming);
        r.action(action_id("forget"));
        finish(&mut r, b"");
        assert!(!r.app().connected);
        assert!(r.app().rows.is_empty());
    }
}
