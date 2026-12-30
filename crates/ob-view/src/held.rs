//! What is held for a review workspace, and whether its PR moved since.

use std::time::Duration;

use ob_history::time::parse_iso;
use ob_proto::gui::{
    FindingSeverity, HeldChange, HeldCheck, HeldFinding, HeldFindings, HeldReview, ReviewAsk,
    ReviewDraft, ReviewProgress,
};
use ob_proto::state::EnvStatus;
use serde::Deserialize;
use serde_json::Value;

/// The workspace's `review` record in `state.json`.
#[derive(Debug, Clone, Deserialize)]
pub struct Env {
    pub slug: String,
    pub pr: u64,
    /// Head last told to review.
    #[serde(default)]
    pub head: Option<String>,
    /// Base when the environment was opened.
    #[serde(default)]
    pub base: Option<String>,
    pub status: EnvStatus,
}

#[derive(Debug, Clone, Deserialize)]
pub struct File {
    pub slug: String,
    pub pr: u64,
    pub head: String,
    pub at: String,
    pub summary: String,
    #[serde(default)]
    pub does: String,
    #[serde(default)]
    pub checked: Vec<Value>,
    #[serde(default)]
    pub skim: String,
    #[serde(default)]
    pub changes: Vec<Value>,
    pub findings: Vec<Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Listed {
    #[serde(default)]
    pub head: Option<String>,
    #[serde(default)]
    pub base: Option<String>,
    /// Epoch ms.
    #[serde(default)]
    pub at: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub ws: String,
    pub env: Env,
    #[serde(default)]
    pub held: Option<File>,
    #[serde(default)]
    pub listed: Option<Listed>,
    #[serde(default)]
    pub progress: Option<ReviewProgress>,
    /// The rows of `<meta>/review-asks/<ws>.json`.
    #[serde(default)]
    pub asks: Vec<Value>,
    /// `<meta>/review-drafts/<ws>.json`.
    #[serde(default)]
    pub drafts: Option<Value>,
}

#[derive(Deserialize)]
struct DraftsIn {
    slug: String,
    pr: u64,
    #[serde(default)]
    rev: u64,
    #[serde(default)]
    drafts: Vec<Value>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    asked: bool,
}

#[derive(Deserialize)]
struct DraftIn {
    id: u64,
    file: String,
    line: u64,
    #[serde(default)]
    left: bool,
    #[serde(default)]
    head: String,
    body: String,
    #[serde(default)]
    replaces: Option<ReplacedIn>,
}

#[derive(Deserialize)]
struct ReplacedIn {
    file: String,
    line: u64,
    summary: String,
}

fn draft(row: Value, held: Option<&HeldFindings>) -> Option<ReviewDraft> {
    let draft: DraftIn = serde_json::from_value(row).ok()?;
    let finding = draft.replaces.as_ref().and_then(|of| {
        held?.findings.iter().find(|found| {
            found.line == of.line && found.file == of.file && found.summary == of.summary
        })
    });

    Some(ReviewDraft {
        id: draft.id,
        file: draft.file,
        line: draft.line,
        left: draft.left,
        stale: held.is_some_and(|held| held.head != draft.head),
        finding: finding.map(|found| found.id),
        body: draft.body,
    })
}

#[derive(Deserialize)]
struct FindingIn {
    id: u64,
    severity: FindingSeverity,
    persona: String,
    file: String,
    line: u64,
    summary: String,
    detail: String,
    suggestion: String,
    #[serde(default)]
    keep: bool,
}

#[derive(Deserialize)]
struct AskIn {
    id: u64,
    slug: String,
    pr: u64,
    about: String,
    question: String,
    #[serde(default)]
    answer: Option<String>,
}

/// A question asked about another PR, from a workspace of the same name, is left out.
fn ask_of(row: Value, env: &Env) -> Option<ReviewAsk> {
    let ask: AskIn = serde_json::from_value(row).ok()?;

    (ask.pr == env.pr && ask.slug.eq_ignore_ascii_case(&env.slug)).then_some(ReviewAsk {
        id: ask.id,
        about: ask.about,
        question: ask.question,
        answer: ask.answer,
    })
}

/// Unreadable or unknown-tier findings are left out, as posting does.
fn finding(row: Value) -> Option<HeldFinding> {
    let found: FindingIn = serde_json::from_value(row).ok()?;

    if matches!(found.severity, FindingSeverity::Unknown) {
        return None;
    }

    Some(HeldFinding {
        id: found.id,
        severity: found.severity,
        persona: found.persona,
        file: found.file,
        line: found.line,
        summary: found.summary,
        detail: found.detail,
        suggestion: found.suggestion,
        send: found.keep,
    })
}

fn named(head: Option<&String>) -> Option<&str> {
    head.map(String::as_str).filter(|head| !head.is_empty())
}

fn read_after(listed: &Listed, held_at: &str) -> bool {
    let read_ms = Duration::from_millis(listed.at).as_secs_f64() * 1000.0;

    parse_iso(held_at).is_some_and(|held_ms| read_ms > held_ms)
}

/// The newest head known and whether it is past the held one. The list wins unless older than the hold.
fn moved(
    env: &Env,
    held: &HeldFindings,
    listed: Option<&Listed>,
) -> (Option<String>, Option<bool>) {
    let told = named(env.head.as_ref());
    let seen = listed.and_then(|row| Some((row, named(row.head.as_ref())?)));

    if let Some((row, head)) = seen {
        if head == held.head {
            return (Some(head.to_owned()), Some(false));
        }
        if read_after(row, &held.at) {
            return (Some(head.to_owned()), Some(true));
        }
    }

    let new_commits = told.filter(|head| *head != held.head).map(|_| true);

    (told.map(str::to_owned), new_commits)
}

#[must_use]
pub fn held(input: Input) -> HeldReview {
    let Input {
        ws,
        env,
        held,
        listed,
        progress,
        asks,
        drafts,
    } = input;
    let drafts = drafts
        .and_then(|raw| serde_json::from_value::<DraftsIn>(raw).ok())
        .filter(|file| file.pr == env.pr && file.slug.eq_ignore_ascii_case(&env.slug));
    let asks = asks
        .into_iter()
        .filter_map(|row| ask_of(row, &env))
        .collect();
    let held = held
        .filter(|file| file.pr == env.pr && file.slug.eq_ignore_ascii_case(&env.slug))
        .map(|file| HeldFindings {
            head: file.head,
            at: file.at,
            summary: file.summary,
            does: file.does,
            checked: file
                .checked
                .into_iter()
                .filter_map(|row| serde_json::from_value::<HeldCheck>(row).ok())
                .collect(),
            skim: file.skim,
            changes: file
                .changes
                .into_iter()
                .filter_map(|row| serde_json::from_value::<HeldChange>(row).ok())
                .collect(),
            findings: file.findings.into_iter().filter_map(finding).collect(),
        });
    let (current_head, new_commits) = held.as_ref().map_or_else(
        || {
            let newest = listed
                .as_ref()
                .and_then(|row| named(row.head.as_ref()))
                .or_else(|| named(env.head.as_ref()));

            (newest.map(str::to_owned), None)
        },
        |held| moved(&env, held, listed.as_ref()),
    );

    let drafts_rev = held
        .as_ref()
        .map(|_| drafts.as_ref().map_or(0, |file| file.rev));
    let summary_asked = drafts.as_ref().is_some_and(|file| file.asked);
    let (summary, drafts) = drafts.map_or_else(Default::default, |file| {
        let rows = file
            .drafts
            .into_iter()
            .filter_map(|row| draft(row, held.as_ref()))
            .collect();

        (file.summary, rows)
    });

    HeldReview {
        ws,
        slug: env.slug,
        pr: env.pr,
        status: (&env.status).into(),
        base: listed.and_then(|row| row.base),
        current_head,
        held,
        progress: progress
            .filter(|_| !matches!(env.status, EnvStatus::Approved | EnvStatus::Posted)),
        new_commits,
        asks,
        drafts,
        summary,
        summary_asked,
        drafts_rev,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    // 2026-01-04T00:00:00.000Z is 1_767_484_800_000.
    const BEFORE: u64 = 1_767_484_799_000;
    const AFTER: u64 = 1_767_484_801_000;

    #[rstest]
    #[case::queued(EnvStatus::Queued, true)]
    #[case::preparing(EnvStatus::Preparing, true)]
    #[case::ready(EnvStatus::Ready, true)]
    #[case::approved(EnvStatus::Approved, false)]
    #[case::posted(EnvStatus::Posted, false)]
    fn reading_progress_ends_once_the_review_is_sent(
        #[case] status: EnvStatus,
        #[case] shown: bool,
    ) {
        let view = held(Input {
            ws: "rv".to_owned(),
            env: Env {
                slug: "o/r".to_owned(),
                pr: 1,
                head: None,
                base: None,
                status,
            },
            held: None,
            listed: None,
            progress: Some(ReviewProgress { done: 1, total: 2 }),
            asks: Vec::new(),
            drafts: None,
        });

        assert_eq!(view.progress.is_some(), shown);
    }

    #[rstest]
    #[case::list_agrees("aaa", Some(("aaa", BEFORE)), Some("aaa"), Some(false))]
    #[case::list_moved_since("aaa", Some(("bbb", AFTER)), Some("bbb"), Some(true))]
    #[case::env_moved("ccc", None, Some("ccc"), Some(true))]
    #[case::env_moved_past_a_stale_list("ccc", Some(("bbb", BEFORE)), Some("ccc"), Some(true))]
    #[case::stale_list_only("aaa", Some(("bbb", BEFORE)), Some("aaa"), None)]
    #[case::no_row("aaa", None, Some("aaa"), None)]
    fn new_commits_are_claimed_only_when_known(
        #[case] told: &str,
        #[case] listed: Option<(&str, u64)>,
        #[case] current: Option<&str>,
        #[case] want: Option<bool>,
    ) {
        let env = Env {
            slug: "o/r".to_owned(),
            pr: 1,
            head: Some(told.to_owned()),
            base: None,
            status: EnvStatus::Ready,
        };
        let held = HeldFindings {
            head: "aaa".to_owned(),
            at: "2026-01-04T00:00:00.000Z".to_owned(),
            summary: String::new(),
            does: String::new(),
            checked: Vec::new(),
            skim: String::new(),
            changes: Vec::new(),
            findings: Vec::new(),
        };
        let listed = listed.map(|(head, at)| Listed {
            head: Some(head.to_owned()),
            base: None,
            at,
        });

        assert_eq!(
            moved(&env, &held, listed.as_ref()),
            (current.map(str::to_owned), want)
        );
    }
}
