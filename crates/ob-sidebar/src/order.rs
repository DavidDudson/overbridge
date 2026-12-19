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

/// A name cut into runs: digits compared as numbers, the rest as text.
fn runs(name: &str) -> Vec<(bool, String)> {
    let mut found: Vec<(bool, String)> = Vec::new();

    for letter in name.chars() {
        let numeric = letter.is_ascii_digit();

        match found.last_mut() {
            Some((kind, text)) if *kind == numeric => text.push(letter),
            _ => found.push((numeric, letter.to_string())),
        }
    }

    found
}

fn run_cmp(first: &(bool, String), second: &(bool, String)) -> Ordering {
    if first.0 && second.0 {
        let (one, two) = (first.1.trim_start_matches('0'), second.1.trim_start_matches('0'));

        return one.len().cmp(&two.len()).then_with(|| one.cmp(two));
    }

    first.1.to_lowercase().cmp(&second.1.to_lowercase()).then_with(|| second.1.cmp(&first.1))
}

/// `left` before `right`, numbers inside names compared as numbers (`ws2` before `ws10`).
fn natural_cmp(left: &str, right: &str) -> Ordering {
    let (first, second) = (runs(left), runs(right));

    first
        .iter()
        .zip(&second)
        .map(|(one, two)| run_cmp(one, two))
        .find(|order| *order != Ordering::Equal)
        .unwrap_or_else(|| first.len().cmp(&second.len()))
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
pub fn workspace_order<S: BuildHasher>(order: &[String], records: &[Record], watched: &HashSet<String, S>) -> Vec<(String, Section)> {
    let mut shown: Vec<&Record> = records.iter().filter(|record| !record.hidden).collect();

    shown.sort_by(|first, second| natural_cmp(&first.ws, &second.ws));
    shown.sort_by_key(|record| order.iter().position(|tab| *tab == record.ws).unwrap_or(order.len()));

    [Section::Workspaces, Section::LocalReview, Section::Reviews, Section::Watching]
        .into_iter()
        .flat_map(|section| {
            shown
                .iter()
                .filter(move |record| section_of(record, watched) == section)
                .map(move |record| (record.ws.clone(), section))
        })
        .collect()
}
