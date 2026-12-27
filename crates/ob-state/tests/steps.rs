use ob_state::{
    BenchmarkFacts, CheckOutcome, Decision, EndMark, Evidence, KindWords, LocalFacts, PrStatus,
    ProgressFacts, ProgressPr, ReceiptFacts, ShipFacts, StepFacts, StepKey, StepNotes, StepRecord,
    StepState, Steps, UserReview, WorkKind, progress_of, steps_of,
};
use pretty_assertions::assert_eq;
use serde_json::json;

/// Each step as `key state`, not-needed ones left out.
fn listed(steps: &Steps) -> Vec<String> {
    steps
        .list()
        .iter()
        .filter(|step| step.state != StepState::NotNeeded)
        .map(|step| {
            let name = |value: serde_json::Value| value.as_str().unwrap_or("?").to_owned();

            format!(
                "{} {}",
                serde_json::to_value(step.key).map_or_default(name),
                serde_json::to_value(step.state).map_or_default(name)
            )
        })
        .collect()
}

fn reason(steps: &Steps, key: StepKey) -> Option<&str> {
    steps
        .list()
        .iter()
        .find(|step| step.key == key)
        .and_then(|step| step.reason.as_deref())
}

fn of(kind: WorkKind) -> StepFacts {
    StepFacts {
        kind,
        ..StepFacts::default()
    }
}

fn open_pr() -> ProgressFacts {
    let pr = ProgressPr {
        status: PrStatus::Pending,
        draft: false,
        reviewers: Vec::new(),
        layer: None,
        decision: Some(Decision::ReviewRequired),
        human_threads: None,
        behind: None,
        head: None,
        ci_failed_head: None,
        checks_pending: Some(true),
        has_checks: None,
        ci_at: None,
    };

    ProgressFacts {
        local: LocalFacts {
            checks: [(
                "app\tjust check".to_owned(),
                CheckOutcome {
                    ok_at: Some(1),
                    fail_at: None,
                },
            )]
            .into(),
            ..LocalFacts::default()
        },
        pr: Some(pr),
        ..ProgressFacts::default()
    }
}

fn steps(progress: &ProgressFacts, facts: &StepFacts) -> Steps {
    steps_of(&progress_of(progress), facts)
}

#[test]
fn each_kind_of_work_lists_its_own_steps() {
    let code = [
        "plan pending",
        "implement pending",
        "checks pending",
        "review pending",
        "user-review pending",
        "proposals pending",
        "pr pending",
        "ci pending",
        "ai-review pending",
        "human-review pending",
        "merge pending",
    ];
    let performance = [
        "plan pending",
        "baseline pending",
        "implement pending",
        "benchmark pending",
        "checks pending",
        "review pending",
        "user-review pending",
        "proposals pending",
        "pr pending",
        "ci pending",
        "ai-review pending",
        "human-review pending",
        "merge pending",
    ];
    let spike = ["plan pending", "outcome pending", "follow-ups pending"];

    for (kind, want) in [
        (WorkKind::Feature, &code[..]),
        (WorkKind::Bug, &code[..]),
        (WorkKind::Performance, &performance[..]),
        (WorkKind::Spike, &spike[..]),
    ] {
        assert_eq!(
            listed(&steps(&ProgressFacts::default(), &of(kind))),
            want,
            "{kind:?}"
        );
    }
}

#[test]
fn a_ticket_only_run_ends_at_its_outcome_and_follow_ups() {
    let facts = StepFacts {
        end: Some(EndMark {
            reason: "ticket filed".to_owned(),
            follow_ups: 2,
        }),
        ..StepFacts::default()
    };
    let got = steps(&ProgressFacts::default(), &facts);

    assert_eq!(listed(&got), ["outcome done", "follow-ups done"],);
    assert_eq!(
        reason(&got, StepKey::Implement),
        Some("ended with no PR: ticket filed")
    );
    assert_eq!(got.headline(), "2 of 2");
}

#[test]
fn an_open_pr_counts_what_is_done_and_names_the_current_step() {
    let got = steps(&open_pr(), &of(WorkKind::Bug));

    assert_eq!(
        listed(&got),
        [
            "plan done",
            "implement done",
            "checks done",
            "review skipped",
            "user-review skipped",
            "pr done",
            "ci running",
            "ai-review not-needed",
            "human-review running",
            "merge pending",
        ]
        .into_iter()
        .filter(|step| !step.ends_with("not-needed"))
        .collect::<Vec<_>>()
    );
    assert_eq!(got.headline(), "6 of 9 · CI");
}

fn perf(bench: BenchmarkFacts) -> StepFacts {
    StepFacts {
        record: StepRecord {
            receipts: Some(ReceiptFacts {
                entries: 1,
                benchmark: Some(bench),
                ..ReceiptFacts::default()
            }),
            ..StepRecord::default()
        },
        ..StepFacts::default()
    }
}

