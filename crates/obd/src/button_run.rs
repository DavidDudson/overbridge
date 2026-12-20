//! `POST /button/press/<ws>/<repo>/<id>`: a top-pane button pressed from a frontend, resolved and run by obd.
//!
//! The frontend sends the button's key and nothing else. obd reads the repo's resolved config (`<ob> config show <worktree>`, a bounded
//! child), picks the button, fills in the facts of the workspace's claim (`{ws}`, `{repo}`, `{branch}`, `{pr}`, `{item}`) from its own views,
//! and either starts the `run` command detached in the worktree or answers the `url` for the frontend to open: a link opens on the user's
//! desktop, which only the frontend can reach. 400 for a key that is not plain names, 404 for a button the config lacks, 422 for one that
//! cannot act, 502 when the config cannot be read. A press is published as the `button:<ws>` key, so every frontend sees it.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::events::Events;
use crate::handler::Reply;
use crate::view_run::{ViewHandle, read};

/// The path prefix of the route.
pub(crate) const PREFIX: &str = "/button/press/";

/// How long the config may take to resolve.
const CONFIG_LIMIT: Duration = Duration::from_secs(10);

/// What a press does.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Press {
    /// Run `command` with `sh -c` in the repo's worktree with `env` added.
    Run {
        command: String,
        env: Vec<(String, String)>,
    },
    /// A web link for the frontend to open.
    Open(String),
}

/// Why a press does nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    Missing,
    NoAction,
    NotWeb,
}

impl Refusal {
    const fn status(self) -> u16 {
        match self {
            Self::Missing => 404,
            Self::NoAction | Self::NotWeb => 422,
        }
    }

    const fn text(self) -> &'static str {
        match self {
            Self::Missing => "no such button in the config",
            Self::NoAction => "the button has no run or url",
            Self::NotWeb => "the button's link is not an http or https link",
        }
    }
}

/// What a button's command or link may name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Facts {
    ws: String,
    repo: String,
    branch: String,
    pr: String,
    item: String,
}

/// A name that is one path segment of letters, digits, `.`, `_` and `-`.
fn plain(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

/// The workspace, repo and button id of a press path; none when any is not a plain name.
fn parse(path: &str) -> Option<(String, String, String)> {
    let mut parts = path.strip_prefix(PREFIX)?.split('/');
    let (ws, repo, id) = (parts.next()?, parts.next()?, parts.next()?);

    (parts.next().is_none() && plain(ws) && plain(repo) && plain(id))
        .then(|| (ws.to_owned(), repo.to_owned(), id.to_owned()))
}

/// What `text` is as one URL component: letters, digits and `-_.!~*'()` stay, the rest is percent-encoded.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// `template` with the facts filled in, each encoded; a name it does not know stays as written.
fn fill(template: &str, facts: &Facts) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let Some((name, tail)) = after.split_once('}') else {
            out.push('{');
            out.push_str(after);
            return out;
        };
        match name {
            "ws" => out.push_str(&encode(&facts.ws)),
            "repo" => out.push_str(&encode(&facts.repo)),
            "branch" => out.push_str(&encode(&facts.branch)),
            "pr" => out.push_str(&encode(&facts.pr)),
            "item" => out.push_str(&encode(&facts.item)),
            other => {
                out.push('{');
                out.push_str(other);
                out.push('}');
            }
        }
        rest = tail;
    }
    out.push_str(rest);

    out
}

/// Whether `url` is a web link a desktop may open: http or https, with no whitespace or control character.
fn openable(url: &str) -> bool {
    let web = ["http://", "https://"].iter().any(|scheme| {
        url.get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    });

    web && !url.chars().any(|ch| ch.is_whitespace() || ch.is_control())
}

