//! The host is the process boundary, so nothing else is faked.

use std::collections::VecDeque;

use ob_bindings::{BindingTarget, KeyBinding, Outcome};
use ob_pane::{Flow, Input, Pane as _, Size};
use ob_prs_cmd::{
    Actions, Bound, Cache, Decorate, Decorated, Facts, Failure, Feedback, Held, HeldFinding, Job,
    PrAction, PrPane, PrRow, Refresher, ReviewEvent, Reviews, Severity, Source, Table,
};
use pretty_assertions::assert_eq;
use serde_json::json;

const SIZE: Size = Size {
    height: 40,
    width: 120,
};

#[derive(Default)]
struct Fake {
    prs: Vec<PrRow>,
    reviews: Vec<PrRow>,
    refreshed: Vec<(Table, bool)>,
    finished: VecDeque<Result<String, Failure>>,
    jobs: Vec<Job>,
    opened: Vec<String>,
    held: Option<Held>,
    posted: Vec<(ReviewEvent, bool)>,
    next_held: Option<Held>,
}

fn row(repo: &str, number: u64, extra: &serde_json::Value) -> PrRow {
    let mut base = json!({
        "repo": repo, "number": number, "title": "t", "url": format!("https://github.com/{repo}/pull/{number}"),
        "author": "a", "draft": false, "updatedAt": "2026-12-01T00:00:00Z", "ci": "success",
        "decision": "APPROVED", "mergeable": "MERGEABLE", "mergeState": "CLEAN"
    });

    if let (Some(into), Some(from)) = (base.as_object_mut(), extra.as_object()) {
        into.extend(from.clone());
    }

    serde_json::from_value(base).unwrap_or_default()
}

fn finding() -> HeldFinding {
    HeldFinding {
        id: 1,
        severity: Severity::Nit,
        persona: "p".to_owned(),
        file: "a.rs".to_owned(),
        line: 1,
        summary: "s".to_owned(),
        detail: String::new(),
        suggestion: String::new(),
        keep: true,
    }
}

impl Source for Fake {
    fn read(&mut self, table: Table) -> Cache {
        let (at, rows) = match table {
            Table::Prs => (1, self.prs.clone()),
            Table::Reviews => (1, self.reviews.clone()),
        };

        Cache {
            at: if rows.is_empty() && self.prs.is_empty() {
                0
            } else {
                at
            },
            rows,
            error: None,
        }
    }

    fn now_ms(&self) -> i64 {
        10
    }

    fn facts(&mut self, _rows: &[PrRow]) -> Facts {
        Facts::default()
    }
}

impl Refresher for Fake {
    fn begin_refresh(&mut self, table: Table, force: bool) {
        self.refreshed.push((table, force));
    }

    fn poll_refresh(&mut self, _table: Table) -> Option<Result<String, Failure>> {
        self.finished.pop_front()
    }
}

impl Actions for Fake {
    fn begin(&mut self, job: &Job) {
        self.jobs.push(job.clone());
    }

    fn poll(&mut self) -> Option<Outcome> {
        None
    }

    fn open(&mut self, url: &str) {
        self.opened.push(url.to_owned());
    }

    fn silence(&mut self, _rows: &[PrRow]) -> String {
        String::new()
    }
}

impl Reviews for Fake {
    fn review_ws(&mut self, _row: &PrRow) -> Result<Option<String>, Failure> {
        Ok(Some("review-ws".to_owned()))
    }

    fn diff(&mut self, _ws: &str) -> String {
        String::new()
    }

    fn dismiss(&mut self, _ws: &str) -> String {
        String::new()
    }
}

impl Feedback for Fake {
    fn read_held(&mut self, _ws: &str) -> Option<Held> {
        let now = self.held.clone();

        if let Some(next) = self.next_held.take() {
            self.held = Some(next);
        }

        now
    }

    fn write_held(&mut self, _ws: &str, held: &Held) -> bool {
        self.held = Some(held.clone());

        true
    }

    fn post(
        &mut self,
        _ws: &str,
        event: ReviewEvent,
        with_comments: bool,
        _confirmed: &Held,
    ) -> String {
        self.posted.push((event, with_comments));

        "posted".to_owned()
    }
}

impl Bound for Fake {
    fn bindings(&mut self, _reload: bool) -> (Vec<KeyBinding>, Option<String>) {
        (Vec::new(), None)
    }

    fn target(&mut self, _table: Table, _row: &PrRow) -> BindingTarget {
        BindingTarget::default()
    }

    fn begin_binding(
        &mut self,
        _binding: &KeyBinding,
        _target: &BindingTarget,
        _input: Option<&str>,
    ) {
    }

    fn poll_binding(&mut self) -> Option<Outcome> {
        None
    }
}

impl Decorate for Fake {
    fn decorate(&mut self, _prs: &[PrRow], _reviews: &[PrRow]) -> Option<Decorated> {
        None
    }

    fn forget(&mut self) {}
}

fn press(pane: &mut PrPane<Fake>, keys: &[&str]) -> Vec<Flow> {
    keys.iter()
        .map(|key| pane.on_input(&Input::Key((*key).to_owned()), SIZE))
        .collect()
}

