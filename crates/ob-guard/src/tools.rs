//! The path and tool rules: what a `Read`, `Glob`, `Grep`, `LS`, `Write`, `Edit`, `MultiEdit` or `NotebookEdit`
//! call may touch; a Bash call goes to `bash.rs`.

use ob_shellview::Vocabulary;
use std::path::{Path, PathBuf};

use ob_fs::is_read_only;

use crate::gh_direct::GhDirect;
use crate::local_dirs::{Reach, glob_base};

use ob_proto::hook;
use serde_json::{Map, Value};

use crate::config::Deny;
use crate::paths::{expand_in, is_inside, join, real_path};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Block(String),
    /// Allowed, with `additionalContext` for the agent (native-tools nudge), never a refusal.
    Advice(String),
    /// A rule not decided in this run (the gh-read record is not kept).
    Deferred(&'static str),
}

#[derive(Debug, Clone, Default)]
pub struct Ctx {
    pub root: PathBuf,
    pub ws: String,
    pub home: PathBuf,
    pub read_paths: Vec<String>,
    pub local: crate::local_dirs::LocalAccess,
    /// `false` takes the root config.yml off the read tools' list.
    pub read_root_config: Option<bool>,
    pub setting: Setting,
    pub deny: Vec<Deny>,
    /// The linked providers' [`ob_provider::Facts::bot_reviewers`].
    pub bot_reviewers: Vec<&'static str>,
    /// Whether direct GitHub access is refused.
    pub gh_direct: GhDirect,
    /// `guard.require-check`: programs a Bash call may run only inside `overbridge check`.
    pub require_check: Vec<String>,
    /// `guard.require-check-scripts`: package scripts that go through `overbridge check` too.
    pub require_check_scripts: Vec<String>,
    /// `check-wake.enabled`: a call that waits on a check is refused.
    pub check_wake: bool,
    /// A check's Bash call may not set a shorter timeout than this; `None` when none applies.
    pub check_call_ms: Option<u64>,
    /// `None` when the state cannot be read.
    pub repos: Option<Vec<String>>,
    /// `native-tools.mode`.
    pub native: NativeMode,
    /// `native-tools.allow`: CLI forms Bash keeps.
    pub native_allow: Vec<String>,
    /// The `.mcp` marker names a live process.
    pub native_loaded: bool,
    /// `gh-bulk.nudge`.
    pub gh_nudge: GhNudge,
    /// `ob_proc::next_major`: raw job-log reads and hand-written Copilot requests are refused,
    /// unless `gh-bulk.nudge` is off.
    pub next_major: bool,
    pub ship_ask: Option<&'static str>,
    /// `guard.browser-mcp`: may the agent call the `chrome-devtools` MCP server that drives its browser panel.
    pub browser_mcp: BrowserMcp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Setting {
    #[default]
    Own,
    Review,
}

impl From<bool> for Setting {
    fn from(review: bool) -> Self {
        if review { Self::Review } else { Self::Own }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum GhNudge {
    #[default]
    Off,
    /// The caller must not write the guard's record, so no read is judged.
    Unrecorded,
    Record(crate::gh_nudge::Nudge),
}

/// `guard.browser-mcp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BrowserMcp {
    #[default]
    Off,
    On,
}

impl From<bool> for BrowserMcp {
    fn from(on: bool) -> Self {
        if on { Self::On } else { Self::Off }
    }
}

/// `native-tools.mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NativeMode {
    #[default]
    Off,
    Nudge,
    Ban,
}

const WRITE_TOOLS: [&str; 4] = ["Write", "Edit", "MultiEdit", "NotebookEdit"];
const READ_TOOLS: [&str; 4] = ["Read", "Glob", "Grep", "LS"];
const PATH_KEYS: [&str; 3] = ["file_path", "path", "notebook_path"];

const ASK_TOOL: &str = "AskUserQuestion";
const BASH_TOOL: &str = "Bash";
const BROWSER_MCP_PREFIX: &str = "mcp__chrome-devtools__";
const BROWSER_MCP_REASON: &str = "Driving the browser panel through chrome-devtools is off. The root config.yml needs `guard.browser-mcp: true`.";
const GLOB_TOOL: &str = "Glob";
const READ_TOOL: &str = "Read";
const REPL_TOOL: &str = "REPL";

pub(crate) const PROPOSE_CALL: &str = "the `guard_propose` tool (`overbridge guard propose --why <reason> --diff <unified diff of config.yml>`)";

/// For a config that cannot be written, where no proposal is made.
pub(crate) const SOURCE_HINT: &str = "The root config.yml is read-only: do not edit it or propose a change to it. Ask the user to make the change in the source that generates the file (their OS or dotfiles configuration), and show them the diff.";

pub(crate) fn propose_hint(root: &Path) -> String {
    if is_read_only(&root_config(root)) {
        return format!(
            "{SOURCE_HINT} A blocked command goes through `overbridge request` instead."
        );
    }

    format!(
        "The root config.yml is the user's: propose the change with {PROPOSE_CALL}, and the user applies it. A blocked command goes through `overbridge request` instead."
    )
}

fn browser_refusal(root: &Path) -> String {
    let how = if is_read_only(&root_config(root)) {
        SOURCE_HINT
    } else {
        "Propose it with the `guard_propose` tool. The user applies it."
    };

    format!("{BROWSER_MCP_REASON} {how}")
}

fn string_field<'a>(ti: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    ti.get(key).and_then(Value::as_str)
}

