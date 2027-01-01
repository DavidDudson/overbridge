use std::cell::RefCell;

use ob_prlist::Gh;
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Value, json};

use super::*;

struct Fake {
    timeline: &'static str,
    /// What the timeline reads once a review was posted for.
    after_post: &'static str,
    post: (i32, &'static str),
    calls: RefCell<Vec<String>>,
}

impl Fake {
    fn new() -> Self {
        Self {
            timeline: "",
            after_post: "",
            post: (0, ""),
            calls: RefCell::new(Vec::new()),
        }
    }

    fn writes(&self) -> usize {
        self.calls
            .borrow()
            .iter()
            .filter(|call| call.contains("-X POST"))
            .count()
    }
}

impl Gh for Fake {
    fn run(&self, args: &[String]) -> GhReply {
        let line = args.join(" ");

        self.calls.borrow_mut().push(line.clone());
        let posted = self.writes() > 0;
        let (code, stdout) = if line.contains("timeline") {
            let read = if posted {
                self.after_post
            } else {
                self.timeline
            };

            (0, read)
        } else if line.contains("/commits/") {
            (0, "2026-12-01T09:00:00Z\n")
        } else if line.contains("-X POST") {
            self.post
        } else {
            (0, "")
        };

        GhReply {
            code,
            stdout: stdout.to_owned(),
            stderr: String::new(),
        }
    }
}

fn asked(fake: &Fake, view: &Value) -> Verdict {
    let ask = Ask {
        gh: fake,
        slug: "o/r",
        pr: 7,
        view,
        config: None,
        comment_refusal: None,
        now: Timestamp::UNIX_EPOCH,
    };

    request(&ask, BotRepo::default())
}

fn draft() -> Value {
    json!({"isDraft": true, "comments": [], "reviews": [], "reviewRequests": []})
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
        ..Fake::new()
    };
    let got = asked(&fake, &draft());

    assert_eq!((got.requested, got.why.as_str()), (requested, why));
    assert_eq!(fake.writes(), writes);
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
    let mut view = draft();
    view["headRefOid"] = json!("new");
    view["reviews"] = json!([{"author": {"login": "copilot-pull-request-reviewer"}, "commit": {"oid": reviewed}, "submittedAt": "2026-12-01T09:45:00Z"}]);
    let fake = Fake {
        timeline,
        after_post: "Copilot 2026-12-01T08:00:00Z\nCopilot 2026-12-01T10:00:00Z",
        ..Fake::new()
    };
    let got = asked(&fake, &view);

    assert_eq!((got.requested, got.why.as_str()), (requested, why));
    assert_eq!(fake.writes(), writes);
}
