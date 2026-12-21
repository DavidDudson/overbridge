//! The path and tool rules of `check` in `src/guard.ts`: what a `Read`, `Glob`, `Grep`, `LS`, `Write`, `Edit`, `MultiEdit` or `NotebookEdit`
//! call may touch; a Bash call goes to `bash.rs`.

use std::path::{Path, PathBuf};

use ob_proto::hook;
use serde_json::{Map, Value};

use crate::config::Deny;
use crate::paths::{expand_in, is_inside, join, real_path};

/// The guard's answer for one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Block(String),
    /// Allowed, with advice for the agent beside it (the native-tools nudge): printed as `additionalContext`, never a refusal.
    Advice(String),
    /// A rule this crate does not decide in this run (the gh-read record is not kept in this run).
    Deferred(&'static str),
}

/// The coding agent whose call is judged: agy has its own shell rules and no native-tools advice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Agent {
    #[default]
    Claude,
    Agy,
}

/// What `check` needs besides the call: the workspace it runs in and the root config's `guard` block.
#[derive(Debug, Clone, Default)]
pub struct Ctx {
    pub root: PathBuf,
    pub ws: String,
    pub home: PathBuf,
    pub read_paths: Vec<String>,
    /// `false` takes the root config.yml off the read tools' list; unset or `true` keeps it.
    pub read_root_config: Option<bool>,
    /// Whose PR the workspace holds.
    pub setting: Setting,
    /// The `guard.deny` rules: patterns over a Bash command and why each blocks.
    pub deny: Vec<Deny>,
    /// Programs a Bash call may run only inside `overbridge check` (`guard.require-check`).
    pub require_check: Vec<String>,
    /// Package script names that go through `overbridge check` too (`guard.require-check-scripts`).
    pub require_check_scripts: Vec<String>,
    /// `check-wake.enabled`: a Bash call that waits on a check is refused.
    pub check_wake: bool,
    /// The repos the workspace holds; `None` when the state cannot be read.
    pub repos: Option<Vec<String>>,
    /// `native-tools.mode`: `overbridge` through Bash is advised or banned.
    pub native: NativeMode,
    /// `native-tools.allow`: the CLI forms Bash keeps.
    pub native_allow: Vec<String>,
    /// This session's tool server is running (its `.mcp` marker names a live process).
    pub native_loaded: bool,
    /// `gh-bulk.nudge`: a per-item `gh` read is refused once with the bulk command.
    pub gh_nudge: GhNudge,
    /// An `AskUserQuestion` that asks to ship is refused: the workspace has no PR and no local review pending (`shipAskFor`), and `watch.local-review` is on.
    pub ship_ask: bool,
    /// `guard.browser-mcp`: whether the agent may call the `chrome-devtools` MCP server that drives its browser panel.
    pub browser_mcp: BrowserMcp,
    /// Whose call this is.
    pub agent: Agent,
}

/// Whose PR the workspace holds: its own, or someone else's under review.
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

/// What the guard does about per-item `gh` reads.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum GhNudge {
    #[default]
    Off,
    /// On, but this run keeps no record of recent reads (a caller that must not write the guard's record), so a read is not judged.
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

/// The name of the tool agy's unreadable calls are given (`UNREADABLE_TOOL`).
const UNREADABLE_TOOL: &str = "AgyUnreadable";
const ASK_TOOL: &str = "AskUserQuestion";
const BASH_TOOL: &str = "Bash";
/// The `chrome-devtools` MCP server that drives the workspace's browser panel.
const BROWSER_MCP_PREFIX: &str = "mcp__chrome-devtools__";
const BROWSER_MCP_REASON: &str = "Driving the browser panel through chrome-devtools is off: the root config.yml needs `guard.browser-mcp: true`. Propose it with the `guard_propose` tool; the user applies it.";
const GLOB_TOOL: &str = "Glob";

pub(crate) const PROPOSE_CALL: &str = "the `guard_propose` tool (`overbridge guard propose --why <reason> --diff <unified diff of config.yml>`)";

pub(crate) fn propose_hint() -> String {
    format!(
        "The root config.yml is the user's: propose the change with {PROPOSE_CALL}, and the user applies it. A blocked command goes through `overbridge request` instead."
    )
}

fn string_field<'a>(ti: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    ti.get(key).and_then(Value::as_str)
}

/// The root config.yml, resolved (`rootConfigOf`).
pub(crate) fn root_config(root: &Path) -> PathBuf {
    real_path(&join(&real_path(root), &["config.yml"]))
}