pub(crate) fn root_config(root: &Path) -> PathBuf {
    real_path(&join(&real_path(root), &["config.yml"]))
}

/// Every path is resolved: symlinks followed, `~` from home, relative paths from the call's folder.
pub(crate) struct Scope<'a> {
    pub(crate) ctx: &'a Ctx,
    pub(crate) vocabulary: Vocabulary,
    pub(crate) ws_path: PathBuf,
    /// Only when not reached through a symlink: `tmp/ws1 -> ws2` would hand ws1 the other workspace's scratch.
    tmp_path: Option<PathBuf>,
    root_path: PathBuf,
    readable: Vec<PathBuf>,
    /// The workspace folder when the payload names none.
    cwd: PathBuf,
}

impl<'a> Scope<'a> {
    pub(crate) fn new(input: &hook::Input, ctx: &'a Ctx, vocabulary: Vocabulary) -> Self {
        let root_path = real_path(&ctx.root);
        let ws_path = real_path(&join(&ctx.root, &[&ctx.ws]));
        let tmp_expected = join(&root_path, &[".overbridge", "tmp", &ctx.ws]);
        let tmp_path = (real_path(&join(&ctx.root, &[".overbridge", "tmp", &ctx.ws]))
            == tmp_expected)
            .then_some(tmp_expected);
        let cwd = input
            .cwd
            .as_deref()
            .map_or_else(|| ws_path.clone(), PathBuf::from);
        let readable = ctx
            .read_paths
            .iter()
            .map(|path| expand_in(&ctx.home, &cwd, path))
            .collect();

        Self {
            ctx,
            vocabulary,
            ws_path,
            tmp_path,
            root_path,
            readable,
            cwd,
        }
    }

    pub(crate) fn expand_in(&self, dir: &Path, path: &str) -> PathBuf {
        expand_in(&self.ctx.home, dir, path)
    }

    pub(crate) fn expand(&self, path: &str) -> PathBuf {
        self.expand_in(&self.cwd, path)
    }

    /// Absolute, no symlink followed, for messages.
    fn named(&self, path: &str) -> PathBuf {
        crate::paths::named_in(&self.ctx.home, &self.cwd, path)
    }

    pub(crate) fn cwd(&self) -> PathBuf {
        self.expand(&self.cwd.to_string_lossy())
    }

    fn in_tmp(&self, abs: &Path) -> bool {
        self.tmp_path
            .as_deref()
            .is_some_and(|tmp| is_inside(abs, tmp))
    }

    /// Whether `path`, as something outside the guard wrote it, is in this workspace or its scratch folder.
    pub(crate) fn own(&self, path: &Path) -> bool {
        let real = self.expand(&path.to_string_lossy());

        is_inside(&real, &self.ws_path) || self.in_tmp(&real)
    }

    /// Under the root outside this workspace and its scratch folder; unlike [`Self::foreign`], `read-paths` do not relax it.
    pub(crate) fn shared(&self, abs: &Path) -> bool {
        is_inside(abs, &self.root_path) && !is_inside(abs, &self.ws_path) && !self.in_tmp(abs)
    }

