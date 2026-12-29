use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::{Problem, re};

const TABLE: &str = include_str!("../../../../proto/native-tools.json");

const CLI_ONLY: &[(&str, &[&str])] = &[
    ("app", &["repo", "ws", "no-wait"]),
    ("artifacts add", &["kind", "title", "ws"]),
    (
        "check",
        &[
            "ws",
            "dir",
            "timeout-seconds",
            "force",
            "fresh",
            "quiet",
            "tail",
            "grep",
            "graph-build",
            "only",
            "affected",
            "base",
            "changed",
            "targets",
            "assertions",
            "fails-on-base",
            "pre-commit",
        ],
    ),
    ("checkout", &["ws"]),
    ("ci logs", &["pr", "run", "job", "failed", "tail"]),
    ("claude", &["role"]),
    ("config set", &["repo"]),
    ("explore", &[]),
    ("item comment", &["body", "body-file"]),
    ("item reopen", &["status"]),
    ("gh diff", &["repo", "fresh"]),
    ("gh issues", &["body", "comments", "json"]),
    (
        "gh pr create",
        &[
            "in",
            "title",
            "body",
            "body-file",
            "base",
            "head",
            "draft",
            "fill",
            "label",
            "reviewer",
        ],
    ),
    (
        "gh pr edit",
        &[
            "in",
            "title",
            "body",
            "body-file",
            "base",
            "add-label",
            "remove-label",
            "add-reviewer",
            "remove-reviewer",
        ],
    ),
    ("gh pr ready", &["in", "undo"]),
    (
        "gh pr merge",
        &[
            "in",
            "squash",
            "merge",
            "rebase",
            "auto",
            "disable-auto",
            "delete-branch",
        ],
    ),
    (
        "gh api",
        &["jq", "raw-field", "paginate", "fresh", "read-only"],
    ),
    (
        "gh list",
        &[
            "state", "label", "assignee", "repo", "limit", "json", "fresh",
        ],
    ),
    ("gh linked", &["repo", "json"]),
    ("gh pr-state", &["repo", "json", "fresh"]),
    (
        "gh prs",
        &[
            "head", "base", "search", "state", "repo", "limit", "fields", "json", "fresh",
        ],
    ),
    ("gh search", &["repo", "type", "limit", "json", "fresh"]),
    ("guard apply", &[]),
    ("guard reject", &[]),
    ("icebox", &["wait-inbox", "prune", "drop-worktree"]),
    ("init", &[]),
    ("item create", &["body-file"]),
    (
        "item edit",
        &[
            "body",
            "body-file",
            "title",
            "add-label",
            "remove-label",
            "add-assignee",
            "remove-assignee",
        ],
    ),
    ("layout", &[]),
    ("model", &["effort", "fresh", "force", "when-idle", "check"]),
    ("mods install", &["name"]),
    ("mods ls", &[]),
    ("mods rm", &[]),
    ("mods update", &[]),
    ("native-tools coverage", &["hours"]),
    ("native-tools md", &[]),
    ("new", &["repo"]),
    ("add", &["ws"]),
    ("perf", &[]),
    ("pr body", &["body-file"]),
    ("propose open", &[]),
    ("prs triage", &["json", "cached"]),
    ("release", &["ws"]),
    (
        "relaunch",
        &[
            "no-code-mode",
            "chrome",
            "env",
            "prompt",
            "fresh",
            "force",
            "keep-launch",
        ],
    ),
    ("repo add", &["branch"]),
    ("repo unlock", &[]),
    (
        "request",
        &[
            "why", "reaches", "undo", "cwd", "timeout", "wait", "no-wait",
        ],
    ),
    ("request approve", &[]),
    ("request status", &["wait"]),
    ("request wait", &["wait"]),
    ("review post", &[]),
    ("scratch-tree", &[]),
    ("shell", &["ws", "dir"]),
    ("shot gui", &["size", "bin", "out"]),
    ("fmt", &["ws", "dir"]),
    ("skills lint", &[]),
    ("thaw", &["prompt"]),
    ("top sweep", &[]),
    ("up", &["fresh"]),
    ("watch ls", &[]),
    ("worklist", &[]),
];

#[derive(Debug, Default)]
pub(super) struct Commands(HashMap<String, HashSet<String>>);

impl Commands {
    pub(super) fn load() -> Self {
        let table: Value = serde_json::from_str(TABLE).unwrap_or_default();
        let mut out = Self::default();

        for tool in table
            .get("tools")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let cli: Vec<&str> = tool
                .get("cli")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let flags = tool
                .get("flags")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|flag| flag.get("name").and_then(Value::as_str));
            let json = (tool.get("json") == Some(&Value::Bool(true))).then_some("json");