/// What pressing button `id` does, from `config`, the resolved config of the repo's worktree.
fn plan(config: &Value, id: &str, facts: &Facts) -> Result<Press, Refusal> {
    let button = config
        .get("buttons")
        .and_then(Value::as_array)
        .and_then(|buttons| {
            buttons
                .iter()
                .find(|button| button.get("id").and_then(Value::as_str) == Some(id))
        })
        .ok_or(Refusal::Missing)?;
    let text = |name: &str| {
        button
            .get(name)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
    };
    if let Some(command) = text("run") {
        return Ok(Press::Run {
            command: command.to_owned(),
            env: vec![
                ("OVERBRIDGE_NAME".to_owned(), facts.ws.clone()),
                ("OVERBRIDGE_WS".to_owned(), facts.ws.clone()),
                ("OVERBRIDGE_REPO".to_owned(), facts.repo.clone()),
                ("OVERBRIDGE_BRANCH".to_owned(), facts.branch.clone()),
                ("OVERBRIDGE_PR".to_owned(), facts.pr.clone()),
                ("OVERBRIDGE_ITEM".to_owned(), facts.item.clone()),
            ],
        });
    }
    let url = fill(text("url").ok_or(Refusal::NoAction)?, facts);

    if openable(&url) {
        Ok(Press::Open(url))
    } else {
        Err(Refusal::NotWeb)
    }
}

/// The claim of `repo` in workspace `ws` from the sidebar view, and the work item of the top view's first item link.
fn facts_of(sidebar: &Value, top: Option<&Value>, ws: &str, repo: &str) -> Facts {
    let claim = sidebar
        .get("workspaces")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|row| row.get("ws").and_then(Value::as_str) == Some(ws))
        .and_then(|row| row.get("repos")?.as_array())
        .into_iter()
        .flatten()
        .find(|claim| claim.get("repo").and_then(Value::as_str) == Some(repo));
    let text = |name: &str| {
        claim
            .and_then(|found| found.get(name))
            .map_or_else(String::new, |value| {
                value.as_str().map_or_else(
                    || {
                        if value.is_number() {
                            value.to_string()
                        } else {
                            String::new()
                        }
                    },
                    str::to_owned,
                )
            })
    };
    let item = top
        .and_then(|view| view.get("links")?.as_array())
        .into_iter()
        .flatten()
        .find_map(|link| link.get("item")?.get("id")?.as_str())
        .unwrap_or_default();

    Facts {
        ws: ws.to_owned(),
        repo: repo.to_owned(),
        branch: text("branch"),
        pr: text("pr"),
        item: item.to_owned(),
    }
}

fn failure(status: u16, why: &str) -> Reply {
    Reply::json(status, &json!({ "error": why }))
}

