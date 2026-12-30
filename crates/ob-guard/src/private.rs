//! Private information in what an agent sends to GitHub or types into a page, and the ways round the push scan.
//! Only from the next major release.

use std::path::{Path, PathBuf};

use ob_private::gate::{self, Gate, Refusal};
use ob_proto::hook;
use ob_shellview::{Invocation, command_invocations, heredoc_bodies};
use serde_json::{Map, Value};

use crate::tools::Ctx;

const SKIP_REASON: &str =
    "the push hook scans for private information, so an agent's git may not skip or move the hooks";

const BROWSER_TEXT_TOOLS: [&str; 7] = [
    "mcp__claude-in-chrome__form_input",
    "mcp__claude-in-chrome__computer",
    "mcp__claude-in-chrome__javascript_tool",
    "mcp__claude-in-chrome__browser_batch",
    "mcp__chrome-devtools__fill",
    "mcp__chrome-devtools__fill_form",
    "mcp__chrome-devtools__type_text",
];

const MCP_WRITE_VERBS: [&str; 10] = [
    "create", "update", "add", "push", "comment", "merge", "submit", "write", "delete", "fork",
];

/// Something a tool call is about to send.
#[derive(Debug, PartialEq, Eq)]
enum Sent {
    /// The words after `gh`, as a shell will run them in `dir`.
    Gh {
        args: Vec<String>,
        dir: PathBuf,
        heredocs: Vec<String>,
    },
    /// Text for `target`; `None` is judged as public.
    Texts {
        target: Option<String>,
        texts: Vec<String>,
    },
}

/// Why the call is refused; `None` lets it through.
pub(crate) fn refusal(input: &hook::Input, ctx: &Ctx) -> Option<String> {
    let cwd = input
        .agent_cwd
        .as_deref()
        .or(input.cwd.as_deref())
        .map_or_else(|| ctx.root.join(&ctx.ws), PathBuf::from);
    let tool = input.tool_name.as_deref().unwrap_or_default();
    let empty = Map::new();
    let ti = input.tool_input.as_ref().unwrap_or(&empty);
    let command = match tool {
        "Bash" => ti.get("command").and_then(Value::as_str).map(str::to_owned),
        _ => crate::tools::pr_tool_command(tool, ti),
    };

    if let Some(reason) = command.as_deref().and_then(bypass) {
        return Some(reason.to_owned());
    }
    let sent = command.map_or_else(
        || tool_sends(tool, ti),
        |line| shell_sends(&line, &cwd, ctx),
    );

    if sent.is_empty() {
        return None;
    }
    let config = ob_config::load_root_layers(&ctx.root.join("config.yml"))
        .map(|layers| layers.to_json().clone())
        .map_err(|error| error.to_string());

    gate::here(&ctx.root, config, |gate| judge(gate, &sent))
        .err()
        .map(|refused| refused.to_string())
}

fn judge(gate: &Gate<'_>, sent: &[Sent]) -> Result<(), Refusal> {
    sent.iter().try_for_each(|one| match one {
        Sent::Gh {
            args,
            dir,
            heredocs,
        } => {
            let words: Vec<&str> = args.iter().map(String::as_str).collect();

            gate.check_shell(&words, dir, heredocs)
        }
        Sent::Texts { target, texts } => {
            let fields: Vec<(&str, &str)> =
                texts.iter().map(|text| ("text", text.as_str())).collect();

            gate.check(target.as_deref(), &fields)
        }
    })
}

fn name_of(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

/// The command that would get round the gate.
fn bypass(command: &str) -> Option<&'static str> {
    command_invocations(command).iter().find_map(|call| {
        let has = |word: &str| call.args.iter().any(|arg| arg == word);

        let moves_hooks = call
            .args
            .iter()
            .any(|arg| arg.to_ascii_lowercase().starts_with("core.hookspath"))
            && !has("--get");

        (name_of(&call.program) == "git" && (moves_hooks || (has("push") && has("--no-verify"))))
            .then_some(SKIP_REASON)
    })
}

/// Every `gh` call of a shell line, in the folder an earlier `cd` left it.
fn shell_sends(line: &str, cwd: &Path, ctx: &Ctx) -> Vec<Sent> {
    let heredocs = heredoc_bodies(line);
    let start = (cwd.to_path_buf(), Vec::new());

    command_invocations(line)
        .into_iter()
        .fold(start, |(dir, mut sent), call| {
            match name_of(&call.program) {
                "cd" => (moved(&dir, call.args.first(), ctx), sent),
                "gh" => {
                    sent.push(Sent::Gh {
                        args: gh_words(&call),
                        dir: dir.clone(),
                        heredocs: heredocs.clone(),
                    });

                    (dir, sent)
                }
                _ => (dir, sent),
            }
        })
        .1
}

fn moved(dir: &Path, to: Option<&String>, ctx: &Ctx) -> PathBuf {
    to.map_or_else(
        || ctx.home.clone(),
        |to| {
            to.strip_prefix("~/")
                .map_or_else(|| dir.join(to), |rest| ctx.home.join(rest))
        },
    )
}

