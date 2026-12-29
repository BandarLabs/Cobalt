//! Books only group existing draft IDs. Moving a chapter never rewrites its text.
use super::{
    action_id, layout, manuscript, word_count, ActionId, BTreeSet, BannerLevel, Clock, Context,
    Draft, Glyph, Key, KeyPress, Keyboard, Manuscript, Menu, Position, Pressed, Screen,
    ScreenBuilder, Typing, APP, BOOKS_KEY, KEYBOARD, LIST_EARLIER, LIST_KEY, LIST_LATER, LIST_MORE,
    NEW, SAVE_AGAIN,
};
use kobo_state::writing::Book;

pub(super) const NEW_BOOK: &str = "new-book";
pub(super) const NEW_MENU: &str = "new-menu";
pub(super) const NEW_CHAPTER: &str = "new-chapter";

#[derive(Clone, Copy)]
pub(super) enum Naming {
    Draft(u32),
    Book(usize),
}

struct Row {
    id: u32,
    title: String,
    detail: String,
    book: bool,
}

pub(super) fn new_book_key(press: KeyPress) -> bool {
    press.modifiers.shift
        && (press.modifiers.control || press.modifiers.command)
        && matches!(press.key, Key::Character('n' | 'N'))
}

impl Draft {
    pub(super) fn chapter_title(&self, id: u32) -> Option<String> {
        let book = self.books.0.get(self.books.containing(id)?)?;
        let index = book.chapters.iter().position(|&n| n == id)?;
        Some(book.chapter_title(index, self.shelf.get(id)?))
    }

    fn stage_books(&mut self) {
        self.saver.put_index(BOOKS_KEY, self.books.encode());
    }

    fn make_book(&mut self, id: u32) {
        let first = self.books.0.len() + 1;
        let title = (first..=first + self.books.0.len())
            .map(|i| format!("Book {i}"))
            .find(|title| !self.books.0.iter().any(|book| book.title == *title))
            .expect("finite library");
        self.book = Some(self.books.0.len());
        self.books.0.push(Book {
            title,
            chapters: vec![id],
        });
    }

    pub(super) fn start_book_here(&mut self, context: &mut Context) {
        let Some(w) = self.writing.as_mut() else {
            return;
        };
        w.listed = true;
        let id = w.id;
        self.make_book(id);
        self.stage_books();
        self.saver.put_index(LIST_KEY, self.shelf.encode());
        self.saver.flush(context);
        self.show(context);
    }

    fn create_chapter(&mut self, context: &mut Context) {
        if !self.has_room() {
            self.notice =
                Some("No room for another chapter. Copy your writing to a computer first.".into());
            self.show(context);
            return;
        }
        let id = self.shelf.add(self.now());
        if let Some(index) = self.book {
            self.books.0[index].chapters.push(id);
        } else {
            self.make_book(id);
        }
        // An explicitly created chapter survives even before its first word.
        self.stage_books();
        self.saver.put_index(LIST_KEY, self.shelf.encode());
        self.begin_writing(context, id, Manuscript::default(), 0, true);
        self.show(context);
    }

    pub(super) fn detach(&mut self, id: u32) {
        if let Some(index) = self.books.containing(id) {
            self.books.0[index].chapters.retain(|&n| n != id);
            if self.books.0[index].chapters.is_empty() {
                self.books.0.remove(index);
                self.book = None;
            }
            self.stage_books();
        }
    }

    // Cobalt's own text field consumes hardware events before Draft sees
    // them. For a translated layout, keep this short field in Draft too.
    pub(super) fn start_name(&mut self, title: String) {
        if self.settings.layout == layout::US {
            self.name_entry.open_with(title);
        } else {
            self.title_keys = Some(Keyboard::with_text(title));
        }
    }

    pub(super) fn title_key(&mut self, context: &mut Context, target: Naming, press: KeyPress) {
        let Some(keys) = &mut self.title_keys else {
            return;
        };
        if press.repeat && press.key != Key::Backspace {
            return;
        }
        if let Some(text) = self.composer.input(self.settings.layout, press) {
            for c in text.chars() {
                keys.type_character(c);
            }
            if !text.is_empty() {
                self.show(context);
            }
            return;
        }
        let action = match press.key {
            Key::Backspace => action_id(kobo_ui::keyboard::BACKSPACE),
            Key::Escape => ActionId::BACK,
            Key::Enter if !press.modifiers.is_shortcut() => action_id(kobo_ui::keyboard::ENTER),
            _ => return,
        };
        self.naming_action(context, target, action);
    }

