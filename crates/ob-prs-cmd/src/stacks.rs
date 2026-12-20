//! Stacked PRs in a PR list (`src/pr-stacks.ts`): a PR whose base branch is another listed PR's head branch sits on top of
//! it. Each stack shows as one summary row, its bottom PR folded over every layer's state; expanded, it shows each layer
//! as itself, bottom first.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::row::{PrRow, StackMark};

const CI_ORDER: [&str; 4] = ["failure", "pending", "success", "none"];

/// One layer of a stack: its row, how deep it sits and whether it closes its siblings.
struct Layer {
    row: PrRow,
    depth: usize,
    last: bool,
}

struct Stack {
    key: String,
    layers: Vec<Layer>,
}

/// The listed PRs a head branch names, by repo, for finding what a PR sits on.
struct Heads<'rows> {
    by_head: HashMap<(&'rows str, &'rows str), Vec<&'rows PrRow>>,
}

impl<'rows> Heads<'rows> {
    fn of(unmerged: &[&'rows PrRow]) -> Self {
        let mut by_head: HashMap<(&str, &str), Vec<&PrRow>> = HashMap::new();

        for row in unmerged
            .iter()
            .filter(|row| !row.cross_repo.unwrap_or(false))
        {
            if let Some(branch) = row.branch.as_deref() {
                by_head
                    .entry((row.repo.as_str(), branch))
                    .or_default()
                    .push(row);
            }
        }

        Self { by_head }
    }

    /// The one listed PR whose head is this PR's base; none when no PR or two share that head.
    fn parent_of(&self, row: &PrRow) -> Option<&'rows PrRow> {
        let base = row.base.as_deref()?;

        if row.branch.as_deref() == Some(base) {
            return None;
        }

        match self.by_head.get(&(row.repo.as_str(), base)) {
            Some(heads) if heads.len() == 1 => heads.first().copied(),
            _ => None,
        }
    }
}

fn walk(
    children_of: &HashMap<&str, Vec<&PrRow>>,
    row: &PrRow,
    place: (usize, bool),
    seen: &HashSet<&str>,
) -> Vec<Layer> {
    let (depth, last) = place;
    let mut children: Vec<&PrRow> = children_of.get(row.url.as_str()).map_or_default(|found| {
        found
            .iter()
            .copied()
            .filter(|child| !seen.contains(child.url.as_str()))
            .collect()
    });

    children.sort_by_key(|child| child.number);
    let mut next = seen.clone();

    next.insert(row.url.as_str());
    let count = children.len();
    let mut layers = vec![Layer {
        row: row.clone(),
        depth,
        last,
    }];

    for (at, child) in children.into_iter().enumerate() {
        layers.extend(walk(
            children_of,
            child,
            (depth.saturating_add(1), at.saturating_add(1) == count),
            &next,
        ));
    }

    layers
}

/// Every stack of two or more PRs in `rows`, linked within each repo by base branch to head branch. A fork's PR never
/// holds one up, and neither does a head branch two listed PRs share.
fn stacks_in(rows: &[PrRow]) -> Vec<Stack> {
    let unmerged: Vec<&PrRow> = rows
        .iter()
        .filter(|row| !row.merged.unwrap_or(false) && row.branch.is_some())
        .collect();
    let heads = Heads::of(&unmerged);
    let mut children_of: HashMap<&str, Vec<&PrRow>> = HashMap::new();

    for row in &unmerged {
        if let Some(parent) = heads.parent_of(row) {
            children_of
                .entry(parent.url.as_str())
                .or_default()
                .push(row);
        }
    }

    unmerged
        .iter()
        .filter(|row| heads.parent_of(row).is_none() && children_of.contains_key(row.url.as_str()))
        .map(|row| Stack {
            key: row.url.clone(),
            layers: walk(&children_of, row, (0, true), &HashSet::new()),
        })
        .collect()
}

fn ci_rank(ci: &str) -> usize {
    CI_ORDER
        .iter()
        .position(|known| *known == ci)
        .unwrap_or(CI_ORDER.len())
}

