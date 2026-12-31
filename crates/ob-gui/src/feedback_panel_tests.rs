use ob_proto::gui::{Feedback, FeedbackCategory, FeedbackItem, FeedbackRecommend, FeedbackState};
use pretty_assertions::assert_eq;

use super::{Body, Decide, code, panel};

fn item(state: FeedbackState, origin: Option<&str>, fix: Option<&str>) -> FeedbackItem {
    FeedbackItem {
        id: "a".to_owned(),
        source: "panel".to_owned(),
        reviewer: "persona-security".to_owned(),
        severity: "nit".to_owned(),
        file: "src/a.rs".to_owned(),
        line: 4,
        summary: "Token is logged".to_owned(),
        detail: "Redact it.".to_owned(),
        category: Some(FeedbackCategory::Security),
        recommend: Some(FeedbackRecommend::Fix),
        repo: Some("app".to_owned()),
        origin: origin.map(str::to_owned),
        state,
        fix: fix.map(str::to_owned),
        reason: None,
        by: None,
        note: None,
        how: None,
    }
}

#[test]
fn a_row_shows_its_code_between_the_right_commits() {
    use FeedbackState::{Fixed, Open, Skipped};

    let (found, fix) = (Some("abc1234"), Some("def5678"));
    let cases = [
        (
            Fixed,
            found,
            fix,
            Some(("abc1234", "def5678")),
            true,
            Some(4),
        ),
        (
            Skipped,
            found,
            None,
            Some(("default", "abc1234")),
            false,
            Some(4),
        ),
        // a fix with no commit leaves only the problem to show
        (
            Fixed,
            found,
            None,
            Some(("default", "abc1234")),
            false,
            Some(4),
        ),
        (Open, None, None, None, false, None),
    ];

    for (state, origin, fix, range, old, line) in cases {
        let (shown, commits) = code(&item(state, origin, fix));
        let got = commits
            .as_ref()
            .map(|one| (one.from.as_str(), one.to.as_str()));

        assert_eq!(
            (got, shown.old, shown.lines),
            (range, old, line.map(|line| line..=line)),
            "{state:?} {origin:?} {fix:?}"
        );
    }
}

#[test]
fn the_picked_row_alone_shows_what_was_said_and_both_commits() {
    let feedback = Feedback {
        ws: "w".to_owned(),
        items: vec![
            item(FeedbackState::Fixed, Some("abc1234ff"), Some("def5678ff")),
            FeedbackItem {
                id: "b".to_owned(),
                reason: Some("wont-fix".to_owned()),
                ..item(FeedbackState::Skipped, Some("abc1234ff"), None)
            },
        ],
    };

    let shown = panel(Some(&feedback), Some("b"));
    let Body::Listed(rows) = shown.body else {
        panic!("rows");
    };

    let got: Vec<_> = rows
        .into_iter()
        .map(|row| (row.commits, row.said))
        .collect();
    assert_eq!(
        (shown.head.as_str(), got),
        (
            "0 open of 2",
            vec![
                ("abc1234 → def5678".to_owned(), vec![]),
                (
                    "abc1234 · skipped".to_owned(),
                    vec!["Redact it.".to_owned()]
                ),
            ]
        )
    );
}

#[test]
fn a_row_says_who_decided_and_how_and_offers_the_other_decisions() {
    use Decide::{Actioned, Dismissed};
    use FeedbackState::{Fixed, NeedsHuman, Open, Skipped};

    let cases = [
        (Open, None, None, "", vec![Actioned, Dismissed]),
        (
            NeedsHuman,
            Some("agent"),
            None,
            "Needs you, left by the agent: two ways",
            vec![Actioned, Dismissed],
        ),
        (
            Fixed,
            Some("agent"),
            Some("different"),
            "Actioned by the agent, differently: two ways",
            vec![Dismissed],
        ),
        (
            Skipped,
            Some("user"),
            None,
            "Dismissed by you: two ways",
            vec![Actioned],
        ),
    ];
    // only left or put off, so it can still be dismissed
    let put_off = [
        ("left-unfixed", "Left unfixed by the review"),
        ("deferred-followup", "Deferred by the review"),
    ];
    for (reason, said) in put_off {
        let feedback = Feedback {
            ws: "w".to_owned(),
            items: vec![FeedbackItem {
                by: Some("review-outcome".to_owned()),
                reason: Some(reason.to_owned()),
                ..item(Skipped, None, None)
            }],
        };
        let Body::Listed(rows) = panel(Some(&feedback), Some("a")).body else {
            panic!("rows");
        };
        let got: Vec<_> = rows
            .into_iter()
            .map(|row| (row.decision, row.offers))
            .collect();

        assert_eq!(got, [(said.to_owned(), vec![Actioned, Dismissed])]);
    }

    for (state, by, how, said, offered) in cases {
        let feedback = Feedback {
            ws: "w".to_owned(),
            items: vec![FeedbackItem {
                by: by.map(str::to_owned),
                how: how.map(str::to_owned),
                note: by.map(|_| "two ways".to_owned()),
                ..item(state, None, None)
            }],
        };
        let Body::Listed(rows) = panel(Some(&feedback), Some("a")).body else {
            panic!("rows");
        };
        let got: Vec<_> = rows
            .into_iter()
            .map(|row| (row.decision, row.offers))
            .collect();

        assert_eq!(got, [(said.to_owned(), offered)], "{state:?}");
    }
}

#[test]
fn a_row_names_its_source_author_and_advice() {
    let feedback = Feedback {
        ws: "w".to_owned(),
        items: vec![FeedbackItem {
            source: "human".to_owned(),
            reviewer: "reviewer-a".to_owned(),
            ..item(FeedbackState::Open, None, None)
        }],
    };

    let Body::Listed(rows) = panel(Some(&feedback), None).body else {
        panic!("rows");
    };

    let got: Vec<_> = rows
        .into_iter()
        .map(|row| (row.place, row.advice))
        .collect();
    assert_eq!(
        got,
        [(
            "src/a.rs:4 · nit · Person · reviewer-a".to_owned(),
            "security · recommend fix".to_owned()
        )]
    );
}