/// `<program> config show <dir>` as JSON.
async fn config_of(program: &std::ffi::OsString, dir: &Path) -> Result<Value, String> {
    let mut cmd = tokio::process::Command::new(program);

    cmd.args(["config", "show"])
        .arg(dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let child = cmd.spawn().map_err(|err| format!("config show: {err}"))?;
    let out = tokio::time::timeout(CONFIG_LIMIT, child.wait_with_output())
        .await
        .map_err(|_late| "config show timed out".to_owned())?
        .map_err(|err| format!("config show: {err}"))?;

    serde_json::from_slice(&out.stdout).map_err(|err| format!("config show: {err}"))
}

/// Starts `command` detached in `dir`; a task waits on it so it never stays a zombie.
fn run(dir: &Path, command: &str, env: &[(String, String)]) -> std::io::Result<()> {
    let mut child = tokio::process::Command::new("sh")
        .args(["-c", command])
        .envs(env.iter().map(|(name, text)| (name, text)))
        .current_dir(dir)
        .process_group(0)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    tokio::spawn(async move { child.wait().await.unwrap_or_default() });

    Ok(())
}

/// Answer one press at `path` and publish it.
pub(crate) async fn answer(handle: &ViewHandle, events: &Events, path: &str) -> Reply {
    let Some((ws, repo, id)) = parse(path) else {
        return failure(400, "not a button key");
    };
    let Some(sidebar) = read(handle, "sidebar").await else {
        return failure(502, "the state could not be read");
    };
    let known = sidebar
        .get("workspaces")
        .and_then(Value::as_array)
        .is_some_and(|rows| {
            rows.iter()
                .any(|row| row.get("ws").and_then(Value::as_str) == Some(ws.as_str()))
        });
    if !known {
        return failure(404, &format!("no workspace {ws}"));
    }
    let dir = handle.root.join(&ws).join(&repo);
    let config = match config_of(&handle.program, &dir).await {
        Ok(config) => config,
        Err(why) => return failure(502, &why),
    };
    let top = read(handle, &format!("top/{ws}")).await;
    let facts = facts_of(&sidebar, top.as_ref(), &ws, &repo);
    let reply = match plan(&config, &id, &facts) {
        Err(refusal) => return failure(refusal.status(), refusal.text()),
        Ok(Press::Open(url)) => json!({ "ok": true, "open": url }),
        Ok(Press::Run { command, env }) => match run(&dir, &command, &env) {
            Ok(()) => json!({ "ok": true, "ran": format!("{repo}/{id}") }),
            Err(err) => return failure(502, &format!("sh: {err}")),
        },
    };
    events.publish(&format!("button:{ws}"));

    Reply::json(200, &reply)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn config() -> Value {
        json!({ "buttons": [
            { "id": "check", "run": "just check" },
            { "id": "docs", "url": "https://x.test/{repo}/{ws}?q={repo}%20a" },
            { "id": "pr", "url": "https://x.test/{repo}/pull/{pr}/{branch}/{item}" },
            { "id": "file", "url": "file:///etc/passwd" },
            { "id": "bare", "status": "echo hi" },
        ] })
    }

    fn facts() -> Facts {
        Facts {
            ws: "w1".to_owned(),
            repo: "app".to_owned(),
            branch: "feat/x y".to_owned(),
            pr: "7".to_owned(),
            item: "ENG-3".to_owned(),
        }
    }

    #[rstest]
    #[case("/button/press/w1/app/check", Some(("w1", "app", "check")))]
    #[case("/button/press/w1/app", None)]
    #[case("/button/press/w1/app/check/x", None)]
    #[case("/button/press/../app/check", None)]
    #[case("/button/press/w1/a b/check", None)]
    #[case("/button/other/w1/app/check", None)]
    fn a_press_path_is_three_plain_names(
        #[case] path: &str,
        #[case] want: Option<(&str, &str, &str)>,
    ) {
        let want = want.map(|(ws, repo, id)| (ws.to_owned(), repo.to_owned(), id.to_owned()));

        assert_eq!(parse(path), want);
    }

    #[test]
    fn a_run_button_carries_the_claims_facts_and_a_link_is_filled_in_with_all_five() {
        assert_eq!(
            plan(&config(), "check", &facts()),
            Ok(Press::Run {
                command: "just check".to_owned(),
                env: vec![
                    ("OVERBRIDGE_NAME".to_owned(), "w1".to_owned()),
                    ("OVERBRIDGE_WS".to_owned(), "w1".to_owned()),
                    ("OVERBRIDGE_REPO".to_owned(), "app".to_owned()),
                    ("OVERBRIDGE_BRANCH".to_owned(), "feat/x y".to_owned()),
                    ("OVERBRIDGE_PR".to_owned(), "7".to_owned()),
                    ("OVERBRIDGE_ITEM".to_owned(), "ENG-3".to_owned()),
                ],
            })
        );
        assert_eq!(
            plan(&config(), "pr", &facts()),
            Ok(Press::Open(
                "https://x.test/app/pull/7/feat%2Fx%20y/ENG-3".to_owned()
            ))
        );
        assert_eq!(
            plan(&config(), "docs", &facts()),
            Ok(Press::Open("https://x.test/app/w1?q=app%20a".to_owned()))
        );
    }

    #[rstest]
    #[case("nope", Refusal::Missing)]
    #[case("file", Refusal::NotWeb)]
    #[case("bare", Refusal::NoAction)]
    fn a_press_that_cannot_act_says_why(#[case] id: &str, #[case] want: Refusal) {
        assert_eq!(plan(&config(), id, &facts()), Err(want));
    }

    #[test]
    fn the_facts_come_from_the_claim_of_that_repo_and_the_first_item_link() {
        let sidebar = json!({ "workspaces": [
            { "ws": "w1", "repos": [
                { "repo": "lib", "branch": "other" },
                { "repo": "app", "branch": "feat/x", "pr": 7 },
            ] },
            { "ws": "w2", "repos": [{ "repo": "app", "branch": "no", "pr": 9 }] },
        ] });
        let top = json!({ "links": [{ "label": "pr" }, { "item": { "id": "ENG-3" } }] });

        assert_eq!(
            facts_of(&sidebar, Some(&top), "w1", "app"),
            Facts {
                ws: "w1".to_owned(),
                repo: "app".to_owned(),
                branch: "feat/x".to_owned(),
                pr: "7".to_owned(),
                item: "ENG-3".to_owned(),
            }
        );
        assert_eq!(facts_of(&sidebar, None, "w1", "none").branch, "");
    }
}
