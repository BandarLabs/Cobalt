//! The shelf, its filters and removal of selected offline copies.
use super::{
    action_id, display, encode_reading, plural, shelf_name, ActionId, BTreeMap, BTreeSet,
    BannerLevel, Context, DownloadState, Fanshelf, Glyph, Screen, ScreenBuilder, TextEntry, View,
    Work, FRESH_KEY,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Offline,
    Complete,
    Ongoing,
    Unread,
}

impl Status {
    const ALL: [(Self, &'static str, &'static str); 4] = [
        (Self::Offline, "offline", "Ready offline"),
        (Self::Complete, "complete", "Complete"),
        (Self::Ongoing, "ongoing", "Ongoing"),
        (Self::Unread, "unread", "Unread"),
    ];

    fn label(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(kind, _, _)| *kind == self)
            .unwrap()
            .2
    }
}

impl Fanshelf {
    pub(super) fn fandoms(&self) -> Vec<(String, usize)> {
        let mut counts = BTreeMap::new();
        for work in &self.works {
            for name in work.fandoms().collect::<BTreeSet<_>>() {
                *counts.entry(name.to_owned()).or_default() += 1;
            }
        }
        counts.into_iter().collect()
    }

    fn matches(&self, work: &Work) -> bool {
        match self.status {
            Some(Status::Offline) => work.downloaded(),
            Some(Status::Complete) => work.complete,
            Some(Status::Ongoing) => !work.complete,
            Some(Status::Unread) => !self.reading.contains(&work.id),
            None => self
                .filter
                .as_ref()
                .is_none_or(|f| work.fandoms().any(|name| name == f)),
        }
    }

    pub(super) fn visible(&self) -> Vec<usize> {
        self.works
            .iter()
            .enumerate()
            .filter(|(_, work)| self.matches(work))
            .map(|(index, _)| index)
            .collect()
    }

    fn filtered(&self) -> bool {
        self.status.is_some() || self.filter.is_some()
    }

    pub(super) fn fandoms_screen(&self, context: &Context) -> Screen {
        let screen = ScreenBuilder::new("fs-fandoms")
            .top_bar("Filter shelf")
            .top_bar_action("shelf", "Shelf")
            .buttons([("offline", "Offline"), ("unread", "Unread")])
            .buttons([("complete", "Complete"), ("ongoing", "Ongoing")]);
        let fandoms = self.fandoms();
        let screen = if fandoms.is_empty() {
            screen.secondary("Fandoms appear when you save works.")
        } else {
            screen.section("Fandoms")
        };
        let rows = fandoms
            .iter()
            .enumerate()
            .map(|(index, (name, count))| {
                (
                    format!("fandom-{index}"),
                    display(name, 90),
                    plural(*count),
                    Glyph::Book,
                )
            })
            .collect();
        Self::paged(context, screen, self.fandom_page, rows)
            .owns_back(true)
            .build()
    }

    fn resume(&self) -> Option<(usize, usize)> {
        let (id, page) = self.last_read.as_ref()?;
        self.works
            .iter()
            .position(|w| &w.id == id && w.downloaded() && self.matches(w))
            .map(|i| (i, *page))
    }