            out.add(&cli.join(" "), flags.chain(json));
        }

        for &(command, flags) in CLI_ONLY {
            out.add(command, flags.iter().copied());
        }

        out
    }

    fn add<'a>(&mut self, command: &str, flags: impl Iterator<Item = &'a str>) {
        self.0
            .entry(command.to_owned())
            .or_default()
            .extend(flags.map(str::to_owned));
    }

    fn longest(&self, words: &[&str]) -> Option<(String, &HashSet<String>)> {
        (1..=words.len()).rev().find_map(|count| {
            let command = words.get(..count)?.join(" ");

            self.0.get(&command).map(|flags| (command, flags))
        })
    }

    fn check(&self, mention: &str) -> Vec<String> {
        let quoted = re(r#""[^"]*"|'[^']*'"#);
        let bare = quoted.strip(mention);
        let cut = [" | ", ";", "&&", " # ", " > "]
            .iter()
            .filter_map(|mark| bare.find(mark))
            .min()
            .unwrap_or(bare.len());
        let tokens: Vec<&str> = bare
            .get(..cut)
            .unwrap_or_default()
            .split_whitespace()
            .collect();
        let command_word = re(r"^[a-z][a-z0-9-]*(\|[a-z][a-z0-9-]*)*$");
        let words: Vec<&str> = tokens
            .iter()
            .copied()
            .take_while(|token| command_word.is_match(token))
            .collect();

        let message_prefix = tokens
            .get(words.len())
            .is_some_and(|token| token.ends_with(':'));
        let retired = words.starts_with(&["ci", "wait"]);

        if words.is_empty() || message_prefix || retired {
            return Vec::new();
        }
        let mut choices: Vec<Vec<&str>> = vec![Vec::new()];

        for token in &words {
            choices = choices
                .iter()
                .flat_map(|head| extended(head, token))
                .collect();
        }
        let flags: Vec<&str> = tokens
            .iter()
            .take_while(|token| **token != "--")
            .flat_map(|token| token.split(['|', '[', ']', '(', ')', '/', ',']))
            .filter_map(|part| part.strip_prefix("--"))
            .map(|part| {
                part.split(|letter: char| !letter.is_ascii_alphanumeric() && letter != '-')
                    .next()
                    .unwrap_or_default()
            })
            .filter(|flag| !flag.is_empty())
            .collect();
        let mut out = Vec::new();

        for choice in choices {
            let Some((command, known)) = self.longest(&choice) else {
                out.push(format!(
                    "`overbridge {}` is not a command",
                    choice.join(" ")
                ));
                continue;
            };

            out.extend(
                flags
                    .iter()
                    .filter(|flag| !known.contains(**flag))
                    .map(|flag| format!("`overbridge {command}` has no --{flag} flag")),
            );
        }

        out
    }
}

fn extended<'a>(head: &[&'a str], token: &'a str) -> Vec<Vec<&'a str>> {
    token
        .split('|')
        .map(|part| [head, &[part]].concat())
        .collect()
}

fn code_lines(text: &str) -> Vec<(usize, String)> {
    let span = re("`([^`]+)`");
    let fence = re("^\\s*(`{3,})");
    let comment = re(r"(^|\s)#\s.*$");
    let mut out = Vec::new();
    let mut open: Option<usize> = None;
    let mut held: Option<(usize, String)> = None;

    for (idx, line) in text.split('\n').enumerate() {
        let number = idx.saturating_add(1);

        let ticks = fence
            .captures(line)
            .and_then(|found| found.get(1))
            .map(|found| found.as_str().len());

        if let Some(count) = ticks
            && open.is_none_or(|opened| count >= opened)
        {
            open = open.map_or(Some(count), |_| None);
        } else if open.is_some() {
            let (start, mut joined) = held.take().unwrap_or((number, String::new()));

            if let Some(head) = line.strip_suffix('\\') {
                joined.push_str(head);
                held = Some((start, joined));
            } else {
                joined.push_str(line);
                out.push((start, comment.strip(&joined)));
            }
        } else {
            out.extend(
                span.all(line).into_iter().filter_map(|found| {
                    found.get(1).map(|code| (number, code.as_str().to_owned()))
                }),
            );
        }
    }

    out
}

pub(super) fn problems(commands: &Commands, file: &str, text: &str) -> Vec<Problem> {
    let call = re(r"(?:^|[\s(])overbridge ");
    let mut out = Vec::new();

    for (number, line) in code_lines(text) {
        let mut rest = line.as_str();

        while let Some(end) = call.end(rest) {
            rest = rest.get(end..).unwrap_or_default();
            let mention = rest
                .find(" overbridge ")
                .and_then(|next| rest.get(..next))
                .unwrap_or(rest);

            out.extend(
                commands
                    .check(mention)
                    .into_iter()
                    .map(|message| Problem::at(file, number, message)),
            );
        }
    }

    out
}
