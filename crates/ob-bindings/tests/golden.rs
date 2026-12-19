//! The bindings against what the TypeScript produced for the same input (recorded from `src/bindings.ts`,
//! `binding-controller.ts` and `prompt.ts`).

use ob_bindings::{
    BindingPane, BindingTarget, ClaimedBranch, Controller, KeyBinding, Prompt, PromptStep, Step,
    binding_env, binding_legend, branch_names_item, pane_bindings, prompt_chunk, run_outcome,
    send_target_of, send_text_of, workspace_for_item,
};
use ob_pane::Input;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const GOLDEN: &str = include_str!("golden/model.json");

fn golden() -> Value {
    serde_json::from_str(GOLDEN).unwrap_or_default()
}

fn field<'a>(value: &'a Value, name: &str) -> &'a Value {
    value.get(name).unwrap_or(&Value::Null)
}

fn list(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn keys_of(value: &Value) -> Vec<Input> {
    list(value)
        .iter()
        .map(|key| Input::Key(text(key)))
        .collect()
}

fn bindings() -> Vec<KeyBinding> {
    pane_bindings(Some(field(&golden(), "block")), BindingPane::Tickets)
}

fn step_json(step: &Step) -> Value {
    match step {
        Step::Pass => json!({ "kind": "pass" }),
        Step::Note { message, error } => {
            json!({ "kind": "note", "message": message, "error": error })
        }
        Step::Prompt => json!({ "kind": "prompt" }),
        Step::Start { binding, .. } => json!({ "kind": "started", "label": binding.label }),
    }
}

#[test]
fn a_pane_takes_the_bindings_it_does_not_use() {
    let got = bindings();

    assert_eq!(
        got.iter()
            .map(|binding| binding.key.as_str())
            .collect::<Vec<_>>(),
        ["N", "T", "J", "!"]
    );
    assert_eq!(binding_legend(&got), text(field(&golden(), "legend")));
}

#[test]
fn keys_and_prompts_step_as_they_did() {
    let gold = golden();
    let all = bindings();
    let mut controller = Controller::new(BindingPane::Tickets, "ticket");
    let mut started: Vec<Value> = Vec::new();

    for case in list(field(&gold, "steps")) {
        let arg = field(&case, "arg");
        let step = match text(field(&case, "do")).as_str() {
            "press" => controller.press(&text(field(arg, "k")), field(arg, "id").as_str(), || {
                (all.clone(), None)
            }),
            "feed" => {
                let only_first = list(arg) == [json!("x"), json!("enter")];

                controller.feed(&keys_of(arg), &all, |id| {
                    id == "r1" || (id == "r2" && !only_first)
                })
            }
            _ => {
                controller.finish();
                Step::Pass
            }
        };

        if let Step::Start { binding, input, .. } = &step {
            started.push(json!({ "run": binding.key, "input": input }));
        }

        assert_eq!(step_json(&step), *field(&case, "step"), "{case}");
        assert_eq!(
            controller.prompt_text().map_or(Value::Null, Value::from),
            *field(&case, "prompt"),
            "{case}"
        );
        assert_eq!(
            controller.running(),
            field(&case, "busy").as_bool().unwrap_or_default(),
            "{case}"
        );
    }

    let want: Vec<Value> = list(field(&gold, "log"))
        .iter()
        .map(|run| json!({ "run": field(run, "run"), "input": field(run, "input") }))
        .collect();

    assert_eq!(started, want);
}

#[test]
fn pasted_lines_join_as_they_did() {
    let base = Prompt {
        label: "l".to_owned(),
        ..Prompt::default()
    };

    for case in list(field(&golden(), "chunks")) {
        let got = match prompt_chunk(&base, &keys_of(field(&case, "ks"))) {
            PromptStep::Edit(prompt) => json!({ "kind": "edit", "text": prompt.text }),
            PromptStep::Cancel => json!({ "kind": "cancel" }),
            PromptStep::Submit(prompt) => json!({ "kind": "submit", "text": prompt.text }),
        };
        let out = field(&case, "out");
        let want =
            json!({ "kind": field(out, "kind"), "text": field(field(out, "prompt"), "text") });
        let want = if text(field(out, "kind")) == "cancel" {
            json!({ "kind": "cancel" })
        } else {
            want
        };

        assert_eq!(got, want, "{case}");
    }
}

#[test]
fn outcomes_and_texts_match() {
    let gold = golden();

    for (at, (code, stderr)) in [
        (0, ""),
        (124, ""),
        (1, "\n  first line  \nsecond"),
        (2, ""),
        (1, "   \n\n"),
    ]
    .into_iter()
    .enumerate()
    {
        let got = run_outcome("lbl", code, stderr);
        let want = list(field(&gold, "outcomes"))
            .get(at)
            .cloned()
            .unwrap_or_default();

        assert_eq!(json!({ "ok": got.ok, "message": got.message }), want);
    }

    let target = BindingTarget {
        name: Some("ws".to_owned()),
        item: Some("ENG-1".to_owned()),
        item_url: Some("u".to_owned()),
        repo: Some("r".to_owned()),
        pr: Some(12),
        pr_url: Some("pu".to_owned()),
    };
    let env_of = |target: &BindingTarget, input: Option<&str>| -> Value {
        Value::Object(
            binding_env(target, input)
                .into_iter()
                .map(|(name, value)| (name.to_owned(), json!(value)))
                .collect(),
        )
    };
    let cases = [
        env_of(&target, Some("typed")),
        env_of(
            &BindingTarget {
                item: Some("5".to_owned()),
                ..BindingTarget::default()
            },
            None,
        ),
        env_of(
            &BindingTarget {
                name: Some(String::new()),
                repo: Some("r".to_owned()),
                ..BindingTarget::default()
            },
            Some(""),
        ),
        env_of(&BindingTarget::default(), None),
    ];

    assert_eq!(cases.to_vec(), list(field(&gold, "envs")));

    let sent = |send: Option<&str>, input: Option<&str>| {
        let bare = KeyBinding {
            key: "k".to_owned(),
            label: "l".to_owned(),
            run: None,
            send: send.map(str::to_owned),
            prompt: None,
            to: None,
        };
        let routed = KeyBinding {
            to: Some("@root".to_owned()),
            ..bare.clone()
        };

        json!({ "text": send_text_of(&bare, input), "to": send_target_of(&routed, &target), "to2": send_target_of(&bare, &BindingTarget::default()) })
            .as_object()
            .map_or(Value::Null, |fields| {
                Value::Object(fields.iter().filter(|(_, value)| !value.is_null()).map(|(name, value)| (name.clone(), value.clone())).collect())
            })
    };
    let got = [
        sent(Some("a\nb"), Some("in\tput")),
        sent(Some("go"), None),
        sent(Some("go"), Some("")),
        sent(None, Some("x")),
    ];

    assert_eq!(got.to_vec(), list(field(&gold, "sends")));
}

#[test]
fn branches_find_their_items() {
    let gold = golden();

    for case in list(field(&gold, "branches")) {
        assert_eq!(
            branch_names_item(&text(field(&case, "b")), &text(field(&case, "id"))),
            field(&case, "named").as_bool().unwrap_or_default(),
            "{case}"
        );
    }

    let claim = |ws: &str, repo: &str, branch: &str| ClaimedBranch {
        ws: ws.to_owned(),
        repo: repo.to_owned(),
        branch: branch.to_owned(),
    };
    let claims = [
        claim("w1", "a", "feat/12-x"),
        claim("w2", "b", "feat/12-y"),
        claim("w3", "b", "feat/ENG-12-z"),
    ];

    for case in list(field(&gold, "works")) {
        let repos: Vec<String> = list(field(&case, "repos")).iter().map(text).collect();

        assert_eq!(
            workspace_for_item(&claims, &text(field(&case, "id")), &repos)
                .map_or(Value::Null, Value::from),
            *field(&case, "ws"),
            "{case}"
        );
    }
}
