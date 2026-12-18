//! The orchestration tab's guard: port of `src/guard-orchestrator.ts`.
//!
//! The orchestrator coordinates (reads, status, starting workspaces), so
//! everything outside an allow list is blocked and the guard fails closed: an unknown tool, command or shell construct is refused.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ob_proto::hook;
use ob_shellview::command_invocations;
use ob_shellview::js::re;
use regress::Regex;

use crate::native::{self, Policy, Who};
use crate::paths::{expand_in, is_inside, real_path, resolve};
use crate::tools::{NativeMode, Verdict, root_config};

/// What the refusals tell the orchestrator to do instead (`START_HINT`).
pub const START_HINT: &str = "All work happens in a workspace: start one with the `start` tool (`overbridge start <repo> <id> --prompt \"<the request>\"`), or with `task` and `prompt` (`overbridge start <repo> --task <slug> --prompt \"<the request>\"`) when there is no item yet.";

/// `ORCHESTRATOR_PROPOSE_HINT`.
const PROPOSE_HINT: &str = "To change the root config.yml (a guard rule, a default, any root-only block), do not edit it and do not ask the user to: propose it with the `guard_propose` tool (`overbridge guard propose --why <reason> --diff <unified diff of config.yml>`), and the user applies it with `overbridge guard apply <id>`.";

fn blocked(what: &str) -> String {
    format!("the orchestrator only coordinates, so {what} is not allowed here. {START_HINT}")
}

/// What the orchestrator's check needs besides the call.
#[derive(Debug, Clone)]
pub struct OrchCtx {
    /// The overbridge root (`root()`).
    pub root: PathBuf,
    /// `<meta>/orchestration/plans`: the one place the orchestrator may write.
    pub plans_dir: PathBuf,
    pub home: PathBuf,
    /// `native-tools.mode`, its `allow` list, and whether this tab's tool server runs.
    pub native: NativeMode,
    pub native_allow: Vec<String>,
    pub native_loaded: bool,
}

const ALLOWED_TOOLS: [&str; 22] = [
    "Read",
    "Glob",
    "Grep",
    "LS",
    "LSP",
    "WebFetch",
    "WebSearch",
    "ToolSearch",
    "AskUserQuestion",
    "TodoWrite",
    "Agent",
    "Task",
    "Skill",
    "EnterPlanMode",
    "ExitPlanMode",
    "BashOutput",
    "REPL",
    "Poll",
    "ListAgents",
    "SendMessage",
    "ListMcpResourcesTool",
    "ReadMcpResourceTool",
];

static MCP_READ: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^mcp__.+__(?:get|search|list|read|fetch|view|lookup|query|find)[A-Za-z_]*$",
        "i",
    )
});
static SAFE_REDIRECT: LazyLock<Regex> =
    LazyLock::new(|| re(r"^>>?\s*(?:&\d|/dev/null(?![^\s;&|]))", ""));
static ASSIGN: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z_][A-Za-z0-9_]*=", ""));
static GIT_BRANCH_WRITE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^(?:-[dDmMcCfu]$|--(?:delete|move|copy|force|set-upstream-to|unset-upstream|edit-description))",
        "",
    )
});
static GIT_ALONE: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?:--no-pager|--git-dir=.+|--work-tree=.+)$", ""));
static METHOD_EQ: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:-X|--method=)(.+)$", ""));
static API_BODY: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?:-[fF]|--field|--raw-field|--input)", ""));

/// Utilities that only read or print, each with the flags that would let it write or run a command.
fn read_util(cmd: &str) -> Option<&'static [&'static str]> {
    let flags: &'static [&'static str] = match cmd {
        "ls" | "eza" | "tree" | "cat" | "bat" | "head" | "tail" | "grep" | "wc" | "jq" | "pwd"
        | "echo" | "printf" | "cd" | "which" | "file" | "stat" | "du" | "dust" | "date" | "cut"
        | "tr" => &[],
        "rg" => &["--pre"],
        "sort" => &["-o", "--output"],
        "fd" => &["-x", "--exec", "-X", "--exec-batch"],
        "find" => &[
            "-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fprint0", "-fprintf",
            "-fls",
        ],
        _ => return None,
    };

    Some(flags)
}

