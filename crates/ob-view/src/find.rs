use ob_proto::state_view::{Claim, Record, StateError, Workspaces};
use std::collections::BTreeMap;

use ob_shellview::redact_message;
use ob_stacks::Stack;
use serde::Serialize;
use serde_json::Value;

const HITS_MAX: usize = 50;

const SUMMARY_CATEGORIES: [&str; 4] = ["ci-failure", "conflict", "next-stack", "review-feedback"];

#[derive(Debug, Clone)]
pub struct EventIn {
    pub ws: String,
    pub id: String,
    pub category: String,
    pub summary: String,
    pub unread: bool,
}

#[derive(Debug, Clone)]
pub struct RequestIn {
    pub ws: String,
    pub id: String,
    pub status: &'static str,
    pub program: String,
}

#[derive(Debug, Clone, Default)]
pub struct Input {
    pub state: Value,
    pub events: Vec<EventIn>,
    pub requests: Vec<RequestIn>,
    pub stacks: BTreeMap<String, Vec<Stack>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hit {
    pub kind: &'static str,
    pub ws: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Found {
    pub query: String,
    pub total: usize,
    pub hits: Vec<Hit>,
}

/// The workspaces a search covers: not admin, iceboxed or review ones.
///
/// # Errors
///
/// `workspaces` or a record is not a mapping.
pub fn listed(state: &Value) -> Result<Vec<Record<'_>>, StateError> {
    let records = Workspaces::of(state)?
        .all()
        .collect::<Result<Vec<_>, _>>()?;

    Ok(records
        .into_iter()
        .filter(|record| {
            ["admin", "iceboxed", "review"]
                .iter()
                .all(|mark| record.fields().get(*mark).is_none_or(Value::is_null))
        })
        .collect())
}

fn claim_text(claim: Claim<'_>, stacks: &[Stack]) -> Result<String, StateError> {
    let repo = claim.repo();
    let branch = claim.branch()?;
    let pr = claim.pr()?;
    let cover = ob_stacks::cover(stacks, &[branch], &[pr]);
    let mut words = vec![repo.to_owned()];

    words.extend(branch.map(str::to_owned));
    words.extend(pr.map(|pr| format!("#{pr}")));
    words.extend(
        cover
            .branches
            .into_iter()
            .filter(|layer| Some(layer.as_str()) != branch),
    );
    words.extend(
        cover
            .prs
            .into_iter()
            .filter(|layer| Some(*layer) != pr)
            .map(|layer| format!("#{layer}")),
    );

    Ok(words.join(" "))
}

fn task_hit(ws: &str, task: &Value) -> Option<Hit> {
    let id = task.get("id").and_then(Value::as_u64)?;
    let title = task.get("title").and_then(Value::as_str)?;
    let resolution = task.get("resolution");
    let word = |key: &str| resolution?.get(key)?.as_str();
    let from_inbox = task.get("kind").and_then(Value::as_str) == Some("ack")
        && task.get("source").is_some_and(|source| !source.is_null());
    let title = if from_inbox {
        "ack".to_owned()
    } else {
        redact_message(title)
    };
    let mut text = format!("[{}] {title}", word("result").unwrap_or("open"));

    if let Some(note) = word("note") {
        text = format!("{text}: {}", redact_message(note));
    }

    Some(Hit {
        kind: "task",
        ws: ws.to_owned(),
        id: Some(id.to_string()),
        text,
    })
}

fn event_hit(event: &EventIn) -> Hit {
    let mut text = event.category.clone();

    if SUMMARY_CATEGORIES.contains(&event.category.as_str()) {
        text = format!("{text} {}", redact_message(&event.summary));
    }
    if event.unread {
        text.push_str(" (unread)");
    }

    Hit {
        kind: "event",
        ws: event.ws.clone(),
        id: Some(event.id.clone()),
        text,
    }
}

fn all_hits(input: &Input) -> Result<Vec<Hit>, StateError> {
    let workspaces = listed(&input.state)?;
    let known = |ws: &str| workspaces.iter().any(|record| record.name() == ws);
    let mut hits = Vec::new();

    for record in &workspaces {
        let ws = record.name();
        hits.push(Hit {
            kind: "workspace",
            ws: ws.to_owned(),
            id: None,
            text: ws.to_owned(),
        });

        for claim in record.claims()? {
            let stacks = input
                .stacks
                .get(claim.repo())
                .map_or(&[][..], Vec::as_slice);

            hits.push(Hit {
                kind: "claim",
                ws: ws.to_owned(),
                id: None,
                text: claim_text(claim, stacks)?,
            });
        }

        let tasks = record.fields().get("tasks").and_then(Value::as_array);
        hits.extend(
            tasks
                .into_iter()
                .flatten()
                .filter_map(|task| task_hit(ws, task)),
        );
    }

    hits.extend(
        input
            .events
            .iter()
            .filter(|event| known(&event.ws))
            .map(event_hit),
    );
    hits.extend(
        input
            .requests
            .iter()
            .filter(|request| known(&request.ws))
            .map(|request| Hit {
                kind: "request",
                ws: request.ws.clone(),
                id: Some(request.id.clone()),
                text: format!("{} {}", request.status, redact_message(&request.program)),
            }),
    );

    Ok(hits)
}

/// # Errors
///
/// The state or a claim in it has the wrong shape.
pub fn find(input: &Input, query: &str) -> Result<Found, StateError> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut hits: Vec<Hit> = all_hits(input)?
        .into_iter()
        .filter(|hit| {
            let held = format!(
                "{} {} {} {}",
                hit.kind,
                hit.ws,
                hit.id.as_deref().unwrap_or_default(),
                hit.text
            )
            .to_lowercase();

            words.iter().all(|word| held.contains(word))
        })
        .collect();
    let total = hits.len();
    hits.truncate(HITS_MAX);

