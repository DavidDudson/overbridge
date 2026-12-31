//! Progress bar tests with literal expectations.

#![cfg(test)]

use ob_state::{
    Cell, CheckOutcome, CheckResult, Decision, Layer, LocalFacts, LocalPhase, PhaseRecord,
    PrStatus, Progress, ProgressFacts, ProgressPr, ReviewFacts, Reviewer, ReviewerState, Segment,
    Stage, StageGroup, StepNotes, bar, bar_text, least_advanced, progress_of, raw_cells, segments,
};
use pretty_assertions::assert_eq;

const T0: u64 = 1_700_000_000_000;
const T0_PLUS_1: u64 = 1_700_000_000_001;
const T0_PLUS_2: u64 = 1_700_000_000_002;
const T0_PLUS_5: u64 = 1_700_000_000_005;
const T0_MINUS_1: u64 = 1_699_999_999_999;

fn facts() -> ProgressFacts {
    ProgressFacts::default()
}

/// An open, non-draft PR whose CI is green and no reviewer has run.
fn pr(status: PrStatus) -> ProgressPr {
    ProgressPr {
        status,
        draft: false,
        reviewers: Vec::new(),
        layer: None,
        decision: None,
        human_threads: None,
        behind: None,
        head: None,
        ci_failed_head: None,
        checks_pending: None,
        has_checks: None,
        ci_at: None,
    }
}

fn reviewer(state: ReviewerState, name: &str) -> Reviewer {
    Reviewer {
        name: name.to_owned(),
        state,
        advisory: false,
    }
}

fn copilot(state: ReviewerState) -> Reviewer {
    reviewer(state, "Copilot")
}

fn outcome(ok_at: Option<u64>, fail_at: Option<u64>) -> CheckOutcome {
    CheckOutcome { ok_at, fail_at }
}

fn checks(entries: &[(&str, Option<u64>, Option<u64>)]) -> LocalFacts {
    LocalFacts {
        checks: entries
            .iter()
            .map(|(key, ok_at, fail_at)| ((*key).to_owned(), outcome(*ok_at, *fail_at)))
            .collect(),
        ..LocalFacts::default()
    }
}

fn review(at: u64, findings: u32) -> ReviewFacts {
    ReviewFacts {
        skipped: None,
        at,
        findings,
        fixed: None,
    }
}

fn phase(phase: LocalPhase, at: u64, layer: Option<Layer>) -> PhaseRecord {
    PhaseRecord { phase, layer, at }
}

/// Local facts after one passing check and a clean mob-review: the usual state when a PR opens.
fn shipped() -> LocalFacts {
    LocalFacts {
        review: Some(review(T0, 0)),
        ..checks(&[("test", Some(T0), None)])
    }
}

fn with_pr(local: LocalFacts, pr: ProgressPr) -> ProgressFacts {
    ProgressFacts {
        local,
        pr: Some(pr),
        ..facts()
    }
}

fn with_local(local: LocalFacts) -> ProgressFacts {
    ProgressFacts { local, ..facts() }
}

fn cell_of(facts: &ProgressFacts, stage: Stage) -> Cell {
    progress_of(facts).cell(stage)
}

fn glyphs(progress: &Progress) -> Vec<String> {
    bar(progress)
        .iter()
        .filter(|cell| cell.glyph != "│")
        .map(|cell| format!("{}{}", cell.glyph, cell.color))
        .collect()
}

#[test]
fn nothing_recorded_plan_is_current_and_all_pending() {
    let progress = progress_of(&facts());
    assert_eq!(progress.current, Stage::Plan);
    assert_eq!(progress.cells, vec![Cell::Pending; 16]);
    assert_eq!(progress.text, "plan");
}

#[test]
fn implement_shows_its_stack_layer() {
    let progress = progress_of(&ProgressFacts {
        phase: Some(phase(
            LocalPhase::Implement,
            T0,
            Some(Layer { index: 2, of: 3 }),
        )),
        ..facts()
    });
    assert_eq!(progress.cell(Stage::Plan), Cell::Done);
    assert_eq!(progress.current, Stage::Implement);
    assert_eq!(progress.text, "implement · 2/3");
}

