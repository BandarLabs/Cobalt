//! Bind ruby to span markers before whitespace normalization. A container can
//! pair individual bases, or annotate a group on the opposite side.
use super::{attribute, declarations, decode_entities, skip_element, State};
use crate::RubyAnchor;
use std::ops::Range;

#[derive(Default)]
pub(super) struct Annotations {
    stack: Vec<Group>,
    pub(super) readings: Vec<String>,
    pub(super) anchors: Vec<RubyAnchor>,
    marker: u16,
    boundary: Option<usize>,
    overflow: usize,
}

#[derive(Default)]
struct Group {
    from: usize,
    base: usize,
    bases: Vec<Range<usize>>,
    cursor: usize,
    layers: usize,
    under: bool,
    side: Option<bool>,
}

impl Group {
    fn range(&mut self, name: &str, tag: &str, at: usize) -> Range<usize> {
        if name == "rtc" || self.bases.is_empty() && self.side.is_some() {
            self.from..at
        } else if let Some(base) = self.bases.get(self.cursor) {
            let span = attribute(tag, "rbspan")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(1)
                .clamp(1, 512);
            self.cursor = (self.cursor + span).min(self.bases.len());
            base.start..self.bases[self.cursor - 1].end
        } else {
            let range = self.base..at;
            self.base = at;
            range
        }
    }
}
impl Annotations {
    pub(super) fn starts(&self, at: usize) -> bool {
        self.boundary == Some(at)
    }
}

fn side(css: &str) -> Option<bool> {
    declarations(Some(css))
        .filter_map(|(k, v)| {
            if !matches!(k, "ruby-position" | "-webkit-ruby-position") {
                return None;
            }
            match v {
                "under" | "after" => Some(true),
                "over" | "before" => Some(false),
                _ => None,
            }
        })
        .last()
}

impl State {
    pub(super) fn annotation<'a>(
        &mut self,
        name: &str,
        tag: &str,
        rest: &'a str,
    ) -> Option<&'a str> {
        if tag.ends_with('/') {
            return Some(rest);
        }
        let closing = tag.starts_with('/');
        let at = self.spans.len();
        let ruby = &mut self.ruby;
        if name == "ruby" {
            if closing {
                if ruby.overflow > 0 {
                    ruby.overflow -= 1;
                } else {
                    ruby.stack.pop();
                }
            } else if ruby.stack.len() >= 8 {
                ruby.overflow += 1;
            } else {
                let css = self.stylesheet.cascade(name, tag, &self.block_stack);
                let under = side(&css).unwrap_or_else(|| {
                    ruby.stack
                        .last()
                        .map_or(self.block_style.ruby_under, |parent| !parent.under)
                });
                ruby.stack.push(Group {
                    from: at,
                    base: at,
                    under,
                    ..Group::default()
                });
            }
            ruby.boundary = Some(at);
            return Some(rest);
        }
        if ruby.overflow > 0 {
            return None;
        }
        let group = ruby.stack.last_mut()?;
        if name == "rb" {
            if closing {
                if group.base < at && group.bases.len() < 512 {
                    group.bases.push(group.base..at);
                }
            } else {
                group.base = at;
            }
            ruby.boundary = Some(at);
            return Some(rest);
        }
        if closing {
            if name == "rtc" {
                group.side = None;
            }
            return Some(rest);
        }
        let css = self.stylesheet.cascade(name, tag, &self.block_stack);
        let end = skip_element(rest, name);
        let consumed = &rest[..rest.len() - end.len()];
        let (body, _) = consumed.rsplit_once("</")?;
        if name == "rtc" {
            group.cursor = 0;
            group.side = Some(side(&css).unwrap_or(group.under ^ (group.layers % 2 == 1)));
            group.layers += 1;
            if body.contains("<rt") {
                return Some(rest);
            }
        }
        let words: String = body
            .split('<')
            .map(|part| part.split_once('>').map_or(part, |(_, t)| t))
            .collect();
        let words = decode_entities(words.trim());
        let under = side(&css).or(group.side).unwrap_or(group.under);
        let range = group.range(name, tag, at);
        let spans = self.spans.get_mut(range)?;
        if words.is_empty() {
            return Some(end);
        }
        if words.len() > 256 || ruby.readings.len() >= 512 || spans.is_empty() {
            return None;
        }
        let mut markers = spans
            .iter_mut()
            .filter(|s| !s.text.trim().is_empty())
            .map(|s| {
                *s.style.ruby.get_or_insert_with(|| {
                    let key = ruby.marker;
                    ruby.marker = ruby.marker.saturating_add(1);
                    key
                })
            });
        let first = markers.next()?;
        let last = markers.last().unwrap_or(first);
        ruby.anchors.push(RubyAnchor { first, last, under });
        ruby.readings.push(words);
        ruby.boundary = Some(at);
        if name == "rtc" {
            group.side = None;
        }
        Some(end)
    }
}
