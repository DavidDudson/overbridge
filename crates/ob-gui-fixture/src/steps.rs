//! What a posted action or a flow runner's advance changes. A step reads the served table and returns the views to replace,
//! so it applies only while those views still allow it, and the same requests always give the same bytes.

use serde_json::{Value, json};

use crate::code::DIFF_PATCH;
use crate::data::{self, set};
use crate::reply::Table;
use crate::scenario::Scenario;

/// The fixtures' clock.
const NOW: u64 = 1_760_000_000_000;
const FIRST_PR: u64 = 101;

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
const COMMON: [Step; 4] = [
    Step {
        on: On::Action("finding-decide"),
        run: disposed,
    },
    Step {
        on: On::Action("settings-save"),
        run: saved,
    },
    Step {
        on: On::Action("armada-pause"),
        run: |table, args| paused(table, args, true),
    },
    Step {
        on: On::Action("armada-resume"),
        run: |table, args| paused(table, args, false),
    },
];

const DEMO: [Step; 5] = [
    Step {
        on: On::Action("pending-comment"),
        run: drafted,
    },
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
        run: pr_opened,
    },
];

/// The saved draft comes back as a pending thread on its line.
fn drafted(table: &Table, args: &Value) -> Changes {
    let path = "/view/pr-threads";
    let added = view(table, path).and_then(|mut threads| {
        let body = args.get("body")?;
        threads.get_mut("threads")?.as_array_mut()?.push(json!({
            "id": "PRRT_draft", "path": args.get("file")?, "line": args.get("line")?,
            "old": false, "resolved": false, "outdated": false,
            "comments": [{"author": "you", "bot": false, "at": "2026-12-01T10:00:00Z",
                          "body": body, "id": "PRRC_draft", "pending": true}],
        }));
        Some(vec![(path.to_owned(), threads)])
    });
    added.unwrap_or_default()
}

const STUCK: [Step; 1] = [Step {
    on: On::Action("inbox-retry"),
    run: retried,
}];

const HELD_REVIEW: [Step; 1] = [Step {
    on: On::Action("review-toggle"),
    run: toggled,
}];

/// Keeps or drops the one finding the press names.
fn toggled(table: &Table, args: &Value) -> Changes {
    let Some(ws) = args.get("workspace").and_then(Value::as_str) else {
        return Vec::new();
    };
    let path = format!("/view/held/{ws}");
    let id = args
        .get("id")
        .and_then(Value::as_str)
        .and_then(|id| id.parse::<u64>().ok());
    let keep = field(args, "keep");
    let Some(mut review) = view(table, &path) else {
        return Vec::new();
    };
    let found = review
        .pointer_mut("/held/findings")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .find(|finding| finding.get("id").and_then(Value::as_u64) == id)
        .filter(|finding| finding.get("send") != Some(&keep));
    let Some(finding) = found else {
        return Vec::new();
    };
    set(finding, "send", keep);

    vec![(path, review)]
}

/// The finding takes the user's decision.
fn disposed(table: &Table, args: &Value) -> Changes {
    let Some(ws) = args.get("workspace").and_then(Value::as_str) else {
        return Vec::new();
    };
    let path = format!("/view/feedback/{ws}");
    let (state, reason) = match args.get("outcome").and_then(Value::as_str) {
        Some("actioned") => ("fixed", None),
        Some("dismissed") => ("skipped", Some("user-dropped")),
        _ => return Vec::new(),
    };
    let id = field(args, "id");
    let Some(mut feedback) = view(table, &path) else {
        return Vec::new();
    };
    let undecided = feedback
        .get_mut("items")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .find(|item| item.get("id") == Some(&id) && !is(item, "state", state))
        .and_then(Value::as_object_mut);
    let Some(item) = undecided else {
        return Vec::new();
    };
    let was_open = matches!(
        item.get("state").and_then(Value::as_str),
        Some("open" | "needs-human")
    );
    item.insert("state".to_owned(), json!(state));
    item.insert("by".to_owned(), json!("user"));
    let note = match reason {
        Some(_) => "dismissed by the user",
        None => "marked actioned by the user",
    };
    item.insert("note".to_owned(), json!(note));
    item.remove("how");
    item.remove("fix");
    match reason {
        Some(reason) => item.insert("reason".to_owned(), json!(reason)),
        None => item.remove("reason"),
    };
    let sidebar = was_open.then(|| settled_one(table, ws)).flatten();

    std::iter::once((path, feedback)).chain(sidebar).collect()
}