#[test]
fn a_benchmark_counts_only_when_the_baseline_came_first() {
    use StepState::{Done, Failed, Pending, Running, Skipped};

    let none = BenchmarkFacts::default();
    for (name, bench, want) in [
        ("nothing run", none.clone(), (Pending, Pending)),
        (
            "some before runs",
            BenchmarkFacts {
                started: true,
                ..none.clone()
            },
            (Running, Pending),
        ),
        (
            "baseline only",
            BenchmarkFacts {
                before: true,
                ..none.clone()
            },
            (Done, Pending),
        ),
        (
            "baseline then after",
            BenchmarkFacts {
                before: true,
                after: true,
                baseline_at: Some(5),
                ..none.clone()
            },
            (Done, Done),
        ),
        (
            "both seen at once",
            BenchmarkFacts {
                before: true,
                after: true,
                ..none.clone()
            },
            (Failed, Pending),
        ),
        (
            "waived",
            BenchmarkFacts {
                waived: Some("no runner".to_owned()),
                ..none
            },
            (Skipped, Skipped),
        ),
    ] {
        let got = steps(&ProgressFacts::default(), &perf(bench));
        let state = |key| {
            got.list()
                .iter()
                .find(|step| step.key == key)
                .map(|step| step.state)
        };

        assert_eq!(
            (state(StepKey::Baseline), state(StepKey::Benchmark)),
            (Some(want.0), Some(want.1)),
            "{name}"
        );
    }
}

#[test]
fn a_step_that_stops_applying_stays_listed_with_the_reason() {
    let facts = StepFacts {
        kind: WorkKind::Performance,
        record: StepRecord {
            receipts: Some(ReceiptFacts::default()),
            ship: Some(ShipFacts {
                local_review: false,
                approvals: vec!["comments".to_owned()],
                code: false,
                docs: true,
            }),
            proposed_at: None,
        },
        ..StepFacts::default()
    };
    let got = steps(&ProgressFacts::default(), &facts);

    assert_eq!(got.list().len(), 17);
    for (key, want) in [
        (StepKey::Baseline, "no receipt owes a benchmark"),
        (StepKey::Captures, "no receipt owes one"),
        (StepKey::UserReview, "this repo asks for no local review"),
        (
            StepKey::Proposals,
            "the diff touches nothing that needs approval",
        ),
    ] {
        assert_eq!(reason(&got, key), Some(want), "{key:?}");
    }
}

#[test]
fn owed_captures_publication_and_reviews_follow_their_evidence() {
    let facts = StepFacts {
        record: StepRecord {
            receipts: Some(ReceiptFacts {
                entries: 2,
                captures: 2,
                captured: 1,
                waived: 1,
                published_at: Some(9),
                ..ReceiptFacts::default()
            }),
            proposed_at: Some(9),
            ..StepRecord::default()
        },
        user_review: UserReview::Waiting,
        ..StepFacts::default()
    };
    let got = steps(&ProgressFacts::default(), &facts);

    assert_eq!(
        listed(&got)
            .into_iter()
            .filter(|step| {
                ["captures", "receipts", "user-review", "proposals"]
                    .iter()
                    .any(|key| step.starts_with(key))
            })
            .collect::<Vec<_>>(),
        [
            "captures done",
            "receipts done",
            "user-review running",
            "proposals done",
        ]
    );
}

#[test]
fn a_merged_pr_skips_what_never_ran() {
    let merged = ProgressFacts {
        merged: true,
        ..ProgressFacts::default()
    };
    let got = steps(&merged, &of(WorkKind::Performance));

    for key in [StepKey::Baseline, StepKey::Checks, StepKey::Review] {
        assert_eq!(reason(&got, key), Some("merged without it"), "{key:?}");
    }
    assert_eq!(got.current(), None);
}

#[test]
fn a_merged_pr_keeps_what_was_recorded_and_settles_the_rest() {
    let merged = ProgressFacts {
        merged: true,
        ..ProgressFacts::default()
    };
    let facts = StepFacts {
        record: StepRecord {
            receipts: Some(ReceiptFacts {
                entries: 2,
                captures: 2,
                captured: 1,
                ..ReceiptFacts::default()
            }),
            ..StepRecord::default()
        },
        evidence: Evidence::in_facts(
            &json!({"checks": {"a\tt": {"okAt": 1}}, "review": {"at": 2}}),
        ),
        ..StepFacts::default()
    };
    let got = steps(&merged, &facts);

    assert_eq!(reason(&got, StepKey::Checks), None);
    assert_eq!(reason(&got, StepKey::Review), None);
    assert_eq!(reason(&got, StepKey::Captures), Some("merged without it"));
    assert_eq!(got.done(), got.total());
}

