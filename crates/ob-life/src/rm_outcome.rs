//! The ending of a workspace's outcome record: read before the removal deletes what the steps come from, written
//! after it succeeds.

use ob_prlist::Bots;
use std::sync::Arc;

use ob_cli::Env;
use ob_fs::liveness::pid_alive;
use ob_fs::outcome::{End, EndClaim, EndStep, Restart};
use ob_pty::supervise::now_ms;
use ob_view::read::{Probe, Settings, Tops, view_with};
use ob_view::worklist::Facts;
use serde_json::Value;

use crate::rm::listed_workspaces;
use crate::rm_cache::{Record, held_top};
use crate::rm_unsaved::work_list;
use crate::{Ctx, SessionApi, rm_answers, rm_facts};

fn text(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_owned)
}

/// The steps as the workspace's top view draws them; empty when it cannot be built.
fn steps_in(view: Option<&Value>) -> Vec<EndStep> {
    view.and_then(|view| view.pointer("/state/progress/steps/list")?.as_array())
        .into_iter()
        .flatten()
        .filter_map(|step| serde_json::from_value(step.clone()).ok())
        .collect()
}

fn ending(record: &Record, view: Option<&Value>, cause: &str, at: u64) -> End {
    let mark = record.get("cleanup");

    End {
        at,
        title: text(view.and_then(|view| view.get("title"))),
        cause: cause.to_owned(),
        reason: text(mark.and_then(|mark| mark.get("reason"))),
        follow_ups: mark
            .and_then(|mark| mark.get("items")?.as_array())
            .into_iter()
            .flatten()
            .filter_map(|id| text(Some(id)))
            .collect(),
        steps: steps_in(view),
        repos: record
            .get("repos")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|repos| repos.keys().cloned())
            .collect(),
        item: text(view.and_then(|view| view.get("item"))),
        priority: text(view.and_then(|view| view.pointer("/priority/name"))),
        cost: None,
        restart: None,
        answers: Vec::new(),
    }
}

/// What start-again needs of the record. A review holds someone else's PR and an admin or orchestration tab is made
/// its own way, so none of those is started again and only that is recorded.
fn restartable(ws: &str, record: &Record) -> Restart {
    let own_way = ws.starts_with('@')
        || ["review", "admin"]
            .iter()
            .any(|mark| record.contains_key(*mark));
    let held = record.get("repos").and_then(Value::as_object);
    let claims = held.into_iter().flatten().map(|(repo, claim)| EndClaim {
        repo: repo.clone(),
        branch: text(claim.get("branch")),
        pr: claim.get("pr").and_then(Value::as_u64),
        base: text(claim.get("base")),
    });

    if own_way {
        return Restart {
            never: true,
            ..Restart::default()
        };
    }

    Restart {
        claims: claims.collect(),
        agent: text(record.get("agent")),
        launch: record.get("launch").cloned(),
        topic: text(record.get("topic")),
        never: false,
        local_dir: record.get("localDir") == Some(&Value::Bool(true)),
    }
}

/// What is known of a workspace about to be removed.
pub(crate) struct Removal<'a> {
    pub(crate) bots: Bots,
    pub(crate) record: &'a Record,
    pub(crate) top: Option<&'a Record>,
    pub(crate) cause: &'a str,
    pub(crate) obd: Option<&'a dyn SessionApi>,
}

/// The ending of a removal asked for directly; `None` when there is no such workspace.
pub(crate) fn ending_now(ctx: &Ctx<'_>, ws: &str, cause: &str) -> Option<End> {
    let env = ctx.env;
    let obd = ctx.obd.map(|api| -> &dyn SessionApi { api });
    let record = listed_workspaces(env).ok()?.get(ws)?.as_object()?.clone();

    let top = held_top(obd, ws);

    rm_facts::keep_prs(ctx, ws, &record, now_ms());

    Some(ending_of(
        env,
        ws,
        &Removal {
            bots: ctx.bots,
            record: &record,
            top: top.as_ref(),
            cause,
            obd,
        },
    ))
}

/// How `ws` stands as it is removed.
pub(crate) fn ending_of(env: &Env, ws: &str, removal: &Removal<'_>) -> End {
    let Removal {
        bots,
        record,
        top,
        cause,
        obd,
    } = *removal;
    let root = ob_config::read_root_text(&env.root.join("config.yml"))
        .ok()
        .and_then(|held| ob_config::parse_yaml(&held, "config.yml").ok())
        .unwrap_or(Value::Null);
    let mut settings = Settings::of(&root, env.vocabulary);

    // an item's labels give its task type, as on the live card
    settings.worklist = work_list(obd).map(Arc::new);
    settings.tops = top
        .map(|top| (ws.to_owned(), Arc::new(Value::Object(top.clone()))))
        .into_iter()
        .collect::<Tops>();
    let now = now_ms();
    let probe = Probe {
        now_ms: now,
        alive: &pid_alive,
    };
    let view = view_with(
        &env.meta(),
        &format!("top/{ws}"),
        (probe, bots),
        &settings,
        &|_| Facts::default(),
    )
    .ok();

    End {
        cost: rm_facts::cost(env, ws),
        restart: Some(restartable(ws, record)),
        answers: rm_answers::answers(&env.meta(), ws),
        ..ending(record, view.as_ref(), cause, now)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn an_ending_keeps_the_mark_and_the_steps() {
        let record = json!({ "cleanup": { "reason": "spike done", "items": ["7", "8"] } });
        let view = json!({
            "title": "Try a cache",
            "state": { "progress": { "steps": { "list": [
                { "key": "plan", "label": "plan", "state": "done" },
                { "key": "pr", "label": "PR", "state": "not-needed", "reason": "no PR" },
            ] } } },
        });
        let found = ending(
            record.as_object().expect("an object"),
            Some(&view),
            "cleanup",
            42,
        );

        assert_eq!(
            found,
            End {
                at: 42,
                title: Some("Try a cache".to_owned()),
                cause: "cleanup".to_owned(),
                reason: Some("spike done".to_owned()),
                follow_ups: vec!["7".to_owned(), "8".to_owned()],
                repos: Vec::new(),
                item: None,
                priority: None,
                cost: None,
                restart: None,
                answers: Vec::new(),
                steps: vec![
                    EndStep {
                        key: "plan".to_owned(),
                        label: "plan".to_owned(),
                        state: "done".to_owned(),
                        reason: None,
                    },
                    EndStep {
                        key: "pr".to_owned(),
                        label: "PR".to_owned(),
                        state: "not-needed".to_owned(),
                        reason: Some("no PR".to_owned()),
                    },
                ],
            }
        );
    }
}