    pub(super) fn shelf_screen(&self, context: &Context) -> Screen {
        let title = self
            .filter
            .as_deref()
            .or_else(|| self.status.map(Status::label))
            .unwrap_or("Fanshelf");
        let mut screen = ScreenBuilder::new("fs-shelf").top_bar(display(title, 60));
        if !self.ready() {
            return screen.secondary("Loading shelf…").build();
        }
        if self.works.is_empty() {
            return screen
                .heading("Add an AO3 work")
                .text("Use the number at the end of a public work link.")
                .secondary("archiveofourown.org/works/4242")
                .primary_button("number", "Enter work number")
                .button("add", "Use a link")
                .button("follow", "Followed tags")
                .build();
        }
        screen = screen.top_bar_action("add", "Add");
        screen = if self.filtered() {
            screen.top_bar_action("all", "All")
        } else {
            screen.top_bar_action("filter", "Filter")
        };
        if let Some(message) = &self.message {
            screen = screen.banner(BannerLevel::Info, message);
        }
        if let Some((index, page)) = self.resume() {
            screen = screen
                .section_with_value("Continue reading", format!("Page {page}"))
                .primary_button(
                    "resume",
                    context.one_line_row(&self.works[index].title, false),
                );
        }
        // Measure just the buttons. A two-part Continue reading section
        // or a wrapped notification should never force another row.
        let actions = [
            ("follow", "Tags"),
            ("updates", "Updates"),
            ("manage", "Manage"),
        ];
        let compact = |bar: ScreenBuilder| {
            bar.band(
                kobo_sdk::BandAlign::Middle,
                actions.map(|(key, label)| {
                    (kobo_sdk::SlotWidth::Fill, move |slot: ScreenBuilder| {
                        slot.inline_action(key, label)
                    })
                }),
            )
        };
        let wrap = compact(ScreenBuilder::new("fs-actions"))
            .build()
            .layout_for(&context.metrics())
            .nodes
            .iter()
            .any(|node| node.text_lines.len() > 1);
        screen = if wrap {
            screen
                .button("follow", "Tags")
                .buttons([("updates", "Updates"), ("manage", "Manage")])
        } else {
            compact(screen)
        };
        if let Some(offline) = self.offline_line().filter(|_| !self.filtered()) {
            screen = screen.secondary(offline);
        }
        let visible = self.visible();
        if visible.is_empty() {
            return screen
                .splash(
                    Some(Glyph::Book),
                    "No matching works",
                    "All shows the whole shelf.",
                )
                .build();
        }
        let rows = visible
            .iter()
            .map(|&index| {
                let work = &self.works[index];
                let badge = Self::badge(work, &self.reading, &self.fresh);
                (
                    format!("work-{index}"),
                    display(&work.title, 100),
                    format!(
                        "{} · {}{}",
                        display(&work.author, 42),
                        work.chapters_label(),
                        badge
                    ),
                    Glyph::Book,
                )
            })
            .collect();
        Self::paged(context, screen, self.shelf_page, rows).build()
    }

    pub(super) fn removable(&self) -> impl Iterator<Item = &Work> {
        self.works.iter().filter(|work| {
            self.matches(work)
                && matches!(
                    work.download,
                    DownloadState::Downloaded | DownloadState::UpdateAvailable
                )
        })
    }

    pub(super) fn manage_screen(&self, context: &Context) -> Screen {
        let mut screen = ScreenBuilder::new("fs-manage")
            .top_bar("Downloads")
            .top_bar_action("shelf", "Shelf");
        let count = self.selected.len();
        if self.confirm_remove {
            let title = if count == 1 {
                "Remove 1 downloaded copy?".to_owned()
            } else {
                format!("Remove {count} downloaded copies?")
            };
            return screen
                .splash(
                    Some(Glyph::Book),
                    title,
                    "Works stay on the shelf. Reading places are kept.",
                )
                .buttons([("manage-cancel", "Go back"), ("remove-copies", "Remove")])
                .owns_back(true)
                .build();
        }
        if let Some(message) = &self.message {
            screen = screen.banner(BannerLevel::Info, message);
        }
        let copies = self.removable().collect::<Vec<_>>();
        if copies.is_empty() {
            return screen
                .secondary("No removable downloads in this view.")
                .owns_back(true)
                .build();
        }
        if let Some(scope) = self
            .filter
            .as_deref()
            .or_else(|| self.status.map(Status::label))
        {
            screen = screen.heading(context.one_line_row(scope, false));
        }
        let scope = if self.filtered() {
            "in this filter"
        } else {
            "on the reader"
        };
        let size = self.shelf_sizes.as_ref().map_or_else(String::new, |sizes| {
            let bytes = copies
                .iter()
                .filter_map(|work| sizes.get(&shelf_name(&work.id)))
                .map(|&bytes| u64::from(bytes))
                .sum();
            format!(", {}", kobo_bookview::offline::size(bytes))
        });
        screen = screen.secondary(format!("{} {scope}{size} · {count} selected", copies.len()));
        if !self.idle() {
            return screen
                .secondary("Wait for the current transfer to finish.")
                .owns_back(true)
                .build();
        }
        screen = if count == copies.len() {
            screen.top_bar_action("select-all", "Clear")
        } else {
            screen.top_bar_action("select-all", "Select all")
        };
        // Keep the list still when the first or last tick changes.
        screen = screen.button_with_state(
            "manage-remove",
            format!("Remove selected ({count})"),
            if count == 0 {
                kobo_sdk::ControlState::Disabled
            } else {
                kobo_sdk::ControlState::Enabled
            },
        );
        let rows = copies
            .iter()
            .map(|w| {
                (
                    w.id.clone(),
                    w.title.clone(),
                    display(&w.author, 42),
                    Glyph::Book,
                )
            })
            .collect();
        Self::page_rows(
            context,
            screen,
            self.manage_page,
            rows,
            Some(&self.selected),
        )
        .owns_back(true)
        .build()
    }