    pub(super) fn naming_screen(&self) -> Screen {
        let prompt = match self.renaming {
            Some(Naming::Book(_)) => "Book title",
            _ if self.book.is_some() => "Chapter title",
            _ => "Draft name",
        };
        let screen = ScreenBuilder::new(APP).top_bar("Rename");
        if let Some(keys) = &self.title_keys {
            screen
                .owns_back(true)
                .heading(prompt)
                .typed(keys, "Type here")
                .keyboard(keys, "Save")
                .build()
        } else {
            screen.text_entry(&self.name_entry, prompt, "Save").build()
        }
    }

    pub(super) fn naming_action(
        &mut self,
        context: &mut Context,
        target: Naming,
        action: ActionId,
    ) {
        if action == ActionId::BACK {
            self.name_entry.close();
            self.title_keys = None;
            self.renaming = None;
        } else {
            let response = if let Some(keys) = &mut self.title_keys {
                match keys.press(action) {
                    Some(Pressed::Submitted) => {
                        let name = keys.take();
                        self.title_keys = None;
                        Some(if name.trim().is_empty() {
                            Typing::Cancelled
                        } else {
                            Typing::Submitted(name)
                        })
                    }
                    Some(_) => Some(Typing::Changed),
                    None => None,
                }
            } else {
                self.name_entry.handle(action)
            };
            match response {
                Some(Typing::Submitted(name)) => {
                    self.renaming = None;
                    match target {
                        Naming::Draft(id) => self.rename(context, id, &name),
                        Naming::Book(index) => {
                            let title = name.split_whitespace().collect::<Vec<_>>().join(" ");
                            if !title.is_empty() {
                                self.books.0[index].title = manuscript::title_of(&title);
                                self.stage_books();
                                self.saver.flush(context);
                            }
                        }
                    }
                }
                Some(Typing::Changed) => {}
                Some(_) => self.renaming = None,
                None => return,
            }
        }
        self.show(context);
    }

    fn rows(&self) -> Vec<Row> {
        if let Some(index) = self.book {
            return self.books.0[index]
                .chapters
                .iter()
                .enumerate()
                .filter_map(|(n, &id)| {
                    let entry = self.shelf.get(id)?;
                    Some(Row {
                        id,
                        title: self.books.0[index].chapter_title(n, entry),
                        detail: if entry.name.is_none() && entry.words > 0 {
                            format!("{} · {}", word_count(entry.words), entry.title)
                        } else {
                            word_count(entry.words)
                        },
                        book: false,
                    })
                })
                .collect();
        }
        let now = self.clock.now().ok();
        let mut rows = Vec::new();
        let mut seen = BTreeSet::new();
        for entry in self.shelf.newest_first() {
            if let Some(index) = self.books.containing(entry.id) {
                if !seen.insert(index) {
                    continue;
                }
                let book = &self.books.0[index];
                let n = book.chapters.len();
                let total = book
                    .chapters
                    .iter()
                    .filter_map(|&id| self.shelf.get(id))
                    .fold(0_usize, |sum, e| sum.saturating_add(e.words));
                let unit = if n == 1 { "chapter" } else { "chapters" };
                rows.push(Row {
                    id: book.chapters[0],
                    title: book.title.clone(),
                    detail: format!("{n} {unit} · {}", word_count(total)),
                    book: true,
                });
            } else if self.moving.is_none() {
                let when = now
                    .filter(|_| entry.updated > 0)
                    .and_then(|now| kobo_sdk::when::spoken(entry.updated, now));
                let count = word_count(entry.words);
                rows.push(Row {
                    id: entry.id,
                    title: entry.shown().to_owned(),
                    detail: when.map_or_else(|| count.clone(), |when| format!("{when} · {count}")),
                    book: false,
                });
            }
        }
        rows
    }