/// The sidebar with one of `ws`'s open findings counted as settled.
fn settled_one(table: &Table, ws: &str) -> Option<(String, Value)> {
    let mut sidebar = view(table, "/view/sidebar")?;
    let counts = sidebar
        .get_mut("workspaces")?
        .as_array_mut()?
        .iter_mut()
        .find(|row| is(row, "ws", ws))?
        .get_mut("feedback")?;
    let count = |key: &str| counts.get(key).and_then(Value::as_u64).unwrap_or_default();
    let (open, settled) = (count("open"), count("settled"));
    set(counts, "open", json!(open.saturating_sub(1)));
    set(counts, "settled", json!(settled.saturating_add(1)));

    Some(("/view/sidebar".to_owned(), sidebar))
}

/// The message is back in line, so it no longer reads as given up.
fn retried(table: &Table, args: &Value) -> Changes {
    let Some(ws) = args.get("workspace").and_then(Value::as_str) else {
        return Vec::new();
    };
    let path = format!("/view/inbox/{ws}");
    let id = field(args, "id");
    let Some(mut inbox) = view(table, &path) else {
        return Vec::new();
    };
    let stuck = inbox
        .get_mut("events")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .find(|event| {
            event.get("id") == Some(&id) && event.get("stuck") == Some(&Value::Bool(true))
        })
        .and_then(Value::as_object_mut);
    let Some(event) = stuck else {
        return Vec::new();
    };
    event.insert("stuck".to_owned(), Value::Bool(false));

    vec![(path, inbox)]
}