/// The words after `gh`, with a `GH_REPO=` in front of it as `--repo`.
fn gh_words(call: &Invocation) -> Vec<String> {
    let repo = call
        .env
        .iter()
        .find_map(|var| var.strip_prefix("GH_REPO="))
        .filter(|_| !call.args.iter().any(|arg| arg == "-R" || arg == "--repo"));
    let flag = repo
        .into_iter()
        .flat_map(|slug| ["--repo".to_owned(), slug.to_owned()]);

    call.args.iter().cloned().chain(flag).collect()
}

/// What a GitHub MCP write or typing into a page sends.
fn tool_sends(tool: &str, ti: &Map<String, Value>) -> Vec<Sent> {
    let github = tool
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
        .is_some_and(|(server, verb)| {
            server.to_ascii_lowercase().contains("github")
                && MCP_WRITE_VERBS.iter().any(|word| verb.contains(word))
        });

    if !github && !BROWSER_TEXT_TOOLS.contains(&tool) {
        return Vec::new();
    }
    let part = |key: &str| ti.get(key).and_then(Value::as_str);
    let target = github
        .then(|| Some(format!("{}/{}", part("owner")?, part("repo")?)))
        .flatten();
    let texts: Vec<String> = ti.values().flat_map(strings).collect();

    vec![Sent::Texts { target, texts }]
}

fn strings(value: &Value) -> Vec<String> {
    match value {
        Value::String(text) => vec![text.clone()],
        Value::Array(items) => items.iter().flat_map(strings).collect(),
        Value::Object(fields) => fields.values().flat_map(strings).collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use ob_private::Visibility;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn ctx(root: &Path) -> Ctx {
        Ctx {
            root: root.to_path_buf(),
            ws: "ws1".into(),
            home: PathBuf::from("/home/u"),
            ..Ctx::default()
        }
    }

    /// Whether the gate refuses `sent` where `jdoe/vault` is private and `jdoe/tool` is not.
    fn refuses(root: &Path, sent: &[Sent]) -> bool {
        let config = json!({});
        let lookup = |slug: &str| {
            Some(if slug == "jdoe/vault" {
                Visibility::Private
            } else {
                Visibility::Public
            })
        };
        let gate = Gate {
            root,
            config: &config,
            home: None,
            user: None,
            now: SystemTime::UNIX_EPOCH,
            lookup: &lookup,
        };

        judge(&gate, sent).is_err()
    }

    #[rstest::rstest]
    #[case::inline("gh issue comment 3 -R jdoe/tool -b 'see vault'", true)]
    #[case::private_repo("gh issue comment 3 -R jdoe/vault -b 'see vault'", false)]
    #[case::env_repo("GH_REPO=jdoe/tool gh issue comment 3 -b 'see vault'", true)]
    #[case::heredoc("gh issue comment 3 -R jdoe/tool -F - <<'E'\nsee vault\nE", true)]
    #[case::substituted_heredoc(
        "gh pr create -R jdoe/tool -t x -b \"$(cat <<'E'\nsee vault\nE\n)\"",
        true
    )]
    #[case::substituted("gh issue comment 3 -R jdoe/tool -b \"$(cat notes)\"", true)]
    #[case::piped("echo x | gh issue comment 3 -R jdoe/tool -F -", true)]
    #[case::read("gh issue view 3 -R jdoe/tool", false)]
    fn a_gh_write_is_judged_by_its_repo(#[case] line: &str, #[case] refused: bool) {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("repos.toml"),
            "[repos.tool]\nurl = 'git@github.com:jdoe/tool.git'\n[repos.vault]\nurl = 'git@github.com:jdoe/vault.git'\n",
        )
        .unwrap();
        let sent = shell_sends(line, root.path(), &ctx(root.path()));

        assert_eq!(refuses(root.path(), &sent), refused, "{sent:?}");
    }

    #[rstest::rstest]
    #[case::no_verify("git push --no-verify", Some(SKIP_REASON))]
    #[case::hooks_flag("git -c core.hooksPath=/dev/null push", Some(SKIP_REASON))]
    #[case::hooks_read("git config --get core.hooksPath", None)]
    #[case::push("git push origin x", None)]
    fn an_agent_cannot_get_round_the_gate(#[case] line: &str, #[case] reason: Option<&str>) {
        assert_eq!(bypass(line), reason);
    }

    #[rstest::rstest]
    #[case::github("mcp__github__add_issue_comment", Some("jdoe/tool"), 1)]
    #[case::browser("mcp__claude-in-chrome__form_input", None, 1)]
    #[case::github_read("mcp__github__get_issue", None, 0)]
    fn a_tool_that_sends_text_is_judged(
        #[case] tool: &str,
        #[case] target: Option<&str>,
        #[case] count: usize,
    ) {
        let input = json!({ "owner": "jdoe", "repo": "tool", "body": "hi" });
        let sent = tool_sends(tool, input.as_object().unwrap());

        assert_eq!(sent.len(), count);
        if let Some(Sent::Texts { target: got, .. }) = sent.first() {
            assert_eq!(got.as_deref(), target);
        }
    }
}