#[test]
fn check_during_implement_leaves_implement_current() {
    let progress = progress_of(&ProgressFacts {
        phase: Some(phase(LocalPhase::Implement, T0, None)),
        local: checks(&[("lint", None, Some(T0))]),
        ..facts()
    });
    assert_eq!(progress.current, Stage::Implement);
    assert_eq!(progress.cell(Stage::CheckFix), Cell::Failed);
}

#[test]
fn failed_check_after_implement_is_the_red_current_fix_cell() {
    let progress = progress_of(&ProgressFacts {
        phase: Some(phase(LocalPhase::MobReview, T0, None)),
        local: checks(&[("lint", None, Some(T0_PLUS_1)), ("test", Some(T0), None)]),
        ..facts()
    });
    assert_eq!(progress.cell(Stage::Check), Cell::Done);
    assert_eq!(progress.cell(Stage::CheckFix), Cell::Failed);
    assert_eq!(progress.current, Stage::CheckFix);
    assert_eq!(progress.text, "check fixes · lint");
}

#[test]
fn check_fix_cell_by_outcome() {
    let table = [
        (
            "passed then failed again",
            Some(T0),
            Some(T0_PLUS_1),
            Cell::Failed,
        ),
        (
            "failed then fixed by a later pass",
            Some(T0_PLUS_1),
            Some(T0),
            Cell::Done,
        ),
        ("never failed", Some(T0), None, Cell::Clean),
        ("failed, never passed", None, Some(T0), Cell::Failed),
    ];
    for (name, ok_at, fail_at, expected) in table {
        assert_eq!(
            cell_of(
                &with_local(checks(&[("lint", ok_at, fail_at)])),
                Stage::CheckFix
            ),
            expected,
            "{name}"
        );
    }
}

#[test]
fn a_later_pass_of_the_same_check_family_covers_a_failure() {
    assert_after_a_later_pass(
        Cell::Done,
        &[
            (
                "a narrower rerun",
                "r\tcargo test -p a -p b",
                "r\tcargo test -p a",
            ),
            (
                "another filter",
                "r\tcargo test -p a",
                "r\tcargo +nightly test some_test",
            ),
            (
                "a spec of the same runner",
                "r\tvitest run --changed origin/main",
                "r\tpnpm exec vitest run a.spec.ts",
            ),
            (
                "a runner with and without run",
                "r\tturbo run lint",
                "r\tturbo lint",
            ),
            (
                "a wrapped recipe",
                "r\tnix develop -c just check",
                "r\tjust check",
            ),
            (
                "the same nx target",
                "r\tnx affected -t lint",
                "r\tnx run app:lint",
            ),
        ],
    );
}

#[test]
fn a_later_pass_of_another_check_leaves_the_failure_red() {
    assert_after_a_later_pass(
        Cell::Failed,
        &[
            (
                "another nx target",
                "r\tnx affected -t lint",
                "r\tnx affected -t test",
            ),
            (
                "another script of one prefix",
                "r\tpnpm test:unit",
                "r\tpnpm build:unit",
            ),
            (
                "fewer nx targets",
                "r\tnx affected -t lint test",
                "r\tnx affected -t lint",
            ),
            (
                "fewer mise tasks",
                "r\tmise run lint ::: test",
                "r\tmise run lint",
            ),
            ("fewer make targets", "r\tmake lint test", "r\tmake lint"),
            (
                "another tool behind a wrapper",
                "r\tmise exec -- cargo test",
                "r\tmise exec -- cargo clippy",
            ),
            (
                "another verb after a cargo flag",
                "r\tcargo --color always test",
                "r\tcargo --color always clippy",
            ),
            (
                "a format check after a lint",
                "r\truff check .",
                "r\truff format --check .",
            ),
            ("another verb", "r\tcargo clippy -p a", "r\tcargo test -p a"),
            ("another recipe", "r\tjust check", "r\tjust gui-test"),
            ("another repo", "r\tcargo test", "s\tcargo test"),
            ("an unknown tool", "r\t./gate.sh a", "r\t./gate.sh b"),
        ],
    );
}

