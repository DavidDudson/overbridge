//! The orchestration tab's guard.
//! The guard fails closed: anything outside an allow list, including an unknown tool, command or shell construct, is refused.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ob_fs::is_read_only;
use ob_proto::hook;
use ob_shellview::js::re;
use ob_shellview::{blank_comment_quotes, command_invocations};
use regress::Regex;

use crate::native::{self, Policy, Who};
use crate::paths::{expand_in, is_inside, real_path, resolve};
use crate::tools::{NativeMode, Verdict, root_config};

pub const START_HINT: &str = "All work happens in a workspace. Start one with the `start` tool (`overbridge start <repo> <id> --prompt \"<the request>\"`). If there is no item yet, use `task` and `prompt` (`overbridge start <repo> --task <slug> --prompt \"<the request>\"`).";

const PROPOSE_HINT: &str = "Do not edit the root config.yml, and do not ask the user to edit it. Propose each change (a guard rule, a default, any root-only block) with the `guard_propose` tool (`overbridge guard propose --why <reason> --diff <unified diff of config.yml>`). The user applies it with `overbridge guard apply <id>`.";

const PROPOSE_SOURCE_HINT: &str = "The root config.yml is read-only: do not edit it. Propose each change (a guard rule, a default, any root-only block) with the `guard_propose` tool (`overbridge guard propose --why <reason> --diff <unified diff of config.yml>`). Then ask the user to make that change in the source that generates the file (their OS or dotfiles configuration), and show them the diff.";

fn propose_hint(ctx: &OrchCtx) -> &'static str {
    if is_read_only(&root_config(&ctx.root)) {
        PROPOSE_SOURCE_HINT
    } else {
        PROPOSE_HINT
    }
}

fn blocked(what: &str) -> String {
    format!("the orchestrator only coordinates, so {what} is not allowed here. {START_HINT}")
}

#[derive(Debug, Clone)]
pub struct OrchCtx {
    pub root: PathBuf,
    /// The one place the orchestrator may write.
    pub plans_dir: PathBuf,
    pub home: PathBuf,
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

const READ_VERBS: [&str; 8] = [
    "get", "search", "list", "read", "fetch", "view", "lookup", "find",
];
const WRITE_VERBS: [&str; 29] = [
    "add", "approve", "archive", "cancel", "clear", "close", "create", "delete", "destroy", "edit",
    "execute", "insert", "mark", "merge", "move", "patch", "post", "publish", "put", "remove",
    "rename", "replace", "reset", "run", "send", "set", "update", "upsert", "write",
];
const JOINERS: [&str; 3] = ["and", "or", "then"];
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

/// Read-or-print utilities, each with the flags that would let it write or run a command.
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

/// An empty list allows the whole group.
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

/// An empty action list allows all.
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

/// JavaScript's `\s`.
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

pub(crate) struct Refused(String);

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

    /// Returns the index of the next character to read.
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

    /// Returns the index of the last character taken.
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

    /// Returns the index of the last character taken.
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

    /// Only safe redirects pass; returns the index of the last character read.
    fn output_redirect(&mut self, chars: &[char], idx: usize) -> Result<usize, Refused> {
        let rest: String = chars.get(idx..).unwrap_or_default().iter().collect();
        let Some(safe) = SAFE_REDIRECT.find(&rest) else {
            return Err(Refused(blocked("redirection to a file")));
        };

        // the `2` of `2>&1` is a descriptor, not an argument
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

/// `git branch` and `git tag` pass only when they list and write nothing.
fn branch_read_only(rest: &[String]) -> bool {
    let listing = rest.iter().any(|arg| arg == "--list" || arg == "-l");
    let writes = rest.iter().any(|arg| GIT_BRANCH_WRITE.find(arg).is_some());

    !writes && (listing || !has_positional(rest))
}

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

#[derive(Default)]
struct ApiCall {
    methods: Vec<String>,
    body: bool,
}

impl ApiCall {
    fn long(&mut self, long: &str, words: &mut std::slice::Iter<'_, String>) {
        let (name, value) = long
            .split_once('=')
            .map_or((long, None), |(name, value)| (name, Some(value)));

        match name {
            "method" => self
                .methods
                .extend(value.map(str::to_owned).or_else(|| words.next().cloned())),
            "field" | "raw-field" | "input" => self.body = true,
            _ => {}
        }
    }

    fn short(&mut self, cluster: &str, words: &mut std::slice::Iter<'_, String>) {
        let Some((at, flag)) = cluster
            .char_indices()
            .find(|(_, flag)| matches!(flag, 'X' | 'f' | 'F' | 'H' | 'p' | 'q' | 't'))
        else {
            return;
        };
        let rest = cluster.get(at.saturating_add(1)..).unwrap_or_default();
        let value = rest.strip_prefix('=').unwrap_or(rest);

        match flag {
            'X' if value.is_empty() => self.methods.extend(words.next().cloned()),
            'X' => self.methods.push(value.to_owned()),
            'f' | 'F' => self.body = true,
            _ => {}
        }
    }
}

fn api_call(args: &[String]) -> ApiCall {
    let mut call = ApiCall::default();
    let mut words = args.iter();

    while let Some(arg) = words.next() {
        if let Some(long) = arg.strip_prefix("--") {
            call.long(long, &mut words);
        } else if let Some(cluster) = arg.strip_prefix('-') {
            call.short(cluster, &mut words);
        }
    }

    call
}

fn gh_api_reason(args: &[String]) -> Option<String> {
    let call = api_call(args);

    if let Some(method) = call
        .methods
        .iter()
        .find(|method| !method.eq_ignore_ascii_case("GET"))
    {
        return Some(blocked(&format!("`gh api --method {method}`")));
    }

    call.body.then(|| blocked("`gh api` with a request body"))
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
    // leading `VAR=value` words only set the environment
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

fn name_words(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut lower = false;

    for ch in name.chars() {
        if !ch.is_ascii_alphanumeric() || (lower && ch.is_ascii_uppercase()) {
            words.push(String::new());
        }

        lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();

        if ch.is_ascii_alphanumeric()
            && let Some(word) = words.last_mut()
        {
            word.push(ch.to_ascii_lowercase());
        }
    }

    words.retain(|word| !word.is_empty());
    words
}

fn mcp_read(tool: &str) -> bool {
    let Some((_, name)) = tool
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
    else {
        return false;
    };
    let words = name_words(name);

    words
        .first()
        .is_some_and(|verb| READ_VERBS.contains(&verb.as_str()))
        && !words.windows(2).any(|pair| {
            matches!(pair, [joiner, verb]
                if JOINERS.contains(&joiner.as_str()) && WRITE_VERBS.contains(&verb.as_str()))
        })
}

fn own_tool(tool: &str) -> bool {
    tool.strip_prefix("mcp__overbridge__")
        .is_some_and(native::orchestrator_may)
}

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
        let command = blank_comment_quotes(&command);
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
                return Verdict::Block(format!("{refused} {}", propose_hint(ctx)));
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
            "{} {}",
            blocked(&format!("the {tool} tool")),
            propose_hint(ctx)
        ));
    }

    if ALLOWED_TOOLS.contains(&tool) || mcp_read(tool) || own_tool(tool) {
        return Verdict::Allow;
    }

    Verdict::Block(blocked(&format!(
        "the {} tool",
        if tool.is_empty() { "unnamed" } else { tool }
    )))
}

/// JavaScript's `String(value)`.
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
