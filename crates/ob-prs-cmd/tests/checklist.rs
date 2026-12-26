//! Recorded traces of keys, states, effects and drawn rows.

use ob_prs_cmd::{
    Checklist, ChecklistStage, Effect, Held, HeldFinding, Severity, open_checklist,
    render_checklist, step_checklist,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn held(count: usize, summary: &str) -> Held {
    let severities = [Severity::ChangeRequested, Severity::Nit, Severity::Future];
    let findings = (0..count)
        .map(|at| HeldFinding {
            id: u64::try_from(at).unwrap_or(0).saturating_add(10),
            severity: severities.get(at % 3).copied().unwrap_or(Severity::Nit),
            persona: "p".to_owned(),
            file: format!("src/file{at}.ts"),
            line: u64::try_from(at).unwrap_or(0).saturating_add(1),
            summary: if at == 2 {
                "a very long summary that will not fit into the narrow box at all, really"
                    .to_owned()
            } else {
                format!("finding {at} \u{1b}[31mred\u{1b}[0m")
            },
            detail: "d".to_owned(),
            suggestion: String::new(),
            keep: at % 2 == 0,
        })
        .collect();

    Held {
        slug: "o/r".to_owned(),
        pr: 42,
        head: "abc".to_owned(),
        at: "2026-12-01T00:00:00Z".to_owned(),
        summary: summary.to_owned(),
        findings,
        extra: Box::default(),
    }
}

fn keeps(held: &Held) -> Value {
    json!(
        held.findings
            .iter()
            .map(|found| found.keep)
            .collect::<Vec<_>>()
    )
}

fn effect_of(effect: Option<&Effect>) -> Value {
    match effect {
        None => Value::Null,
        Some(Effect::Save(saved)) => json!({"kind": "save", "keep": keeps(saved)}),
        Some(Effect::Send {
            event,
            with_comments,
        }) => {
            json!({"kind": "send", "event": event.wire(), "withComments": with_comments})
        }
        Some(Effect::Close) => json!({"kind": "close"}),
    }
}

const fn stage_name(list: &Checklist) -> &'static str {
    match list.stage {
        ChecklistStage::List => "list",
        ChecklistStage::Confirm => "confirm",
    }
}

fn number(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap_or(0)).unwrap_or(0)
}

fn press_all(at: usize, case: &Value, mut list: Checklist) -> Checklist {
    for step in case["trace"].as_array().into_iter().flatten() {
        let key = step["key"].as_str().unwrap_or_default();
        let next = step_checklist(list, key);
        let said = format!("case {at}, key {key}");

        list = next.state;
        assert_eq!(json!(list.selected), step["selected"], "{said}: selected");
        assert_eq!(json!(stage_name(&list)), step["stage"], "{said}: stage");
        assert_eq!(json!(list.event.wire()), step["event"], "{said}: event");
        assert_eq!(keeps(&list.held), step["keep"], "{said}: keep");
        assert_eq!(
            effect_of(next.effect.as_ref()),
            step["effect"],
            "{said}: effect"
        );
    }

    list
}

#[test]
fn steps_and_draws_as_the_typescript_does() {
    let golden: Value =
        serde_json::from_str(include_str!("golden/checklist.json")).expect("golden parses");

    for (at, case) in golden["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .enumerate()
    {
        let count = number(&case["n"]);
        let summary = if count == 1 {
            ""
        } else {
            "the panel's take on this PR"
        };
        let start = open_checklist("ws", held(count, summary), case["approve"] == true);
        let list = press_all(at, case, start);

        for drawn in case["renders"].as_array().expect("renders") {
            let (width, height) = (number(&drawn["width"]), number(&drawn["height"]));

            assert_eq!(
                json!(render_checklist(&list, width, height)),
                drawn["lines"],
                "case {at}: {width}x{height}"
            );
        }
    }
}

#[test]
fn a_saved_review_keeps_the_fields_the_checklist_does_not_read() {
    let file = json!({
        "slug": "o/r", "pr": 1, "head": "a", "at": "b", "summary": "c", "findings": [],
        "does": "d", "checked": [{"check": "e", "result": "f", "ok": true}], "skim": "g"
    });
    let read: Held = serde_json::from_value(file.clone()).expect("held");

    assert_eq!(serde_json::to_value(read).expect("json"), file);
}
