use std::cell::RefCell;

use ob_prlist::{Gh, GhReply};
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::json;

use super::*;

struct Fake {
    checks: Value,
    view: Value,
    calls: RefCell<Vec<String>>,
}

impl Fake {
    fn new(view: Value, checks: Value) -> Self {
        Self {
            checks,
            view,
            calls: RefCell::new(Vec::new()),
        }
    }

    fn writes(&self) -> usize {
        self.calls
            .borrow()
            .iter()
            .filter(|call| call.starts_with("pr comment"))
            .count()
    }
}

impl Gh for Fake {
    fn run(&self, args: &[String]) -> GhReply {
        let line = args.join(" ");

        self.calls.borrow_mut().push(line.clone());
        let (code, stdout) = if line.starts_with("pr checks") {
            (8, self.checks.to_string())
        } else {
            (0, String::new())
        };

        GhReply {
            code,
            stdout,
            stderr: String::new(),
        }
    }
}

const CONFIGURED: BotRepo = BotRepo {
    configured: true,
    drafts: false,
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

fn rabbit(
    fake: &Fake,
    repo: BotRepo,
    comment_refusal: Option<&'static str>,
) -> Result<(bool, String), String> {
    let now = "2026-12-01T10:01:00Z"
        .parse()
        .map_err(|fault| format!("{fault}"))?;
    let ask = Ask {
        gh: fake,
        slug: "o/r",
        pr: 7,
        view: &fake.view,
        config: None,
        comment_refusal,
        now,
    };
    let done = request(&ask, repo);

    Ok((done.requested, done.why))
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
    let fake = Fake::new(draft(comments, reviewers), checks);

    assert_eq!(
        rabbit(&fake, CONFIGURED, None)?,
        (requested, why.to_owned())
    );
    assert_eq!(fake.writes(), usize::from(requested));
    Ok(())
}

#[rstest]
#[case::unused(
    true,
    BotRepo::default(),
    None,
    "the repo shows no CodeRabbit config, comment or check"
)]
#[case::ready(false, CONFIGURED, None, "a ready PR is reviewed without asking")]
#[case::comments_off(
    true,
    CONFIGURED,
    Some(ob_config::COMMENT_REFUSAL),
    ob_config::COMMENT_REFUSAL
)]
#[case::drafts_on(true, BotRepo { drafts: true, ..CONFIGURED }, None, "its config reviews drafts without asking")]
fn coderabbit_is_left_alone(
    #[case] is_draft: bool,
    #[case] repo: BotRepo,
    #[case] comment_refusal: Option<&'static str>,
    #[case] why: &str,
) -> Result<(), String> {
    let mut view = draft(&[], &[]);
    view["isDraft"] = json!(is_draft);
    let fake = Fake::new(view, json!([]));

    assert_eq!(
        rabbit(&fake, repo, comment_refusal)?,
        (false, why.to_owned())
    );
    Ok(())
}