#[test]
fn a_closed_pr_owes_no_merge() {
    let mut closed = open_pr();
    if let Some(pr) = closed.pr.as_mut() {
        pr.status = PrStatus::Closed;
    }
    let got = steps(&closed, &of(WorkKind::Bug));

    for key in [StepKey::Ci, StepKey::HumanReview, StepKey::Merge] {
        assert_eq!(reason(&got, key), Some("the PR was closed"), "{key:?}");
    }
    assert!(listed(&got).contains(&"pr done".to_owned()));

    let abandoned = StepFacts {
        end: Some(EndMark {
            reason: "duplicate".to_owned(),
            follow_ups: 0,
        }),
        ..of(WorkKind::Bug)
    };
    let got = steps(&closed, &abandoned);

    assert_eq!(
        reason(&got, StepKey::Review),
        Some("ended with no PR: duplicate")
    );
}

#[test]
fn the_record_keeps_the_first_baseline_and_the_other_facts() {
    let read = |after| ReceiptFacts {
        entries: 1,
        benchmark: Some(BenchmarkFacts {
            before: true,
            after,
            ..BenchmarkFacts::default()
        }),
        ..ReceiptFacts::default()
    };
    let mut facts = serde_json::json!({"v": 2, "checks": {}});

    StepRecord::update_in(&mut facts, "r", |held| {
        held.with_receipts(read(false), 5, false)
    });
    StepRecord::update_in(&mut facts, "r", |held| {
        held.with_receipts(read(true), 9, true)
    });
    StepRecord::update_in(&mut facts, "r", |held| {
        held.with_receipts(read(true), 12, false)
    });

    assert_eq!(
        facts,
        serde_json::json!({"v": 2, "checks": {}, "steps": {"repos": {"r": {"receipts": {
            "entries": 1, "captures": 0, "captured": 0, "waived": 0, "publishedAt": 9,
            "benchmark": {"started": false, "before": true, "after": true, "baselineAt": 5}
        }}}}})
    );
}

#[test]
fn a_changed_manifest_is_unpublished_and_repos_add_up() {
    let read = |entries| ReceiptFacts {
        entries,
        ..ReceiptFacts::default()
    };
    let mut facts = serde_json::json!({"v": 2});

    StepRecord::update_in(&mut facts, "a", |held| held.with_receipts(read(1), 5, true));
    StepRecord::update_in(&mut facts, "a", |held| {
        held.with_receipts(read(2), 9, false)
    });
    StepRecord::update_in(&mut facts, "b", |held| {
        held.with_receipts(read(0), 9, false)
    });

    assert_eq!(StepRecord::in_facts(&facts).receipts, Some(read(2)));
}

#[test]
fn an_after_run_seen_with_the_first_read_proves_no_baseline() {
    let read = ReceiptFacts {
        benchmark: Some(BenchmarkFacts {
            before: true,
            after: true,
            ..BenchmarkFacts::default()
        }),
        ..ReceiptFacts::default()
    };
    let got = StepRecord::default().with_receipts(read, 5, false);

    assert_eq!(
        got.receipts
            .and_then(|each| each.benchmark)
            .and_then(|each| each.baseline_at),
        None
    );
}

#[test]
fn labels_and_the_title_type_name_the_kind() {
    let more = [KindWords {
        kind: WorkKind::Performance,
        words: vec!["speed".to_owned()],
    }];

    for (labels, title, want) in [
        (&[][..], "perf(gh): read once", WorkKind::Performance),
        (&[][..], "fix!: crash", WorkKind::Bug),
        (&[][..], "spike: warm cache", WorkKind::Spike),
        (&["Bug"][..], "crash on start", WorkKind::Bug),
        (&["bug", "performance"][..], "slow", WorkKind::Performance),
        (&["speed"][..], "slow", WorkKind::Performance),
        (
            &["enhancement"][..],
            "feat(x): a fix for perf",
            WorkKind::Feature,
        ),
    ] {
        assert_eq!(WorkKind::of(labels, title, &more), want, "{title}");
    }
}

#[test]
fn an_unsettled_step_says_what_is_left_of_it() {
    let notes = StepNotes {
        failing_checks: "lint".to_owned(),
        open_findings: 2,
        ..StepNotes::default()
    };
    let facts = StepFacts {
        notes,
        record: StepRecord {
            receipts: Some(ReceiptFacts {
                entries: 2,
                captures: 2,
                captured: 1,
                benchmark: Some(BenchmarkFacts {
                    before: true,
                    ..BenchmarkFacts::default()
                }),
                ..ReceiptFacts::default()
            }),
            ..StepRecord::default()
        },
        ..StepFacts::default()
    };
    let mut progress = open_pr();
    progress.local.checks = [(
        "app\tjust lint".to_owned(),
        CheckOutcome {
            ok_at: None,
            fail_at: Some(2),
        },
    )]
    .into();
    let steps = steps(&progress, &facts);
    let cases = [
        (StepKey::Checks, Some("failing lint")),
        (StepKey::Benchmark, Some("after benchmark still to run")),
        (StepKey::Captures, Some("1 of 2 captured")),
        (StepKey::Ci, None),
    ];

    for (key, want) in cases {
        assert_eq!(reason(&steps, key), want, "{key:?}");
    }
}
