//! What a PR lacks, as a nudge lists it.

use serde::{Deserialize, Serialize};
use sha1::{Digest as _, Sha1};

use crate::facts::{MainBreak, PrFacts};
use crate::hold::{DraftHold, fails_only_with_main};

/// The kind of a need.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NeedKind {
    /// A merge conflict with the base branch.
    Conflict,
    /// Failing checks.
    Ci,
    /// Unresolved bot review threads.
    Threads,
    /// Behind the base branch.
    Behind,
    /// Waiting on people.
    Blocked,
}

/// One thing a PR lacks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Need {
    /// What kind it is.
    pub kind: NeedKind,
    /// Stable text the need-set hash reads: same need, same key.
    pub key: String,
    /// What the agent reads.
    pub text: String,
}

impl Need {
    /// What it is about, in the few words a person reads after "nudges about".
    #[must_use]
    pub fn about(&self) -> String {
        match self.kind {
            NeedKind::Conflict => "a merge conflict".to_owned(),
            NeedKind::Ci => match self.key.strip_prefix("ci:") {
                Some(checks) if !checks.is_empty() => checks.replace(',', ", "),
                _ => "CI".to_owned(),
            },
            NeedKind::Threads => "review threads".to_owned(),
            NeedKind::Behind => "being behind its base".to_owned(),
            NeedKind::Blocked => "a reviewer's requests".to_owned(),
        }
    }
}

const fn plural(count: u64) -> &'static str {
    if count == 1 { "" } else { "s" }
}