/// Where a call runs and what it may reach: the workspace, its scratch folder and the `read-paths`, with every path resolved as the
/// TypeScript guard resolves it (symlinks followed, `~` from the home folder, relative paths from the call's folder).
pub(crate) struct Scope<'a> {
    pub(crate) ctx: &'a Ctx,
    pub(crate) ws_path: PathBuf,
    /// The workspace's own scratch folder, granted only when not reached through a symlink: `tmp/ws1 -> ws2` would hand ws1 the other workspace's scratch.
    tmp_path: Option<PathBuf>,
    root_path: PathBuf,
    readable: Vec<PathBuf>,
    /// Where the call runs, as the payload names it (the workspace folder when it names none).
    cwd: PathBuf,
}

impl<'a> Scope<'a> {
    pub(crate) fn new(input: &hook::Input, ctx: &'a Ctx) -> Self {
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

    /// `p` as named, for a message: absolute but with no symlink followed.
    fn named(&self, path: &str) -> PathBuf {
        crate::paths::named_in(&self.ctx.home, &self.cwd, path)
    }

    /// The folder a Bash call runs in, resolved.
    pub(crate) fn cwd(&self) -> PathBuf {
        self.expand(&self.cwd.to_string_lossy())
    }

    fn in_tmp(&self, abs: &Path) -> bool {
        self.tmp_path
            .as_deref()
            .is_some_and(|tmp| is_inside(abs, tmp))
    }

    /// Under the root but outside this workspace and its scratch folder: a bare clone, an `@explore` checkout, another workspace.
    /// Unlike [`Self::foreign`], `read-paths` do not relax it.
    pub(crate) fn shared(&self, abs: &Path) -> bool {
        is_inside(abs, &self.root_path) && !is_inside(abs, &self.ws_path) && !self.in_tmp(abs)
    }

    /// Under the root but outside this workspace; `read-paths` only ever relax reads, never writes.
    pub(crate) fn foreign(&self, abs: &Path) -> bool {
        is_inside(abs, &self.root_path)
            && !is_inside(abs, &self.ws_path)
            && !self.in_tmp(abs)
            && !self.readable.iter().any(|dir| is_inside(abs, dir))
    }
}

/// Why the call is blocked, or [`Verdict::Allow`]. A payload with no `cwd` runs in the workspace folder.
#[must_use]
pub fn check(input: &hook::Input, ctx: &Ctx) -> Verdict {
    let scope = Scope::new(input, ctx);
    let tool = input.tool_name.as_deref().unwrap_or("");
    let empty = Map::new();
    let ti = input.tool_input.as_ref().unwrap_or(&empty);

    if tool == UNREADABLE_TOOL {
        return Verdict::Block(
            string_field(ti, "reason")
                .unwrap_or("overbridge cannot read this agy tool call")
                .to_owned(),
        );
    }

    if tool == ASK_TOOL {
        return if ctx.ship_ask && crate::ship_ask::asks_to_ship(ti) {
            Verdict::Block(crate::ship_ask::SHIP_ASK_REASON.to_owned())
        } else {
            Verdict::Allow
        };
    }

    if tool.starts_with(BROWSER_MCP_PREFIX) {
        return match ctx.browser_mcp {
            BrowserMcp::On => Verdict::Allow,
            BrowserMcp::Off => Verdict::Block(BROWSER_MCP_REASON.to_owned()),
        };
    }

    if tool == BASH_TOOL {
        return crate::bash::check(input, &scope);
    }

    let is_write = WRITE_TOOLS.contains(&tool);

    if !is_write && !READ_TOOLS.contains(&tool) {
        return Verdict::Allow;
    }

    let root_cfg = root_config(&ctx.root);
    let reads_root_config = ctx.read_root_config != Some(false) && ctx.setting == Setting::Own;
    let readable_root = reads_root_config.then_some(root_cfg.as_path());

    for path in &tool_paths(tool, ti) {
        let abs = scope.expand(path);
        let named = scope.named(path);
        let refusal = if is_write {
            write_refusal(tool, &scope, &abs, &named, &root_cfg)
        } else {
            read_refusal(&scope, &abs, &named, readable_root)
        };

        if let Some(reason) = refusal {
            return Verdict::Block(reason);
        }
    }

    Verdict::Allow
}

/// The paths a file tool call names.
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
        && let Some(pattern) =
            string_field(ti, "pattern").filter(|path| path.starts_with(['~', '/']))
    {
        paths.push(pattern.to_owned());
    }

    paths
}

