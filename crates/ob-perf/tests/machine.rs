//! The machine view against what `src/perf-usage.ts` drew for the same samples (`tests/golden/machine.json`, recorded from the TypeScript).

use ob_perf::{MachineFrame, MachineView, render_machine};
use pretty_assertions::assert_eq;
use serde::Deserialize;

#[derive(Deserialize)]
struct Golden {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    height: usize,
    width: usize,
    #[serde(rename = "windowLabel")]
    window_label: String,
    message: Option<String>,
    view: Option<MachineView>,
    out: Vec<String>,
}

const NOW: i64 = 1_700_000_000_000;

#[test]
fn every_case_draws_what_the_typescript_drew() {
    let golden: Golden = serde_json::from_str(include_str!("golden/machine.json")).unwrap();

    for case in golden.cases {
        let message = case.message.unwrap_or_default();
        let frame = MachineFrame {
            height: case.height,
            width: case.width,
            window_label: &case.window_label,
            message: &message,
            now: NOW,
            limit_lines: &[],
        };

        assert_eq!(
            render_machine(case.view.as_ref(), &frame),
            case.out,
            "{}",
            case.name
        );
    }
}

#[test]
fn limit_lines_follow_the_summary_after_a_blank_row() {
    let lines = vec!["session x".to_owned(), "        now".to_owned()];
    let frame = MachineFrame {
        height: 8,
        width: 60,
        window_label: "1h",
        message: "",
        now: NOW,
        limit_lines: &lines,
    };
    let rows = render_machine(None, &frame);

    assert_eq!(rows.len(), 7);
    assert!(rows.get(3).is_some_and(|row| row.contains("session x")));
    assert!(rows.get(4).is_some_and(|row| row.contains("now")));
}
