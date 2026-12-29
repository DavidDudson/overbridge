//! What a posted action or a flow runner's advance changes. A step reads the served table and returns the views to replace,
//! so it applies only while those views still allow it, and the same requests always give the same bytes.

use serde_json::{Value, json};

use crate::data::{self, set};
use crate::reply::Table;
use crate::scenario::Scenario;

/// The fixtures' clock.
const NOW: u64 = 1_760_000_000_000;
const PR: u64 = 101;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum On<'a> {
    /// A `POST /v1/action` naming it.
    Action(&'a str),
    /// `Server::advance` or `POST /fixture/advance/<name>`.
    Advance(&'a str),
}

/// By request path.
type Changes = Vec<(String, Value)>;

struct Step {
    on: On<'static>,
    /// Empty when the step does not apply.
    run: fn(&Table, &Value) -> Changes,
}

/// Every scenario's.
const COMMON: [Step; 2] = [
    Step {
        on: On::Action("armada-pause"),
        run: |table, args| paused(table, args, true),
    },
    Step {
        on: On::Action("armada-resume"),
        run: |table, args| paused(table, args, false),
    },
];

const DEMO: [Step; 4] = [
    Step {
        on: On::Action("start"),
        run: start,
    },
    Step {
        on: On::Action("request-approve"),
        run: |table, args| decide(table, args, "approved"),
    },
    Step {
        on: On::Action("request-deny"),
        run: |table, args| decide(table, args, "denied"),
    },
    Step {
        on: On::Advance("pr-opened"),
        run: |table, _args| pr_opened(table),
    },
];

/// The views `on` replaces under `scenario`.
pub(crate) fn changes(scenario: Scenario, table: &Table, on: On<'_>, args: &Value) -> Changes {
    let own: &[Step] = if scenario == Scenario::Demo {
        &DEMO
    } else {
        &[]
    };

    own.iter()
        .chain(&COMMON)
        .find(|step| step.on == on)
        .map_or_else(Vec::new, |step| (step.run)(table, args))
}

fn view(table: &Table, path: &str) -> Option<Value> {
    serde_json::from_str(&table.get(path)?.body).ok()
}

fn is(value: &Value, key: &str, want: &str) -> bool {
    value.get(key).and_then(Value::as_str) == Some(want)
}

fn field(value: &Value, key: &str) -> Value {
    value.get(key).cloned().unwrap_or_default()
}

fn paused(table: &Table, args: &Value, pause: bool) -> Changes {
    let Some(mut armadas) = view(table, data::ARMADAS_PATH) else {
        return Vec::new();
    };
    armadas
        .get_mut("armadas")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter(|armada| armada.get("name") == args.get("name"))
        .filter_map(Value::as_object_mut)
        .for_each(|armada| {
            armada.insert("paused".to_owned(), pause.into());
        });

    vec![(data::ARMADAS_PATH.to_owned(), armadas)]
}

/// The work list row becomes a workspace with its own views, as `overbridge start` makes one.
fn start(table: &Table, args: &Value) -> Changes {
    started(table, args).unwrap_or_default()
}

fn started(table: &Table, args: &Value) -> Option<Changes> {
    let (repo, id) = (args.get("repo")?.as_str()?, args.get("id")?.as_str()?);
    let ws = format!("gh-{repo}-{id}");
    let mut worklist = view(table, "/view/worklist")?;
    let row = worklist
        .get_mut("rows")?
        .as_array_mut()?
        .iter_mut()
        .find(|row| is(row, "repo", repo) && is(row, "id", id))?;
    set(row, "status", json!("in-progress"));
    let (title, url) = (field(row, "title"), field(row, "url"));

    let mut sidebar = view(table, "/view/sidebar")?;
    let cards = sidebar.get_mut("workspaces")?.as_array_mut()?;
    if cards.iter().any(|card| is(card, "ws", &ws)) {
        return None;
    }
    cards.push(json!({
        "ws": ws,
        "agent": {"state": "busy", "since": NOW},
        "repos": [{"repo": repo, "branch": format!("{id}-work")}],
        "iceboxed": false,
        "blocked": false,
        "group": "burning-tokens",
        "waitingSince": NOW,
        "title": title,
        "item": format!("#{id}"),
        "itemUrl": url,
    }));

    let mut top = data::bare_top();
    set(&mut top, "ws", json!(ws));
    set(&mut top, "title", title.clone());
    set(&mut top, "item", json!(format!("#{id}")));
    set(
        &mut top,
        "headline",
        json!(format!("#{id} {}", title.as_str()?)),
    );
    set(
        &mut top,
        "links",
        json!([{"label": format!("#{id}"), "url": url}]),
    );
    let agent = json!({"ws": ws, "agent": {"state": "busy", "since": NOW}});
    let mut local = view(table, "/view/local/ws1")?;
    set(&mut local, "ws", json!(ws));
    set(&mut local, "repos", json!([]));
    let mut menu = view(table, "/view/menu/ws1")?;
    set(&mut menu, "ws", json!(ws));

    Some(vec![
        ("/view/sidebar".to_owned(), sidebar),
        ("/view/worklist".to_owned(), worklist),
        (format!("/view/top/{ws}"), top),
        (
            format!("/view/turns/{ws}"),
            json!({"ws": ws, "turns": [], "categories": []}),
        ),
        (format!("/view/agent/{ws}"), agent),
        (format!("/view/local/{ws}"), local),
        (format!("/view/menu/{ws}"), menu),
        (format!("/view/diff/{ws}"), json!({"repos": []})),
    ])
}

/// The pending request leaves the queue, and its workspace's card counts one less.
fn decide(table: &Table, args: &Value, outcome: &str) -> Changes {
    decided(table, args, outcome).unwrap_or_default()
}

fn decided(table: &Table, args: &Value, outcome: &str) -> Option<Changes> {
    let mut requests = view(table, "/view/requests")?;
    let rows = requests.get_mut("rows")?.as_array_mut()?;
    let at = rows.iter().position(|row| {
        is(row, "status", "pending")
            && row.get("id") == args.get("id")
            && row.get("digest") == args.get("digest")
    })?;
    let row = rows.remove(at);
    let ws = field(&row, "ws");
    let left = rows
        .iter()
        .filter(|other| other.get("ws") == Some(&ws))
        .count();
    let decision = json!({"ws": ws, "program": row.pointer("/argv/0"), "outcome": outcome, "at": row.get("createdAt")});
    match requests.get_mut("decided").and_then(Value::as_array_mut) {
        Some(all) => all.insert(0, decision),
        None => set(&mut requests, "decided", json!([decision])),
    }

    let mut sidebar = view(table, "/view/sidebar")?;
    let card = sidebar
        .get_mut("workspaces")?
        .as_array_mut()?
        .iter_mut()
        .find(|card| card.get("ws") == Some(&ws));
    let counted = card.is_some_and(|card| data::count_requests(card, left));

    Some(
        std::iter::once(("/view/requests".to_owned(), requests))
            .chain(counted.then(|| ("/view/sidebar".to_owned(), sidebar)))
            .collect(),
    )
}

/// The first started workspace with no PR opens a draft one.
fn pr_opened(table: &Table) -> Changes {
    opened(table).unwrap_or_default()
}

fn opened(table: &Table) -> Option<Changes> {
    let mut sidebar = view(table, "/view/sidebar")?;
    let card = sidebar
        .get_mut("workspaces")?
        .as_array_mut()?
        .iter_mut()
        .find(|card| {
            field(card, "ws")
                .as_str()
                .is_some_and(|ws| ws.starts_with("gh-"))
                && card.pointer("/repos/0/pr").is_none()
        })?;
    let ws = card.get("ws")?.as_str()?.to_owned();
    let repo = card.pointer("/repos/0/repo")?.as_str()?.to_owned();
    let item = card
        .get("item")?
        .as_str()?
        .trim_start_matches('#')
        .to_owned();
    let title = field(card, "title");
    set(card.pointer_mut("/repos/0")?, "pr", json!(PR));
    let url = format!("https://example.test/{repo}/pull/{PR}");

    let mut top = view(table, &format!("/view/top/{ws}"))?;
    top.get_mut("links")?.as_array_mut()?.push(json!({
        "label": format!("{repo} #{PR}"), "url": url, "status": "blocked",
        "pr": {"repo": repo, "number": PR, "title": title, "draft": true, "stack": [], "reviewers": []},
    }));
    let mut prs = view(table, "/view/prs/prs")?;
    prs.get_mut("rows")?.as_array_mut()?.push(json!({
        "repo": repo, "number": PR, "title": title, "url": url, "author": "dev", "draft": true,
        "updatedAt": "2026-01-04T00:00:00Z",
    }));
    let worklist = row_with_pr(table, &repo, &item, &url)?;

    Some(vec![
        ("/view/sidebar".to_owned(), sidebar),
        (format!("/view/top/{ws}"), top),
        ("/view/prs/prs".to_owned(), prs),
        ("/view/worklist".to_owned(), worklist),
    ])
}

/// The work list with the draft PR on `item`'s row.
fn row_with_pr(table: &Table, repo: &str, item: &str, url: &str) -> Option<Value> {
    let mut worklist = view(table, "/view/worklist")?;
    let row = worklist
        .get_mut("rows")?
        .as_array_mut()?
        .iter_mut()
        .find(|row| is(row, "repo", repo) && is(row, "id", item))?;
    let pr = json!({"number": PR, "url": url, "state": "draft", "reviewers": [], "unresolved": []});
    set(row, "pr", pr);

    Some(worklist)
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::{
        Agent, DiffView, LocalWork, Prs, Requests, Sidebar, Top, TopMenu, Turns, Worklist,
    };
    use pretty_assertions::assert_eq;
    use serde::de::DeserializeOwned;

    use super::*;
    use crate::reply::Reply;

    fn parse<T: DeserializeOwned>(body: &str) -> serde_json::Result<()> {
        serde_json::from_str::<T>(body).map(drop)
    }

    fn check(path: &str, body: &str) -> serde_json::Result<()> {
        match path.split('/').nth(2) {
            Some("sidebar") => parse::<Sidebar>(body),
            Some("worklist") => parse::<Worklist>(body),
            Some("prs") => parse::<Prs>(body),
            Some("requests") => parse::<Requests>(body),
            Some("top") => parse::<Top>(body),
            Some("turns") => parse::<Turns>(body),
            Some("agent") => parse::<Agent>(body),
            Some("local") => parse::<LocalWork>(body),
            Some("menu") => parse::<TopMenu>(body),
            Some("diff") => parse::<DiffView>(body),
            _ => Err(serde::de::Error::custom("no model for this path")),
        }
    }

    /// Applies one step and returns the replaced paths, each checked against its model.
    fn apply(table: &mut Table, on: On<'_>, args: &Value) -> Vec<String> {
        changes(Scenario::Demo, table, on, args)
            .into_iter()
            .map(|(path, view)| {
                let body = view.to_string();
                let checked = check(&path, &body).map_err(|error| error.to_string());
                assert_eq!(checked, Ok(()), "{path}");
                table.insert(path.clone(), Reply { status: 200, body });
                path
            })
            .collect()
    }

    /// Starts `app#1`, approves and denies a request, then opens its PR.
    fn demo_run() -> (Table, [Vec<String>; 4]) {
        let mut table = data::table(Scenario::Demo);
        let [start, first, second] = calls();
        let replaced = [
            apply(&mut table, On::Action("start"), &start),
            apply(&mut table, On::Action("request-approve"), &first),
            apply(&mut table, On::Action("request-deny"), &second),
            apply(&mut table, On::Advance("pr-opened"), &Value::Null),
        ];

        (table, replaced)
    }

    fn calls() -> [Value; 3] {
        [
            json!({"repo": "app", "id": "1"}),
            json!({"id": "11111111111111111111111111111111", "digest": "d1"}),
            json!({"id": "33333333333333333333333333333333", "digest": "d3"}),
        ]
    }

    #[test]
    fn each_demo_step_replaces_valid_views() {
        let (_table, [started, approved, denied, opened]) = demo_run();

        assert_eq!(
            started,
            [
                "/view/sidebar",
                "/view/worklist",
                "/view/top/gh-app-1",
                "/view/turns/gh-app-1",
                "/view/agent/gh-app-1",
                "/view/local/gh-app-1",
                "/view/menu/gh-app-1",
                "/view/diff/gh-app-1",
            ]
        );
        assert_eq!(approved, ["/view/requests", "/view/sidebar"]);
        assert_eq!(denied, ["/view/requests", "/view/sidebar"]);
        assert_eq!(
            opened,
            [
                "/view/sidebar",
                "/view/top/gh-app-1",
                "/view/prs/prs",
                "/view/worklist"
            ]
        );
    }

    #[test]
    fn a_step_applies_once() {
        let (mut table, _replaced) = demo_run();
        let [start, first, _second] = calls();

        let again = [
            apply(&mut table, On::Action("start"), &start),
            apply(&mut table, On::Action("request-approve"), &first),
            apply(&mut table, On::Advance("pr-opened"), &Value::Null),
        ];

        assert_eq!(again, [const { Vec::<String>::new() }; 3]);
    }

    #[test]
    fn a_decision_moves_the_request_and_counts_the_card_down() {
        let (table, _replaced) = demo_run();

        let requests = view(&table, "/view/requests").unwrap_or_default();
        let sidebar = view(&table, "/view/sidebar").unwrap_or_default();

        assert_eq!(
            [
                requests.pointer("/decided/0/program"),
                requests.pointer("/decided/0/outcome"),
                sidebar.pointer("/workspaces/0/state/pending/0/count"),
            ],
            [
                Some(&json!("curl")),
                Some(&json!("denied")),
                Some(&json!(2))
            ]
        );
        assert_eq!(
            requests.get("rows").and_then(Value::as_array).map(Vec::len),
            Some(2)
        );
    }

    #[test]
    fn only_the_demo_scenario_starts_work() {
        let table = data::table(Scenario::Full);
        let start = json!({"repo": "app", "id": "1"});

        let changed = changes(Scenario::Full, &table, On::Action("start"), &start);

        assert_eq!(changed, []);
    }
}
