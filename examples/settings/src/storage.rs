//! Storage is measured on demand by the runtime, never by a sandboxed app.
use super::{
    action_id, page_controls, ActionId, Context, Glyph, Screen, ScreenBuilder, StoreResult, MORE,
    PREVIOUS,
};
use kobo_policy::storage::{Report, KEY};

pub const OPEN: &str = "storage";
const RETRY: &str = "storage-refresh";

#[derive(Default)]
pub struct Storage {
    report: Option<Report>,
    pending: bool,
    page: usize,
    selected: Option<usize>,
    layout: Option<(kobo_sdk::DisplayMetrics, bool, Vec<std::ops::Range<usize>>)>,
}

fn size(bytes: u64) -> String {
    let (unit, scale) = match bytes {
        0 => return "0 KB".to_owned(),
        1..=999 => return "<1 KB".to_owned(),
        1000..=999_999 => ("KB", 1000),
        1_000_000..=999_999_999 => ("MB", 1_000_000),
        _ => ("GB", 1_000_000_000),
    };
    let tenths = bytes.saturating_add(scale / 20) / (scale / 10);
    if tenths == 0 {
        return format!("<1 {unit}");
    }
    if tenths % 10 == 0 || tenths >= 1000 {
        format!("{} {unit}", (tenths + 5) / 10)
    } else {
        format!("{}.{} {unit}", tenths / 10, tenths % 10)
    }
}

fn capacity(bytes: u64) -> String {
    if bytes < 1_000_000_000 {
        return size(bytes);
    }
    let hundredths = bytes.saturating_add(5_000_000) / 10_000_000;
    format!("{}.{:02} GB", hundredths / 100, hundredths % 100)
}

impl Storage {
    pub fn open(&mut self, context: &mut Context) {
        self.page = 0;
        self.selected = None;
        if !self.pending {
            self.pending = true;
            context.store().load(KEY);
        }
    }

    pub fn receive(&mut self, result: StoreResult) {
        self.pending = false;
        self.layout = None;
        self.report = match result {
            StoreResult::Loaded {
                value: Some(bytes), ..
            } => Report::decode(&bytes),
            _ => None,
        };
    }

    pub fn summary(&self) -> String {
        self.report.as_ref().map_or_else(
            || "Apps and files".into(),
            |r| format!("{} free", capacity(r.free)),
        )
    }

    fn header(report: &Report, compact: bool) -> ScreenBuilder {
        let used = report.total - report.free;
        let percent =
            u8::try_from(u128::from(used) * 100 / u128::from(report.total)).unwrap_or(100);
        let head = ScreenBuilder::new("settings-storage")
            .top_bar("Storage")
            .owns_back(true)
            .top_bar_glyph(RETRY, "Refresh", Glyph::Refresh)
            .section_with_value(
                format!("{} used of {}", size(used), capacity(report.total)),
                format!("{} free", capacity(report.free)),
            )
            .progress(percent);
        if compact || report.partial {
            return head;
        }
        let apps = report
            .apps
            .iter()
            .map(kobo_policy::storage::Usage::bytes)
            .fold(0, u64::saturating_add);
        head.facts([
            ("Apps and data", size(apps)),
            ("Other files", size(used.saturating_sub(apps))),
        ])
    }

    fn listing(report: &Report, range: std::ops::Range<usize>, compact: bool) -> ScreenBuilder {
        Self::header(report, compact)
            .section(if report.partial {
                "Some apps omitted"
            } else {
                "Apps by size"
            })
            .rows_with_trailing(range.map(|i| {
                let app = &report.apps[i];
                (
                    format!("usage-{i}"),
                    app.name.as_str(),
                    "",
                    kobo_sdk::RowLead::Number(u16::try_from(i + 1).unwrap_or_default()),
                    size(app.bytes()),
                )
            }))
    }

    fn pages(report: &Report, context: &Context) -> (bool, Vec<std::ops::Range<usize>>) {
        let metrics = context.metrics();
        let fits = |range, compact| {
            !page_controls(Self::listing(report, range, compact), 0, 2)
                .build()
                .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
                .has_errors()
        };
        let compact = !report.apps.is_empty() && !fits(0..1, false);
        let mut pages = Vec::new();
        // All rows have one title and one trailing size. Measure a page
        // once, then check each following page as a whole before shrinking it.
        let mut limit = 12;
        let mut i = 0;
        while i < report.apps.len() {
            let start = i;
            i = (start + limit).min(report.apps.len());
            while i > start + 1 && !fits(start..i, compact) {
                i -= 1;
            }
            if start == 0 {
                limit = i;
            }
            pages.push(start..i);
        }
        (compact, pages)
    }

    pub fn screen(&mut self, context: &Context) -> Screen {
        let head = ScreenBuilder::new("settings-storage")
            .top_bar("Storage")
            .owns_back(true);
        if self.pending {
            return head
                .splash(Some(Glyph::Folder), "Measuring storage…", "")
                .build();
        }
        let Some(r) = &self.report else {
            return head
                .splash(Some(Glyph::Folder), "Storage details are unavailable.", "")
                .primary_button(RETRY, "Retry")
                .build();
        };
        if let Some(app) = self.selected.and_then(|i| r.apps.get(i)) {
            return ScreenBuilder::new("settings-storage-app")
                .top_bar(app.name.clone())
                .owns_back(true)
                .heading_at_level(2, size(app.bytes()))
                .section("Storage used")
                .facts([
                    ("App", size(app.program)),
                    ("Documents and data", size(app.data)),
                    ("Previous version", size(app.previous)),
                ])
                .build();
        }
        if r.apps.is_empty() {
            return Self::header(r, false)
                .secondary(if r.partial {
                    "App sizes exceed the scan limit."
                } else {
                    "No app data found."
                })
                .build();
        }
        if self
            .layout
            .as_ref()
            .is_none_or(|(metrics, _, _)| *metrics != context.metrics())
        {
            let (compact, pages) = Self::pages(r, context);
            self.layout = Some((context.metrics(), compact, pages));
        }
        let (_, compact, pages) = self.layout.as_ref().expect("measured this report");
        let page = self.page.min(pages.len() - 1);
        page_controls(
            Self::listing(r, pages[page].clone(), *compact),
            page,
            pages.len(),
        )
        .build()
    }

    pub fn action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == ActionId::BACK {
            return self.selected.take().is_some();
        }
        if self.selected.is_some() || self.pending {
            return true;
        }
        if action == action_id(RETRY) {
            self.open(context);
        } else if let Some(r) = &self.report {
            if action == action_id(MORE) {
                if let Some((_, _, pages)) = &self.layout {
                    self.page = (self.page + 1).min(pages.len().saturating_sub(1));
                }
            } else if action == action_id(PREVIOUS) {
                self.page = self.page.saturating_sub(1);
            } else if let Some(i) =
                (0..r.apps.len()).find(|i| action_id(&format!("usage-{i}")) == action)
            {
                self.selected = Some(i);
            }
        }
        true
    }
}