/// Each row: a case, a failed `repo\tcommand` and the one that passed after it.
fn assert_after_a_later_pass(expected: Cell, table: &[(&str, &str, &str)]) {
    for &(name, failed, passed) in table {
        let local = checks(&[(failed, None, Some(T0)), (passed, Some(T0_PLUS_1), None)]);
        assert_eq!(
            cell_of(&with_local(local), Stage::CheckFix),
            expected,
            "{name}"
        );
    }
}

#[test]
fn a_failure_after_the_covering_pass_is_live_again() {
    let local = checks(&[
        ("r\tcargo test -p a", Some(T0), None),
        ("r\tcargo test -p b", None, Some(T0_PLUS_1)),
    ]);

    assert_eq!(cell_of(&with_local(local), Stage::CheckFix), Cell::Failed);
}

#[test]
fn review_fix_clears_once_every_finding_is_fixed_or_skipped() {
    let table = [
        ("all fixed", Some(3), None, Cell::Done),
        ("fixed and skipped", Some(2), Some(1), Cell::Done),
        ("one left", Some(1), Some(1), Cell::Failed),
    ];
    for (name, fixed, skipped, expected) in table {
        let local = LocalFacts {
            review: Some(ReviewFacts {
                fixed,
                skipped,
                ..review(T0, 3)
            }),
            ..LocalFacts::default()
        };
        assert_eq!(
            cell_of(&with_local(local), Stage::ReviewFix),
            expected,
            "{name}"
        );
    }
}

#[test]
fn busy_agent_on_a_failed_current_cell_is_fixing_it() {
    let busy = ProgressFacts {
        busy: true,
        ..with_local(checks(&[("lint", None, Some(T0))]))
    };
    assert_eq!(cell_of(&busy, Stage::CheckFix), Cell::Running);
    let idle = with_local(checks(&[("lint", None, Some(T0))]));
    assert_eq!(cell_of(&idle, Stage::CheckFix), Cell::Failed);
}

#[test]
fn mob_review_running_then_findings_until_marked() {
    let running = ProgressFacts {
        phase: Some(phase(LocalPhase::MobReview, T0, None)),
        ..facts()
    };
    assert_eq!(cell_of(&running, Stage::Review), Cell::Running);

    let found = with_local(LocalFacts {
        review: Some(review(T0, 3)),
        ..LocalFacts::default()
    });
    assert_eq!(cell_of(&found, Stage::ReviewFix), Cell::Failed);
    assert_eq!(progress_of(&found).text, "review fixes · 3 findings");

    let table = [
        (
            "marked after the review",
            LocalFacts {
                review: Some(review(T0, 3)),
                marked_at: Some(T0_PLUS_1),
                ..LocalFacts::default()
            },
            Cell::Done,
        ),
        (
            "no findings",
            LocalFacts {
                review: Some(review(T0, 0)),
                ..LocalFacts::default()
            },
            Cell::Clean,
        ),
        (
            "marked before the review",
            LocalFacts {
                review: Some(review(T0_PLUS_2, 1)),
                marked_at: Some(T0_PLUS_1),
                ..LocalFacts::default()
            },
            Cell::Failed,
        ),
    ];
    for (name, local, expected) in table {
        assert_eq!(
            cell_of(&with_local(local), Stage::ReviewFix),
            expected,
            "{name}"
        );
    }
    assert_eq!(
        progress_of(&with_local(LocalFacts {
            review: Some(review(T0, 1)),
            ..LocalFacts::default()
        }))
        .text,
        "review fixes · 1 finding"
    );
}

#[test]
fn review_from_before_the_current_phase_does_not_count() {
    let stale = ProgressFacts {
        phase: Some(phase(LocalPhase::MobReview, T0_PLUS_5, None)),
        local: LocalFacts {
            review: Some(review(T0, 0)),
            ..LocalFacts::default()
        },
        ..facts()
    };
    assert_eq!(cell_of(&stale, Stage::Review), Cell::Running);
}

#[test]
fn draft_pr_is_the_current_cell() {
    let progress = progress_of(&with_pr(
        shipped(),
        ProgressPr {
            draft: true,
            ..pr(PrStatus::Blocked)
        },
    ));
    assert_eq!(progress.current, Stage::Pr);
    assert_eq!(progress.text, "PR · draft");
}

