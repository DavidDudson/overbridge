//! Matches the old items of a diff to the new ones: by place and name, then identical tokens, then similarity.

use std::collections::HashMap;

use ob_units::{Bytes, Count, Ratio};

use crate::fan::fan_out;
use crate::parse::{Parsed, parse};
use ob_syntax::Languages;

use crate::{Item, Kind};

/// Fewer tokens than this are too little to call two differently named items the same.
const MIN_RENAME_TOKENS: usize = 8;
const MIN_SIMILAR_TOKENS: usize = 12;
const SIMILAR: f64 = 0.6;
const SAME_NAME_BONUS: f64 = 0.2;
/// Over this many candidate pairs, similarity is not tried.
const MAX_PAIRS: usize = 40_000;

/// Both sides of one changed file; a missing side is `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FileText<'a> {
    pub old_path: &'a str,
    pub new_path: &'a str,
    pub old: Option<&'a str>,
    pub new: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Added,
    Removed,
    Changed,
    Renamed,
    /// To another file or container; the name may differ too.
    Moved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    Signature,
    /// The signature is the same.
    Body,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    pub path: String,
    pub item: Item,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub status: Status,
    /// Set on every `Changed`, and on a rename or move that also edited the item.
    pub edit: Option<Edit>,
    pub old: Option<Located>,
    pub new: Option<Located>,
    /// The two sides were matched by similarity, so they may be unrelated.
    pub guess: bool,
}

/// One file's part of the diff: what its items did, and the items of each side in source order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileItems {
    pub changes: Vec<Change>,
    pub old: Vec<Item>,
    pub new: Vec<Item>,
}

/// What each file's items did, in the order of `files`: a removal under its old file, all else under its new one.
///
/// `None` for a file of another language, or with a side over `limit` or not parsing cleanly.
/// Each side is parsed once, on a few threads.
#[must_use]
pub fn changes(
    languages: Languages,
    files: &[FileText<'_>],
    limit: Bytes,
) -> Vec<Option<FileItems>> {
    let sides: Vec<(&str, Option<&str>)> = files
        .iter()
        .flat_map(|text| [(text.old_path, text.old), (text.new_path, text.new)])
        .collect();
    let mut parsed = fan_out(sides.len(), |at| {
        sides
            .get(at)
            .and_then(|(path, source)| side(languages, path, *source, limit))
    })
    .into_iter();
    let mut old = Side::default();
    let mut new = Side::default();
    let mut out: Vec<Option<FileItems>> = Vec::new();
    for (file, text) in files.iter().enumerate() {
        let (before, after) = (parsed.next().flatten(), parsed.next().flatten());
        let (Some(before), Some(after)) = (before, after) else {
            out.push(None);
            continue;
        };
        out.push(Some(FileItems {
            changes: Vec::new(),
            old: items(&before),
            new: items(&after),
        }));
        old.extend(file, text.old_path, before);
        new.extend(file, text.new_path, after);
    }
    let mut matching = Matching::new(&old.entries, &new.entries);
    matching.by_place();
    matching.by_tokens();
    matching.by_similarity();
    for (file, change) in matching.report() {
        if let Some(Some(found)) = out.get_mut(file) {
            found.changes.push(change);
        }
    }
    out
}

fn items(parsed: &[Parsed]) -> Vec<Item> {
    parsed.iter().map(|node| node.item.clone()).collect()
}

/// `Some` with no items for an absent side.
fn side(
    languages: Languages,
    path: &str,
    source: Option<&str>,
    limit: Bytes,
) -> Option<Vec<Parsed>> {
    let Some(source) = source else {
        return Some(Vec::new());
    };
    parse(languages.for_path(path)?, source, limit)
}

struct Entry<'a> {
    file: usize,
    path: &'a str,
    parsed: Parsed,
}

#[derive(Default)]
struct Side<'a> {
    entries: Vec<Entry<'a>>,
}

impl<'a> Side<'a> {
    fn extend(&mut self, file: usize, path: &'a str, items: Vec<Parsed>) {
        let base = self.entries.len();
        self.entries.extend(items.into_iter().map(|mut parsed| {
            parsed.parent = parsed.parent.map(|parent| parent.saturating_add(base));
            Entry { file, path, parsed }
        }));
    }
}

/// A method is a function that sits in a type, so moving one out keeps its family.
fn family(kind: Kind) -> Kind {
    if kind == Kind::Method {
        Kind::Function
    } else {
        kind
    }
}

struct Matching<'a, 'p> {
    old: &'a [Entry<'p>],
    new: &'a [Entry<'p>],
    /// Per old item: its new item and whether that is a guess.
    pairs: Vec<Option<(usize, bool)>>,
    taken: Vec<bool>,
    /// Per old item: the old items directly inside it.
    old_members: Vec<Vec<usize>>,
    /// The new items inside each new item, by name and family, in order.
    new_members: HashMap<(usize, &'a str, Kind), Vec<usize>>,
}