/// The views `on` replaces under `scenario`.
pub(crate) fn changes(scenario: Scenario, table: &Table, on: On<'_>, args: &Value) -> Changes {
    let is = |wanted| scenario == wanted;
    let own: &[Step] = match (
        is(Scenario::Demo),
        is(Scenario::Stuck),
        is(Scenario::HeldReview),
    ) {
        (true, ..) => &DEMO,
        (_, true, _) => &STUCK,
        (.., true) => &HELD_REVIEW,
        _ => &[],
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

/// Each change becomes the app's value, and a reset key goes back to a default the stub does not know. A repo's
/// change writes or removes its override.
fn saved(table: &Table, args: &Value) -> Changes {
    let path = "/view/settings";
    let changes: Vec<Value> = args
        .get("changes")
        .and_then(Value::as_str)
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default();
    let Some(mut read) = view(table, path) else {
        return Vec::new();
    };
    let (overrides, global): (Vec<_>, Vec<_>) = changes
        .iter()
        .partition(|change| change.get("repo").is_some());
    let settings = read.get_mut("settings").and_then(Value::as_array_mut);
    for (setting, change) in settings.into_iter().flatten().filter_map(|setting| {
        global
            .iter()
            .find(|change| change.get("key") == setting.get("key"))
            .map(|change| (setting, change))
    }) {
        let value = field(change, "value");
        // a reset of a default keeps the value the server would still report
        if value.is_null() && is(setting, "source", "default") {
            continue;
        }
        let source = if value.is_null() { "default" } else { "app" };
        set(setting, "value", value.to_string().into());
        set(setting, "source", source.into());
    }
    let repos = read.get_mut("repos").and_then(Value::as_array_mut);
    if let Some(repos) = repos {
        for change in overrides {
            overridden(repos, change);
        }
    }

    let dropped: Vec<&Value> = changes
        .iter()
        .filter(|change| change.get("key").is_some_and(|key| key == "registered"))
        .filter_map(|change| change.get("repo"))
        .collect();
    if let Some(repos) = read.get_mut("registered").and_then(Value::as_array_mut) {
        repos.retain(|repo| !repo.get("name").is_some_and(|name| dropped.contains(&name)));
    }

    vec![(path.to_owned(), read)]
}

fn overridden(repos: &mut Vec<Value>, change: &Value) {
    let name = field(change, "repo");
    if !repos.iter().any(|repo| repo.get("name") == Some(&name)) {
        repos.push(json!({"name": name, "settings": []}));
    }
    let settings = repos
        .iter_mut()
        .filter(|repo| repo.get("name") == Some(&name))
        .filter_map(|repo| repo.get_mut("settings").and_then(Value::as_array_mut));

    for held in settings {
        held.retain(|setting| setting.get("key") != change.get("key"));
        held.extend(change.get("value").map(|value| {
            json!({"key": field(change, "key"), "value": value.to_string(), "source": "app", "perRepo": true, "restart": false})
        }));
    }
}

fn paused(table: &Table, args: &Value, pause: bool) -> Changes {
    let Some(mut armadas) = view(table, data::ARMADAS_PATH) else {
        return Vec::new();
    };
    let changed = armadas
        .get_mut("armadas")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter(|armada| armada.get("name") == args.get("name"))
        .filter(|armada| armada.get("paused").and_then(Value::as_bool) != Some(pause))
        .map(|armada| set(armada, "paused", pause.into()))
        .count();
    if changed == 0 {
        return Vec::new();
    }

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
        (format!("/view/artifacts/{ws}"), json!({"artifacts": []})),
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
        (is(row, "status", "pending") || (outcome == "denied" && is(row, "status", "manual")))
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

/// One past the highest number in the PR list, from `FIRST_PR` up.
fn next_number(prs: &Value) -> Option<u64> {
    let highest = prs
        .get("rows")?
        .as_array()?
        .iter()
        .filter_map(|row| row.get("number")?.as_u64())
        .fold(FIRST_PR - 1, u64::max);

    Some(highest.saturating_add(1))
}

/// For the workspace `args.ws` names, else the first one started without a PR.
fn pr_opened(table: &Table, args: &Value) -> Changes {
    opened(table, args.get("ws").and_then(Value::as_str)).unwrap_or_default()
}

fn opened(table: &Table, only: Option<&str>) -> Option<Changes> {
    let mut sidebar = view(table, "/view/sidebar")?;
    let card = sidebar
        .get_mut("workspaces")?
        .as_array_mut()?
        .iter_mut()
        .find(|card| {
            field(card, "ws")
                .as_str()
                .is_some_and(|ws| ws.starts_with("gh-") && only.is_none_or(|only| only == ws))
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
    let number = next_number(&view(table, "/view/prs/prs")?)?;
    set(card.pointer_mut("/repos/0")?, "pr", json!(number));
    let url = format!("https://example.test/{repo}/pull/{number}");
    let pr = json!({"repo": repo, "number": number, "title": title, "draft": true});
    let top = top_with_pr(table, &ws, &url, &pr)?;
    let prs = prs_with_pr(table, &url, &pr)?;
    let worklist = row_with_pr(table, &repo, &item, number, &url)?;
    let diff = json!({"repos": [{"repo": repo, "diff": DIFF_PATCH}]});

    Some(vec![
        ("/view/sidebar".to_owned(), sidebar),
        (format!("/view/top/{ws}"), top),
        ("/view/prs/prs".to_owned(), prs),
        ("/view/worklist".to_owned(), worklist),
        (format!("/view/diff/{ws}"), diff),
    ])
}

/// The workspace's header with a link to its draft PR.
fn top_with_pr(table: &Table, ws: &str, url: &str, pr: &Value) -> Option<Value> {
    let mut top = view(table, &format!("/view/top/{ws}"))?;
    let label = format!("{} #{}", pr.get("repo")?.as_str()?, pr.get("number")?);
    let mut linked = pr.clone();
    set(&mut linked, "stack", json!([]));
    set(&mut linked, "reviewers", json!([]));
    let link = json!({"label": label, "url": url, "status": "blocked", "pr": linked});
    top.get_mut("links")?.as_array_mut()?.push(link);

    Some(top)
}

/// The PR list with the draft PR added.
fn prs_with_pr(table: &Table, url: &str, pr: &Value) -> Option<Value> {
    let mut prs = view(table, "/view/prs/prs")?;
    let mut row = pr.clone();
    set(&mut row, "url", json!(url));
    set(&mut row, "author", json!("dev"));
    set(&mut row, "updatedAt", json!("2026-01-04T00:00:00Z"));
    prs.get_mut("rows")?.as_array_mut()?.push(row);

    Some(prs)
}

/// The work list with the draft PR on `item`'s row.
fn row_with_pr(table: &Table, repo: &str, item: &str, number: u64, url: &str) -> Option<Value> {
    let mut worklist = view(table, "/view/worklist")?;
    let row = worklist
        .get_mut("rows")?
        .as_array_mut()?
        .iter_mut()
        .find(|row| is(row, "repo", repo) && is(row, "id", item))?;
    let pr =
        json!({"number": number, "url": url, "state": "draft", "reviewers": [], "unresolved": []});
    set(row, "pr", pr);

    Some(worklist)
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::{
        Agent, Armadas, Artifacts, DiffView, Inbox, LocalWork, PrThreads, Prs, Requests, Sidebar,
        Top, TopMenu, Turns, Worklist,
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
            Some("armadas") => parse::<Armadas>(body),
            Some("artifacts") => parse::<Artifacts>(body),
            Some("worklist") => parse::<Worklist>(body),
            Some("prs") => parse::<Prs>(body),
            Some("requests") => parse::<Requests>(body),
            Some("top") => parse::<Top>(body),
            Some("turns") => parse::<Turns>(body),
            Some("agent") => parse::<Agent>(body),
            Some("local") => parse::<LocalWork>(body),
            Some("menu") => parse::<TopMenu>(body),
            Some("inbox") => parse::<Inbox>(body),
            Some("diff") => parse::<DiffView>(body),
            Some("held") => parse::<ob_proto::gui::HeldReview>(body),
            Some("pr-threads") => parse::<PrThreads>(body),
            Some("feedback") => parse::<ob_proto::gui::Feedback>(body),
            Some("chat") => parse::<ob_chat::ChatView>(body),
            Some("settings") => parse::<ob_proto::gui::ConfigSettings>(body),
            _ => Err(serde::de::Error::custom("no model for this path")),
        }
    }

    /// Applies one step and returns the replaced paths, each checked against its model.
    fn apply(table: &mut Table, on: On<'_>, args: &Value) -> Vec<String> {
        apply_as(Scenario::Demo, table, on, args)
    }

    fn apply_as(scenario: Scenario, table: &mut Table, on: On<'_>, args: &Value) -> Vec<String> {
        changes(scenario, table, on, args)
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
    fn a_retry_puts_the_given_up_message_back_in_line_once() {
        let mut table = data::table(Scenario::Stuck);
        let args = json!({"workspace": "ws1", "id": "check-1"});

        let pressed = [(), ()].map(|()| {
            apply_as(
                Scenario::Stuck,
                &mut table,
                On::Action("inbox-retry"),
                &args,
            )
        });

        assert_eq!(pressed, [vec!["/view/inbox/ws1".to_owned()], Vec::new()]);
    }

    #[test]
    fn a_toggle_drops_the_one_finding_and_stays_a_held_view() {
        let mut table = data::table(Scenario::HeldReview);
        let args = json!({"workspace": "app-review-7", "id": "0", "keep": false});

        let pressed = [(), ()].map(|()| {
            apply_as(
                Scenario::HeldReview,
                &mut table,
                On::Action("review-toggle"),
                &args,
            )
        });
        let held: ob_proto::gui::HeldReview =
            serde_json::from_str(&table["/view/held/app-review-7"].body).expect("a held view");
        let sent: Vec<bool> = held
            .held
            .expect("held findings")
            .findings
            .iter()
            .map(|finding| finding.send)
            .collect();

        assert_eq!(
            pressed,
            [vec!["/view/held/app-review-7".to_owned()], Vec::new()]
        );
        assert_eq!(sent, [false, false]);
    }

    #[test]
    fn a_dismissal_replaces_the_feedback_with_a_valid_view_once() {
        let mut table = data::table(Scenario::Full);
        let args = json!({"workspace": "ws1", "id": "e5f6", "outcome": "dismissed"});

        let pressed = [(), ()].map(|()| {
            apply_as(
                Scenario::Full,
                &mut table,
                On::Action("finding-decide"),
                &args,
            )
        });

        assert_eq!(
            pressed,
            [
                vec!["/view/feedback/ws1".to_owned(), "/view/sidebar".to_owned()],
                Vec::new()
            ]
        );
        let sidebar = view(&table, "/view/sidebar").unwrap_or_default();
        assert_eq!(
            sidebar.pointer("/workspaces/0/feedback"),
            Some(&json!({"open": 2, "settled": 3}))
        );
    }

    #[test]
    fn a_saved_draft_replaces_the_threads_with_a_valid_view() {
        let mut table = data::table(Scenario::Demo);
        let args = json!({"file": "src/planner/retry.rs", "line": 19, "body": "Why?"});

        let replaced = apply(&mut table, On::Action("pending-comment"), &args);

        assert_eq!(replaced, ["/view/pr-threads"]);
    }

    #[test]
    fn resetting_a_default_keeps_its_value() {
        let mut table = data::table(Scenario::Full);
        let held = |table: &Table| {
            view(table, "/view/settings").and_then(|view| view.get("settings").cloned())
        };
        let before = held(&table);

        apply(
            &mut table,
            On::Action("settings-save"),
            &json!({"changes": json!([{"key": "watch.automerge"}]).to_string()}),
        );

        assert_eq!(held(&table), before);
    }

    #[test]
    fn a_repo_save_and_reset_stay_under_that_repo() {
        let mut table = data::table(Scenario::Demo);
        let key = "check-queue.heavy-max-parallel";
        let save = |table: &mut Table, change: Value| {
            let changes = json!([change]).to_string();
            apply(
                table,
                On::Action("settings-save"),
                &json!({"changes": changes}),
            )
        };
        let heavy = |table: &Table| {
            let view: Value = serde_json::from_str(&table["/view/settings"].body).expect("json");
            let held = view["repos"][0]["settings"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|setting| setting["key"] == key)
                .map(|setting| setting["value"].clone());
            (held, view["settings"].clone())
        };
        let (_, every) = heavy(&table);

        save(&mut table, json!({"key": key, "repo": "api", "value": 4}));
        let saved = heavy(&table);
        save(&mut table, json!({"key": key, "repo": "api"}));
        let reset = heavy(&table);

        assert_eq!(saved, (Some(json!("4")), every.clone()));
        assert_eq!(reset, (None, every));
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
                "/view/artifacts/gh-app-1",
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
                "/view/worklist",
                "/view/diff/gh-app-1"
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
    fn a_manual_request_is_denied_but_never_approved() {
        let mut table = data::table(Scenario::Demo);
        let manual = json!({"id": "22222222222222222222222222222222", "digest": "d2"});

        let approved = apply(&mut table, On::Action("request-approve"), &manual);
        let denied = apply(&mut table, On::Action("request-deny"), &manual);

        assert_eq!(approved, Vec::<String>::new());
        assert_eq!(denied, ["/view/requests", "/view/sidebar"]);
    }

    #[test]
    fn a_pause_replaces_a_valid_view_only_when_it_changes() {
        let mut table = data::table(Scenario::ArmadaRunning);
        let night = json!({"name": "night"});
        let mut press = |action| {
            apply_as(
                Scenario::ArmadaRunning,
                &mut table,
                On::Action(action),
                &night,
            )
        };

        let replaced = [
            press("armada-pause"),
            press("armada-pause"),
            press("armada-resume"),
        ];

        let armadas = vec![data::ARMADAS_PATH.to_owned()];
        assert_eq!(replaced, [armadas.clone(), Vec::new(), armadas]);
    }

    #[test]
    fn the_served_chat_read_is_a_running_session_of_its_type() {
        let table = data::table(Scenario::SdkView);
        let Reply { body, .. } = &table["/view/chat/ws1"];

        let checked = check("/view/chat/ws1", body).map_err(|error| error.to_string());
        let read: ob_chat::ChatView = serde_json::from_str(body).expect("a chat view");

        assert_eq!(checked, Ok(()));
        assert_eq!(
            (read.state, read.next, read.queued),
            (
                ob_chat::SessionState::Running,
                read.events.len(),
                vec!["Then add a changelog line".to_owned()]
            )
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
