//! The path and tool rules of `check` in `src/guard.ts`: what a `Read`, `Glob`, `Grep`, `LS`, `Write`, `Edit`, `MultiEdit` or `NotebookEdit`
//! call may touch. Bash text rules are not here; a Bash call is [`Verdict::Deferred`].

use std::path::{Path, PathBuf};

use ob_proto::hook::HookInput;
use serde_json::{Map, Value};

use crate::paths::{expand_in, is_inside, join, real_path};

/// The guard's answer for one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Block(String),
    /// A rule this crate does not decide (Bash text, the ship-ask state); nothing is compared.
    Deferred(&'static str),
}

/// What `check` needs besides the call: the workspace it runs in and the root config's `guard` block.
#[derive(Debug, Clone)]
pub struct Ctx {
    pub root: PathBuf,
    pub ws: String,
    pub home: PathBuf,
    pub read_paths: Vec<String>,
    /// `false` takes the root config.yml off the read tools' list; unset or `true` keeps it.
    pub read_root_config: Option<bool>,
    /// A review environment: someone else's PR.
    pub review: bool,
}

const WRITE_TOOLS: [&str; 4] = ["Write", "Edit", "MultiEdit", "NotebookEdit"];
const READ_TOOLS: [&str; 4] = ["Read", "Glob", "Grep", "LS"];
const PATH_KEYS: [&str; 3] = ["file_path", "path", "notebook_path"];

/// The name of the tool agy's unreadable calls are given (`UNREADABLE_TOOL`).
const UNREADABLE_TOOL: &str = "AgyUnreadable";
const ASK_TOOL: &str = "AskUserQuestion";
const BASH_TOOL: &str = "Bash";
const GLOB_TOOL: &str = "Glob";

const PROPOSE_CALL: &str = "the `guard_propose` tool (`overbridge guard propose --why <reason> --diff <unified diff of config.yml>`)";

fn propose_hint() -> String {
    format!(
        "The root config.yml is the user's: propose the change with {PROPOSE_CALL}, and the user applies it. A blocked command goes through `overbridge request` instead."
    )
}

fn string_field<'a>(ti: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    ti.get(key).and_then(Value::as_str)
}

/// The root config.yml, resolved (`rootConfigOf`).
fn root_config(root: &Path) -> PathBuf {
    real_path(&join(&real_path(root), &["config.yml"]))
}

