//! The model and the classifier against what the TypeScript `src/change-proposal*.ts` produced for the same inputs.

use ob_propose::{
    Batch, Decision, NewProposal, Status, add, classify, decide, parse_patch, result_of, revise,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const CLASSIFY: &str = include_str!("golden/classify.json");
const MODEL: &str = include_str!("golden/model.json");

fn cases(raw: &str) -> Vec<Value> {
    serde_json::from_str(raw).unwrap_or_default()
}

fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

#[test]
fn kinds_and_patches_equal_typescript() {
    let all = cases(CLASSIFY);

    assert_eq!(all.len(), 26);

    for case in &all {
        let (file, diff) = (str_of(case, "file"), str_of(case, "diff"));
        let name = str_of(case, "name");
        let want = case.get("parsed").cloned().unwrap_or_default();
        let got = match parse_patch(diff) {
            Ok(parsed) => json!({"ok": true, "value": parsed}),
            Err(error) => json!({"ok": false, "error": error.to_string()}),
        };

        assert_eq!(
            classify(file, diff).word(),
            str_of(case, "kind"),
            "kind of {name}"
        );
        assert_eq!(got, want, "patch of {name}");
    }
}

fn new_proposal(value: &Value) -> NewProposal {
    NewProposal {
        dir: str_of(value, "dir").to_owned(),
        file: str_of(value, "file").to_owned(),
        kind: ob_propose::Kind::parse_word(str_of(value, "kind"))
            .unwrap_or(ob_propose::Kind::Other),
        why: str_of(value, "why").to_owned(),
        diff: str_of(value, "diff").to_owned(),
        applied: value.get("applied").and_then(Value::as_bool) == Some(true),
    }
}

fn decision(value: &Value) -> Decision {
    let status = Status::parse_word(str_of(value, "status")).unwrap_or(Status::Pending);
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);

    Decision {
        status,
        note: text("note"),
        error: text("error"),
        applied: value.get("applied").and_then(Value::as_bool),
        reported: value.get("reported").and_then(Value::as_bool),
    }
}

fn step(batch: &Batch, op: &Value) -> Batch {
    if let Some(items) = op.get("add").and_then(Value::as_array) {
        return add(batch, items.iter().map(new_proposal).collect()).0;
    }

    if let Some(args) = op.get("decide") {
        let parts = args.as_array().cloned().unwrap_or_default();

        return decide(
            batch,
            parts.first().and_then(Value::as_u64).unwrap_or_default(),
            &decision(parts.get(1).unwrap_or(&Value::Null)),
        )
        .unwrap_or_else(|_| batch.clone());
    }

    if let Some(args) = op.get("revise") {
        let parts = args.as_array().cloned().unwrap_or_default();

        return revise(
            batch,
            parts.first().and_then(Value::as_u64).unwrap_or_default(),
            parts.get(1).and_then(Value::as_str).unwrap_or_default(),
            parts.get(2).and_then(Value::as_str),
        )
        .unwrap_or_else(|_| batch.clone());
    }

    if let Some(pids) = op.get("pids").and_then(Value::as_array) {
        let pid = |index: usize| {
            pids.get(index)
                .and_then(Value::as_u64)
                .and_then(|number| u32::try_from(number).ok())
        };

        return Batch {
            waiter: pid(0),
            ui: pid(1),
            ..batch.clone()
        };
    }

    let mut next = batch.clone();

    next.mark_reported();

    next
}

#[test]
fn transitions_and_results_equal_typescript() {
    let golden: Value = serde_json::from_str(MODEL).expect("golden parses");
    let steps = golden
        .get("steps")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut batch = Batch::empty();

    assert_eq!(steps.len(), 10);

    for case in &steps {
        let name = str_of(case, "name");

        batch = step(&batch, case.get("op").unwrap_or(&Value::Null));

        assert_eq!(
            serde_json::to_value(&batch).expect("batch"),
            case.get("batch").cloned().unwrap_or_default(),
            "batch after {name}"
        );
        assert_eq!(
            serde_json::to_value(result_of(&batch)).expect("result"),
            case.get("result").cloned().unwrap_or_default(),
            "result after {name}"
        );
    }
}

#[test]
fn refusals_use_typescript_words() {
    let item = |file: &str| NewProposal {
        dir: "/r".to_owned(),
        file: file.to_owned(),
        kind: ob_propose::Kind::Docs,
        why: "w".to_owned(),
        diff: "d".to_owned(),
        applied: false,
    };
    let denied = Decision {
        status: Status::Denied,
        note: None,
        error: None,
        applied: None,
        reported: None,
    };
    let (batch, _) = add(&Batch::empty(), vec![item("a.md")]);
    let gone = decide(&batch, 1, &denied).expect("decide");

    assert_eq!(
        revise(&batch, 9, "x", None)
            .expect_err("no proposal")
            .to_string(),
        "no proposal 9 (have 1)"
    );
    assert_eq!(
        decide(&batch, 9, &denied)
            .expect_err("no proposal")
            .to_string(),
        "no proposal 9 (have 1)"
    );
    let approved = Decision {
        status: Status::Approved,
        applied: Some(true),
        ..denied
    };
    let twice = decide(&gone, 1, &approved).expect("second decision is a no-op");

    assert_eq!(
        (twice.proposals[0].status, twice.proposals[0].applied),
        (Status::Denied, false)
    );
    assert_eq!(
        revise(&gone, 1, "x", None)
            .expect_err("decided")
            .to_string(),
        "proposal 1 is denied: only a pending or changed proposal can be revised"
    );
}