#[test]
fn ci_running_then_failing() {
    assert_eq!(
        progress_of(&with_pr(shipped(), pr(PrStatus::Pending))).text,
        "CI · running"
    );
    let failing = progress_of(&with_pr(shipped(), pr(PrStatus::Failing)));
    assert_eq!(failing.cell(Stage::Ci), Cell::Done);
    assert_eq!(failing.current, Stage::CiFix);
    assert_eq!(failing.text, "CI fixes · failing");
}

#[test]
fn ai_review_running_then_feedback() {
    let running = ProgressPr {
        reviewers: vec![copilot(ReviewerState::Reviewing)],
        ..pr(PrStatus::Blocked)
    };
    assert_eq!(
        progress_of(&with_pr(shipped(), running)).text,
        "AI review · Copilot"
    );

    let feedback = ProgressPr {
        reviewers: vec![
            reviewer(ReviewerState::Comments, "CodeRabbit"),
            copilot(ReviewerState::Reviewed),
        ],
        ..pr(PrStatus::Blocked)
    };
    let progress = progress_of(&with_pr(shipped(), feedback));
    assert_eq!(progress.current, Stage::AiFix);
    assert_eq!(progress.text, "AI fixes · CodeRabbit");
}

#[test]
fn running_coderabbit_review_is_never_waited_in() {
    let advisory = ProgressPr {
        reviewers: vec![Reviewer {
            advisory: true,
            ..reviewer(ReviewerState::Reviewing, "CodeRabbit")
        }],
        ..pr(PrStatus::Blocked)
    };
    assert_eq!(
        cell_of(&with_pr(shipped(), advisory), Stage::AiReview),
        Cell::Done
    );
}

#[test]
fn no_ai_reviewer_makes_both_ai_cells_not_apply() {
    let silent = ProgressPr {
        reviewers: vec![copilot(ReviewerState::None)],
        ..pr(PrStatus::Mergeable)
    };
    let progress = progress_of(&with_pr(shipped(), silent));
    assert_eq!(progress.cell(Stage::AiReview), Cell::NotApplicable);
    assert_eq!(progress.cell(Stage::AiFix), Cell::NotApplicable);
}

#[test]
fn conflict_fails_sync_main_and_leaves_ci_unknown() {
    let progress = progress_of(&with_pr(shipped(), pr(PrStatus::Conflict)));
    assert_eq!(progress.cell(Stage::Ci), Cell::Skipped);
    assert_eq!(progress.current, Stage::SyncMain);
    assert_eq!(progress.text, "sync main · conflicts");
}

#[test]
fn mergeable_has_every_cell_up_to_it_settled_and_a_cyan_bar() {
    let ready = ProgressPr {
        reviewers: vec![copilot(ReviewerState::Reviewed)],
        layer: Some(Layer { index: 1, of: 2 }),
        ..pr(PrStatus::Mergeable)
    };
    let progress = progress_of(&with_pr(shipped(), ready));
    assert!(progress.mergeable);
    assert_eq!(progress.text, "mergeable (stack 1/2)");
    assert_eq!(
        progress.cells,
        vec![
            Cell::Done,
            Cell::Done,
            Cell::Done,
            Cell::Clean,
            Cell::Done,
            Cell::Clean,
            Cell::Done,
            Cell::Done,
            Cell::Clean,
            Cell::Done,
            Cell::Clean,
            Cell::Done,
            Cell::Clean,
            Cell::Done,
            Cell::Done,
            Cell::Pending,
        ]
    );
    assert_eq!(
        glyphs(&progress),
        [
            "■cyan", "■cyan", "■cyan", "▪cyan", "■cyan", "▪cyan", "■cyan", "■cyan", "▪cyan",
            "■cyan", "▪cyan", "■cyan", "▪cyan", "■cyan", "■cyan", "□grey"
        ]
    );
}

#[test]
fn pr_opened_without_local_checks_skips_them() {
    let progress = progress_of(&ProgressFacts {
        pr: Some(pr(PrStatus::Pending)),
        ..facts()
    });
    assert_eq!(progress.cell(Stage::Check), Cell::Skipped);
    assert_eq!(progress.current, Stage::Ci);
}

