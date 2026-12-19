//! What pressing a top-pane button does, from the repo's resolved config.
//!
//! A button reaches the pane as `<repo>/<id>`; its `run` command or `url` is in the config. This picks the button out of the `buttons`
//! of `overbridge config show` and says what to do: run the command in the repo's worktree, or open the link. It runs and opens nothing.
//! A link is filled in with the workspace and repo only; a button that needs the PR, branch or item is refused, since the pane does not
//! carry them.

use serde_json::Value;
use thiserror::Error;

use crate::key::workspace;
use crate::top::openable;

/// What the shell does for a pressed button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Press {
    /// Run `command` with `sh -c` in the worktree of `repo`, with `env` added.
    Run {
        /// The repo the button belongs to.
        repo: String,
        /// The shell command.
        command: String,
        /// Variables added to the environment.
        env: Vec<(String, String)>,
    },
    /// Open a web link.
    Open(String),
}

/// Why a press does nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Refusal {
    /// The key is not `<repo>/<id>` of plain names.
    #[error("not a button key")]
    Key,
    /// The config has no such button.
    #[error("no such button in the config")]
    Missing,
    /// The button has neither `run` nor `url`.
    #[error("the button has no run or url")]
    NoAction,
    /// The link needs a fact the pane does not have.
    #[error("the button needs {{{0}}}, which the GUI does not carry yet")]
    Fact(&'static str),
    /// The link is not http or https.
    #[error("the button's link is not an http or https link")]
    NotWeb,
}

/// Facts a link may name that the pane does not have.
const MISSING_FACTS: [&str; 3] = ["pr", "branch", "item"];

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

/// `template` with `{ws}` and `{repo}` filled in.
fn fill(template: &str, ws: &str, repo: &str) -> Result<String, Refusal> {
    let mut out = String::new();
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let Some((name, tail)) = after.split_once('}') else {
            out.push('{');
            out.push_str(after);
            return Ok(out);
        };
        match name {
            "ws" => out.push_str(&encode(ws)),
            "repo" => out.push_str(&encode(repo)),
            other => {
                if let Some(fact) = MISSING_FACTS.iter().find(|fact| **fact == other) {
                    return Err(Refusal::Fact(fact));
                }
                out.push('{');
                out.push_str(other);
                out.push('}');
            }
        }
        rest = tail;
    }
    out.push_str(rest);

    Ok(out)
}

/// The press for button `key` of workspace `ws`, from `config`, the resolved config of that repo's worktree.
///
/// # Errors
/// [`Refusal`] when the key is malformed, the button is not in the config, has no action, or names a fact or link the GUI cannot use.
pub fn plan(config: &Value, key: &str, ws: &str) -> Result<Press, Refusal> {
    let ws = workspace(ws).ok_or(Refusal::Key)?;
    let (repo, id) = key.split_once('/').ok_or(Refusal::Key)?;
    let repo = workspace(repo).ok_or(Refusal::Key)?;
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
            env: vec![
                ("OVERBRIDGE_WS".to_owned(), ws),
                ("OVERBRIDGE_REPO".to_owned(), repo.clone()),
            ],
            repo,
            command: command.to_owned(),
        });
    }
    let url = fill(text("url").ok_or(Refusal::NoAction)?, &ws, &repo)?;

    openable(&url)
        .map(|link| Press::Open(link.to_owned()))
        .ok_or(Refusal::NotWeb)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn config() -> Value {
        json!({ "buttons": [
            { "id": "check", "label": "Check", "run": "just check" },
            { "id": "docs", "label": "Docs", "url": "https://x.test/{repo}/{ws}?q={repo}%20a" },
            { "id": "pr", "label": "PR", "url": "https://x.test/{repo}/pull/{pr}" },
            { "id": "file", "label": "File", "url": "file:///etc/passwd" },
            { "id": "bare", "label": "Bare", "status": "echo hi" },
        ] })
    }

    #[test]
    fn a_run_button_runs_in_its_repo_and_a_url_button_opens_filled_in() {
        assert_eq!(
            plan(&config(), "app/check", "ws-1"),
            Ok(Press::Run {
                repo: "app".to_owned(),
                command: "just check".to_owned(),
                env: vec![
                    ("OVERBRIDGE_WS".to_owned(), "ws-1".to_owned()),
                    ("OVERBRIDGE_REPO".to_owned(), "app".to_owned()),
                ],
            })
        );
        assert_eq!(
            plan(&config(), "my.app/docs", "w_1"),
            Ok(Press::Open(
                "https://x.test/my.app/w_1?q=my.app%20a".to_owned()
            ))
        );
    }

    #[rstest]
    #[case::no_slash("check", "w1", Refusal::Key)]
    #[case::path_in_repo("../app/check", "w1", Refusal::Key)]
    #[case::path_in_ws("app/check", "../w1", Refusal::Key)]
    #[case::unknown_id("app/nope", "w1", Refusal::Missing)]
    #[case::needs_pr("app/pr", "w1", Refusal::Fact("pr"))]
    #[case::not_web("app/file", "w1", Refusal::NotWeb)]
    #[case::status_only("app/bare", "w1", Refusal::NoAction)]
    fn a_press_that_cannot_run_says_why(
        #[case] key: &str,
        #[case] ws: &str,
        #[case] want: Refusal,
    ) {
        assert_eq!(plan(&config(), key, ws), Err(want));
    }

    #[test]
    fn a_config_with_no_buttons_has_no_button() {
        assert_eq!(plan(&json!({}), "app/check", "w1"), Err(Refusal::Missing));
    }
}
