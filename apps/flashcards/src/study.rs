//! Which cards are due on the reader today, and in what order.
//!
//! The bundle carries the queue the computer saw on the day it was made.
//! That queue is where the reader starts, not where it stops: every card the
//! reader grades gets its own next day from [`crate::scheduler`], a missed
//! card comes back at the end of the same session, and cards Anki had
//! scheduled for later days come due when their day arrives.

use crate::scheduler::{self, Prior, Schedule};
use crate::Grade;
use kobo_flashcards_format::{BundleManifest, Card, ReviewRecord};
use std::collections::{BTreeMap, BTreeSet};

/// The earliest day a collection's creation date is believed: 1 January
/// 1990. Anki stores review dates as days since the collection was made, and
/// a converter that left that date at zero would otherwise put every review
/// card in the collection due at once.
const EARLIEST_COLLECTION_DAY: i64 = 7_305;

/// A deck with cards of its own. Subdecks share the source calendar of
/// their root, but can be studied independently.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Group {
    pub deck_id: i64,
    pub name: String,
    /// The reader day Anki counts its review dates from, when known.
    day_zero: Option<i64>,
}

#[derive(Default, Clone)]
pub struct DeckStats {
    pub total: usize,
    pub due: usize,
    pub cleared: usize,
    /// Optional new cards, outside Anki's queue. Never part of All due cards.
    pub new: Vec<i64>,
}

pub const NEW_BATCH: usize = 20;

#[derive(Clone, Debug)]
pub struct Study {
    today: i64,
    offset_minutes: i16,
    groups: Vec<Group>,
    /// The group of each card, by its index in the manifest.
    card_groups: Vec<Option<usize>>,
    /// Position in the imported queue, for cards that were due on import day.
    queue_rank: BTreeMap<i64, usize>,
    schedules: BTreeMap<i64, Schedule>,
    /// Cards missed today, in the order they were missed.
    again_order: Vec<i64>,
    /// Every card due today, in the order they come up.
    due: Vec<i64>,
    /// Fixed at Start, so grading a card never draws a replacement.
    session_new: BTreeSet<i64>,
    /// The day an undated grade is taken to have been given.
    undated_day: i64,
}

impl Study {
    pub fn new(manifest: &BundleManifest, today: i64, offset_minutes: i16) -> Self {
        let created = |source: usize| {
            manifest
                .sources
                .get(source)
                .and_then(|source| local_day(source.collection_created, offset_minutes))
                .filter(|day| (EARLIEST_COLLECTION_DAY..=today).contains(day))
        };
        let names: BTreeMap<i64, &str> = manifest
            .decks
            .iter()
            .map(|deck| (deck.id, deck.name.as_str()))
            .collect();
        let roots = root_decks(manifest);
        let home = |card: &Card| {
            if card.original_deck_id == 0 {
                card.deck_id
            } else {
                card.original_deck_id
            }
        };
        let mut calendars = BTreeMap::new();
        for queue in &manifest.review_queue.decks {
            calendars
                .entry(queue.root_deck_id)
                .or_insert_with(|| created(queue.source_index));
        }
        let shared_day = one_day((0..manifest.sources.len()).map(created));
        let queue_rank = manifest
            .review_queue
            .card_ids
            .iter()
            .enumerate()
            .map(|(rank, id)| (*id, rank))
            .collect();
        let mut ids: Vec<_> = manifest
            .cards
            .iter()
            .map(home)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        ids.sort_by_key(|id| names.get(id).copied().unwrap_or_default());
        let mut indices = BTreeMap::new();
        let groups = ids
            .into_iter()
            .enumerate()
            .map(|(index, deck_id)| {
                indices.insert(deck_id, index);
                let root = roots.get(&deck_id).copied().unwrap_or(deck_id);
                Group {
                    deck_id,
                    name: names
                        .get(&deck_id)
                        .copied()
                        .unwrap_or("Imported deck")
                        .to_owned(),
                    day_zero: calendars.get(&root).copied().unwrap_or(shared_day),
                }
            })
            .collect();
        let card_groups = manifest
            .cards
            .iter()
            .map(|card| indices.get(&home(card)).copied())
            .collect();
        // A grade from before the reader dated them was given after the
        // newest change to any card in the bundle, since the bundle was made
        // after it. Counting it as today's instead moved it forward every
        // day, so those cards never came due again.
        let undated_day = manifest
            .cards
            .iter()
            .map(|card| card.modified)
            .max()
            .and_then(|seconds| local_day(seconds, offset_minutes))
            .filter(|day| (EARLIEST_COLLECTION_DAY..=today).contains(day))
            .unwrap_or(today);
        let mut study = Self {
            today,
            offset_minutes,
            undated_day,
            groups,
            card_groups,
            queue_rank,
            schedules: BTreeMap::new(),
            again_order: Vec::new(),
            due: Vec::new(),
            session_new: BTreeSet::new(),
        };
        study.rebuild(manifest);
        study
    }