    fn list_head(&self) -> ScreenBuilder {
        let mut screen = if self.moving.is_some() {
            ScreenBuilder::new(APP)
                .top_bar("Add to book")
                .top_bar_action(NEW_BOOK, "New book")
        } else {
            let head = ScreenBuilder::new(APP);
            let head = if let Some(index) = self.book {
                head.top_bar(&self.books.0[index].title)
                    .top_bar_action(NEW_CHAPTER, "New chapter")
            } else if self.books_damaged {
                head.top_bar("Drafts").top_bar_action(NEW, "New draft")
            } else {
                let head = head.top_bar("Drafts").top_bar_action(NEW_MENU, "New");
                if self.menu == Menu::New {
                    head.popover(NEW_MENU, |menu| {
                        menu.button(NEW_BOOK, "New book").button(NEW, "New draft")
                    })
                } else {
                    head
                }
            };
            head.top_bar_overflow(
                LIST_MORE,
                self.menu == Menu::List,
                [(KEYBOARD, "Bluetooth keyboard")]
                    .into_iter()
                    .chain(self.turn_items()),
            )
        };
        if self.saver.failure().is_some() {
            screen = screen
                .banner(
                    BannerLevel::Attention,
                    "Changes not saved. Keep Draft open.",
                )
                .banner_action(SAVE_AGAIN, "Try again");
        } else if self.books_damaged {
            screen = screen.banner(
                BannerLevel::Attention,
                "Book list unreadable. Chapters are shown as drafts.",
            );
        } else if let Some(notice) = &self.notice {
            screen = screen.banner(BannerLevel::Info, notice.clone());
        }
        screen
    }

    fn row_menu(&self, screen: ScreenBuilder, row: &Row) -> ScreenBuilder {
        let id = row.id;
        let items = if row.book {
            vec![(format!("title-{id}"), "Rename book", Glyph::Tag)]
        } else {
            let mut items = vec![(format!("rename-{id}"), "Rename", Glyph::Tag)];
            if !self.books_damaged {
                if self.book.is_some() {
                    items.push((format!("detach-{id}"), "Move to drafts", Glyph::Note));
                } else {
                    items.push((format!("move-{id}"), "Add to book", Glyph::Book));
                }
            }
            items.push((format!("copy-{id}"), "Copy to computer", Glyph::Download));
            items.push((format!("delete-{id}"), "Delete", Glyph::Trash));
            items
        };
        screen.row_overflow(format!("menu-{id}"), true, items)
    }

    fn paginate(&self, measuring: &Context) -> (Vec<Row>, Vec<Vec<usize>>) {
        let mut rows = self.rows();
        for row in &mut rows {
            row.title = measuring.one_line_row_with_menu(&row.title, false);
            row.detail = measuring.one_line_row_with_menu(&row.detail, false);
        }
        let measured = rows
            .iter()
            .map(|r| (r.title.as_str(), r.detail.as_str()))
            .collect::<Vec<_>>();
        let pages = measuring.paginate_rows_with_menu_under(
            &measured,
            false,
            Position::AtTheFoot,
            &self.list_head().build(),
        );
        (rows, pages)
    }

    pub(super) fn last_list_page(&self, context: &Context) -> usize {
        self.paginate(&context.measuring(self.orientation()))
            .1
            .len()
            .saturating_sub(1)
    }

    pub(super) fn drafts(&self, measuring: &Context) -> Screen {
        let (rows, pages) = self.paginate(measuring);
        let mut screen = self.list_head();
        let owns = self.book.is_some()
            || self.moving.is_some()
            || self.menu != Menu::Closed
            || self.deleting.is_some()
            || self.saver.failure().is_some();
        if rows.is_empty() {
            if self.moving.is_some() {
                screen = screen.empty_state("Create a book with this draft as Chapter 1.");
            } else {
                screen = screen.empty_state("No drafts.");
                if !self.books_damaged {
                    screen = screen.outlined_button(NEW_BOOK, "New book");
                }
                screen = screen.primary_button(NEW, "New draft");
            }
            return screen.build().with_own_back(owns);
        }
        let page = self.list_page.min(pages.len().saturating_sub(1));
        let shown = pages
            .get(page)
            .into_iter()
            .flatten()
            .filter_map(|i| rows.get(*i))
            .collect::<Vec<_>>();
        if self.moving.is_some() {
            screen = screen.rows(shown.iter().map(|r| {
                (
                    format!("book-{}", r.id),
                    r.title.clone(),
                    r.detail.clone(),
                    Glyph::Book,
                )
            }));
        } else {
            screen = screen.rows_with_menu(shown.iter().map(|r| {
                let (prefix, glyph) = if r.book {
                    ("book", Glyph::Book)
                } else {
                    ("open", Glyph::Note)
                };
                (
                    format!("{prefix}-{}", r.id),
                    r.title.clone(),
                    r.detail.clone(),
                    if self.selected_row == Some(r.id) {
                        Glyph::Next
                    } else {
                        glyph
                    },
                    format!("menu-{}", r.id),
                )
            }));
            if let Some(row) = shown.iter().find(|row| self.menu == Menu::Row(row.id)) {
                screen = self.row_menu(screen, row);
            }
        }
        if pages.len() > 1 {
            screen = screen.page_turns(LIST_EARLIER, LIST_LATER).page_position(
                u16::try_from(page + 1).unwrap_or(u16::MAX),
                u16::try_from(pages.len()).unwrap_or(u16::MAX),
            );
        }
        self.confirming(screen).build().with_own_back(owns)
    }

