use std::collections::BTreeMap;

use ob_state::{
    CheckKind, CheckOutcome, LocalFacts, PrStatus, ProblemPr, ProgressFacts, ProgressPr,
    ReviewFacts, check_kind, problem_count,
};

#[test]
fn a_command_has_the_kind_of_what_it_runs() {
    use CheckKind::{Build, Format, Lint, Other, Test, Types};

    for (command, kind) in [
        ("cargo test -p ob-state", Test),
        ("cargo nextest run", Test),
        ("cargo clippy -p ob -- -D warnings", Lint),
        ("cargo check", Types),
        ("cargo fmt --check", Format),
        ("cargo build --release", Build),
        ("nx affected -t lint --base=origin/main", Lint),
        ("nx run app:typecheck", Types),
        ("pnpm run test:unit", Test),
        ("npm run type-check", Types),
        ("vitest run a.spec.ts", Test),
        ("tsc --noEmit", Types),
        ("eslint .", Lint),
        ("prettier --check .", Format),
        ("ruff check .", Lint),
        ("ruff format .", Format),
        ("python -m pytest", Test),
        ("nix develop --command just rs-test", Test),
        ("just check", Other),
        ("just lint test", Other),
        ("echo test", Other),
        ("", Other),
    ] {
        assert_eq!(check_kind(command), kind, "{command}");
    }
}

const fn pr(status: PrStatus, failing: u32, humans: u32, bots: u32) -> ProblemPr {
    ProblemPr {
        repo: String::new(),
        conflicting: false,
        pr: ProgressPr {
            status,
            draft: false,
            reviewers: Vec::new(),
            layer: None,
            decision: None,
            human_threads: Some(humans),
            behind: None,
            head: None,
            ci_failed_head: None,
            checks_pending: None,
            has_checks: None,
            ci_at: None,
        },
        failing,
        bot_threads: bots,
    }
}

fn in_repo(repo: &str, pr: ProblemPr) -> ProblemPr {
    ProblemPr {
        repo: repo.to_owned(),
        ..pr
    }
}

/// Two local checks failing and a review with 5 findings, 1 fixed and 1 skipped.
fn local() -> ProgressFacts {
    let failed = CheckOutcome {
        ok_at: None,
        fail_at: Some(10),
    };
    ProgressFacts {
        phase: None,
        local: LocalFacts {
            checks: BTreeMap::from([
                ("app\tvitest".to_owned(), failed),
                ("app\ttsc".to_owned(), failed),
            ]),
            refused: BTreeMap::new(),
            review: Some(ReviewFacts {
                at: 20,
                findings: 5,
                fixed: Some(1),
                skipped: Some(1),
            }),
            marked_at: None,
        },
        pr: None,
        merged: false,
        busy: false,
    }
}

#[test]
fn problems_are_failing_checks_findings_threads_and_conflicts() {
    for (name, prs, want) in [
        ("local work", vec![], 5),
        (
            "CI names stand in for local checks",
            vec![in_repo("app", pr(PrStatus::Failing, 1, 2, 3))],
            9,
        ),
        (
            "another repo's CI leaves local checks standing",
            vec![in_repo("lib", pr(PrStatus::Failing, 1, 0, 0))],
            6,
        ),
        (
            "local checks count under a quiet PR",
            vec![pr(PrStatus::Pending, 0, 0, 0)],
            5,
        ),
        (
            "a conflict is one",
            vec![pr(PrStatus::Conflict, 0, 0, 0)],
            6,
        ),
        (
            "a failing PR that conflicts counts both",
            vec![in_repo(
                "app",
                ProblemPr {
                    conflicting: true,
                    ..pr(PrStatus::Failing, 1, 0, 0)
                },
            )],
            5,
        ),
        (
            "a closed PR counts nothing",
            vec![pr(PrStatus::Closed, 4, 4, 4)],
            5,
        ),
    ] {
        assert_eq!(problem_count(&local(), &prs), want, "{name}");
    }
    let merged = ProgressFacts {
        merged: true,
        ..local()
    };
    assert_eq!(problem_count(&merged, &[]), 0);
}
