//! What the watch does with a `blocked:` cleanup mark: drop it once everything it names has closed.

use std::collections::{BTreeMap, BTreeSet};

use ob_proto::state::{State, Workspace};

use crate::blocker::BlockReads;

const PREFIX: &str = "blocked:";

/// The numbers a `blocked:` reason waits on. Empty when the mark is not to be re-checked: another reason, no `#n`, or a
/// reference into a repo this cannot tell (`owner/name#n`).
#[must_use]
pub fn mark_waits(reason: &str) -> Vec<u64> {
    let Some(rest) = reason.trim_start().strip_prefix(PREFIX) else {
        return Vec::new();
    };
    let mut parts = rest.split('#');
    let mut before = parts.next().unwrap_or_default();
    let mut numbers = BTreeSet::new();

    for part in parts {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();

        if let Ok(number) = digits.parse::<u64>() {
            let qualified = before
                .chars()
                .next_back()
                .is_some_and(|last| last.is_ascii_alphanumeric() || "-_./".contains(last));

            if qualified {
                return Vec::new();
            }
            numbers.insert(number);
        }
        before = part;
    }

    numbers.into_iter().collect()
}

/// A workspace waiting on issues or PRs of one repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkWait<'a> {
    /// The workspace.
    pub ws: &'a str,
    /// The lowercased `owner/name` its numbers belong to.
    pub slug: String,
    /// What it names.
    pub numbers: Vec<u64>,
}

/// Each workspace whose `blocked:` mark can be re-checked.
///
/// The mark's repos must name exactly one GitHub repo (`slug_of`). Admin, review and iceboxed workspaces and ones
/// being removed are left out.
pub fn marks_waiting(
    state: &State,
    slug_of: impl Fn(&str) -> Option<String>,
    removing: impl Fn(&Workspace) -> bool,
) -> Vec<MarkWait<'_>> {
    state
        .workspaces
        .iter()
        .filter(|(ws, workspace)| {
            !ws.starts_with('@')
                && workspace.admin.is_none()
                && workspace.review.is_none()
                && workspace.iceboxed.is_none()
                && !removing(workspace)
        })
        .filter_map(|(ws, workspace)| {
            let mark = workspace.cleanup.as_ref()?;
            let numbers = mark_waits(&mark.reason);
            let slugs: BTreeSet<String> = mark
                .heads
                .keys()
                .filter_map(|repo| slug_of(repo))
                .map(|slug| slug.to_lowercase())
                .collect();
            let mut slugs = slugs.into_iter();
            let slug = slugs.next()?;

            (!numbers.is_empty() && slugs.next().is_none()).then_some(MarkWait {
                ws: ws.as_str(),
                slug,
                numbers,
            })
        })
        .collect()
}

/// Why each waiting mark is stale: every number it names was read as closed or merged. Workspaces with any other
/// number are absent.
#[must_use]
pub fn stale_marks(waits: &[MarkWait<'_>], reads: &BlockReads) -> BTreeMap<String, String> {
    waits
        .iter()
        .filter(|wait| {
            wait.numbers.iter().all(|number| {
                reads
                    .get(&wait.slug)
                    .and_then(|by_number| by_number.get(number))
                    .and_then(Option::as_ref)
                    .is_some_and(|item| matches!(item.state.as_str(), "CLOSED" | "MERGED"))
            })
        })
        .map(|wait| {
            let named: Vec<String> = wait
                .numbers
                .iter()
                .map(|number| format!("#{number}"))
                .collect();

            (wait.ws.to_owned(), format!("{} closed", named.join(", ")))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use ob_gh::{GhItem, ItemKind};
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::*;

    fn item(number: u64, state: &str) -> GhItem {
        GhItem {
            number,
            kind: ItemKind::Issue,
            repo: "o/r".into(),
            title: "t".into(),
            state: state.into(),
            url: "u".into(),
            labels: vec![],
            author: None,
            updated_at: None,
            closed_at: None,
            merged_at: None,
            body: None,
            is_draft: None,
            head: None,
            base: None,
            head_sha: None,
            mergeable: None,
            merge_state_status: None,
            review_decision: None,
            checks: None,
            unresolved: None,
            closes: None,
            closed_by: None,
            comments: None,
            comment_count: None,
            complete: true,
        }
    }

    fn state(reason: &str, extra: &Value) -> State {
        let mut workspace = json!({
            "repos": {},
            "cleanup": {"reason": reason, "at": "t", "heads": {"app": "abc"}},
        });

        if let (Some(into), Some(from)) = (workspace.as_object_mut(), extra.as_object()) {
            into.extend(from.clone());
        }

        serde_json::from_value(json!({"version": 1, "workspaces": {"w1": workspace}}))
            .expect("state parses")
    }

    #[rstest]
    #[case::closed("blocked: depends on #860 ... still open", json!({}), Some("#860 closed"))]
    #[case::merged_pr("blocked: waits on #9", json!({}), Some("#9 closed"))]
    #[case::all_closed("blocked: #860 and #9", json!({}), Some("#9, #860 closed"))]
    #[case::one_still_open("blocked: #860 and #7", json!({}), None)]
    #[case::missing("blocked: #404", json!({}), None)]
    #[case::not_read("blocked: #500", json!({}), None)]
    #[case::no_number("blocked: waiting on the vendor", json!({}), None)]
    #[case::other_repo("blocked: #860 and other/repo#9", json!({}), None)]
    #[case::not_a_block("split into #860", json!({}), None)]
    #[case::iceboxed("blocked: #860", json!({"iceboxed": {"since": "t"}}), None)]
    fn a_blocked_mark_is_stale_once_all_it_names_closed(
        #[case] reason: &str,
        #[case] extra: Value,
        #[case] want: Option<&str>,
    ) {
        let state = state(reason, &extra);
        let waits = marks_waiting(&state, |_| Some("O/R".to_owned()), |_| false);
        let reads = BlockReads::from([(
            "o/r".to_owned(),
            BTreeMap::from([
                (860, Some(item(860, "CLOSED"))),
                (9, Some(item(9, "MERGED"))),
                (7, Some(item(7, "OPEN"))),
                (404, None),
            ]),
        )]);

        let found = stale_marks(&waits, &reads);

        assert_eq!(found.get("w1").map(String::as_str), want);
    }
}