#[test]
fn merged_settles_every_cell_and_turns_the_bar_purple() {
    let local = LocalFacts {
        review: Some(review(T0, 2)),
        ..checks(&[("lint", None, Some(T0))])
    };
    let progress = progress_of(&ProgressFacts {
        merged: true,
        local,
        ..facts()
    });
    assert_eq!(progress.current, Stage::Merged);
    assert_eq!(progress.text, "merged");
    assert_eq!(
        progress
            .cells
            .iter()
            .filter(|cell| **cell == Cell::Done)
            .count(),
        13
    );
    assert_eq!(
        progress
            .cells
            .iter()
            .filter(|cell| **cell == Cell::Clean)
            .count(),
        3
    );
    assert_eq!(
        glyphs(&progress)
            .iter()
            .filter(|look| look.ends_with("purple"))
            .count(),
        16
    );
}

#[test]
fn closed_pr_says_so() {
    assert_eq!(
        progress_of(&ProgressFacts {
            pr: Some(pr(PrStatus::Closed)),
            ..facts()
        })
        .text,
        "closed PR"
    );
}

#[test]
fn ci_fix_cell_follows_the_failed_head() {
    let table = [
        (
            "failed on an earlier head, new head building",
            ProgressPr {
                head: Some("b".into()),
                ci_failed_head: Some("a".into()),
                ..pr(PrStatus::Pending)
            },
            Cell::Running,
        ),
        (
            "failed on an earlier head, green now",
            ProgressPr {
                head: Some("b".into()),
                ci_failed_head: Some("a".into()),
                ..pr(PrStatus::Blocked)
            },
            Cell::Done,
        ),
        ("never failed", pr(PrStatus::Blocked), Cell::Clean),
    ];
    for (name, pull, expected) in table {
        assert_eq!(
            cell_of(&with_pr(shipped(), pull), Stage::CiFix),
            expected,
            "{name}"
        );
    }
    let same = ProgressPr {
        head: Some("a".into()),
        ci_failed_head: Some("a".into()),
        ..pr(PrStatus::Pending)
    };
    assert_eq!(
        raw_cells(&with_pr(shipped(), same)).get(8),
        Some(&Cell::Pending)
    );
}

#[test]
fn green_checks_on_a_pr_waiting_for_review_finish_ci() {
    let waiting = ProgressPr {
        checks_pending: Some(false),
        decision: Some(Decision::ReviewRequired),
        ..pr(PrStatus::Pending)
    };
    let progress = progress_of(&with_pr(shipped(), waiting));
    assert_eq!(progress.cell(Stage::Ci), Cell::Done);
    assert_eq!(progress.current, Stage::HumanReview);
    let running = ProgressPr {
        checks_pending: Some(true),
        ..pr(PrStatus::Pending)
    };
    assert_eq!(progress_of(&with_pr(shipped(), running)).current, Stage::Ci);
}

#[test]
fn green_ci_after_a_local_failure_clears_it_earlier_green_does_not() {
    let local = LocalFacts {
        review: Some(review(T0, 0)),
        ..checks(&[("lint", None, Some(T0)), ("test", Some(T0), None)])
    };
    assert_eq!(
        cell_of(&with_local(local.clone()), Stage::CheckFix),
        Cell::Failed
    );
    let table = [
        (
            "ci after the failure",
            ProgressPr {
                ci_at: Some(T0_PLUS_1),
                ..pr(PrStatus::Blocked)
            },
            Cell::Done,
        ),
        (
            "ci before the failure",
            ProgressPr {
                ci_at: Some(T0_MINUS_1),
                ..pr(PrStatus::Blocked)
            },
            Cell::Failed,
        ),
        ("ci time unknown", pr(PrStatus::Blocked), Cell::Failed),
        (
            "ci failing",
            ProgressPr {
                ci_at: Some(T0_PLUS_1),
                ..pr(PrStatus::Failing)
            },
            Cell::Failed,
        ),
    ];
    for (name, pull, expected) in table {
        assert_eq!(
            cell_of(&with_pr(local.clone(), pull), Stage::CheckFix),
            expected,
            "{name}"
        );
    }
}