const GIT_READ: [&str; 21] = [
    "status",
    "log",
    "show",
    "diff",
    "rev-parse",
    "ls-files",
    "ls-remote",
    "blame",
    "describe",
    "shortlog",
    "cat-file",
    "merge-base",
    "grep",
    "fetch",
    "branch",
    "tag",
    "remote",
    "stash",
    "worktree",
    "config",
    "reflog",
];

/// `gh` groups and their read-only subcommands; an empty list allows the group.
fn gh_read(group: &str) -> Option<&'static [&'static str]> {
    let subs: &'static [&'static str] = match group {
        "pr" => &["list", "view", "diff", "checks", "status"],
        "issue" => &["list", "view", "status"],
        "repo" | "workflow" | "release" => &["list", "view"],
        "run" => &["list", "view", "watch"],
        "search" | "status" | "api" => &[],
        "auth" => &["status"],
        "stack" => &["view"],
        _ => return None,
    };

    Some(subs)
}

/// `overbridge` subcommands the orchestrator may run, with the actions allowed (empty: all).
fn overbridge_allowed(sub: &str) -> Option<&'static [&'static str]> {
    let actions: &'static [&'static str] = match sub {
        "status" | "ahead" | "whoami" | "gh" | "next" | "start" | "rm" | "icebox" | "block"
        | "thaw" | "relaunch" | "model" | "send" | "tab" | "go" | "cleanup" | "release" | "up"
        | "layout" | "diff" | "history" | "help" | "--help" | "-h" | "version" | "--version"
        | "ext" => &[],
        "pr" => &["checks"],
        "logs" => &["ls", "tail", "path"],
        "repo" => &["ls", "add"],
        "item" => &["view", "from-branch", "branch", "assigned"],
        "config" => &["get", "check", "show"],
        "worklist" => &["show"],
        "prs" => &["triage"],
        "whip" => &["plan"],
        "guard" => &["propose", "draft", "ls", "show"],
        _ => return None,
    };

    Some(actions)
}

/// JavaScript's `\s`: the characters `/\s/.test` accepts.
fn js_space(ch: char) -> bool {
    matches!(
        ch,
        '\t' | '\n'
            | '\u{b}'
            | '\u{c}'
            | '\r'
            | ' '
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    ) || ('\u{2000}'..='\u{200a}').contains(&ch)
}

fn end_word(words: &mut Vec<String>, word: &mut String, in_word: &mut bool) {
    if *in_word {
        words.push(std::mem::take(word));
    }

    word.clear();
    *in_word = false;
}

fn end_segment(
    segments: &mut Vec<Vec<String>>,
    words: &mut Vec<String>,
    word: &mut String,
    in_word: &mut bool,
) {
    end_word(words, word, in_word);

    if !words.is_empty() {
        segments.push(std::mem::take(words));
    }

    words.clear();
}

/// Why a scan stopped: the guard message for a construct it cannot show safely.
pub(crate) struct Refused(String);

/// The state of a `split_command` scan: the finished segments, the word being read and any open quote.
#[derive(Default)]
struct Scan {
    segments: Vec<Vec<String>>,
    words: Vec<String>,
    word: String,
    in_word: bool,
    quote: Option<char>,
}

impl Scan {
    fn end_word(&mut self) {
        end_word(&mut self.words, &mut self.word, &mut self.in_word);
    }

    fn end_segment(&mut self) {
        end_segment(
            &mut self.segments,
            &mut self.words,
            &mut self.word,
            &mut self.in_word,
        );
    }

    /// Reads the character at `idx`; the index of the next one to read.
    fn step(&mut self, chars: &[char], idx: usize, ch: char) -> Result<usize, Refused> {
        let next = chars.get(idx.saturating_add(1)).copied();

        if self.quote == Some('\'') {
            if ch == '\'' {
                self.quote = None;
            } else {
                self.word.push(ch);
            }

            return Ok(idx.saturating_add(1));
        }

        if ch == '`' || (ch == '$' && next == Some('(')) {
            return Err(Refused(blocked("command substitution")));
        }

        let last = if self.quote == Some('"') {
            self.double_quoted(chars, idx, ch)
        } else {
            self.unquoted(chars, idx, ch)?
        };

        Ok(last.saturating_add(1))
    }