fn screen(pane: &PrPane<Fake>) -> String {
    pane.render(SIZE).join("\n")
}

fn fake() -> Fake {
    Fake {
        prs: vec![row("o/r", 1, &json!({}))],
        reviews: vec![row("o/q", 7, &json!({"group": "direct"}))],
        held: Some(Held {
            slug: "o/q".to_owned(),
            pr: 7,
            head: "abc".to_owned(),
            at: "2026-12-01T00:00:00Z".to_owned(),
            summary: String::new(),
            findings: vec![finding()],
            extra: Box::default(),
        }),
        ..Fake::default()
    }
}

#[test]
fn an_empty_cache_starts_a_refresh_of_each_table() {
    let pane = PrPane::new(Fake::default(), Table::Prs);

    assert_eq!(
        pane.host().refreshed,
        vec![(Table::Prs, false), (Table::Reviews, false)]
    );
}

#[test]
fn a_toggle_made_elsewhere_is_not_overwritten() {
    let mut host = fake();
    let mut elsewhere = host.held.clone().expect("held");
    elsewhere.findings[0].keep = false;
    host.next_held = Some(elsewhere.clone());
    let mut pane = PrPane::new(host, Table::Reviews);

    press(&mut pane, &["P", " "]);

    assert!(screen(&pane).contains("the feedback was refreshed"));
    assert_eq!(pane.host().held, Some(elsewhere));
}

#[test]
fn a_merge_asks_first_and_any_other_key_cancels() {
    let mut pane = PrPane::new(fake(), Table::Prs);

    press(&mut pane, &["m"]);
    assert!(screen(&pane).contains("merge o/r#1? y/enter to confirm, any other key cancels"));
    press(&mut pane, &["x"]);
    assert!(screen(&pane).contains("cancelled"));
    assert_eq!(pane.host().jobs, vec![]);
}

#[test]
fn y_confirms_the_merge_on_the_row_it_asked_about() {
    let mut pane = PrPane::new(fake(), Table::Prs);

    press(&mut pane, &["m", "y"]);

    assert_eq!(
        pane.host().jobs,
        vec![Job::Act(
            PrAction::Merge,
            Box::new(row("o/r", 1, &json!({})))
        )]
    );
}

#[test]
fn the_cursor_walks_over_the_edge_into_the_reviews() {
    let mut pane = PrPane::new(fake(), Table::Prs);

    press(&mut pane, &["j", "o"]);

    assert_eq!(
        pane.host().opened,
        vec!["https://github.com/o/q/pull/7".to_owned()]
    );
}

#[test]
fn a_review_is_posted_only_after_the_confirm() {
    let mut pane = PrPane::new(fake(), Table::Reviews);

    press(&mut pane, &["P", "enter"]);
    assert_eq!(pane.host().posted, vec![]);

    let flows = press(&mut pane, &["y"]);

    assert_eq!(flows, vec![Flow::Work]);
    pane.work();
    assert_eq!(pane.host().posted, vec![(ReviewEvent::Comment, true)]);
    assert!(screen(&pane).contains("posted"));
}

#[test]
fn an_approval_opens_at_the_confirm_and_sends_the_summary_only() {
    let mut pane = PrPane::new(fake(), Table::Reviews);

    press(&mut pane, &["A"]);
    press(&mut pane, &["y"]);
    pane.work();

    assert_eq!(pane.host().posted, vec![(ReviewEvent::Approve, false)]);
}

#[test]
fn a_refresh_that_failed_shows_its_error() {
    let mut pane = PrPane::new(
        Fake {
            finished: VecDeque::from([Err(Failure("boom".to_owned()))]),
            ..Fake::default()
        },
        Table::Prs,
    );

    pane.tick();

    assert!(screen(&pane).contains("error: boom"));
}

#[test]
fn a_pane_is_animated_only_while_something_it_draws_moves() {
    let still = json!({"group": "direct"});
    let cases = [
        ("nothing", json!({}), still.clone(), false),
        (
            "pending checks",
            json!({}),
            json!({"group": "direct", "ci": "pending"}),
            true,
        ),
        (
            "a conflict",
            json!({"mergeable": "CONFLICTING"}),
            still,
            true,
        ),
    ];

    for (name, prs, reviews, want) in cases {
        let pane = PrPane::new(
            Fake {
                prs: vec![row("o/r", 1, &prs)],
                reviews: vec![row("o/q", 7, &reviews)],
                ..fake()
            },
            Table::Prs,
        );

        assert_eq!(pane.animated(), want, "{name}");
    }
}

#[test]
fn a_running_refresh_is_animated() {
    let mut pane = PrPane::new(fake(), Table::Prs);

    assert!(!pane.animated());
    press(&mut pane, &["r"]);
    assert!(pane.animated());
}

#[test]
fn the_checklist_over_pending_checks_is_not_animated() {
    let mut pane = PrPane::new(
        Fake {
            reviews: vec![row("o/q", 7, &json!({"group": "direct", "ci": "pending"}))],
            ..fake()
        },
        Table::Reviews,
    );

    assert!(pane.animated());
    press(&mut pane, &["P"]);
    assert!(!pane.animated());
}