#[test]
fn no_checks_after_a_ci_failure_wait_for_the_new_head() {
    let pull = ProgressPr {
        checks_pending: Some(false),
        has_checks: Some(false),
        head: Some("b".into()),
        ci_failed_head: Some("a".into()),
        ..pr(PrStatus::Blocked)
    };
    let cells = raw_cells(&with_pr(shipped(), pull));
    assert_eq!(
        (cells.get(7), cells.get(8)),
        (Some(&Cell::Pending), Some(&Cell::Running))
    );
}

#[test]
fn required_review_with_human_threads_puts_the_fixes_first() {
    let pull = ProgressPr {
        decision: Some(Decision::ReviewRequired),
        human_threads: Some(1),
        ..pr(PrStatus::Blocked)
    };
    assert_eq!(
        progress_of(&with_pr(shipped(), pull)).current,
        Stage::HumanFix
    );
}

#[test]
fn mergeable_is_less_advanced_than_merged() {
    let merged = progress_of(&ProgressFacts {
        merged: true,
        ..facts()
    });
    let ready = progress_of(&with_pr(
        shipped(),
        ProgressPr {
            decision: Some(Decision::Approved),
            ..pr(PrStatus::Mergeable)
        },
    ));
    assert!(ready.mergeable);
    let list = [merged, ready.clone()];
    assert_eq!(least_advanced(&list), Some(&ready));
}

#[test]
fn least_advanced_sorts_closed_last_and_keeps_the_first_tie() {
    let closed = progress_of(&ProgressFacts {
        pr: Some(pr(PrStatus::Closed)),
        ..facts()
    });
    let failing = progress_of(&with_pr(shipped(), pr(PrStatus::Failing)));
    let twin = progress_of(&with_pr(
        shipped(),
        ProgressPr {
            layer: Some(Layer { index: 2, of: 2 }),
            ..pr(PrStatus::Failing)
        },
    ));
    let list = [closed, failing.clone(), twin];
    assert_eq!(least_advanced(&list), Some(&failing));
    assert_eq!(least_advanced(&[]), None);
}

#[test]
fn mergeable_pr_with_open_review_findings_is_not_mergeable_and_stays_red() {
    let local = LocalFacts {
        review: Some(review(T0, 2)),
        ..shipped()
    };
    let progress = progress_of(&with_pr(
        local,
        ProgressPr {
            decision: Some(Decision::Approved),
            ..pr(PrStatus::Mergeable)
        },
    ));
    assert!(!progress.mergeable);
    assert_eq!(progress.current, Stage::ReviewFix);
    assert_eq!(
        bar(&progress)
            .iter()
            .filter(|cell| cell.color == "red")
            .count(),
        1
    );
}

#[test]
fn pr_with_no_checks_has_no_ci_cells_and_leaves_a_local_failure_failing() {
    let local = LocalFacts {
        review: Some(review(T0, 0)),
        ..checks(&[("repo\teslint .", None, Some(T0))])
    };
    let pull = ProgressPr {
        checks_pending: Some(false),
        has_checks: Some(false),
        ..pr(PrStatus::Blocked)
    };
    let progress = progress_of(&with_pr(local, pull));
    assert_eq!(
        [progress.cell(Stage::Ci), progress.cell(Stage::CiFix)],
        [Cell::NotApplicable, Cell::NotApplicable]
    );
    assert_eq!(progress.cell(Stage::CheckFix), Cell::Failed);
}

#[test]
fn failing_commands_are_named_by_their_tool_once_each() {
    let table = [
        (
            checks(&[
                ("just test a", None, Some(T0)),
                ("just test b", None, Some(T0)),
                ("just build", Some(T0), None),
            ]),
            "check fixes · test",
        ),
        (
            checks(&[
                ("app\tbun run lint", None, Some(T0)),
                ("app\tcargo clippy --all", None, Some(T0)),
            ]),
            "check fixes · lint, cargo clippy",
        ),
        (
            checks(&[("API_TOKEN=x nx --cwd web test", None, Some(T0))]),
            "check fixes · test",
        ),
    ];
    for (local, expected) in table {
        assert_eq!(progress_of(&with_local(local)).text, expected);
    }
}