    /// A character inside double quotes; the index of the last character it took.
    fn double_quoted(&mut self, chars: &[char], idx: usize, ch: char) -> usize {
        if ch == '"' {
            self.quote = None;
        } else if ch == '\\' && chars.get(idx.saturating_add(1)).is_some() {
            self.word.extend(chars.get(idx.saturating_add(1)));

            return idx.saturating_add(1);
        } else {
            self.word.push(ch);
        }

        idx
    }

    /// A character outside any quote; the index of the last character it took.
    fn unquoted(&mut self, chars: &[char], idx: usize, ch: char) -> Result<usize, Refused> {
        let next = chars.get(idx.saturating_add(1)).copied();

        match ch {
            '\'' | '"' => {
                self.quote = Some(ch);
                self.in_word = true;
            }
            '\\' if next.is_some() => {
                self.word.extend(next.as_ref());
                self.in_word = true;

                return Ok(idx.saturating_add(1));
            }
            '<' | '>' if next == Some('(') => return Err(Refused(blocked("process substitution"))),
            '<' if next == Some('>') => return Err(Refused(blocked("redirection"))),
            '<' => self.end_word(),
            '>' => return self.output_redirect(chars, idx),
            ';' | '|' | '&' | '\n' => {
                self.end_segment();

                if (ch == '|' || ch == '&') && next == Some(ch) {
                    return Ok(idx.saturating_add(1));
                }
            }
            _ if js_space(ch) => self.end_word(),
            _ => {
                self.word.push(ch);
                self.in_word = true;
            }
        }

        Ok(idx)
    }

    /// A `>` at `idx`: only the safe redirects pass; the index of the last character of the one it read.
    fn output_redirect(&mut self, chars: &[char], idx: usize) -> Result<usize, Refused> {
        let rest: String = chars.get(idx..).unwrap_or_default().iter().collect();
        let Some(safe) = SAFE_REDIRECT.find(&rest) else {
            return Err(Refused(blocked("redirection to a file")));
        };

        // the `2` of `2>&1` names a descriptor, not an argument
        if self.in_word && self.word.len() == 1 && self.word.chars().all(|dir| dir.is_ascii_digit())
        {
            self.word.clear();
            self.in_word = false;
        }

        self.end_word();

        Ok(idx.saturating_add(
            rest.get(..safe.end())
                .map_or(1, |text| text.chars().count())
                .saturating_sub(1),
        ))
    }
}

/// `splitCommand`: simple commands as word lists, or the reason the command cannot be shown safely.
pub(crate) fn split_command(cmd: &str) -> Result<Vec<Vec<String>>, Refused> {
    let chars: Vec<char> = cmd.chars().collect();
    let mut scan = Scan::default();
    let mut idx = 0;

    while let Some(&ch) = chars.get(idx) {
        idx = scan.step(&chars, idx, ch)?;
    }

    if scan.quote.is_some() {
        return Err(Refused(blocked("an unterminated quote")));
    }

    scan.end_segment();

    Ok(scan.segments)
}

fn has_positional(args: &[String]) -> bool {
    args.iter().any(|arg| !arg.starts_with('-'))
}

/// `git branch` and `git tag` read only when they list and write nothing.
fn branch_read_only(rest: &[String]) -> bool {
    let listing = rest.iter().any(|arg| arg == "--list" || arg == "-l");
    let writes = rest.iter().any(|arg| GIT_BRANCH_WRITE.find(arg).is_some());

    !writes && (listing || !has_positional(rest))
}

/// Whether the read-only verb `verb` runs with these arguments.
fn git_verb_allowed(verb: &str, rest: &[String]) -> bool {
    let sub = rest.first().map(String::as_str);

    match verb {
        "branch" | "tag" => branch_read_only(rest),
        "remote" => matches!(sub, None | Some("-v" | "show" | "get-url")),
        "stash" => matches!(sub, Some("list" | "show")),
        "worktree" => sub == Some("list"),
        "config" => rest.iter().any(|arg| {
            ["--get", "--get-all", "--get-regexp", "--list", "-l"].contains(&arg.as_str())
        }),
        "reflog" => sub.is_none_or(|sub_arg| sub_arg == "show" || sub_arg.starts_with('-')),
        "fetch" => !rest.iter().any(|arg| arg.contains(':')),
        _ => true,
    }
}