/// Why a write to `abs` (named `named` in messages) is refused, or `None`.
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
            format!(". {}", propose_hint())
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

/// Why a read of `abs` is refused, or `None`. `readable_root` is the root config when reads of it are allowed.
fn read_refusal(
    scope: &Scope<'_>,
    abs: &Path,
    named: &Path,
    readable_root: Option<&Path>,
) -> Option<String> {
    (scope.foreign(abs) && readable_root != Some(abs)).then(|| {
        format!(
            "{} is outside workspace {}; only {} is accessible",
            named.display(),
            scope.ctx.ws,
            scope.ws_path.display()
        )
    })
}

#[cfg(test)]
mod tests {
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

    fn call(tool: &str, input: &Value) -> hook::Input {
        serde_json::from_value(json!({ "hook_event_name": "PreToolUse", "cwd": "/w/ws1/app", "tool_name": tool, "tool_input": input })).unwrap()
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

        assert_eq!(check(&ask, &ch), Verdict::Allow);

        ch.ship_ask = true;

        assert_eq!(
            check(&ask, &ch),
            Verdict::Block(crate::ship_ask::SHIP_ASK_REASON.to_owned())
        );
        assert_eq!(check(&other, &ch), Verdict::Allow);
    }

    #[test]
    fn an_unreadable_agy_call_blocks_with_its_reason() {
        let ch = ctx(Path::new("/w"));

        assert_eq!(
            check(
                &call("AgyUnreadable", &json!({ "reason": "cannot parse" })),
                &ch
            ),
            Verdict::Block("cannot parse".into())
        );
        assert_eq!(
            check(&call("AgyUnreadable", &json!({})), &ch),
            Verdict::Block("overbridge cannot read this agy tool call".into())
        );
    }

    #[test]
    fn other_tools_are_allowed() {
        assert_eq!(
            check(
                &call("WebFetch", &json!({ "url": "https://x" })),
                &ctx(Path::new("/w"))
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
                &ch
            ),
            Verdict::Allow
        );
        assert_eq!(
            check(
                &call("Write", &json!({ "file_path": "/w/shared/doc.md" })),
                &ch
            ),
            Verdict::Block("Write on /w/shared/doc.md is outside workspace ws1 (/w/ws1)".into())
        );
    }

    #[test]
    fn the_root_config_reads_unless_switched_off_or_in_review() {
        let read = call("Read", &json!({ "file_path": "/w/config.yml" }));
        let mut ch = ctx(Path::new("/w"));

        assert_eq!(check(&read, &ch), Verdict::Allow);

        ch.read_root_config = Some(false);
        let blocked = Verdict::Block(
            "/w/config.yml is outside workspace ws1; only /w/ws1 is accessible".into(),
        );
        assert_eq!(check(&read, &ch), blocked);

        ch.read_root_config = None;
        ch.setting = Setting::Review;
        assert_eq!(check(&read, &ch), blocked);
    }

    #[test]
    fn writing_the_root_config_points_at_the_proposal_tool() {
        let got = check(
            &call("Edit", &json!({ "file_path": "/w/config.yml" })),
            &ctx(Path::new("/w")),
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
                &ch
            ),
            Verdict::Block("workspace .claude config is managed by overbridge".into())
        );
        assert_eq!(
            check(
                &call(
                    "MultiEdit",
                    &json!({ "file_path": "/w/ws1/.agents/hooks.json" })
                ),
                &ch
            ),
            Verdict::Block("workspace .agents config is managed by overbridge".into())
        );
        assert_eq!(
            check(
                &call(
                    "Read",
                    &json!({ "file_path": "/w/ws1/.claude/settings.json" })
                ),
                &ch
            ),
            Verdict::Allow
        );
    }

    #[test]
    fn every_path_a_call_names_counts() {
        let ch = ctx(Path::new("/w"));
        let outside =
            Verdict::Block("/w/ws2/a is outside workspace ws1; only /w/ws1 is accessible".into());

        assert_eq!(
            check(
                &call("Grep", &json!({ "path": "/w/ws1", "paths": ["/w/ws2/a"] })),
                &ch
            ),
            outside
        );
        assert_eq!(
            check(&call("Glob", &json!({ "pattern": "/w/ws2/a" })), &ch),
            outside
        );
        assert_eq!(
            check(&call("Glob", &json!({ "pattern": "**/*.ts" })), &ch),
            Verdict::Allow
        );
        assert_eq!(
            check(
                &call("NotebookEdit", &json!({ "notebook_path": "/w/ws2/a" })),
                &ch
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
