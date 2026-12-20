//! Which workspaces get a card and in what order (`workspaceOrder` of `src/sidebar.ts`).

use std::cmp::Ordering;
use std::collections::HashSet;
use std::hash::BuildHasher;

use crate::entry::Section;

/// What the state says of one workspace, read by the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub ws: String,
    /// Iceboxed or being removed: no card, no digit.
    pub hidden: bool,
    /// A review environment.
    pub review: bool,
    /// Its local review is waiting on you.
    pub local_review: bool,
}

/// A piece of a name: a run of digits or a run of anything else.
struct Run {
    numeric: bool,
    text: String,
}

/// A name cut into runs: digits compared as numbers, the rest as text.
fn runs(name: &str) -> Vec<Run> {
    let mut found: Vec<Run> = Vec::new();

    for letter in name.chars() {
        let numeric = letter.is_ascii_digit();

        match found.last_mut() {
            Some(run) if run.numeric == numeric => run.text.push(letter),
            _ => found.push(Run {
                numeric,
                text: letter.to_string(),
            }),
        }
    }

    found
}

/// How two runs order apart from case; digit runs by value.
fn primary(first: &Run, second: &Run) -> Ordering {
    if first.numeric && second.numeric {
        let (one, two) = (
            first.text.trim_start_matches('0'),
            second.text.trim_start_matches('0'),
        );

        return one.len().cmp(&two.len()).then_with(|| one.cmp(two));
    }

    first.text.to_lowercase().cmp(&second.text.to_lowercase())
}

/// `left` before `right`, numbers inside names compared as numbers (`ws2` before `ws10`); case only breaks a tie, lower case first.
fn natural_cmp(left: &str, right: &str) -> Ordering {
    let (first, second) = (runs(left), runs(right));
    let by_value = first
        .iter()
        .zip(&second)
        .map(|(one, two)| primary(one, two))
        .find(|order| *order != Ordering::Equal)
        .unwrap_or_else(|| first.len().cmp(&second.len()));

    by_value.then_with(|| right.cmp(left))
}

fn section_of<S: BuildHasher>(record: &Record, watched: &HashSet<String, S>) -> Section {
    if record.review {
        Section::Reviews
    } else if record.local_review {
        Section::LocalReview
    } else if watched.contains(&record.ws) {
        Section::Watching
    } else {
        Section::Workspaces
    }
}

/// The workspaces with a card, in the order the sidebar lists them and numbers them.
///
/// The main list comes first, then local reviews, review environments and watched ones; each group follows the multiplexer's tab `order`, tabs it does not list last in natural name order.
#[must_use]
pub fn workspace_order<S: BuildHasher>(
    order: &[String],
    records: &[Record],
    watched: &HashSet<String, S>,
) -> Vec<(String, Section)> {
    let mut shown: Vec<&Record> = records.iter().filter(|record| !record.hidden).collect();

    shown.sort_by(|first, second| natural_cmp(&first.ws, &second.ws));
    shown.sort_by_key(|record| {
        order
            .iter()
            .position(|tab| *tab == record.ws)
            .unwrap_or(order.len())
    });

    [
        Section::Workspaces,
        Section::LocalReview,
        Section::Reviews,
        Section::Watching,
    ]
    .into_iter()
    .flat_map(|section| {
        shown
            .iter()
            .filter(move |record| section_of(record, watched) == section)
            .map(move |record| (record.ws.clone(), section))
    })
    .collect()
}