/// Why the call is blocked, or [`Verdict::Allow`]. A payload with no `cwd` runs in the workspace folder.
pub fn check(input: &HookInput, ctx: &Ctx) -> Verdict {
    let root_path = real_path(&ctx.root);
    let ws_path = real_path(&join(&ctx.root, &[&ctx.ws]));
    // the workspace's own scratch folder, granted only when not reached through a symlink: `tmp/ws1 -> ws2` would hand ws1 the other workspace's scratch
    let tmp_expected = join(&root_path, &[".overbridge", "tmp", &ctx.ws]);
    let tmp_path = (real_path(&join(&ctx.root, &[".overbridge", "tmp", &ctx.ws])) == tmp_expected)
        .then_some(tmp_expected);
    let in_tmp = |abs: &Path| tmp_path.as_deref().is_some_and(|t| is_inside(abs, t));
    let tool = input.tool_name.as_deref().unwrap_or("");
    let empty = Map::new();
    let ti = input.tool_input.as_ref().unwrap_or(&empty);
    let cwd = match input.cwd.as_deref() {
        Some(c) => PathBuf::from(c),
        None => ws_path.clone(),
    };
    let expand = |p: &str| expand_in(&ctx.home, &cwd, p);

    if tool == UNREADABLE_TOOL {
        return Verdict::Block(
            string_field(ti, "reason")
                .unwrap_or("overbridge cannot read this agy tool call")
                .to_owned(),
        );
    }

    if tool == ASK_TOOL {
        return Verdict::Deferred("ship-ask needs the workspace state");
    }

    if tool == BASH_TOOL {
        return Verdict::Deferred("bash rules");
    }

    let is_write = WRITE_TOOLS.contains(&tool);

    if !is_write && !READ_TOOLS.contains(&tool) {
        return Verdict::Allow;
    }

    let readable: Vec<PathBuf> = ctx.read_paths.iter().map(|p| expand(p)).collect();
    let root_cfg = root_config(&ctx.root);
    let reads_root_config = ctx.read_root_config != Some(false) && !ctx.review;
    // under the root but outside this workspace; `read-paths` only ever relaxes reads, never writes
    let foreign = |abs: &Path| {
        is_inside(abs, &root_path)
            && !is_inside(abs, &ws_path)
            && !in_tmp(abs)
            && !readable.iter().any(|dir| is_inside(abs, dir))
    };

    let mut paths: Vec<String> = PATH_KEYS
        .iter()
        .filter_map(|k| string_field(ti, k))
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect();

    if let Some(listed) = ti.get("paths").and_then(Value::as_array) {
        paths.extend(listed.iter().filter_map(Value::as_str).map(str::to_owned));
    }

    if tool == GLOB_TOOL
        && let Some(pattern) = string_field(ti, "pattern").filter(|p| p.starts_with(['~', '/']))
    {
        paths.push(pattern.to_owned());
    }

    for p in &paths {
        let abs = expand(p);
        let abs_text = abs.display();

        if is_write {
            if !is_inside(&abs, &ws_path) && !in_tmp(&abs) {
                let hint = if abs == root_cfg {
                    format!(". {}", propose_hint())
                } else {
                    String::new()
                };

                return Verdict::Block(format!(
                    "{tool} on {abs_text} is outside workspace {} ({}){hint}",
                    ctx.ws,
                    ws_path.display()
                ));
            }

            if is_inside(&abs, &ws_path.join(".claude")) {
                return Verdict::Block(
                    "workspace .claude config is managed by overbridge".to_owned(),
                );
            }

            if is_inside(&abs, &ws_path.join(".agents")) {
                return Verdict::Block(
                    "workspace .agents config is managed by overbridge".to_owned(),
                );
            }
        } else if foreign(&abs) && !(reads_root_config && abs == root_cfg) {
            return Verdict::Block(format!(
                "{abs_text} is outside workspace {}; only {} is accessible",
                ctx.ws,
                ws_path.display()
            ));
        }
    }

    Verdict::Allow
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
            review: false,
        }
    }

    fn call(tool: &str, input: &Value) -> HookInput {
        serde_json::from_value(json!({ "hook_event_name": "PreToolUse", "cwd": "/w/ws1/app", "tool_name": tool, "tool_input": input })).unwrap()
    }

    #[test]
    fn bash_and_the_ask_tool_are_not_judged_here() {
        let c = ctx(Path::new("/w"));

        assert_eq!(
            check(&call("Bash", &json!({ "command": "ls" })), &c),
            Verdict::Deferred("bash rules")
        );
        assert_eq!(
            check(&call("AskUserQuestion", &json!({})), &c),
            Verdict::Deferred("ship-ask needs the workspace state")
        );
    }

    #[test]
    fn an_unreadable_agy_call_blocks_with_its_reason() {
        let c = ctx(Path::new("/w"));

        assert_eq!(
            check(
                &call("AgyUnreadable", &json!({ "reason": "cannot parse" })),
                &c
            ),
            Verdict::Block("cannot parse".into())
        );
        assert_eq!(
            check(&call("AgyUnreadable", &json!({})), &c),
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
        let mut c = ctx(Path::new("/w"));
        c.read_paths = vec!["/w/shared".into(), "~/notes".into()];

        assert_eq!(
            check(
                &call("Read", &json!({ "file_path": "/w/shared/doc.md" })),
                &c
            ),
            Verdict::Allow
        );
        assert_eq!(
            check(
                &call("Write", &json!({ "file_path": "/w/shared/doc.md" })),
                &c
            ),
            Verdict::Block("Write on /w/shared/doc.md is outside workspace ws1 (/w/ws1)".into())
        );
    }

    #[test]
    fn the_root_config_reads_unless_switched_off_or_in_review() {
        let read = call("Read", &json!({ "file_path": "/w/config.yml" }));
        let mut c = ctx(Path::new("/w"));

        assert_eq!(check(&read, &c), Verdict::Allow);

        c.read_root_config = Some(false);
        let blocked = Verdict::Block(
            "/w/config.yml is outside workspace ws1; only /w/ws1 is accessible".into(),
        );
        assert_eq!(check(&read, &c), blocked);

        c.read_root_config = None;
        c.review = true;
        assert_eq!(check(&read, &c), blocked);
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
        let c = ctx(Path::new("/w"));

        assert_eq!(
            check(
                &call(
                    "Write",
                    &json!({ "file_path": "/w/ws1/.claude/settings.json" })
                ),
                &c
            ),
            Verdict::Block("workspace .claude config is managed by overbridge".into())
        );
        assert_eq!(
            check(
                &call(
                    "MultiEdit",
                    &json!({ "file_path": "/w/ws1/.agents/hooks.json" })
                ),
                &c
            ),
            Verdict::Block("workspace .agents config is managed by overbridge".into())
        );
        assert_eq!(
            check(
                &call(
                    "Read",
                    &json!({ "file_path": "/w/ws1/.claude/settings.json" })
                ),
                &c
            ),
            Verdict::Allow
        );
    }

    #[test]
    fn every_path_a_call_names_counts() {
        let c = ctx(Path::new("/w"));
        let outside =
            Verdict::Block("/w/ws2/a is outside workspace ws1; only /w/ws1 is accessible".into());

        assert_eq!(
            check(
                &call("Grep", &json!({ "path": "/w/ws1", "paths": ["/w/ws2/a"] })),
                &c
            ),
            outside
        );
        assert_eq!(
            check(&call("Glob", &json!({ "pattern": "/w/ws2/a" })), &c),
            outside
        );
        assert_eq!(
            check(&call("Glob", &json!({ "pattern": "**/*.ts" })), &c),
            Verdict::Allow
        );
        assert_eq!(
            check(
                &call("NotebookEdit", &json!({ "notebook_path": "/w/ws2/a" })),
                &c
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
        let c = ctx(&root);
        let write = |c: &Ctx| {
            check(
                &call(
                    "Write",
                    &json!({ "file_path": root.join(".overbridge/tmp/ws1/x.json") }),
                ),
                c,
            )
        };

        assert_eq!(write(&c), Verdict::Allow);

        std::os::unix::fs::symlink(root.join("ws2"), root.join(".overbridge/tmp/ws1")).unwrap();

        assert!(
            matches!(write(&c), Verdict::Block(_)),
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
        let c = ctx(&root);
        let write = |p: &str| check(&call("Write", &json!({ "file_path": root.join(p) })), &c);

        assert!(matches!(write("ws1/escape/x"), Verdict::Block(_)), "escape");
        assert!(
            matches!(write("ws1/dangling/x"), Verdict::Block(_)),
            "dangling"
        );
        assert_eq!(write("ws1/new/x"), Verdict::Allow);
    }
}