/// The needs of one PR, none when it has none. `main` marks checks also red on the default branch; a held `draft` has no conflict, CI or behind need.
#[must_use]
pub fn needs_of(row: &PrFacts, main: Option<&MainBreak>, draft: DraftHold) -> Vec<Need> {
    let conflicting = row.mergeable.as_deref() == Some("CONFLICTING")
        || row.merge_state.as_deref() == Some("DIRTY");
    let held = draft == DraftHold::Held;
    let mut needs = Vec::new();

    if conflicting && !held {
        needs.push(Need {
            kind: NeedKind::Conflict,
            key: "conflict".into(),
            text: "merge conflict with the base branch: run /merge-main".into(),
        });
    }

    if row.ci.as_deref() == Some("failure") && !held {
        let failing = row.failing.as_deref().unwrap_or(&[]);
        let red = main.map_or(&[][..], |main| main.failing.as_slice());
        let (shared, own): (Vec<&String>, Vec<&String>) =
            failing.iter().partition(|failing| red.contains(*failing));
        let join = |list: &[&String]| {
            list.iter()
                .map(|text| text.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let branch = main.map_or("the default branch", |main| main.branch.as_str());
        let parts: Vec<String> = [
            (!own.is_empty()).then(|| format!("failing checks: {}", join(&own))),
            (!shared.is_empty())
                .then(|| format!("failing checks also red on {branch}: {}", join(&shared))),
            failing.is_empty().then(|| "CI is failing".to_owned()),
        ]
        .into_iter()
        .flatten()
        .collect();
        needs.push(Need {
            kind: NeedKind::Ci,
            key: format!("ci:{}", failing.join(",")),
            text: parts.join("; "),
        });
    }

    let threads = row.bot_threads.unwrap_or(0);
    if threads > 0 {
        needs.push(Need {
            kind: NeedKind::Threads,
            key: format!("threads:{threads}"),
            text: format!(
                "{threads} unresolved bot review thread{}: run /pickup",
                plural(threads)
            ),
        });
    }

    if row.merge_state.as_deref() == Some("BEHIND") && !held {
        needs.push(Need {
            kind: NeedKind::Behind,
            key: "behind".into(),
            text: "behind a base branch that must be up to date to merge: run /merge-main".into(),
        });
    }

    let humans = row.human_threads.unwrap_or(0);
    let blocked: Vec<String> = [
        (row.decision.as_deref() == Some("CHANGES_REQUESTED"))
            .then(|| "a reviewer requested changes".to_owned()),
        (humans > 0).then(|| {
            format!(
                "{humans} unresolved review thread{} from people (answer or fix them, leave them open for the reviewer)",
                plural(humans)
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !blocked.is_empty() && !conflicting {
        needs.push(Need {
            kind: NeedKind::Blocked,
            key: format!(
                "blocked:{}:{humans}:{}",
                blocked.len(),
                row.decision.as_deref().unwrap_or("")
            ),
            text: format!("blocked: {}", blocked.join("; ")),
        });
    }

    needs
}

/// Drop the ci need whose failing checks are all red on the default branch: nothing in the PR can fix them, so it is not a need to act on.
#[must_use]
pub fn without_main_only(
    needs: &[Need],
    failing: &[String],
    checks_cut: bool,
    main: Option<&MainBreak>,
) -> Vec<Need> {
    let main_failing = main.map_or(&[][..], |main| main.failing.as_slice());
    if !fails_only_with_main(failing, checks_cut, main_failing) {
        return needs.to_vec();
    }
    needs
        .iter()
        .filter(|count| count.kind != NeedKind::Ci)
        .cloned()
        .collect()
}

/// A short hash of one unit's need-sets (one per PR, bottom to top): equal while the same things are wrong.
#[must_use]
pub fn need_hash(per_pr: &[(u64, Vec<Need>)]) -> String {
    let text = per_pr
        .iter()
        .filter(|(_, needs)| !needs.is_empty())
        .map(|(pr, needs)| {
            let mut keys: Vec<&str> = needs.iter().map(|count| count.key.as_str()).collect();
            keys.sort_unstable();
            format!("{pr}:{}", keys.join("|"))
        })
        .collect::<Vec<_>>()
        .join(";");
    ob_fs::hex(Sha1::digest(text.as_bytes()).iter().take(6))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|text| (*text).to_owned()).collect()
    }

    fn texts(needs: &[Need]) -> Vec<String> {
        needs
            .iter()
            .map(|count| format!("{}={}", count.key, count.text))
            .collect()
    }

    #[test]
    fn a_clean_pr_has_no_needs() {
        assert_eq!(needs_of(&PrFacts::default(), None, DraftHold::Open), []);
    }

    #[test]
    fn conflict_and_bot_threads() {
        let row = PrFacts {
            mergeable: Some("CONFLICTING".into()),
            bot_threads: Some(2),
            ..PrFacts::default()
        };
        assert_eq!(
            texts(&needs_of(&row, None, DraftHold::Open)),
            [
                "conflict=merge conflict with the base branch: run /merge-main",
                "threads:2=2 unresolved bot review threads: run /pickup",
            ]
        );
    }

    #[test]
    fn failing_checks_split_by_what_main_shares() {
        let row = PrFacts {
            ci: Some("failure".into()),
            failing: Some(names(&["lint", "test"])),
            ..PrFacts::default()
        };
        let main = MainBreak {
            branch: "main".into(),
            failing: names(&["test"]),
        };
        assert_eq!(
            texts(&needs_of(&row, Some(&main), DraftHold::Open)),
            ["ci:lint,test=failing checks: lint; failing checks also red on main: test"]
        );
    }

    #[test]
    fn failure_with_no_names_says_so() {
        let row = PrFacts {
            ci: Some("failure".into()),
            ..PrFacts::default()
        };
        assert_eq!(
            texts(&needs_of(&row, None, DraftHold::Open)),
            ["ci:=CI is failing"]
        );
    }

    #[test]
    fn a_held_draft_keeps_only_thread_and_blocked_needs() {
        let row = PrFacts {
            mergeable: Some("CONFLICTING".into()),
            ci: Some("failure".into()),
            merge_state: Some("BEHIND".into()),
            bot_threads: Some(1),
            ..PrFacts::default()
        };
        assert_eq!(
            texts(&needs_of(&row, None, DraftHold::Held)),
            ["threads:1=1 unresolved bot review thread: run /pickup"]
        );
    }

    #[test]
    fn people_block_unless_the_pr_conflicts() {
        let blocked = PrFacts {
            decision: Some("CHANGES_REQUESTED".into()),
            human_threads: Some(1),
            ..PrFacts::default()
        };
        assert_eq!(
            texts(&needs_of(&blocked, None, DraftHold::Open)),
            [
                "blocked:2:1:CHANGES_REQUESTED=blocked: a reviewer requested changes; 1 unresolved review thread from people (answer or fix them, leave them open for the reviewer)"
            ]
        );
        let conflicting = PrFacts {
            merge_state: Some("DIRTY".into()),
            ..blocked
        };
        assert_eq!(
            needs_of(&conflicting, None, DraftHold::Open)
                .iter()
                .map(|count| count.kind)
                .collect::<Vec<_>>(),
            [NeedKind::Conflict]
        );
    }

    #[test]
    fn the_ci_need_goes_when_only_main_is_red() {
        let row = PrFacts {
            ci: Some("failure".into()),
            failing: Some(names(&["test"])),
            bot_threads: Some(1),
            ..PrFacts::default()
        };
        let main = MainBreak {
            branch: "main".into(),
            failing: names(&["test"]),
        };
        let needs = needs_of(&row, Some(&main), DraftHold::Open);
        let kept = without_main_only(&needs, &names(&["test"]), false, Some(&main));
        assert_eq!(
            kept.iter().map(|count| count.kind).collect::<Vec<_>>(),
            [NeedKind::Threads]
        );
        assert_eq!(
            without_main_only(&needs, &names(&["test"]), true, Some(&main)).len(),
            2
        );
    }

    #[test]
    fn hash_reads_keys_sorted_and_skips_clean_prs() {
        let need = |key: &str| Need {
            kind: NeedKind::Ci,
            key: key.into(),
            text: String::new(),
        };
        let first_hash = need_hash(&[(7, vec![need("b"), need("a")]), (8, vec![])]);
        let second_hash = need_hash(&[(7, vec![need("a"), need("b")])]);
        assert_eq!(first_hash, second_hash);
        // `printf '7:a|b' | sha1sum`, first 12 hex chars
        assert_eq!(first_hash, "fb21ce5cd74e");
    }
}