    /// Replays the review log. A grade counts for a card while the card
    /// still carries the Anki schedule it was given against, so pushing an
    /// unchanged collection again keeps the reader's progress, and a card
    /// studied in Anki since then starts from Anki's word instead.
    pub fn replay(&mut self, manifest: &BundleManifest, records: &[ReviewRecord]) {
        for record in records {
            let Ok(index) = manifest
                .cards
                .binary_search_by_key(&record.card_id, |card| card.id)
            else {
                continue;
            };
            let card = &manifest.cards[index];
            if record.imported_due != card.due
                || record.imported_reps != i64::from(card.repetitions)
            {
                continue;
            }
            let Some(grade) = Grade::from_action(&record.grade) else {
                continue;
            };
            // A clock that went backwards is not allowed to put a grade in
            // the future.
            let day = record.day.unwrap_or(self.undated_day).min(self.today);
            self.apply(index, card, grade, day);
        }
        self.rebuild(manifest);
    }

    /// Grades a card today.
    pub fn grade(&mut self, manifest: &BundleManifest, card_id: i64, grade: Grade) {
        if let Ok(index) = manifest
            .cards
            .binary_search_by_key(&card_id, |card| card.id)
        {
            self.apply(index, &manifest.cards[index], grade, self.today);
            self.rebuild(manifest);
        }
    }

    /// Moves to a new day, if it is one. True when anything changed.
    pub fn set_today(&mut self, manifest: &BundleManifest, today: i64) -> bool {
        if today == self.today {
            return false;
        }
        self.today = today;
        self.rebuild(manifest);
        true
    }

    pub const fn today(&self) -> i64 {
        self.today
    }

    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// Count all decks in one pass instead of walking every card per row.
    pub fn deck_stats(&self, manifest: &BundleManifest) -> Vec<DeckStats> {
        let mut stats = vec![DeckStats::default(); self.groups.len()];
        for id in &self.due {
            if let Some(group) = self.group_of(manifest, *id) {
                stats[group].due += 1;
            }
        }
        let mut new = Vec::new();
        let mut studied_new = vec![0; self.groups.len()];
        for (index, card) in manifest.cards.iter().enumerate() {
            let Some(group) = self.card_groups[index] else {
                continue;
            };
            let stat = &mut stats[group];
            stat.total += 1;
            if let Some(schedule) = self.schedules.get(&card.id) {
                if schedule.last_day == self.today && schedule.due_day > self.today {
                    stat.cleared += 1;
                    if card.queue == 0
                        && card.card_type == 0
                        && !self.queue_rank.contains_key(&card.id)
                    {
                        studied_new[group] += 1;
                    }
                }
            } else if stat.due == 0
                && card.queue == 0
                && card.card_type == 0
                && !self.queue_rank.contains_key(&card.id)
            {
                new.push((group, card.due, card.id));
            }
        }
        new.sort_unstable();
        for (group, _, id) in new {
            let stat = &mut stats[group];
            // Returning to a partially completed optional batch offers its
            // remainder. Finishing an imported queue never starts a new one.
            if stat.cleared == studied_new[group] && stat.new.len() + studied_new[group] < NEW_BATCH
            {
                stat.new.push(id);
            }
        }
        stats
    }

    pub fn set_session_new(&mut self, manifest: &BundleManifest, ids: &[i64]) {
        if ids.is_empty() && self.session_new.is_empty() {
            return;
        }
        self.session_new = ids.iter().copied().collect();
        self.rebuild(manifest);
    }