impl<'a, 'p> Matching<'a, 'p> {
    fn new(old: &'a [Entry<'p>], new: &'a [Entry<'p>]) -> Self {
        let mut old_members = vec![Vec::new(); old.len()];
        for (index, entry) in old.iter().enumerate() {
            let parent = entry.parsed.parent;
            if let Some(list) = parent.and_then(|parent| old_members.get_mut(parent)) {
                list.push(index);
            }
        }
        let mut new_members: HashMap<_, Vec<usize>> = HashMap::new();
        for (index, entry) in new.iter().enumerate() {
            if let Some(parent) = entry.parsed.parent {
                new_members
                    .entry(member(parent, entry))
                    .or_default()
                    .push(index);
            }
        }
        Self {
            old,
            new,
            pairs: vec![None; old.len()],
            taken: vec![false; new.len()],
            old_members,
            new_members,
        }
    }

    fn free_old(&self) -> Vec<(usize, &'a Entry<'p>)> {
        let old = self.old;
        old.iter()
            .enumerate()
            .filter(|(index, _)| matches!(self.pairs.get(*index), Some(None)))
            .collect()
    }

    fn free_new(&self) -> Vec<(usize, &'a Entry<'p>)> {
        let new = self.new;
        new.iter()
            .enumerate()
            .filter(|(index, _)| self.taken.get(*index) == Some(&false))
            .collect()
    }

    /// Pairs the two, then their members by name, so a renamed or moved container keeps them.
    fn pair(&mut self, old: usize, new: usize, guess: bool) {
        let (Some(slot @ None), Some(taken @ false)) =
            (self.pairs.get_mut(old), self.taken.get_mut(new))
        else {
            return;
        };
        *slot = Some((new, guess));
        *taken = true;
        // An old item pairs only once, so its members are read once.
        let members = self.old_members.get_mut(old).map(std::mem::take);
        let entries = self.old;
        for index in members.into_iter().flatten() {
            let Some(entry) = entries.get(index) else {
                continue;
            };
            let candidates = self.new_members.get(&member(new, entry));
            let found = self.first_free(candidates.into_iter().flatten().copied(), None);
            if let Some(other) = found {
                self.pair(index, other, guess);
            }
        }
    }

    /// Same file, container, kind and name. Identical duplicates pair first, the rest in order.
    fn by_place(&mut self) {
        for identical in [true, false] {
            let mut places: HashMap<_, Vec<usize>> = HashMap::new();
            for (index, entry) in self.free_new() {
                places.entry(place(entry)).or_default().push(index);
            }
            for (index, entry) in self.free_old() {
                let candidates = places.get(&place(entry)).into_iter().flatten().copied();
                let like = identical.then_some(&entry.parsed.full);
                self.pair_first(index, candidates, like);
            }
        }
    }

    fn pair_first(
        &mut self,
        old: usize,
        candidates: impl Iterator<Item = usize>,
        like: Option<&Vec<String>>,
    ) {
        if let Some(new) = self.first_free(candidates, like) {
            self.pair(old, new, false);
        }
    }

    /// The first candidate not yet paired, with the tokens `like` when given.
    fn first_free(
        &self,
        mut candidates: impl Iterator<Item = usize>,
        like: Option<&Vec<String>>,
    ) -> Option<usize> {
        candidates.find(|other| {
            let same = || self.new.get(*other).map(|new| &new.parsed.full) == like;
            self.taken.get(*other) == Some(&false) && (like.is_none() || same())
        })
    }

    /// Identical but for the name. Differently named items pair only when there is one candidate on each side.
    fn by_tokens(&mut self) {
        let mut olds: HashMap<_, Count> = HashMap::new();
        for (_, entry) in self.free_old() {
            let count = olds.entry(content(entry)).or_default();
            *count = [*count, Count::from(1)].into_iter().sum();
        }
        let mut news: HashMap<_, Vec<usize>> = HashMap::new();
        for (index, entry) in self.free_new() {
            news.entry(content(entry)).or_default().push(index);
        }
        for (index, entry) in self.free_old() {
            let key = content(entry);
            let Some(candidates) = news.get(&key) else {
                continue;
            };
            let single = entry.parsed.full.len() >= MIN_RENAME_TOKENS
                && olds.get(&key) == Some(&Count::from(1))
                && candidates.len() == 1;
            if let Some(other) = self.identical(entry, candidates, single) {
                self.pair(index, other, false);
            }
        }
    }

    /// The candidate of the same name, its own file first; else the `single` one there is.
    fn identical(&self, entry: &Entry<'_>, candidates: &[usize], single: bool) -> Option<usize> {
        let free = || {
            candidates
                .iter()
                .filter(|other| self.taken.get(**other) == Some(&false))
                .filter_map(|other| Some((*other, self.new.get(*other)?)))
        };
        free()
            .filter(|(_, new)| new.parsed.item.name == entry.parsed.item.name)
            .min_by_key(|(_, new)| new.file != entry.file)
            .or_else(|| free().next().filter(|_| single))
            .map(|(other, _)| other)
    }

    fn by_similarity(&mut self) {
        let long = |(_, entry): &(usize, &Entry<'_>)| entry.parsed.full.len() >= MIN_SIMILAR_TOKENS;
        let olds: Vec<_> = self.free_old().into_iter().filter(long).collect();
        let news: Vec<_> = self.free_new().into_iter().filter(long).collect();
        if olds.len().saturating_mul(news.len()) > MAX_PAIRS {
            return;
        }
        let news: Vec<_> = news
            .into_iter()
            .map(|(index, entry)| (index, entry, bigrams(&entry.parsed.full)))
            .collect();
        let mut scored: Vec<_> = olds
            .into_iter()
            .flat_map(|(index, entry)| {
                let grams = bigrams(&entry.parsed.full);
                news.iter()
                    .filter(|(_, new, _)| {
                        family(new.parsed.item.kind) == family(entry.parsed.item.kind)
                    })
                    .map(|(other, new, others)| (score(entry, new, &grams, others), index, *other))
                    .filter(|(score, ..)| *score >= SIMILAR)
                    .collect::<Vec<_>>()
            })
            .collect();
        scored.sort_by(|left, right| {
            right
                .0
                .total_cmp(&left.0)
                .then((left.1, left.2).cmp(&(right.1, right.2)))
        });
        for (_, old, new) in scored {
            self.pair(old, new, true);
        }
    }

    fn report(&self) -> Vec<(usize, Change)> {
        let mut out = Vec::new();
        for (entry, pair) in self.old.iter().zip(&self.pairs) {
            let Some((other, guess)) = *pair else {
                out.push((
                    entry.file,
                    one_sided(Status::Removed, Some(located(entry)), None),
                ));
                continue;
            };
            let Some(new) = self.new.get(other) else {
                continue;
            };
            let (before, after) = (&entry.parsed, &new.parsed);
            let edit = if before.signature == after.signature {
                (before.body != after.body).then_some(Edit::Body)
            } else {
                Some(Edit::Signature)
            };
            // A member that stayed inside its matched container moved only if the container did.
            let with_parent = before.parent.is_some_and(|parent| {
                matches!(self.pairs.get(parent), Some(Some((matched, _))) if Some(*matched) == after.parent)
            });
            let moved = !with_parent
                && (entry.file != new.file || before.item.container != after.item.container);
            let status = if moved {
                Status::Moved
            } else if before.item.name != after.item.name {
                Status::Renamed
            } else if edit.is_some() {
                Status::Changed
            } else {
                continue;
            };
            out.push((
                new.file,
                Change {
                    status,
                    edit,
                    old: Some(located(entry)),
                    new: Some(located(new)),
                    guess,
                },
            ));
        }
        for (entry, taken) in self.new.iter().zip(&self.taken) {
            if !taken {
                out.push((
                    entry.file,
                    one_sided(Status::Added, None, Some(located(entry))),
                ));
            }
        }
        out.sort_by_key(|(_, change)| {
            change
                .new
                .as_ref()
                .or(change.old.as_ref())
                .map(|at| *at.item.lines.start())
        });
        out
    }
}

