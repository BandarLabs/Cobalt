//! Anki names a path with `::`. Only the groups containing cards have
//! schedules. A folder is a view over those groups, never a second queue.
use super::{
    bounded_label,
    study::{DeckStats, Group},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Picker {
    pub rows: Vec<DeckChoice>,
    pub due: usize,
    pub selected: usize,
    pub available: bool,
}

pub(super) struct DeckChoice {
    pub members: Vec<usize>,
    pub folder: Option<String>,
    pub checked: bool,
    pub action: String,
    pub title: String,
    pub summary: String,
    pub due: usize,
}

impl Picker {
    pub fn new(
        groups: &[Group],
        stats: &[DeckStats],
        selected: &BTreeSet<usize>,
        parent: &str,
    ) -> Self {
        let mut picker = Self::default();
        let mut due_groups = Vec::new();
        let mut branches = BTreeMap::<&str, Vec<usize>>::new();
        let prefix = format!("{parent}::");
        for (index, group) in groups.iter().enumerate() {
            let stat = &stats[index];
            let count = stat.due + stat.new.len();
            picker.available |= count > 0;
            if selected.contains(&index) {
                picker.selected += count;
            }
            let name = group.name.as_str();
            let path = if parent.is_empty() {
                name
            } else if name == parent {
                // This deck also has cards directly in it.
                ""
            } else if let Some(path) = name.strip_prefix(&prefix) {
                path
            } else {
                continue;
            };
            picker.due += stat.due;
            if parent.is_empty() && stat.due > 0 {
                due_groups.push(index);
            }
            let child = path.split_once("::").map_or(path, |(child, _)| child);
            branches.entry(child).or_default().push(index);
        }
        for (name, indices) in branches {
            let path = if parent.is_empty() {
                name.to_owned()
            } else if name.is_empty() {
                parent.to_owned()
            } else {
                format!("{parent}::{name}")
            };
            let first = indices[0];
            let folder = indices.iter().any(|&i| groups[i].name != path);
            let members: Vec<usize> = indices
                .iter()
                .copied()
                .filter(|&i| stats[i].due != 0 || !stats[i].new.is_empty())
                .collect();
            let marked = members.iter().filter(|i| selected.contains(i)).count();
            let checked = marked > 0 && marked == members.len();
            let due = indices.iter().map(|&i| stats[i].due).sum();
            let new: usize = indices.iter().map(|&i| stats[i].new.len()).sum();
            let total: usize = indices.iter().map(|&i| stats[i].total).sum();
            let cleared: usize = indices.iter().map(|&i| stats[i].cleared).sum();
            let summary = summary(total, due, new, cleared, folder, marked, members.len());
            picker.rows.push(DeckChoice {
                action: if folder {
                    format!("branch-{first}")
                } else {
                    format!("deck-{first}")
                },
                title: bounded_label(
                    if name.is_empty() {
                        "In this deck"
                    } else {
                        name
                    },
                    "Imported deck",
                ),
                summary,
                due,
                members,
                checked,
                folder: folder.then_some(path),
            });
        }
        // Avoid a second row for the exact same set of cards.
        if due_groups.len() > 1 && !picker.rows.iter().any(|row| row.members == due_groups) {
            picker.rows.insert(
                0,
                DeckChoice {
                    action: "deck-all".into(),
                    title: "All due cards".into(),
                    summary: format!("Across {} decks", due_groups.len()),
                    due: picker.due,
                    checked: selected.iter().copied().eq(due_groups.iter().copied()),
                    members: due_groups,
                    folder: None,
                },
            );
        }
        picker
    }
}

fn summary(
    total: usize,
    due: usize,
    new: usize,
    cleared: usize,
    folder: bool,
    marked: usize,
    eligible: usize,
) -> String {
    if marked > 0 && marked < eligible {
        format!("{marked} of {eligible} selected")
    } else if folder && due > 0 && new > 0 {
        format!("{due} due · {new} new")
    } else {
        let progress = if new > 0 {
            format!("{new} new to study")
        } else if folder && due > 0 {
            format!("{due} due")
        } else if cleared > 0 {
            format!("{cleared} done today")
        } else if due > 0 {
            "Due today".to_owned()
        } else {
            "None due".to_owned()
        };
        format!(
            "{total} {} · {progress}",
            if total == 1 { "card" } else { "cards" }
        )
    }
}
