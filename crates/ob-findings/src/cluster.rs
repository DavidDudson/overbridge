//! Which findings say the same thing.

use std::collections::{BTreeMap, BTreeSet};

use crate::fields::{Object, number, pair, shown, text, truthy};
use crate::js;
use crate::resolve::Resolved;

/// `coderabbit-cli` is the `CodeRabbit` CLI run as a panel reviewer; `coderabbit` is its PR bot.
pub(crate) const SOURCES: [&str; 6] = [
    "panel",
    "coderabbit-cli",
    "coderabbit",
    "copilot",
    "other-bot",
    "human",
];

const STOP: [&str; 30] = [
    "the", "and", "that", "this", "with", "for", "are", "not", "but", "can", "will", "should",
    "could", "would", "from", "have", "has", "was", "its", "when", "which", "also", "into", "than",
    "then", "use", "using", "used", "code", "here",
];

const MORE_STOP: [&str; 6] = ["there", "may", "might", "line", "file", "add"];

/// Findings this close are the same spot, a little further the same region; the shared words needed rise with the distance.
const SPOT_LINES: f64 = 3.0;

const REGION_LINES: f64 = 10.0;

const SPOT_MIN: f64 = 0.1;

const REGION_MIN: f64 = 0.25;

const FILE_MIN: f64 = 0.4;

const NO_FILE_MIN: f64 = 0.5;

#[derive(Debug)]
pub(crate) struct Cluster {
    /// Indexes into the clustered findings.
    pub(crate) members: Vec<usize>,
    /// Who raised it, as [`party`] names them.
    pub(crate) sources: Vec<String>,
    pub(crate) reviewers: Vec<String>,
}

/// Who raised it, as tables name them: a panel persona or an unlisted bot's login, else the stored source.
pub(crate) fn party(record: &Object) -> String {
    match text(record, "source") {
        Some("panel") => shown(record, "reviewer"),
        Some("other-bot") => text(record, "reviewer")
            .filter(|login| !login.is_empty() && *login != "other-bot")
            .unwrap_or("unnamed bot")
            .to_owned(),
        _ => shown(record, "source"),
    }
}