    pub(crate) fn under_root(&self, abs: &Path) -> bool {
        is_inside(abs, &self.root_path)
    }

    /// `read-paths` only relax reads, never writes.
    pub(crate) fn foreign(&self, abs: &Path) -> bool {
        is_inside(abs, &self.root_path)
            && !is_inside(abs, &self.ws_path)
            && !self.in_tmp(abs)
            && !self.readable.iter().any(|dir| is_inside(abs, dir))
    }
}

/// The `gh` command a `gh_pr_*` or `gh_stack_submit` tool call runs, for the rules that read commands.
pub(crate) fn pr_tool_command(tool: &str, input: &Map<String, Value>) -> Option<String> {
    if tool == "mcp__overbridge__gh_stack_submit" {
        return Some("gh stack submit".to_owned());
    }
    let verb = tool.strip_prefix("mcp__overbridge__gh_pr_")?;
    // quoted only when a shell would need it, so deny rules match as they do on `gh`
    let quoted = |text: &str| {
        let plain = |ch: char| ch.is_ascii_alphanumeric() || "_./:=@,-".contains(ch);

        if !text.is_empty() && text.chars().all(plain) {
            text.to_owned()
        } else {
            format!("'{}'", text.replace('\'', r"'\''"))
        }
    };
    let word = |value: &Value| value.as_str().map_or_else(|| value.to_string(), quoted);
    // trimmed as the MCP converter trims a numeric positional
    let number = input.get("number").map(|value| {
        value.as_str().map_or_else(
            || value.to_string(),
            |text| quoted(ob_shellview::js::trim(text)),
        )
    });
    let flags = input
        .iter()
        .filter(|(name, _)| !matches!(name.as_str(), "number" | "in"))
        .filter_map(|(name, value)| {
            value.as_bool().map_or_else(
                || Some(format!("--{name} {}", word(value))),
                |on| on.then(|| format!("--{name}")),
            )
        });

    Some(
        ["gh pr".to_owned(), verb.to_owned()]
            .into_iter()
            .chain(number)
            .chain(flags)
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// A payload with no `cwd` runs in the workspace folder.
#[must_use]
pub fn check(input: &hook::Input, ctx: &Ctx, vocabulary: Vocabulary) -> Verdict {
    let verdict = rules(input, ctx, vocabulary);

    if !ctx.next_major || matches!(verdict, Verdict::Block(_)) {
        return verdict;
    }

    crate::private::refusal(input, ctx, vocabulary).map_or(verdict, Verdict::Block)
}

fn rules(input: &hook::Input, ctx: &Ctx, vocabulary: Vocabulary) -> Verdict {
    let scope = Scope::new(input, ctx, vocabulary);
    let tool = input.tool_name.as_deref().unwrap_or("");
    let empty = Map::new();
    let ti = input.tool_input.as_ref().unwrap_or(&empty);

    if tool == ASK_TOOL {
        return match ctx.ship_ask {
            Some(reason) if crate::ship_ask::asks_to_ship(ti) => Verdict::Block(reason.to_owned()),
            _ => Verdict::Allow,
        };
    }

    if tool.starts_with(BROWSER_MCP_PREFIX) {
        return match ctx.browser_mcp {
            BrowserMcp::On => Verdict::Allow,
            BrowserMcp::Off => Verdict::Block(browser_refusal(&ctx.root)),
        };
    }

    if tool == BASH_TOOL {
        return crate::bash::check(input, &scope);
    }

    if tool == FETCH_TOOL
        && ctx.gh_direct == GhDirect::Refused
        && let Some(reason) = fetch_refusal(ti)
    {
        return Verdict::Block(reason);
    }

    if tool == REPL_TOOL && ctx.check_wake {
        return string_field(ti, "code")
            .and_then(crate::refusals::script_wait_refusal)
            .map_or(Verdict::Allow, |reason| Verdict::Block(reason.to_owned()));
    }

    if mcp_comment(tool) {
        let named = string_field(ti, "owner")
            .zip(string_field(ti, "repo"))
            .map(|(owner, repo)| format!("{owner}/{repo}"));

        if let Some(why) =
            crate::bash::comment_refusal(ctx, named.into_iter().collect(), vocabulary)
        {
            return Verdict::Block(why.to_owned());
        }
    }

    if let Some(command) = pr_tool_command(tool, ti) {
        return crate::bash::pr_write_refusal(&command, ctx, vocabulary)
            .map_or(Verdict::Allow, Verdict::Block);
    }

    let is_write = WRITE_TOOLS.contains(&tool);

    if !is_write && !READ_TOOLS.contains(&tool) {
        return Verdict::Allow;
    }

    path_verdict(tool, ti, &scope, is_write)
}

/// The verdict on the paths a file tool names.
fn path_verdict(tool: &str, ti: &Map<String, Value>, scope: &Scope<'_>, is_write: bool) -> Verdict {
    let ctx = scope.ctx;
    let root_cfg = root_config(&ctx.root);
    let reads_root_config = ctx.read_root_config != Some(false) && ctx.setting == Setting::Own;
    let readable_root = reads_root_config.then_some(root_cfg.as_path());

    for path in &tool_paths(tool, ti) {
        let abs = scope.expand(path);
        let named = scope.named(path);
        let refusal = if is_write {
            write_refusal(tool, scope, &abs, &named, &root_cfg)
        } else {
            read_refusal(scope, &abs, &named, readable_root)
                .or_else(|| local_refusal(tool, scope, path, abs))
        };

        if let Some(reason) = refusal {
            return Verdict::Block(reason);
        }
    }

    Verdict::Allow
}

fn local_refusal(tool: &str, scope: &Scope<'_>, path: &str, abs: PathBuf) -> Option<String> {
    let reach = if tool == READ_TOOL {
        Reach::File
    } else {
        Reach::Search
    };
    let abs = if tool == GLOB_TOOL {
        scope.expand(&glob_base(path))
    } else {
        abs
    };

    crate::local_dirs::refusal(scope, &abs, reach)
}

/// A GitHub, Jira or Atlassian MCP tool that writes a comment or a review.
fn mcp_comment(tool: &str) -> bool {
    tool.strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
        .is_some_and(|(server, verb)| {
            let server = server.to_ascii_lowercase();
            let verb = verb.to_ascii_lowercase();

            ["github", "jira", "atlassian"]
                .iter()
                .any(|name| server.contains(name))
                && ["comment", "review", "reply"]
                    .iter()
                    .any(|word| verb.contains(word))
                && ![
                    "get",
                    "list",
                    "search",
                    "request",
                    "resolve",
                    "unresolve",
                    "delete",
                    "dismiss",
                ]
                .iter()
                .any(|read| verb.starts_with(read))
        })
}

pub(crate) const FETCH_TOOL: &str = "WebFetch";

pub(crate) fn fetch_refusal(ti: &Map<String, Value>) -> Option<String> {
    let url = string_field(ti, "url")?.to_owned();

    crate::gh_direct::refused_request(&[url])
}

fn tool_paths(tool: &str, ti: &Map<String, Value>) -> Vec<String> {
    let mut paths: Vec<String> = PATH_KEYS
        .iter()
        .filter_map(|key| string_field(ti, key))
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect();

    if let Some(listed) = ti.get("paths").and_then(Value::as_array) {
        paths.extend(listed.iter().filter_map(Value::as_str).map(str::to_owned));
    }

    if tool == GLOB_TOOL
        && let Some(pattern) = string_field(ti, "pattern")
    {
        if pattern.starts_with(['~', '/']) {
            paths.push(pattern.to_owned());
        } else if pattern.split('/').any(|part| part == "..") {
            let base = string_field(ti, "path").unwrap_or(".");

            paths.push(format!("{base}/{}", glob_base(pattern)));
        }
    }

    paths
}

fn write_refusal(
    tool: &str,
    scope: &Scope<'_>,
    abs: &Path,
    named: &Path,
    root_cfg: &Path,
) -> Option<String> {
    let ws_path = &scope.ws_path;

    if !is_inside(abs, ws_path) && !scope.in_tmp(abs) {
        let hint = if abs == root_cfg {
            format!(". {}", propose_hint(&scope.ctx.root))
        } else {
            String::new()
        };

        return Some(format!(
            "{tool} on {} is outside workspace {} ({}){hint}",
            named.display(),
            scope.ctx.ws,
            ws_path.display()
        ));
    }

    [".claude", ".agents"]
        .into_iter()
        .find(|dir| is_inside(abs, &ws_path.join(dir)))
        .map(|dir| format!("workspace {dir} config is managed by overbridge"))
}

/// `readable_root` is the root config when reads of it are allowed.
fn read_refusal(
    scope: &Scope<'_>,
    abs: &Path,
    named: &Path,
    readable_root: Option<&Path>,
) -> Option<String> {
    (scope.foreign(abs) && readable_root != Some(abs)).then(|| {
        format!(
            "{} is outside workspace {}. Only {} is accessible",
            named.display(),
            scope.ctx.ws,
            scope.ws_path.display()
        )
    })
}

#[cfg(test)]
mod tests {
    const WORDS: Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn ctx(root: &Path) -> Ctx {
        Ctx {
            root: root.to_path_buf(),
            ws: "ws1".into(),
            home: PathBuf::from("/home/u"),
            read_paths: vec![],
            read_root_config: None,
            setting: Setting::Own,
            ..Ctx::default()
        }
    }

    #[rstest::rstest]
    #[case::next(true, "https://api.github.com/repos/o/r", true)]
    #[case::stable(false, "https://api.github.com/repos/o/r", false)]
    #[case::website(true, "https://github.com/o/r", false)]
    fn an_api_fetch_is_refused_only_on_the_next_major(
        #[case] next_major: bool,
        #[case] url: &str,
        #[case] refused: bool,
    ) {
        let ctx = Ctx {
            gh_direct: next_major.into(),
            ..ctx(Path::new("/w"))
        };
        let verdict = check(&call("WebFetch", &json!({ "url": url })), &ctx, WORDS);

        assert_eq!(matches!(verdict, Verdict::Block(_)), refused, "{verdict:?}");
    }

    #[rstest::rstest]
    #[case::next(true, GhNudge::Unrecorded, "gh run view --job 7 --log", true)]
    #[case::stable(
        false,
        GhNudge::Unrecorded,
        "gh api repos/o/r/actions/jobs/7/logs",
        false
    )]
    #[case::nudge_off(true, GhNudge::Off, "gh api repos/o/r/actions/jobs/7/logs", false)]
    fn a_raw_job_log_read_is_refused_only_on_the_next_major(
        #[case] next_major: bool,
        #[case] gh_nudge: GhNudge,
        #[case] cmd: &str,
        #[case] refused: bool,
    ) {
        let ctx = Ctx {
            gh_nudge,
            next_major,
            ..ctx(Path::new("/w"))
        };
        let verdict = check(&call("Bash", &json!({ "command": cmd })), &ctx, WORDS);
        let said = matches!(&verdict, Verdict::Block(why) if why.contains("overbridge ci logs app --job 7"));

        assert_eq!(said, refused, "{verdict:?}");
    }

    #[rstest::rstest]
    #[case::next(true, true)]
    #[case::stable(false, false)]
    fn a_hand_written_copilot_request_is_refused_only_on_the_next_major(
        #[case] next_major: bool,
        #[case] refused: bool,
    ) {
        let ctx = Ctx {
            bot_reviewers: ob_provider_copilot::PROVIDER.facts.bot_reviewers.to_vec(),
            gh_nudge: GhNudge::Unrecorded,
            next_major,
            ..ctx(Path::new("/w"))
        };
        let cmd = "gh api repos/{owner}/{repo}/pulls/7/requested_reviewers -f reviewers[]=Copilot";
        let verdict = check(&call("Bash", &json!({ "command": cmd })), &ctx, WORDS);
        let said = format!("{verdict:?}").contains("overbridge pr request-reviews app --pr 7");
        let blocked = matches!(verdict, Verdict::Block(_));

        assert_eq!((said, blocked), (true, refused), "{verdict:?}");
    }

    #[rstest::rstest]
    #[case::next(true, true)]
    #[case::stable(false, false)]
    fn skipping_the_push_scan_is_refused_only_on_the_next_major(
        #[case] next_major: bool,
        #[case] refused: bool,
    ) {
        let ctx = Ctx {
            next_major,
            ..ctx(Path::new("/w"))
        };
        let verdict = check(
            &call("Bash", &json!({ "command": "git push --no-verify" })),
            &ctx,
            WORDS,
        );

        assert_eq!(matches!(verdict, Verdict::Block(_)), refused, "{verdict:?}");
    }

    fn call(tool: &str, input: &Value) -> hook::Input {
        serde_json::from_value(json!({ "hook_event_name": "PreToolUse", "cwd": "/w/ws1/app", "tool_name": tool, "tool_input": input })).unwrap()
    }

    #[rstest::rstest]
    #[case::merge(Setting::Own, "merge", json!({ "number": "12", "squash": true }), None)]
    #[case::in_review(Setting::Review, "merge", json!({ "number": 12 }), Some("review environment"))]
    #[case::padded_number(Setting::Review, "ready", json!({ "number": " 12 " }), Some("review environment"))]
    #[case::long_title(Setting::Own, "create", json!({ "title": "a".repeat(80) }), Some("the PR title"))]
    #[case::quoted_title(Setting::Own, "edit", json!({ "title": "it's done" }), None)]
    fn a_pr_tool_meets_the_rules_of_its_command(
        #[case] setting: Setting,
        #[case] verb: &str,
        #[case] input: Value,
        #[case] refused: Option<&str>,
    ) {
        let ctx = Ctx {
            setting,
            ..ctx(Path::new("/w"))
        };
        let verdict = check(
            &call(&format!("mcp__overbridge__gh_pr_{verb}"), &input),
            &ctx,
            WORDS,
        );

        match refused {
            Some(want) => assert!(
                matches!(&verdict, Verdict::Block(why) if why.contains(want)),
                "{verdict:?}"
            ),
            None => assert_eq!(verdict, Verdict::Allow),
        }
    }

    #[test]
    fn a_pr_tool_reads_as_the_command_a_deny_rule_names() {
        let input = json!({ "number": " 12 ", "base": "main", "title": "two words" });
        let got = input
            .as_object()
            .and_then(|map| pr_tool_command("mcp__overbridge__gh_pr_edit", map));

        assert_eq!(
            got.as_deref(),
            Some("gh pr edit 12 --base main --title 'two words'")
        );
    }

    #[test]
    fn the_ask_tool_is_refused_only_to_ship() {
        let ask = call(
            "AskUserQuestion",
            &json!({ "questions": [{ "question": "Should I ship it?" }] }),
        );
        let other = call(
            "AskUserQuestion",
            &json!({ "questions": [{ "question": "Which database?" }] }),
        );
        let mut ch = ctx(Path::new("/w"));

        assert_eq!(check(&ask, &ch, WORDS), Verdict::Allow);

        ch.ship_ask = Some(crate::ship_ask::SHIP_ASK_REASON);

        assert_eq!(
            check(&ask, &ch, WORDS),
            Verdict::Block(crate::ship_ask::SHIP_ASK_REASON.to_owned())
        );
        assert_eq!(check(&other, &ch, WORDS), Verdict::Allow);
    }

    #[test]
    fn other_tools_are_allowed() {
        assert_eq!(
            check(
                &call("WebFetch", &json!({ "url": "https://x" })),
                &ctx(Path::new("/w")),
                WORDS
            ),
            Verdict::Allow
        );
    }

    #[test]
    fn read_paths_relax_reads_and_never_writes() {
        let mut ch = ctx(Path::new("/w"));
        ch.read_paths = vec!["/w/shared".into(), "~/notes".into()];

        assert_eq!(
            check(
                &call("Read", &json!({ "file_path": "/w/shared/doc.md" })),
                &ch,
                WORDS
            ),
            Verdict::Allow
        );
        assert_eq!(
            check(
                &call("Write", &json!({ "file_path": "/w/shared/doc.md" })),
                &ch,
                WORDS
            ),
            Verdict::Block("Write on /w/shared/doc.md is outside workspace ws1 (/w/ws1)".into())
        );
    }

    #[test]
    fn the_root_config_reads_unless_switched_off_or_in_review() {
        let read = call("Read", &json!({ "file_path": "/w/config.yml" }));
        let mut ch = ctx(Path::new("/w"));

        assert_eq!(check(&read, &ch, WORDS), Verdict::Allow);

        ch.read_root_config = Some(false);
        let blocked = Verdict::Block(
            "/w/config.yml is outside workspace ws1. Only /w/ws1 is accessible".into(),
        );
        assert_eq!(check(&read, &ch, WORDS), blocked);

        ch.read_root_config = None;
        ch.setting = Setting::Review;
        assert_eq!(check(&read, &ch, WORDS), blocked);
    }

    #[test]
    fn writing_the_root_config_points_at_the_proposal_tool() {
        let got = check(
            &call("Edit", &json!({ "file_path": "/w/config.yml" })),
            &ctx(Path::new("/w")),
            WORDS,
        );

        let Verdict::Block(reason) = got else {
            panic!("expected a block, got {got:?}")
        };

        assert!(reason.starts_with("Edit on /w/config.yml is outside workspace ws1 (/w/ws1). The root config.yml is the user's: propose the change with the `guard_propose` tool"), "{reason}");
    }

    #[test]
    fn managed_config_folders_cannot_be_written() {
        let ch = ctx(Path::new("/w"));

        assert_eq!(
            check(
                &call(
                    "Write",
                    &json!({ "file_path": "/w/ws1/.claude/settings.json" })
                ),
                &ch,
                WORDS
            ),
            Verdict::Block("workspace .claude config is managed by overbridge".into())
        );
        assert_eq!(
            check(
                &call(
                    "MultiEdit",
                    &json!({ "file_path": "/w/ws1/.agents/hooks.json" })
                ),
                &ch,
                WORDS
            ),
            Verdict::Block("workspace .agents config is managed by overbridge".into())
        );
        assert_eq!(
            check(
                &call(
                    "Read",
                    &json!({ "file_path": "/w/ws1/.claude/settings.json" })
                ),
                &ch,
                WORDS
            ),
            Verdict::Allow
        );
    }

    #[test]
    fn every_path_a_call_names_counts() {
        let ch = ctx(Path::new("/w"));
        let outside =
            Verdict::Block("/w/ws2/a is outside workspace ws1. Only /w/ws1 is accessible".into());

        assert_eq!(
            check(
                &call("Grep", &json!({ "path": "/w/ws1", "paths": ["/w/ws2/a"] })),
                &ch,
                WORDS
            ),
            outside
        );
        assert_eq!(
            check(&call("Glob", &json!({ "pattern": "/w/ws2/a" })), &ch, WORDS),
            outside
        );
        assert_eq!(
            check(&call("Glob", &json!({ "pattern": "**/*.ts" })), &ch, WORDS),
            Verdict::Allow
        );
        assert_eq!(
            check(
                &call("NotebookEdit", &json!({ "notebook_path": "/w/ws2/a" })),
                &ch,
                WORDS
            ),
            Verdict::Block("NotebookEdit on /w/ws2/a is outside workspace ws1 (/w/ws1)".into())
        );
    }

    #[test]
    fn the_scratch_folder_is_granted_unless_it_is_a_symlink_to_another_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("ws1")).unwrap();
        std::fs::create_dir_all(root.join("ws2")).unwrap();
        std::fs::create_dir_all(root.join(".overbridge/tmp")).unwrap();
        let ch = ctx(&root);
        let write = |ch: &Ctx| {
            check(
                &call(
                    "Write",
                    &json!({ "file_path": root.join(".overbridge/tmp/ws1/x.json") }),
                ),
                ch,
                WORDS,
            )
        };

        assert_eq!(write(&ch), Verdict::Allow);

        std::os::unix::fs::symlink(root.join("ws2"), root.join(".overbridge/tmp/ws1")).unwrap();

        assert!(
            matches!(write(&ch), Verdict::Block(_)),
            "a scratch symlink to another workspace is not a grant"
        );
    }

    #[test]
    fn a_write_through_a_symlink_out_of_the_workspace_is_blocked() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("ws1")).unwrap();
        std::fs::create_dir_all(root.join("ws2")).unwrap();
        std::os::unix::fs::symlink(root.join("ws2"), root.join("ws1/escape")).unwrap();
        std::os::unix::fs::symlink("/nonexistent/target", root.join("ws1/dangling")).unwrap();
        let ch = ctx(&root);
        let write = |part: &str| {
            check(
                &call("Write", &json!({ "file_path": root.join(part) })),
                &ch,
                WORDS,
            )
        };

        assert!(matches!(write("ws1/escape/x"), Verdict::Block(_)), "escape");
        assert!(
            matches!(write("ws1/dangling/x"), Verdict::Block(_)),
            "dangling"
        );
        assert_eq!(write("ws1/new/x"), Verdict::Allow);
    }
}