#[test]
fn human_cells_by_decision() {
    let table = [
        (
            "no decision read, open threads",
            None,
            Some(1),
            PrStatus::Blocked,
            Cell::Skipped,
            Cell::Failed,
        ),
        (
            "no decision read, mergeable",
            None,
            None,
            PrStatus::Mergeable,
            Cell::Done,
            Cell::Clean,
        ),
        (
            "review required",
            Some(Decision::ReviewRequired),
            None,
            PrStatus::Blocked,
            Cell::Running,
            Cell::Skipped,
        ),
        (
            "changes requested with threads",
            Some(Decision::ChangesRequested),
            Some(2),
            PrStatus::Blocked,
            Cell::Done,
            Cell::Failed,
        ),
        (
            "no review required",
            Some(Decision::None),
            None,
            PrStatus::Mergeable,
            Cell::NotApplicable,
            Cell::NotApplicable,
        ),
        (
            "approved",
            Some(Decision::Approved),
            None,
            PrStatus::Mergeable,
            Cell::Done,
            Cell::Clean,
        ),
    ];
    for (name, decision, threads, status, review_cell, fix_cell) in table {
        let progress = progress_of(&with_pr(
            shipped(),
            ProgressPr {
                decision,
                human_threads: threads,
                ..pr(status)
            },
        ));
        assert_eq!(
            [
                progress.cell(Stage::HumanReview),
                progress.cell(Stage::HumanFix)
            ],
            [review_cell, fix_cell],
            "{name}"
        );
    }
}

#[test]
fn human_texts() {
    let waiting = progress_of(&with_pr(
        shipped(),
        ProgressPr {
            decision: Some(Decision::ReviewRequired),
            ..pr(PrStatus::Blocked)
        },
    ));
    assert_eq!(waiting.current, Stage::HumanReview);
    assert_eq!(waiting.text, "human review · waiting");
    let changes = progress_of(&with_pr(
        shipped(),
        ProgressPr {
            decision: Some(Decision::ChangesRequested),
            human_threads: Some(2),
            ..pr(PrStatus::Blocked)
        },
    ));
    assert_eq!(changes.current, Stage::HumanFix);
    assert_eq!(
        changes.text,
        "human fixes · changes requested, 2 unresolved"
    );
}

#[test]
fn behind_its_base_fails_sync_main() {
    let progress = progress_of(&with_pr(
        shipped(),
        ProgressPr {
            decision: Some(Decision::Approved),
            behind: Some(true),
            ..pr(PrStatus::Blocked)
        },
    ));
    assert_eq!(progress.current, Stage::SyncMain);
    assert_eq!(progress.text, "sync main · behind main");
}

#[test]
fn bar_has_sixteen_cells_in_four_groups() {
    assert_eq!(
        bar_text(&bar(&progress_of(&facts()))),
        "□□□□□□│□□□│□□□□│□□□"
    );
}

#[test]
fn the_graphical_bar_folds_each_fix_into_its_gate() {
    // sixteen cells by first letter, then the eleven segments
    let cases = [
        ("................", "..........."),
        ("ddrp............", "ddr........"),
        ("dddfdf..........", "ddff......."),
        ("ddcfdc.dr.......", "ddfd.r....."),
        ("sn..............", "..........."),
        ("ddcccc?ddddddd..", "dddd.dddd.."),
        ("dddddddddddddddd", "mmmmmmmmmmm"),
        ("...............d", "mmmmmmmmmmm"),
    ];
    for (cells, want) in cases {
        let names: Vec<String> = cells.chars().map(cell_name).collect();
        let drawn: String = segments(&names)
            .into_iter()
            .map(|(_, segment)| match segment {
                Segment::NotReached => '.',
                Segment::Done => 'd',
                Segment::Running => 'r',
                Segment::Failed => 'f',
                Segment::Merged => 'm',
            })
            .collect();

        assert_eq!(drawn, want, "{cells}");
    }
}

