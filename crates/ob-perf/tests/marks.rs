use ob_perf::gui::{Input, perf};
use ob_proto::gui::perf::{Perf, PerfChip, PerfMarks};
use pretty_assertions::assert_eq;
use serde_json::json;

fn built(rows: &serde_json::Value) -> serde_json::Result<Perf> {
    let input: Input = serde_json::from_value(json!({
        "window": "24h",
        "views": {"at": 10_000_000, "windows": {"24h": rows}},
    }))?;

    Ok(perf(input))
}

fn marks(problem: Option<&str>, chips: &[PerfChip]) -> PerfMarks {
    PerfMarks {
        problem: problem.map(str::to_owned),
        chips: chips.to_vec(),
    }
}

#[rstest::rstest]
#[case::fails_often(20, 4, 100, 200, marks(Some("Fails 1 in 5"), &[PerfChip::Failing, PerfChip::Test]))]
#[case::fails_mostly(4, 3, 100, 200, marks(Some("Fails 3 of 4"), &[PerfChip::Failing, PerfChip::Test]))]
#[case::fails_rarely(20, 2, 100, 200, marks(None, &[PerfChip::Test]))]
#[case::spiky(2, 0, 100_000, 400_000, marks(Some("Worst is 8\u{d7} the mean"), &[PerfChip::Spiky, PerfChip::Test]))]
#[case::slow_but_steady(2, 0, 200_000, 150_000, marks(None, &[PerfChip::Test]))]
fn a_command_says_why_it_stands_out(
    #[case] count: i64,
    #[case] failed: i64,
    #[case] ms: i64,
    #[case] worst: i64,
    #[case] want: PerfMarks,
) -> serde_json::Result<()> {
    let found = built(&json!({"commands": [{
        "source": "check", "label": "t", "cls": "test", "count": count,
        "ms": ms, "maxMs": worst, "queuedMs": 0, "failed": failed, "fulls": [], "ctx": 0, "ctxN": 0,
    }]}))?;

    assert_eq!(found.commands[0].marks, want);

    Ok(())
}

#[rstest::rstest]
#[case::once("guard", 1, marks(None, &[PerfChip::Guard]))]
#[case::again("permission", 2, marks(Some("Refused more than once"), &[PerfChip::PermissionCheck]))]
#[case::classifier("classifier", 1, marks(None, &[PerfChip::PermissionCheck]))]
#[case::rejected_by_the_user("user", 1, marks(None, &[]))]
fn a_denial_says_who_refused_it(
    #[case] source: &str,
    #[case] count: i64,
    #[case] want: PerfMarks,
) -> serde_json::Result<()> {
    let found = built(&json!({"denials": [{
        "source": source, "rule": "r", "reason": "why", "count": count,
        "workspaces": [], "tools": [], "commandClasses": [], "firstAt": 0, "lastAt": 0,
    }]}))?;

    assert_eq!(found.denials[0].marks, want);

    Ok(())
}

#[rstest::rstest]
#[case::new(9_000_000, 1, marks(Some("New in the last hour"), &[PerfChip::New, PerfChip::LastHour]))]
#[case::recurring(0, 11, marks(Some("Keeps happening"), &[PerfChip::LastHour]))]
#[case::quiet(0, 2, marks(None, &[PerfChip::LastHour]))]
fn an_error_is_new_or_keeps_happening(
    #[case] first: i64,
    #[case] count: i64,
    #[case] want: PerfMarks,
) -> serde_json::Result<()> {
    let found = built(&json!({"errors": [{
        "component": "c", "message": "m", "count": count, "firstAt": first,
        "lastAt": 9_500_000, "workspaces": [], "fatal": false,
    }]}))?;

    assert_eq!(found.errors[0].marks, want);

    Ok(())
}
