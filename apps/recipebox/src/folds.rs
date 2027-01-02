//! Where a page ends.
//!
//! The things on a page are laid out once on a panel far taller than any
//! reader has, and the page ends after the last of them that would be whole
//! on the real one. What is measured is then what is drawn, headings, gaps
//! and all.

use kobo_sdk::{Chrome, DisplayMetrics, Screen, ScreenBuilder, MAX_ROWS};
use kobo_ui::Layout;
use std::ops::Range;

/// The pages of what is on screen, kept from one drawing to the next.
#[derive(Default)]
pub struct Folds {
    of: Option<(DisplayMetrics, String)>,
    pages: Vec<Range<usize>>,
}

impl Folds {
    pub fn clear(&mut self) {
        self.of = None;
    }

    pub fn pages(&self) -> usize {
        self.pages.len()
    }

    /// Notes how many pages there are of something folded in another way.
    pub fn set(&mut self, pages: Vec<Range<usize>>) {
        self.of = None;
        self.pages = pages;
    }

    /// The pages of `name`, folded now unless they are known.
    pub fn of(
        &mut self,
        metrics: DisplayMetrics,
        name: &str,
        fold: impl FnOnce() -> Vec<Range<usize>>,
    ) -> &[Range<usize>] {
        let known = self
            .of
            .as_ref()
            .is_some_and(|(for_metrics, of)| *for_metrics == metrics && of == name);
        if !known {
            self.pages = fold();
            self.of = Some((metrics, name.to_owned()));
        }
        &self.pages
    }
}

fn tall(metrics: &DisplayMetrics) -> DisplayMetrics {
    DisplayMetrics {
        height: 40_000,
        ..*metrics
    }
}

fn laid_out(metrics: &DisplayMetrics, screen: &Screen) -> Layout {
    screen.layout_with(metrics, &Chrome::measuring(true))
}

/// The room between the bars, in pixels.
pub fn room(metrics: &DisplayMetrics, screen: &Screen) -> i32 {
    laid_out(metrics, screen).content.height
}

/// How tall everything between the bars is, whether there is room or not.
pub fn height(metrics: &DisplayMetrics, screen: &Screen) -> i32 {
    laid_out(&tall(metrics), screen).content_used()
}

pub fn fits(metrics: &DisplayMetrics, screen: &Screen) -> bool {
    height(metrics, screen) <= room(metrics, screen)
}

/// Cuts `count` things into pages.
///
/// `build` makes the page that holds a range of them, and is told whether it
/// is the first. `foot` finds how far down one of them reaches, given its
/// place on the page. `leads` says that a thing may not be the last on its
/// page, because it is the heading of what follows.
pub fn fold(
    metrics: &DisplayMetrics,
    count: usize,
    build: impl Fn(bool, Range<usize>) -> ScreenBuilder,
    foot: impl Fn(&Screen, &Layout, usize, usize) -> Option<i32>,
    leads: impl Fn(usize) -> bool,
) -> Vec<Range<usize>> {
    let tall = tall(metrics);
    let mut pages: Vec<Range<usize>> = Vec::new();
    let mut start = 0;
    while start < count || pages.is_empty() {
        let first = pages.is_empty();
        let end = (start + MAX_ROWS).min(count);
        let screen = build(first, start..end).build();
        let content = laid_out(metrics, &build(first, start..start).build()).content;
        let bottom = content.y + content.height;
        let layout = laid_out(&tall, &screen);
        let mut fit = (start..end)
            .take_while(|at| {
                foot(&screen, &layout, start, *at).is_some_and(|reaches| reaches <= bottom)
            })
            .count();
        while fit > 0 && start + fit < count && leads(start + fit - 1) {
            fit -= 1;
        }
        if fit == 0 && !first && start < count {
            // Taller than a page by itself, which nothing here should be. A
            // page with its end cut off is better than no more pages.
            fit = 1;
        }
        pages.push(start..start + fit);
        start += fit;
    }
    pages
}