/// Each party once, in the order of [`SOURCES`] and then by name; an unknown source has none.
pub(crate) fn parties<'found>(findings: impl Iterator<Item = &'found Resolved>) -> Vec<String> {
    findings
        .filter_map(|found| {
            let source = text(&found.record, "source")?;
            let rank = SOURCES.iter().position(|known| *known == source)?;

            Some((rank, party(&found.record)))
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|(_, name)| name)
        .collect()
}

fn is_stop(word: &str) -> bool {
    STOP.contains(&word) || MORE_STOP.contains(&word) || word == "consider"
}

/// Significant words of the summary and the start of the recommendation.
fn tokens(record: &Object) -> BTreeSet<String> {
    let recommendation = text(record, "recommendation").unwrap_or_default();
    let joined = format!(
        "{} {}",
        shown(record, "summary"),
        js::utf16_prefix(recommendation, 400)
    )
    .to_lowercase();

    js::strip_comments(&joined, " ")
        .split(|ch: char| !(ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_'))
        .filter(|word| word.len() >= 3 && !is_stop(word))
        .map(|word| match word.strip_suffix('s') {
            Some(stem) if word.len() > 4 => stem.to_owned(),
            _ => word.to_owned(),
        })
        .collect()
}

fn similarity(left: &BTreeSet<String>, right: &BTreeSet<String>) -> f64 {
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let both = left.intersection(right).count();
    let union = left.len().saturating_add(right.len()).saturating_sub(both);

    f64::from(u32::try_from(both).unwrap_or(u32::MAX))
        / f64::from(u32::try_from(union).unwrap_or(u32::MAX))
}

struct Facts {
    ws: String,
    reviewer: String,
    file: String,
    line: f64,
    dedupe: Option<String>,
    words: BTreeSet<String>,
}

impl Facts {
    fn of(found: &Resolved) -> Self {
        let record = &found.record;

        Self {
            ws: shown(record, "ws"),
            reviewer: shown(record, "reviewer"),
            file: text(record, "file").unwrap_or_default().to_owned(),
            line: number(record, "line").unwrap_or(0.0),
            dedupe: record.get("dedupeKey").map(|_| shown(record, "dedupeKey")),
            words: tokens(record),
        }
    }
}

fn same_issue(left: &Facts, right: &Facts) -> bool {
    if left.reviewer == right.reviewer || left.ws != right.ws {
        return false;
    }
    let sim = similarity(&left.words, &right.words);

    if left.file.is_empty() || right.file.is_empty() {
        return sim >= NO_FILE_MIN;
    }

    if left.file != right.file {
        return false;
    }

    if !truthy(left.line) || !truthy(right.line) {
        return sim >= FILE_MIN;
    }
    let apart = (left.line - right.line).abs();

    if apart <= SPOT_LINES {
        sim >= SPOT_MIN
    } else if apart <= REGION_LINES {
        sim >= REGION_MIN
    } else {
        sim >= FILE_MIN
    }
}

struct Sets {
    parent: Vec<usize>,
}

impl Sets {
    fn new(count: usize) -> Self {
        Self {
            parent: (0..count).collect(),
        }
    }

    fn find(&mut self, item: usize) -> usize {
        let mut root = item;

        while let Some(up) = self.parent.get(root).copied().filter(|up| *up != root) {
            root = up;
        }
        let mut walk = item;

        while walk != root {
            let up = self.parent.get(walk).copied().unwrap_or(root);

            if let Some(slot) = self.parent.get_mut(walk) {
                *slot = root;
            }
            walk = up;
        }

        root
    }

    fn union(&mut self, left: usize, right: usize) {
        let from = self.find(left);
        let into = self.find(right);

        if let Some(slot) = self.parent.get_mut(from) {
            *slot = into;
        }
    }
}

fn union_workspace(facts: &[Facts], members: &[usize], sets: &mut Sets) {
    for (place, first) in members.iter().enumerate() {
        for second in members.iter().skip(place.saturating_add(1)) {
            let pair_of = facts.get(*first).zip(facts.get(*second));

            if pair_of.is_some_and(|(left, right)| same_issue(left, right)) {
                sets.union(*first, *second);
            }
        }
    }
    let mut keyed: BTreeMap<&str, usize> = BTreeMap::new();

    for member in members {
        let Some(key) = facts.get(*member).and_then(|found| found.dedupe.as_deref()) else {
            continue;
        };

        match keyed.get(key) {
            Some(seen) => sets.union(*seen, *member),
            None => {
                keyed.insert(key, *member);
            }
        }
    }
}

fn linked(link: &Object, index_of: &BTreeMap<String, usize>) -> Vec<usize> {
    let ws = shown(link, "ws");

    link.get("ids")
        .and_then(|ids| ids.as_array())
        .into_iter()
        .flatten()
        .filter_map(|id| {
            let name = id
                .as_str()
                .map_or_else(|| js::stringify(Some(id)), str::to_owned);

            index_of.get(&format!("{ws}\0{name}")).copied()
        })
        .collect()
}

fn group(sets: &mut Sets, count: usize) -> Vec<Vec<usize>> {
    let mut slots: BTreeMap<usize, usize> = BTreeMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();

    for item in 0..count {
        let root = sets.find(item);
        let slot = *slots.entry(root).or_insert_with(|| {
            groups.push(Vec::new());

            groups.len().saturating_sub(1)
        });

        if let Some(members) = groups.get_mut(slot) {
            members.push(item);
        }
    }

    groups
}

pub(crate) fn clusters(findings: &[Resolved], links: &[Object]) -> Vec<Cluster> {
    let facts: Vec<Facts> = findings.iter().map(Facts::of).collect();
    let mut sets = Sets::new(findings.len());
    let mut by_ws: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut index_of: BTreeMap<String, usize> = BTreeMap::new();

    for (item, found) in facts.iter().enumerate() {
        by_ws.entry(found.ws.as_str()).or_default().push(item);
    }

    for members in by_ws.values() {
        union_workspace(&facts, members, &mut sets);
    }

    for (item, found) in findings.iter().enumerate() {
        index_of.insert(pair(&found.record, "id"), item);

        if text(&found.record, "thread").is_some_and(|thread| !thread.is_empty()) {
            index_of.insert(pair(&found.record, "thread"), item);
        }
    }

    for link in links {
        let hits = linked(link, &index_of);

        for other in hits.iter().skip(1) {
            if let Some(head) = hits.first() {
                sets.union(*head, *other);
            }
        }
    }

    group(&mut sets, findings.len())
        .into_iter()
        .map(|members| summarise(findings, members))
        .collect()
}

fn summarise(findings: &[Resolved], members: Vec<usize>) -> Cluster {
    let mut reviewers: Vec<String> = members
        .iter()
        .filter_map(|member| findings.get(*member))
        .map(|found| shown(&found.record, "reviewer"))
        .collect();

    reviewers.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
    reviewers.dedup();

    Cluster {
        sources: parties(members.iter().filter_map(|member| findings.get(*member))),
        members,
        reviewers,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn found(value: &serde_json::Value) -> Resolved {
        Resolved {
            record: value.as_object().cloned().unwrap_or_default(),
            disposition: None,
        }
    }

    fn base(id: &str, reviewer: &str, source: &str, line: u32, summary: &str) -> Resolved {
        found(
            &json!({"id": id, "ws": "w", "reviewer": reviewer, "source": source, "file": "a.ts", "line": line, "summary": summary, "recommendation": ""}),
        )
    }

    fn shapes(groups: &[Cluster]) -> Vec<Vec<usize>> {
        groups.iter().map(|group| group.members.clone()).collect()
    }

    #[test]
    fn a_near_spot_with_shared_words_is_one_issue() {
        let findings = [
            base("a", "security", "panel", 10, "Unvalidated shell input"),
            base(
                "b",
                "copilot-bot",
                "copilot",
                12,
                "Shell input is not validated",
            ),
            base("c", "style", "panel", 90, "Rename the helper"),
        ];
        let groups = clusters(&findings, &[]);

        assert_eq!(shapes(&groups), vec![vec![0, 1], vec![2]]);
        assert_eq!(
            groups.first().map(|group| group.sources.clone()),
            Some(vec!["security".to_owned(), "copilot".to_owned()])
        );
    }

    #[test]
    fn the_same_reviewer_never_overlaps_itself() {
        let findings = [
            base("a", "security", "panel", 10, "Unvalidated shell input"),
            base("b", "security", "panel", 10, "Unvalidated shell input"),
        ];

        assert_eq!(shapes(&clusters(&findings, &[])), vec![vec![0], vec![1]]);
    }

    #[test]
    fn a_link_and_a_dedupe_key_join_findings_that_share_no_words() {
        let mut keyed = base("b", "r2", "panel", 70, "zzz");

        keyed.record.insert("dedupeKey".to_owned(), json!("K"));
        let mut first = base("a", "r1", "panel", 1, "qqq");

        first.record.insert("dedupeKey".to_owned(), json!("K"));
        let third = base("c", "r3", "panel", 50, "yyy");
        let link = json!({"ws": "w", "ids": ["a", "c"]});
        let links = [link.as_object().cloned().unwrap_or_default()];

        assert_eq!(
            shapes(&clusters(&[first, keyed, third], &links)),
            vec![vec![0, 1, 2]]
        );
    }

    #[test]
    fn plural_words_and_stop_words_do_not_count() {
        let set = tokens(&base("a", "r", "panel", 1, "The Inputs and code").record);

        assert_eq!(
            set.into_iter().collect::<Vec<_>>(),
            vec!["input".to_owned()]
        );
    }
}