    /// Filter the ordered queue without regrouping cards or moving misses.
    pub fn due(&self, manifest: &BundleManifest, selection: Option<&BTreeSet<usize>>) -> Vec<i64> {
        self.due
            .iter()
            .copied()
            .filter(|card_id| {
                selection.is_none_or(|groups| {
                    self.group_of(manifest, *card_id)
                        .is_some_and(|g| groups.contains(&g))
                })
            })
            .collect()
    }

    /// Cards graded today that are not due again today.
    pub fn cleared_today(
        &self,
        manifest: &BundleManifest,
        selection: Option<&BTreeSet<usize>>,
    ) -> usize {
        self.schedules
            .iter()
            .filter(|(card_id, schedule)| {
                schedule.last_day == self.today
                    && schedule.due_day > self.today
                    && (selection.is_none_or(|groups| {
                        self.group_of(manifest, **card_id)
                            .is_some_and(|g| groups.contains(&g))
                    }))
            })
            .count()
    }

    /// The first day after today that a card in the selection comes due.
    pub fn next_due_day(
        &self,
        manifest: &BundleManifest,
        selection: Option<&BTreeSet<usize>>,
    ) -> Option<i64> {
        manifest
            .cards
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                selection.is_none_or(|groups| {
                    self.card_groups[*index].is_some_and(|g| groups.contains(&g))
                })
            })
            .filter_map(|(index, card)| match self.schedules.get(&card.id) {
                Some(schedule) => Some(schedule.due_day),
                None if self.queue_rank.contains_key(&card.id) => None,
                None => self.anki_due_day(index, card),
            })
            .filter(|day| *day > self.today)
            .min()
    }

    fn group_of(&self, manifest: &BundleManifest, card_id: i64) -> Option<usize> {
        let index = manifest
            .cards
            .binary_search_by_key(&card_id, |card| card.id)
            .ok()?;
        self.card_groups.get(index).copied().flatten()
    }

    fn apply(&mut self, index: usize, card: &Card, grade: Grade, day: i64) {
        let prior = Prior::of(card, self.anki_due_day(index, card));
        let next = scheduler::answer(self.schedules.get(&card.id), prior, day, grade);
        self.schedules.insert(card.id, next);
        self.again_order.retain(|known| *known != card.id);
        if grade == Grade::Again {
            self.again_order.push(card.id);
        }
    }

    /// The reader day Anki had this card due, for cards with a dated
    /// schedule: reviews and relearning count days from the collection's
    /// creation, learning steps carry a time of day.
    fn anki_due_day(&self, index: usize, card: &Card) -> Option<i64> {
        match card.queue {
            2 | 3 => {
                let group = self.card_groups.get(index).copied().flatten()?;
                let zero = self.groups.get(group)?.day_zero?;
                Some(zero.saturating_add(card.due))
            }
            1 => local_day(card.due, self.offset_minutes),
            _ => None,
        }
    }

    fn rebuild(&mut self, manifest: &BundleManifest) {
        let today = self.today;
        let mut fresh: Vec<((u8, i64, i64), i64)> = Vec::new();
        let mut missed = Vec::new();
        for (index, card) in manifest.cards.iter().enumerate() {
            if self.card_groups.get(index).copied().flatten().is_none() {
                continue;
            }
            match self.schedules.get(&card.id) {
                Some(schedule) if schedule.due_day <= today => {
                    if schedule.again && schedule.last_day == today {
                        missed.push(card.id);
                    } else {
                        fresh.push(((1, schedule.due_day, card.id), card.id));
                    }
                }
                Some(_) => {}
                None => {
                    if let Some(rank) = self.queue_rank.get(&card.id) {
                        let rank = i64::try_from(*rank).unwrap_or(i64::MAX);
                        fresh.push(((0, rank, 0), card.id));
                    } else if self.session_new.contains(&card.id)
                        && card.queue == 0
                        && card.card_type == 0
                    {
                        fresh.push(((2, card.due, card.id), card.id));
                    } else if let Some(day) = self.anki_due_day(index, card) {
                        if day <= today {
                            fresh.push(((1, day, card.id), card.id));
                        }
                    }
                }
            }
        }
        fresh.sort_unstable();
        self.again_order.retain(|card_id| missed.contains(card_id));
        self.due = fresh.into_iter().map(|(_, card_id)| card_id).collect();
        self.due.extend(self.again_order.iter().copied());
    }
}