    Ok(Found {
        query: query.to_owned(),
        total,
        hits,
    })
}

#[cfg(test)]
mod tests {
    use ob_stacks::{Layer, Stack};
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::{EventIn, Input, RequestIn, find};

    fn event(ws: &str, category: &str, summary: &str) -> EventIn {
        EventIn {
            ws: ws.to_owned(),
            id: format!("{category}-1"),
            category: category.to_owned(),
            summary: summary.to_owned(),
            unread: true,
        }
    }

    fn input() -> Input {
        Input {
            state: json!({"workspaces": {
                "alpha": {
                    "repos": {"app": {"branch": "feat/7-login", "pr": 12}},
                    "tasks": [{"id": 3, "title": "fix redirect", "resolution":
                        {"result": "blocked", "note": "token=ghp_abcdefghijklmnopqrstuvwxyz0123456789"}},
                        {"id": 4, "title": "answer: the staging password", "kind": "ack", "source": "m-1"}],
                },
                "frozen": {"iceboxed": {"since": "x"}, "repos": {"app": {"branch": "feat/8-login"}}},
            }}),
            events: vec![
                event("alpha", "ci-failure", "lint failed"),
                event("alpha", "message", "typed words"),
                event("alpha", "check-result", "curl secret-host"),
                event("frozen", "ci-failure", "lint failed"),
            ],
            requests: vec![RequestIn {
                ws: "alpha".to_owned(),
                id: "r1".to_owned(),
                status: "pending",
                program: "docker".to_owned(),
            }],
            stacks: [(
                "app".to_owned(),
                vec![Stack {
                    number: None,
                    trunk: "main".to_owned(),
                    layers: [("feat/6-base", 11), ("feat/7-login", 12)]
                        .map(|(branch, pr)| Layer {
                            branch: branch.to_owned(),
                            pr: Some(pr),
                        })
                        .to_vec(),
                }],
            )]
            .into(),
        }
    }

    #[rstest]
    #[case::claim_by_branch("LOGIN", &["claim alpha app feat/7-login #12 feat/6-base #11"])]
    #[case::claim_by_lower_layer("#11", &["claim alpha app feat/7-login #12 feat/6-base #11"])]
    #[case::message_task_title_is_not_searched("staging", &[])]
    #[case::task_by_title_and_state("redirect blocked", &["task alpha [blocked] fix redirect"])]
    #[case::request_by_program("docker", &["request alpha pending docker"])]
    #[case::watch_summary("lint", &["event alpha ci-failure lint failed (unread)"])]
    #[case::workspace_by_name("workspace alpha", &["workspace alpha alpha"])]
    #[case::typed_text_is_not_searched("typed words", &[])]
    #[case::command_text_is_not_searched("secret-host", &[])]
    #[case::task_secret_is_not_searched("ghp_abc", &[])]
    #[case::iceboxed_is_left_out("feat/8", &[])]
    fn finds(#[case] query: &str, #[case] expected: &[&str]) {
        let found: Vec<String> = find(&input(), query)
            .expect("state")
            .hits
            .iter()
            .map(|hit| {
                let text = hit.text.split(':').next().unwrap_or_default();
                format!("{} {} {text}", hit.kind, hit.ws)
            })
            .collect();

        assert_eq!(found, expected);
    }

    #[rstest]
    fn reads_the_files_behind_an_encoded_query() {
        let meta = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            meta.path().join("state.json"),
            json!({"workspaces": {"alpha": {"repos": {"app": {"branch": "feat/7-login"}}}}})
                .to_string(),
        )
        .expect("state");
        let probe = crate::read::Probe {
            now_ms: 1,
            alive: &|_| false,
        };

        let found = crate::read::view(
            meta.path(),
            "find/feat%2F7%20app",
            probe,
            crate::testkit_bots::BOTS,
        )
        .expect("view");

        assert_eq!(
            found,
            json!({"query": "feat/7 app", "total": 1, "hits":
                [{"kind": "claim", "ws": "alpha", "text": "app feat/7-login"}]})
        );
    }

    #[rstest]
    fn caps_the_hits_and_keeps_the_total() {
        let many = Input {
            events: (0..60).map(|_| event("alpha", "info", "x")).collect(),
            ..input()
        };

        let found = find(&many, "info").expect("state");

        assert_eq!((found.total, found.hits.len()), (60, 50));
    }
}