fn git_verb_reason(verb: &str, rest: &[String]) -> Option<String> {
    if git_verb_allowed(verb, rest) {
        return None;
    }

    Some(blocked(&format!(
        "`git {}`",
        std::iter::once(verb)
            .chain(rest.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
    )))
}

fn git_reason(args: &[String]) -> Option<String> {
    let mut at = 0;

    while let Some(arg) = args
        .get(at)
        .map(String::as_str)
        .filter(|arg| arg.starts_with('-'))
    {
        if matches!(arg, "-C" | "--git-dir" | "--work-tree") {
            at = at.saturating_add(2);
        } else if GIT_ALONE.find(arg).is_some() {
            at = at.saturating_add(1);
        } else {
            return Some(blocked(&format!("`git {arg}`")));
        }
    }

    let verb = args.get(at).map(String::as_str);

    match verb {
        Some(value) if GIT_READ.contains(&value) => {
            git_verb_reason(value, args.get(at.saturating_add(1)..).unwrap_or_default())
        }
        Some(value)
            if crate::shared_git::rebasing(
                value,
                args.get(at.saturating_add(1)..).unwrap_or_default(),
                None,
            ) =>
        {
            Some(format!(
                "{} ({START_HINT})",
                crate::shared_git::SHARED_REBASE
            ))
        }
        _ => Some(blocked(&format!("`git {}`", verb.unwrap_or("")))),
    }
}

fn gh_api_reason(args: &[String]) -> Option<String> {
    let method_at = args.iter().position(|arg| arg == "-X" || arg == "--method");
    let method = method_at.map_or_else(
        || {
            args.iter().find_map(|arg| {
                METHOD_EQ
                    .find(arg)
                    .and_then(|matched| {
                        matched
                            .group(1)
                            .and_then(|rest| arg.get(rest))
                            .map(str::to_owned)
                    })
                    .filter(|sub_arg| !sub_arg.is_empty())
            })
        },
        |idx| args.get(idx.saturating_add(1)).cloned(),
    );

    if let Some(matched) = method.filter(|matched| !matched.eq_ignore_ascii_case("GET")) {
        return Some(blocked(&format!("`gh api --method {matched}`")));
    }

    if args.iter().any(|arg| API_BODY.find(arg).is_some()) {
        return Some(blocked("`gh api` with a request body"));
    }

    None
}

fn gh_reason(args: &[String]) -> Option<String> {
    let group = args.first().map(String::as_str);

    if group == Some("api") {
        return gh_api_reason(args.get(1..).unwrap_or_default());
    }

    let sub = args.get(1).map_or("", String::as_str);
    let allowed = group
        .and_then(gh_read)
        .filter(|subs| subs.is_empty() || subs.contains(&sub));

    if allowed.is_some() {
        return None;
    }

    Some(blocked(&format!(
        "`gh {}`",
        args.iter()
            .take(2)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ")
    )))
}

fn overbridge_reason(args: &[String]) -> Option<String> {
    let sub = args.first().map(String::as_str);
    let action = args.get(1).map_or("", String::as_str);

    if sub == Some("relaunch")
        && args
            .iter()
            .any(|arg| arg == "--" || arg == "--env" || arg.starts_with("--env="))
    {
        return Some("an agent can relaunch only with --no-code-mode and --chrome; --env and agent arguments are for the user".to_owned());
    }

    let allowed = sub
        .and_then(overbridge_allowed)
        .filter(|actions| actions.is_empty() || actions.contains(&action));

    if allowed.is_some() {
        return None;
    }

    Some(blocked(&format!(
        "`overbridge {}`",
        args.iter()
            .take(2)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ")
    )))
}

fn segment_reason(words: &[String]) -> Option<String> {
    // leading `VAR=value` words only set the environment of the command after them
    let at = words.iter().position(|word| ASSIGN.find(word).is_none())?;
    let program = words.get(at)?.rsplit('/').next().unwrap_or_default();
    let args = words.get(at.saturating_add(1)..).unwrap_or_default();

    match program {
        "git" => return git_reason(args),
        "gh" => return gh_reason(args),
        "gs" => {
            return gh_reason(
                &std::iter::once("stack".to_owned())
                    .chain(args.iter().cloned())
                    .collect::<Vec<_>>(),
            );
        }
        "overbridge" | "ws" => return overbridge_reason(args),
        _ => {}
    }

    let Some(flags) = read_util(program) else {
        return Some(blocked(&format!("`{program}`")));
    };

    args.iter()
        .find(|arg| {
            flags.iter().any(|file| {
                arg.as_str() == *file
                    || arg
                        .strip_prefix(file)
                        .is_some_and(|rest| rest.starts_with('='))
            })
        })
        .map(|bad| blocked(&format!("`{program} {bad}`")))
}

fn is_root_config(ctx: &OrchCtx, cwd: &Path, path: &str) -> bool {
    real_path(&expand_in(&ctx.home, cwd, path)) == root_config(&ctx.root)
}

fn writes_plan(ctx: &OrchCtx, cwd: &Path, target: Option<&str>) -> bool {
    let Some(target) = target.filter(|text| !text.is_empty()) else {
        return false;
    };

    is_inside(
        &real_path(&resolve(cwd, &expand_in(&ctx.home, cwd, target))),
        &real_path(&ctx.plans_dir),
    )
}

fn own_tool(tool: &str) -> bool {
    tool.strip_prefix("mcp__overbridge__")
        .is_some_and(native::orchestrator_may)
}

/// `checkOrchestrator`: [`Verdict::Block`] with the reason, [`Verdict::Advice`] for an allowed call with a native-tools nudge, else [`Verdict::Allow`].
#[must_use]
pub fn check(input: &hook::Input, ctx: &OrchCtx) -> Verdict {
    let tool = input.tool_name.as_deref().unwrap_or_default();
    let cwd = PathBuf::from(input.cwd.as_deref().unwrap_or("/"));
    let target = input
        .tool_input
        .as_ref()
        .and_then(|text| text.get("file_path"))
        .and_then(serde_json::Value::as_str);

    if tool == "Bash" {
        let command = input
            .tool_input
            .as_ref()
            .and_then(|text| text.get("command"))
            .map_or_else(String::new, js_string);
        let segments = match split_command(&command) {
            Ok(sub_arg) => sub_arg,
            Err(Refused(reason)) => return Verdict::Block(reason),
        };
        let refused = segments.iter().find_map(|sub_arg| segment_reason(sub_arg));

        if let Some(refused) = &refused {
            if segments
                .iter()
                .flatten()
                .any(|word| word.ends_with("config.yml") && is_root_config(ctx, &cwd, word))
            {
                return Verdict::Block(format!("{refused} {PROPOSE_HINT}"));
            }

            return Verdict::Block(refused.clone());
        }

        let invocations: Vec<Vec<String>> = command_invocations(&command)
            .into_iter()
            .filter(|ch| matches!(ch.program.as_str(), "overbridge" | "ws"))
            .map(|ch| ch.args)
            .collect();
        let value = native::verdict(
            &invocations,
            &Policy {
                mode: ctx.native,
                allow: &ctx.native_allow,
                who: Who::Orchestrator,
                loaded: ctx.native_loaded,
            },
        );

        return match (value.block, value.advice) {
            (Some(right), _) => Verdict::Block(right),
            (None, Some(arg)) => Verdict::Advice(arg),
            (None, None) => Verdict::Allow,
        };
    }

    let writes = matches!(tool, "Write" | "Edit" | "MultiEdit");

    if writes && writes_plan(ctx, &cwd, target) {
        return Verdict::Allow;
    }

    if writes && target.is_some_and(|text| is_root_config(ctx, &cwd, text)) {
        return Verdict::Block(format!(
            "{} {PROPOSE_HINT}",
            blocked(&format!("the {tool} tool"))
        ));
    }

    if ALLOWED_TOOLS.contains(&tool) || MCP_READ.find(tool).is_some() || own_tool(tool) {
        return Verdict::Allow;
    }

    Verdict::Block(blocked(&format!(
        "the {} tool",
        if tool.is_empty() { "unnamed" } else { tool }
    )))
}

/// JavaScript's `String(value)` for a JSON value.
fn js_string(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(sub_arg) => sub_arg.clone(),
        serde_json::Value::Null => "null".to_owned(),
        other @ (serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::Array(_)
        | serde_json::Value::Object(_)) => other.to_string(),
    }
}