/// The top-level deck of every deck, by id. Anki nests decks by name, so a
/// deck's root is the deck named by the first part of its own name.
fn root_decks(manifest: &BundleManifest) -> BTreeMap<i64, i64> {
    let by_name: BTreeMap<&str, i64> = manifest
        .decks
        .iter()
        .rev()
        .map(|deck| (deck.name.as_str(), deck.id))
        .collect();
    manifest
        .decks
        .iter()
        .map(|deck| {
            let top = deck.name.split("::").next().unwrap_or(&deck.name);
            (deck.id, by_name.get(top).copied().unwrap_or(deck.id))
        })
        .collect()
}

/// The day every one of `days` is, if they all name the same one. A source
/// without a creation day, or none at all, leaves nothing to count from.
fn one_day(mut days: impl Iterator<Item = Option<i64>>) -> Option<i64> {
    let first = days.next()??;
    days.all(|day| day == Some(first)).then_some(first)
}

/// Days since 1970 on the reader's calendar for a Unix time in seconds.
fn local_day(seconds: i64, offset_minutes: i16) -> Option<i64> {
    (seconds > 0).then(|| {
        seconds
            .saturating_add(i64::from(offset_minutes) * 60)
            .div_euclid(86_400)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_flashcards_format::{Deck, DeckQueue, ReviewQueue, Source, CONVERTER_REVISION};

    const DAY: i64 = 20_000;

    fn source(created_day: i64) -> Source {
        Source {
            package_kind: "apkg".to_owned(),
            collection_member: "collection.anki2".to_owned(),
            collection_schema: 18,
            normalized_schema: 18,
            collection_id: 1,
            collection_created: created_day * 86_400 + 4 * 3_600,
            collection_modified: 1,
            schema_modified: 1,
            dirty: 0,
            user_sequence: 0,
            last_sync: 0,
            note_count: 0,
            card_count: 0,
            converter_revision: CONVERTER_REVISION.to_owned(),
            original_config_json: "{}".to_owned(),
            original_models_json: "{}".to_owned(),
            original_decks_json: "{}".to_owned(),
            original_deck_configurations_json: "{}".to_owned(),
            original_tags_json: "{}".to_owned(),
            normalized_config: Vec::new(),
            normalized_tags: Vec::new(),
        }
    }

    fn card(id: i64, deck_id: i64, queue: i32, due: i64) -> Card {
        Card {
            id,
            note_id: id,
            deck_id,
            ordinal: 0,
            user_sequence: 0,
            queue,
            card_type: queue.max(0),
            due,
            interval: if queue == 2 { 10 } else { 0 },
            ease_factor: if queue == 2 { 2500 } else { 0 },
            repetitions: if queue == 2 { 3 } else { 0 },
            lapses: 0,
            remaining_steps: 0,
            original_due: 0,
            original_deck_id: 0,
            flags: 0,
            data: String::new(),
            modified: 1,
            template_name: String::new(),
            front: format!("Front {id}"),
            back: format!("Back {id}"),
            front_spans: Vec::new(),
            back_spans: Vec::new(),
            tags: Vec::new(),
            question_media_names: Vec::new(),
            answer_media_names: Vec::new(),
            media_names: Vec::new(),
            attachments: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    /// Three new cards due on import day in "Words", and two review cards in
    /// "Verbs" that Anki had due after import day.
    fn manifest(created_day: i64) -> BundleManifest {
        let mut manifest = BundleManifest::empty(source(created_day));
        for (id, name) in [(1, "Words"), (2, "Verbs"), (3, "Verbs::Irregular")] {
            manifest.decks.push(Deck {
                id,
                name: name.to_owned(),
                configuration_id: Some(1),
                original_json: "{}".to_owned(),
            });
        }
        manifest.cards = vec![
            card(1, 1, 0, 1),
            card(2, 1, 0, 2),
            card(3, 1, 0, 3),
            card(4, 2, 2, DAY - created_day + 2),
            card(5, 3, 2, DAY - created_day + 5),
        ];
        manifest.review_queue = ReviewQueue {
            card_ids: vec![1, 2, 3],
            new_count: 3,
            learning_count: 0,
            review_count: 0,
            decks: vec![DeckQueue {
                source_index: 0,
                root_deck_id: 1,
                card_ids: vec![1, 2, 3],
                new_count: 3,
                learning_count: 0,
                review_count: 0,
            }],
        };
        manifest
    }

    #[test]
    fn a_missed_card_comes_back_after_the_rest_of_the_queue() {
        let manifest = manifest(19_000);
        let mut study = Study::new(&manifest, DAY, 0);
        assert_eq!(study.due(&manifest, None), vec![1, 2, 3]);
        study.grade(&manifest, 1, Grade::Again);
        assert_eq!(study.due(&manifest, None), vec![2, 3, 1]);
        study.grade(&manifest, 2, Grade::Again);
        assert_eq!(study.due(&manifest, None), vec![3, 1, 2]);
        study.grade(&manifest, 3, Grade::Good);
        study.grade(&manifest, 1, Grade::Good);
        assert_eq!(study.due(&manifest, None), vec![2]);
        study.grade(&manifest, 2, Grade::Hard);
        assert!(study.due(&manifest, None).is_empty());
        assert_eq!(study.cleared_today(&manifest, None), 3);
    }

    #[test]
    fn graded_cards_come_due_again_on_their_own() {
        let manifest = manifest(19_000);
        let mut study = Study::new(&manifest, DAY, 0);
        for card_id in [1, 2, 3] {
            study.grade(&manifest, card_id, Grade::Good);
        }
        let next = study
            .next_due_day(&manifest, Some(&BTreeSet::from([2])))
            .expect("a next day");
        assert!(next > DAY);
        assert!(study.set_today(&manifest, next));
        assert!(!study.due(&manifest, Some(&BTreeSet::from([2]))).is_empty());
        assert_eq!(study.cleared_today(&manifest, None), 0);
    }

    #[test]
    fn a_partly_studied_new_batch_can_be_finished_without_refilling_it() {
        let mut m = manifest(19_000);
        m.cards.extend((6..=32).map(|id| card(id, 3, 0, id)));
        let mut study = Study::new(&m, DAY, 0);
        let initial = study.deck_stats(&m)[1].new.clone();
        assert_eq!(initial.len(), super::NEW_BATCH);
        study.set_session_new(&m, &initial);
        study.grade(&m, initial[0], Grade::Good);
        study.set_session_new(&m, &[]);
        assert_eq!(study.deck_stats(&m)[1].new, initial[1..]);
    }

    #[test]
    fn subdecks_offer_only_unseen_new_cards_and_only_when_explicitly_chosen() {
        let mut manifest = manifest(19_000);
        manifest
            .cards
            .extend([card(6, 3, 0, 2), card(7, 3, 0, 1), card(8, 3, -1, 0)]);
        let mut study = Study::new(&manifest, DAY, 0);
        let stats = study.deck_stats(&manifest);
        assert_eq!(stats[1].new, [7, 6]);
        assert_eq!(study.due(&manifest, None), [1, 2, 3]);
        study.set_session_new(&manifest, &stats[1].new);
        let selection = BTreeSet::from([1, 2]);
        assert_eq!(study.due(&manifest, Some(&selection)), [1, 2, 3, 7, 6]);
        study.grade(&manifest, 7, Grade::Again);
        assert_eq!(study.due(&manifest, Some(&selection)), [1, 2, 3, 6, 7]);
        study.set_session_new(&manifest, &[]);
        assert_eq!(study.due(&manifest, None), [1, 2, 3, 7]);
    }

    #[test]
    fn anki_review_cards_come_due_on_their_own_day_in_their_own_deck() {
        let manifest = manifest(19_000);
        let mut study = Study::new(&manifest, DAY, 0);
        assert_eq!(study.groups().len(), 3);
        assert_eq!(study.groups()[0].name, "Verbs");
        assert_eq!(study.groups()[1].name, "Verbs::Irregular");
        assert!(study
            .due(&manifest, Some(&BTreeSet::from([0, 1])))
            .is_empty());
        assert_eq!(
            study.next_due_day(&manifest, Some(&BTreeSet::from([0, 1]))),
            Some(DAY + 2)
        );
        study.set_today(&manifest, DAY + 5);
        assert_eq!(
            study.due(&manifest, Some(&BTreeSet::from([0, 1]))),
            vec![4, 5]
        );
    }

    #[test]
    fn a_merged_deck_without_a_due_queue_is_dated_when_every_source_counts_from_one_day() {
        let mut manifest = manifest(19_000);
        manifest.sources.push(source(19_000));
        let mut study = Study::new(&manifest, DAY, 0);
        assert_eq!(
            study.next_due_day(&manifest, Some(&BTreeSet::from([0, 1]))),
            Some(DAY + 2)
        );
        study.set_today(&manifest, DAY + 5);
        assert_eq!(
            study.due(&manifest, Some(&BTreeSet::from([0, 1]))),
            vec![4, 5]
        );
    }

    #[test]
    fn a_merged_deck_without_a_due_queue_waits_when_its_sources_count_from_different_days() {
        let mut manifest = manifest(19_000);
        manifest.sources.push(source(18_000));
        let mut study = Study::new(&manifest, DAY, 0);
        assert_eq!(
            study.next_due_day(&manifest, Some(&BTreeSet::from([0, 1]))),
            None
        );
        study.set_today(&manifest, DAY + 400);
        assert!(study
            .due(&manifest, Some(&BTreeSet::from([0, 1])))
            .is_empty());
    }

    #[test]
    fn a_collection_without_a_creation_date_offers_only_its_imported_queue() {
        let manifest = manifest(0);
        let mut study = Study::new(&manifest, DAY, 0);
        study.set_today(&manifest, DAY + 400);
        assert_eq!(study.due(&manifest, None), vec![1, 2, 3]);
        assert_eq!(
            study.next_due_day(&manifest, Some(&BTreeSet::from([0, 1]))),
            None
        );
    }

    #[test]
    fn a_logged_grade_survives_a_new_push_of_the_same_schedule_only() {
        let manifest = manifest(19_000);
        let record = |card_id: i64, reps: i64| ReviewRecord {
            bundle_sha256: "a".repeat(64),
            card_id,
            grade: "good".to_owned(),
            imported_due: card_id,
            imported_reps: reps,
            day: Some(DAY - 1),
        };
        let mut study = Study::new(&manifest, DAY, 0);
        study.replay(&manifest, &[record(1, 0), record(2, 4)]);
        // Card 1 was graded yesterday against the schedule it still has, so
        // it is not due; card 2 has been studied in Anki since, so Anki's
        // queue stands.
        assert_eq!(study.due(&manifest, None), vec![2, 3]);
    }

    /// A grade logged before grades carried a day stays on one day, so its
    /// card comes due again instead of always being days away.
    #[test]
    fn an_undated_grade_does_not_move_forward_with_the_calendar() {
        let mut manifest = manifest(19_000);
        for card in &mut manifest.cards {
            card.modified = (DAY - 40) * 86_400;
        }
        let mut study = Study::new(&manifest, DAY, 0);
        study.replay(
            &manifest,
            &[ReviewRecord {
                bundle_sha256: "a".repeat(64),
                card_id: 1,
                grade: "good".to_owned(),
                imported_due: 1,
                imported_reps: 0,
                day: None,
            }],
        );
        assert!(study.due(&manifest, None).contains(&1));
        assert_eq!(study.cleared_today(&manifest, None), 0);
    }

    #[test]
    fn a_grade_dated_in_the_future_counts_as_today() {
        let manifest = manifest(19_000);
        let mut study = Study::new(&manifest, DAY, 0);
        study.replay(
            &manifest,
            &[ReviewRecord {
                bundle_sha256: "a".repeat(64),
                card_id: 3,
                grade: "again".to_owned(),
                imported_due: 3,
                imported_reps: 0,
                day: Some(DAY + 30),
            }],
        );
        assert_eq!(study.due(&manifest, None), vec![1, 2, 3]);
    }
}