fn total(layers: &[PrRow], field: fn(&PrRow) -> Option<u64>) -> u64 {
    layers.iter().filter_map(field).sum()
}

/// The bottom PR with every layer's trouble folded in: the worst CI, a conflict or a change request in any layer, the
/// threads and failed checks of all of them, and the newest update. None for no layers.
#[must_use]
pub fn summary_of(layers: &[PrRow]) -> Option<PrRow> {
    let (bottom, rest) = layers.split_first()?;

    if rest.is_empty() {
        return Some(bottom.clone());
    }

    let mut out = bottom.clone();

    if let Some(newest) = layers.iter().map(|layer| layer.updated_at.as_str()).max() {
        newest.clone_into(&mut out.updated_at);
    }

    if let Some(worst) = layers
        .iter()
        .filter_map(|layer| layer.ci.as_deref())
        .min_by_key(|ci| ci_rank(ci))
    {
        out.ci = Some(worst.to_owned());
    }

    if layers.iter().any(PrRow::conflicted) {
        out.mergeable = Some("CONFLICTING".to_owned());
    }

    if layers
        .iter()
        .any(|layer| layer.decision.as_deref() == Some("CHANGES_REQUESTED"))
    {
        out.decision = Some("CHANGES_REQUESTED".to_owned());
    }

    let human = total(layers, |layer| layer.human_threads);
    let bots = total(layers, |layer| layer.bot_threads);

    if human > 0 {
        out.human_threads = Some(human);
    }

    if bots > 0 {
        out.bot_threads = Some(bots);
    }

    let failing: BTreeSet<&String> = layers
        .iter()
        .filter_map(|layer| layer.failing.as_ref())
        .flatten()
        .collect();

    if !failing.is_empty() {
        out.failing = Some(failing.into_iter().cloned().collect());
    }

    if layers
        .iter()
        .any(|layer| layer.review_requested.unwrap_or(false))
    {
        out.review_requested = Some(true);
    }

    Some(out)
}

fn drawn(stack: &Stack, expanded: &BTreeSet<String>) -> Vec<PrRow> {
    let size = stack.layers.len();
    let open = expanded.contains(&stack.key);
    let mark = |position: usize, layer: &Layer| StackMark {
        key: stack.key.clone(),
        depth: layer.depth,
        position,
        size,
        expanded: open,
        last: layer.last,
        layers: None,
    };

    if open {
        return stack
            .layers
            .iter()
            .enumerate()
            .map(|(at, layer)| PrRow {
                stack: Some(mark(at, layer)),
                ..layer.row.clone()
            })
            .collect();
    }

    let own: Vec<PrRow> = stack.layers.iter().map(|layer| layer.row.clone()).collect();
    let (Some(summary), Some(bottom)) = (summary_of(&own), stack.layers.first()) else {
        return Vec::new();
    };

    vec![PrRow {
        stack: Some(StackMark {
            layers: Some(own),
            ..mark(0, bottom)
        }),
        ..summary
    }]
}

/// The rows to draw: each stack folded into its summary row, or, when its key is in `expanded`, its layers as themselves.
/// A stack takes the place of its first PR in `rows`; every other row keeps its place.
#[must_use]
pub fn fold_stacks(rows: &[PrRow], expanded: &BTreeSet<String>) -> Vec<PrRow> {
    let stacks = stacks_in(rows);
    let mut stack_of: HashMap<&str, usize> = HashMap::new();

    for (at, stack) in stacks.iter().enumerate() {
        for layer in &stack.layers {
            stack_of.insert(layer.row.url.as_str(), at);
        }
    }

    let mut first_at: HashMap<usize, usize> = HashMap::new();

    for (at, row) in rows.iter().enumerate() {
        if let Some(stack) = stack_of.get(row.url.as_str()) {
            first_at.entry(*stack).or_insert(at);
        }
    }

    let mut out = Vec::new();

    for (at, row) in rows.iter().enumerate() {
        match stack_of
            .get(row.url.as_str())
            .and_then(|found| stacks.get(*found).map(|stack| (*found, stack)))
        {
            None => out.push(row.clone()),
            Some((found, stack)) if first_at.get(&found) == Some(&at) => {
                out.extend(drawn(stack, expanded));
            }
            Some(_) => {}
        }
    }

    out
}