    fn remove_selected(&mut self, context: &mut Context) {
        if !self.confirm_remove || !self.idle() {
            return;
        }
        let ids: BTreeSet<_> = self
            .removable()
            .filter(|w| self.selected.contains(&w.id))
            .map(|w| w.id.clone())
            .collect();
        for work in &mut self.works {
            if ids.contains(&work.id) {
                context.shelf().remove(shelf_name(&work.id));
                work.download = DownloadState::NotDownloaded;
                self.fresh.remove(&work.id);
            }
        }
        self.confirm_remove = false;
        self.selected.clear();
        self.save_works(context);
        context.store().save(FRESH_KEY, encode_reading(&self.fresh));
        context.shelf().list();
        self.message = Some(if ids.len() == 1 {
            "Removed 1 copy. Reading place kept.".into()
        } else {
            format!("Removed {} copies. Reading places kept.", ids.len())
        });
    }

    pub(super) fn shelf_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id("add") || action == action_id("number") {
            self.from_feed = false;
            self.from_updates = false;
            self.work_entry = if action == action_id("number") {
                TextEntry::new().numeric()
            } else {
                TextEntry::new().address()
            };
            self.work_entry.open();
            self.view = View::Add;
        } else if action == action_id("resume") {
            if let Some((index, _)) = self.resume() {
                self.from_feed = false;
                self.from_updates = false;
                self.start_read(context, index);
            }
            return true;
        } else if action == action_id("filter") {
            self.fandom_page = 0;
            self.view = View::Fandoms;
        } else if action == action_id("all") {
            self.filter = None;
            self.status = None;
            self.shelf_page = 0;
            self.view = View::Shelf;
        } else if self.view == View::Fandoms {
            let status = Status::ALL
                .iter()
                .find(|(_, name, _)| action == action_id(name))
                .map(|(status, _, _)| *status);
            let filter = self
                .fandoms()
                .into_iter()
                .enumerate()
                .find(|(i, _)| action == action_id(&format!("fandom-{i}")))
                .map(|(_, (name, _))| name);
            if filter.is_none() && status.is_none() {
                return false;
            }
            self.filter = filter;
            self.status = status;
            self.shelf_page = 0;
            self.view = View::Shelf;
        } else if action == action_id("manage") {
            self.confirm_remove = false;
            self.selected.clear();
            self.manage_page = 0;
            self.view = View::Manage;
        } else if self.view == View::Manage
            && !self.confirm_remove
            && action == action_id("select-all")
        {
            let all = self
                .removable()
                .map(|w| w.id.clone())
                .collect::<BTreeSet<_>>();
            if self.selected == all {
                self.selected.clear();
            } else {
                self.selected = all;
            }
        } else if self.view == View::Manage && action == action_id("manage-remove") {
            self.confirm_remove = !self.selected.is_empty() && self.idle();
        } else if action == action_id("manage-cancel") {
            self.confirm_remove = false;
        } else if self.view == View::Manage && action == action_id("remove-copies") {
            self.remove_selected(context);
            return true;
        } else if self.view == View::Manage && !self.confirm_remove {
            let Some(id) = self
                .removable()
                .find(|w| action == action_id(&format!("copy-{}", w.id)))
                .map(|w| w.id.clone())
            else {
                return false;
            };
            if !self.selected.remove(&id) {
                self.selected.insert(id);
            }
        } else {
            return false;
        }
        self.message = None;
        true
    }
}
