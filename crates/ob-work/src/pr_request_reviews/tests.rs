use std::cell::RefCell;
use std::path::PathBuf;

use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::json;

use super::*;

struct Fake {
    timeline: &'static str,
    /// What the timeline reads once a review was posted for.
    after_post: &'static str,
    post: (i32, &'static str),
    checks: Value,
    view: Value,
    calls: RefCell<Vec<String>>,
}

impl Fake {
    fn new(view: Value) -> Self {
        Self {
            timeline: "",
            after_post: "",
            post: (0, ""),
            checks: json!([]),
            view,
            calls: RefCell::new(Vec::new()),
        }
    }

    fn writes(&self) -> Vec<String> {
        self.calls
            .borrow()
            .iter()
            .filter(|call| call.contains("-X POST") || call.starts_with("pr comment"))
            .cloned()
            .collect()
    }
}

impl Gh for Fake {
    fn run(&self, args: &[String]) -> Reply {
        let line = args.join(" ");

        self.calls.borrow_mut().push(line.clone());
        let posted = !self.writes().is_empty();
        let (code, stdout) = if line.starts_with("pr view") {
            (0, self.view.to_string())
        } else if line.starts_with("pr checks") {
            (8, self.checks.to_string())
        } else if line.contains("timeline") {
            let read = if posted {
                self.after_post
            } else {
                self.timeline
            };

            (0, read.to_owned())
        } else if line.contains("/commits/") {
            (0, "2026-12-01T09:00:00Z\n".to_owned())
        } else if line.contains("-X POST") {
            (self.post.0, self.post.1.to_owned())
        } else {
            (0, String::new())
        };

        Reply {
            code,
            stdout,
            stderr: String::new(),
        }
    }
}

fn target() -> Target {
    Target {
        slug: "o/r".to_owned(),
        pr: 7,
        dir: PathBuf::from("/nonexistent"),
        head: None,
    }
}

const CONFIGURED: Repo = Repo {
    configured: true,
    drafts: false,
    pending: DEFAULT_PENDING,
    comment_refusal: None,
};

fn draft(comments: &[(&str, &str)], reviewers: &[&str]) -> Value {
    let comments: Vec<Value> = comments
        .iter()
        .map(|(who, body)| {
            json!({"author": {"login": who}, "body": body, "createdAt": "2026-12-01T10:00:00Z"})
        })
        .collect();
    let reviews: Vec<Value> = reviewers
        .iter()
        .map(|who| json!({"author": {"login": who}}))
        .collect();

    json!({"isDraft": true, "comments": comments, "reviews": reviews, "reviewRequests": []})
}

fn rabbit(fake: &Fake, repo: Repo) -> Result<(bool, String), String> {
    let now = "2026-12-01T10:01:00Z"
        .parse()
        .map_err(|fault| format!("{fault}"))?;
    let done = report(fake, &target(), repo, now)?;

    done.verdicts
        .0
        .into_iter()
        .find(|(id, _)| *id == "coderabbit")
        .map(|(_, verdict)| (verdict.requested, verdict.why))
        .ok_or_else(|| "no coderabbit verdict".to_owned())
}

#[rstest]
#[case::draft(&[], &[], json!([]), true, "commented on the draft")]
#[case::draft_skip_notice(&[("coderabbitai", "Review skipped: draft detected")], &[], json!([{"name": "CodeRabbit", "state": "SUCCESS", "description": "Review skipped"}]), true, "commented on the draft")]
#[case::reviewed(&[], &["coderabbitai"], json!([]), false, "already reviewed")]
#[case::asked_before(&[("dave", "@coderabbitai review")], &[], json!([]), false, "already requested")]
#[case::quota_comment(&[("coderabbitai", "<!-- rate limited by coderabbit.ai -->")], &[], json!([]), false, "out of quota")]
#[case::quota_check(&[], &[], json!([{"name": "CodeRabbit", "state": "SUCCESS", "description": "Review rate limited"}]), false, "out of quota")]
#[case::failed(&[("coderabbitai", "<!-- failure by coderabbit.ai -->")], &[], json!([]), false, "the review failed")]
#[case::skipped(&[("coderabbitai", "Review skipped: too many files")], &[], json!([]), false, "it skipped the review")]
#[case::running(&[], &[], json!([{"name": "CodeRabbit", "state": "PENDING", "startedAt": "2026-12-01T10:00:00Z"}]), false, "its check is still running")]
fn a_draft_is_asked_only_when_nothing_answered(
    #[case] comments: &[(&str, &str)],
    #[case] reviewers: &[&str],
    #[case] checks: Value,
    #[case] requested: bool,
    #[case] why: &str,
) -> Result<(), String> {
    let fake = Fake {
        checks,
        timeline: "Copilot",
        ..Fake::new(draft(comments, reviewers))
    };

    assert_eq!(rabbit(&fake, CONFIGURED)?, (requested, why.to_owned()));
    assert_eq!(fake.writes().len(), usize::from(requested));
    Ok(())
}

#[rstest]
#[case::unused(true, Repo { configured: false, ..CONFIGURED }, "the repo shows no CodeRabbit config, comment or check")]
#[case::ready(false, CONFIGURED, "a ready PR is reviewed without asking")]
#[case::comments_off(true, Repo { comment_refusal: Some(ob_config::COMMENT_REFUSAL), ..CONFIGURED }, ob_config::COMMENT_REFUSAL)]
#[case::drafts_on(true, Repo { drafts: true, ..CONFIGURED }, "its config reviews drafts without asking")]
fn coderabbit_is_left_alone(
    #[case] is_draft: bool,
    #[case] repo: Repo,
    #[case] why: &str,
) -> Result<(), String> {
    let mut view = draft(&[], &[]);
    view["isDraft"] = json!(is_draft);
    let fake = Fake {
        timeline: "Copilot",
        ..Fake::new(view)
    };

    assert_eq!(rabbit(&fake, repo)?, (false, why.to_owned()));
    Ok(())
}

#[rstest]
#[case::quota_spent("", (0, ""), true, "requested, but the timeline shows no request: the quota may be spent", 1)]
#[case::already("Copilot", (0, ""), false, "already requested", 0)]
#[case::not_enabled("", (1, "HTTP 404"), false, "Copilot review is not enabled for this repo", 1)]
fn copilot_is_requested_once(
    #[case] timeline: &'static str,
    #[case] post: (i32, &'static str),
    #[case] requested: bool,
    #[case] why: &str,
    #[case] writes: usize,
) {
    let fake = Fake {
        timeline,
        post,
        ..Fake::new(draft(&[], &[]))
    };
    let got = copilot(&fake, &target(), &fake.view);

    assert_eq!((got.requested, got.why.as_str()), (requested, why));
    assert_eq!(fake.writes().len(), writes);
}

#[rstest]
#[case::head_reviewed("new", "", false, "already reviewed", 0)]
#[case::moved_since_the_review("old", "", true, "requested", 1)]
#[case::asked_for_an_older_head("old", "Copilot 2026-12-01T08:00:00Z", true, "requested", 1)]
#[case::asked_for_this_head("old", "Copilot 2026-12-01T09:50:00Z", false, "already requested", 0)]
#[case::asked_then_answered_for_an_older_head(
    "old",
    "Copilot 2026-12-01T09:30:00Z",
    true,
    "requested",
    1
)]
fn copilot_is_requested_once_a_head(
    #[case] reviewed: &str,
    #[case] timeline: &'static str,
    #[case] requested: bool,
    #[case] why: &str,
    #[case] writes: usize,
) {
    let mut view = draft(&[], &[]);
    view["headRefOid"] = json!("new");
    view["reviews"] = json!([{"author": {"login": "copilot-pull-request-reviewer"}, "commit": {"oid": reviewed}, "submittedAt": "2026-12-01T09:45:00Z"}]);
    let fake = Fake {
        timeline,
        after_post: "Copilot 2026-12-01T08:00:00Z\nCopilot 2026-12-01T10:00:00Z",
        ..Fake::new(view)
    };
    let got = copilot(&fake, &target(), &fake.view);

    assert_eq!((got.requested, got.why.as_str()), (requested, why));
    assert_eq!(fake.writes().len(), writes);
}

#[rstest]
#[case::review(Some(r#"{"workspaces":{"w":{"review":{"pr":1}}}}"#), Some(true))]
#[case::own(Some(r#"{"workspaces":{"w":{}}}"#), Some(false))]
#[case::no_file(None, Some(true))]
#[case::damaged(Some("{"), None)]
fn a_review_workspace_is_refused(#[case] state: Option<&str>, #[case] held: Option<bool>) {
    let dir = tempfile::tempdir().unwrap();
    if let Some(state) = state {
        std::fs::write(dir.path().join("state.json"), state).unwrap();
    }

    assert_eq!(held_for_review(dir.path(), "w").ok(), held);
}