fn member<'a>(parent: usize, entry: &'a Entry<'_>) -> (usize, &'a str, Kind) {
    let item = &entry.parsed.item;
    (parent, &item.name, family(item.kind))
}

fn place<'a>(entry: &'a Entry<'_>) -> (usize, &'a str, Kind, &'a str) {
    let item = &entry.parsed.item;
    (entry.file, &item.container, family(item.kind), &item.name)
}

fn located(entry: &Entry<'_>) -> Located {
    Located {
        path: entry.path.to_owned(),
        item: entry.parsed.item.clone(),
    }
}

const fn one_sided(status: Status, old: Option<Located>, new: Option<Located>) -> Change {
    Change {
        status,
        edit: None,
        old,
        new,
        guess: false,
    }
}

fn content<'a>(entry: &'a Entry<'_>) -> (Kind, &'a [String]) {
    (family(entry.parsed.item.kind), &entry.parsed.full)
}

fn score(old: &Entry<'_>, new: &Entry<'_>, grams: &Grams<'_>, others: &Grams<'_>) -> f64 {
    let bonus = if new.parsed.item.name == old.parsed.item.name {
        SAME_NAME_BONUS
    } else {
        0.0
    };
    dice(grams, others) + bonus
}

type Grams<'a> = HashMap<(&'a str, &'a str), Count>;

fn bigrams(tokens: &[String]) -> Grams<'_> {
    let mut grams = Grams::new();
    for pair in tokens.windows(2) {
        if let [first, second] = pair {
            let count = grams.entry((first.as_str(), second.as_str())).or_default();
            *count = [*count, Count::from(1)].into_iter().sum();
        }
    }
    grams
}

/// Twice the shared bigrams over the total: 1 for equal token lists, 0 for disjoint ones.
fn dice(left: &Grams<'_>, right: &Grams<'_>) -> f64 {
    let shared: Count = left
        .iter()
        .filter_map(|(gram, count)| right.get(gram).map(|other| *count.min(other)))
        .sum();
    let total: Count = left.values().chain(right.values()).copied().sum();
    Ratio::of([shared, shared].into_iter().sum(), total).map_or(0.0, f64::from)
}