/// A layer above a stack's bottom PR, which follows its bottom PR wherever that goes.
fn is_layer(row: &PrRow) -> bool {
    row.stack.as_ref().is_some_and(|mark| mark.depth > 0)
}

/// The PR a key acts on: the bottom PR's own row for a folded summary, else the row itself.
#[must_use]
pub fn own_row(row: &PrRow) -> &PrRow {
    row.stack
        .as_ref()
        .and_then(|mark| mark.layers.as_ref())
        .and_then(|layers| layers.first())
        .unwrap_or(row)
}

/// Every PR a drawn row stands for, as its own row: all of a folded stack's layers, else the row's own.
#[must_use]
pub fn own_rows(row: &PrRow) -> Vec<&PrRow> {
    row.stack
        .as_ref()
        .and_then(|mark| mark.layers.as_ref())
        .map_or_else(|| vec![own_row(row)], |layers| layers.iter().collect())
}

/// `leads`, ordered by a view, with each expanded stack's layers after its bottom PR, in stack order.
#[must_use]
pub fn with_layers(leads: &[PrRow], all: &[PrRow]) -> Vec<PrRow> {
    let mut layers: HashMap<&str, Vec<&PrRow>> = HashMap::new();

    for row in all.iter().filter(|row| is_layer(row)) {
        if let Some(mark) = &row.stack {
            layers.entry(mark.key.as_str()).or_default().push(row);
        }
    }

    let mut out = Vec::new();

    for lead in leads {
        out.push(lead.clone());

        if let Some(mark) = lead.stack.as_ref().filter(|_| !is_layer(lead)) {
            let mut under = layers.get(mark.key.as_str()).cloned().unwrap_or_default();

            under.sort_by_key(|row| row.stack.as_ref().map_or(0, |mark| mark.position));
            out.extend(under.into_iter().cloned());
        }
    }

    out
}

/// The rows a view orders: every row but the layers above a bottom PR, which [`with_layers`] puts back.
#[must_use]
pub fn without_layers(rows: &[PrRow]) -> Vec<PrRow> {
    rows.iter().filter(|row| !is_layer(row)).cloned().collect()
}

/// PRs a drawn row stands for: a folded stack counts all its layers.
fn pr_count(row: &PrRow) -> usize {
    row.stack
        .as_ref()
        .map_or(1, |mark| if mark.expanded { 1 } else { mark.size })
}

/// PRs in `rows`, a folded stack counting all its layers.
#[must_use]
pub fn prs_in(rows: &[PrRow]) -> usize {
    rows.iter().map(pr_count).sum()
}

/// The title's lead: `▸ 3 ` on a folded stack, `▾ 3 ` on an expanded bottom PR, the tree glyph on a layer above it.
#[must_use]
pub fn stack_prefix(row: &PrRow) -> String {
    let Some(mark) = &row.stack else {
        return String::new();
    };

    if mark.depth == 0 {
        return format!("{} {} ", if mark.expanded { "▾" } else { "▸" }, mark.size);
    }

    format!(
        "{}{} ",
        "  ".repeat(mark.depth.saturating_sub(1)),
        if mark.last { "└" } else { "├" }
    )
}

/// The stack key to expand or fold for the drawn row, if it is in a stack.
#[must_use]
pub fn stack_key_of(row: Option<&PrRow>) -> Option<&str> {
    row?.stack.as_ref().map(|mark| mark.key.as_str())
}

/// `expanded` with `key` flipped.
#[must_use]
pub fn toggle_stack(expanded: &BTreeSet<String>, key: &str) -> BTreeSet<String> {
    let mut next = expanded.clone();

    if !next.remove(key) {
        next.insert(key.to_owned());
    }

    next
}