fn cell_name(letter: char) -> String {
    match letter {
        'd' => "done",
        'c' => "clean",
        'r' => "running",
        'f' => "failed",
        'p' => "pending",
        's' => "skipped",
        'n' => "n/a",
        _ => "from-a-newer-server",
    }
    .to_owned()
}

#[test]
fn the_graphical_bar_groups_its_segments() {
    let groups: Vec<StageGroup> = segments(&[]).into_iter().map(|(group, _)| group).collect();

    assert_eq!(
        groups,
        [
            [StageGroup::Local; 4].as_slice(),
            [StageGroup::Remote; 2].as_slice(),
            [StageGroup::People; 2].as_slice(),
            [StageGroup::Land; 3].as_slice(),
        ]
        .concat()
    );
}

#[test]
fn a_refusal_is_listed_until_a_later_pass_of_its_family_in_its_repo() {
    let refused = |checks: LocalFacts| LocalFacts {
        refused: [("app\tnx run-many -t lint".to_owned(), T0)].into(),
        ..checks
    };
    let narrower = "app\tnx run-many -t lint -p web";
    let cases = [
        ("alone", checks(&[]), true),
        (
            "earlier pass",
            checks(&[(narrower, Some(T0_MINUS_1), None)]),
            true,
        ),
        (
            "later failure",
            checks(&[(narrower, None, Some(T0_PLUS_1))]),
            true,
        ),
        (
            "another repo",
            checks(&[("web\tnx run-many -t lint -p web", Some(T0_PLUS_1), None)]),
            true,
        ),
        (
            "another family",
            checks(&[("app\tnx test web", Some(T0_PLUS_1), None)]),
            true,
        ),
        (
            "later pass",
            checks(&[(narrower, Some(T0_PLUS_1), None)]),
            false,
        ),
    ];
    for (name, local, listed) in cases {
        let notes = StepNotes::of(&refused(local));
        let found = notes
            .checks
            .iter()
            .any(|check| check.result == CheckResult::Refused);
        assert_eq!(found, listed, "{name}");
    }
    assert_eq!(
        cell_of(&with_local(refused(checks(&[]))), Stage::Check),
        Cell::Pending
    );
}

#[test]
fn each_cell_state_has_its_glyph_and_colour() {
    let local = LocalFacts {
        review: Some(review(T0, 2)),
        ..checks(&[("lint", Some(T0), None)])
    };
    let looks = glyphs(&progress_of(&with_local(local)));
    assert_eq!(
        looks.get(..6),
        Some(&["■green", "■green", "■green", "▪green", "■green", "■red"].map(String::from)[..])
    );
}

#[test]
fn stages_know_their_group_label_and_section() {
    let table = [
        (Stage::Plan, StageGroup::Local, "plan", ("plan", "design")),
        (
            Stage::Review,
            StageGroup::Local,
            "mob review",
            ("review", "panel"),
        ),
        (Stage::CiFix, StageGroup::Remote, "CI fixes", ("ci", "fix")),
        (Stage::AiFix, StageGroup::People, "AI fixes", ("ai", "fix")),
        (
            Stage::Mergeable,
            StageGroup::Land,
            "mergeable",
            ("land", "ready"),
        ),
    ];
    for (stage, group, label, section) in table {
        assert_eq!(
            (stage.group(), stage.label(), stage.section_step()),
            (group, label, section)
        );
    }
    assert_eq!(Stage::ALL.len(), 16);
}

#[test]
fn progress_travels_as_json() {
    let progress = progress_of(&with_pr(shipped(), pr(PrStatus::Failing)));
    let json = serde_json::to_value(&progress).expect("serialises");
    assert_eq!(json["current"], "ci-fix");
    assert_eq!(json["cells"][4], "done");
    assert_eq!(json["text"], "CI fixes · failing");
    let back: Progress = serde_json::from_value(json).expect("deserialises");
    assert_eq!(back, progress);
    let parsed: ProgressFacts = serde_json::from_str(r#"{"local":{"checks":{"lint":{"failAt":5}}},"pr":{"status":"blocked","draft":false,"decision":"REVIEW_REQUIRED"},"busy":true}"#).expect("parses");
    assert_eq!(
        parsed.pr.and_then(|pull| pull.decision),
        Some(Decision::ReviewRequired)
    );
}