    /// Keyboard focus replaces the leading glyph only while navigating.
    /// Never let a key behind a menu or confirmation open or create a draft.
    pub(super) fn library_key(&mut self, context: &mut Context, press: KeyPress) {
        if press.key == Key::Escape {
            self.drafts_action(context, ActionId::BACK);
            return;
        }
        if self.menu != Menu::Closed
            || self.moving.is_some()
            || self.deleting.is_some()
            || self.saver.failure().is_some()
        {
            return;
        }
        if press.modifiers.is_shortcut() {
            if matches!(press.key, Key::Character('n' | 'N')) {
                let action = if press.modifiers.shift {
                    if self.book.is_some() || self.books_damaged || !new_book_key(press) {
                        return;
                    }
                    NEW_BOOK
                } else if self.book.is_some() {
                    NEW_CHAPTER
                } else {
                    NEW
                };
                self.hide_panel_keys(context);
                self.drafts_action(context, action_id(action));
            }
            return;
        }
        if !matches!(press.key, Key::Up | Key::Down | Key::Enter) {
            return;
        }
        let (rows, pages) = self.paginate(&context.measuring(self.orientation()));
        let Some(visible) = pages.get(self.list_page.min(pages.len().saturating_sub(1))) else {
            return;
        };
        let current = visible
            .iter()
            .copied()
            .find(|&i| Some(rows[i].id) == self.selected_row);
        if press.key == Key::Enter {
            if let Some(row) = current.map(|i| &rows[i]) {
                let verb = if row.book { "book" } else { "open" };
                self.hide_panel_keys(context);
                self.drafts_action(context, action_id(&format!("{verb}-{}", row.id)));
            }
            return;
        }
        let target = match (current, press.key) {
            (Some(i), Key::Up) => i.checked_sub(1),
            (Some(i), _) => Some(i + 1),
            (None, Key::Up) => visible.last().copied(),
            (None, _) => visible.first().copied(),
        };
        if let Some(index) = target.filter(|&i| i < rows.len()) {
            if let Some(page) = pages.iter().position(|p| p.contains(&index)) {
                self.selected_row = Some(rows[index].id);
                self.list_page = page;
                self.show(context);
            }
        }
    }

    pub(super) fn library_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        self.notice = None;
        if action == ActionId::BACK {
            if self.menu == Menu::Closed {
                self.book = None;
                self.moving = None;
                self.list_page = 0;
            }
            self.menu = Menu::Closed;
        } else if action == action_id(SAVE_AGAIN) {
            self.saver.retry(context);
        } else if self.books_damaged {
            return false;
        } else if action == action_id(NEW_MENU) {
            self.menu = if self.menu == Menu::New {
                Menu::Closed
            } else {
                Menu::New
            };
        } else if action == action_id(NEW_CHAPTER) && self.book.is_some()
            || action == action_id(NEW_BOOK) && self.book.is_none()
        {
            self.menu = Menu::Closed;
            if let Some(id) = self.moving.take() {
                self.make_book(id);
                self.stage_books();
                self.saver.flush(context);
                self.list_page = 0;
            } else {
                self.create_chapter(context);
                return true;
            }
        } else {
            for row in self.rows() {
                let id = row.id;
                let is = |verb: &str| action == action_id(&format!("{verb}-{id}"));
                if row.book && is("book") {
                    self.book = self.books.containing(id);
                    if let (Some(index), Some(added)) = (self.book, self.moving.take()) {
                        self.books.0[index].chapters.push(added);
                        self.stage_books();
                        self.saver.flush(context);
                    }
                } else if row.book && is("title") {
                    self.renaming = self.books.containing(id).map(Naming::Book);
                    self.start_name(row.title);
                } else if !row.book && is("move") && self.book.is_none() {
                    if self.books.0.is_empty() {
                        self.make_book(id);
                        self.stage_books();
                        self.saver.flush(context);
                    } else {
                        self.moving = Some(id);
                    }
                } else if !row.book && is("detach") && self.book.is_some() {
                    self.detach(id);
                    self.saver.flush(context);
                    self.book = None;
                } else {
                    continue;
                }
                self.list_page = 0;
                self.menu = Menu::Closed;
                self.show(context);
                return true;
            }
            return false;
        }
        self.show(context);
        true
    }
}
