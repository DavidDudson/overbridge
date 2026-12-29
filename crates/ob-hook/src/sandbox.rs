//! Observe-mode sandbox: judge what a tool call reaches against the root `sandbox:` policy and keep the would-prompt events.
//!
//! Never changes a call. A missing, unreadable or invalid config, or a policy that is off, records nothing.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use ob_fs::claude_project_folder;
use ob_sandbox::config::Mode;
use ob_sandbox::{Call, Ctx, SandboxSection, events};
use ob_section::Section as _;
use serde_json::Value;

use crate::env::Env;
use crate::history::{MAX_FILE_BYTES, append_trim, store_file};

pub(crate) fn section(root: &Path) -> Option<SandboxSection> {
    let text = ob_config::read_root_text(&root.join("config.yml")).ok()?;

    let parsed = text.contains("sandbox") || text.contains("webhooks");
    let json = if parsed {
        ob_config::parse_yaml(&text, "config.yml").ok()?
    } else {
        Value::Null
    };
    let mut section = SandboxSection::load(&json)
        .ok()
        .filter(|section| section.mode != Mode::Off)?;

    if let Some(port) = json.pointer("/webhooks/port").and_then(Value::as_u64) {
        section.web_ports.push(port.to_string());
    }

    Some(section)
}

fn folders_in(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
}

/// A workspace folder and the worktrees in it.
fn project_names(workspace: &Path) -> impl Iterator<Item = String> {
    std::iter::once(workspace.to_path_buf())
        .chain(folders_in(workspace))
        .map(|dir| claude_project_folder(&dir.to_string_lossy()))
}

/// The Claude project folders only `ws` maps to. Claude's naming is lossy, so a name another workspace shares is left out.
fn own_projects(env: &Env, ws: &str) -> Vec<String> {
    let own = env.root.join(ws);
    let others: HashSet<String> = folders_in(&env.root)
        .filter(|path| *path != own)
        .flat_map(|path| project_names(&path).collect::<Vec<_>>())
        .collect();

    project_names(&own)
        .filter(|name| !others.contains(name))
        .map(|name| {
            env.claude_config
                .join("projects")
                .join(name)
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

/// Append the events `input` earns for workspace `ws`.
pub(crate) fn record(cfg: &SandboxSection, env: &Env, input: &Value, now: u64) {
    let Some(ws) = env.ws() else {
        return;
    };
    let meta = env.meta();
    let root = env.root.to_string_lossy();
    let home = env.home.to_string_lossy();
    // Every call is hooked: walk the root only for one that names a saved result.
    let projects = if input.to_string().contains("tool-results") {
        own_projects(env, ws)
    } else {
        Vec::new()
    };
    let call = Call {
        ctx: Ctx {
            root: &root,
            ws,
            home: &home,
            projects: &projects,
        },
        agent: "claude",
        now,
    };

    for event in events(cfg, &call, input) {
        drop(append_trim(
            &store_file(&meta, "sandbox", ws),
            &event,
            MAX_FILE_BYTES,
        ));
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn env(root: &Path) -> Env {
        Env::from_vars(
            &|key| {
                (key == "OVERBRIDGE_ROOT")
                    .then(|| root.to_string_lossy().into_owned())
                    .or_else(|| (key == "OVERBRIDGE_NAME").then(|| "ws1".to_owned()))
            },
            Path::new("/home/u"),
        )
    }

    #[test]
    fn a_config_without_the_section_observes_and_off_or_no_config_records_nothing() {
        let root = tempfile::tempdir().unwrap();

        assert!(section(root.path()).is_none());

        fs::write(root.path().join("config.yml"), "version: 1\n").unwrap();
        assert_eq!(
            section(root.path()).map(|cfg| cfg.mode),
            Some(Mode::Observe)
        );

        fs::write(
            root.path().join("config.yml"),
            "{\"sandbox\": {\"mode\": \"off\"}}\n",
        )
        .unwrap();
        assert!(section(root.path()).is_none());

        fs::write(root.path().join("config.yml"), "sandbox:\n  mode: off\n").unwrap();
        assert!(section(root.path()).is_none());
    }

    #[test]
    fn only_tool_results_of_folders_no_other_workspace_maps_to_go_unrecorded() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();

        // `ws1/a-b` and `ws1-a/b` share a project folder name.
        for dir in ["ws1/repo", "ws1/a-b", "ws1-a/b", "ws2/repo"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }

        let env = env(&root);
        let cfg = SandboxSection::default();
        let config = Path::new("/home/u/.claude/projects");
        let result = |dir: &str| {
            let name = claude_project_folder(&root.join(dir).to_string_lossy());

            config.join(name).join("s1/tool-results/x.txt")
        };

        for dir in ["ws1", "ws1/repo", "ws1/a-b", "ws2/repo"] {
            let input = json!({ "tool_name": "Read", "tool_input": { "file_path": result(dir) } });

            record(&cfg, &env, &input, 5);
        }

        let text = fs::read_to_string(root.join(".overbridge/sandbox/ws1.jsonl")).unwrap();
        let targets: Vec<String> = text
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter_map(|event| event["target"].as_str().map(str::to_owned))
            .collect();

        assert_eq!(
            targets,
            [result("ws1/a-b"), result("ws2/repo")].map(|path| path.to_string_lossy().into_owned())
        );
    }

    #[test]
    fn an_observed_call_appends_would_prompt_events_under_the_meta_folder() {
        let root = tempfile::tempdir().unwrap();

        fs::write(
            root.path().join("config.yml"),
            "sandbox:\n  mode: observe\n",
        )
        .unwrap();

        let cfg = section(root.path()).unwrap();
        let env = env(root.path());
        let meta = root.path().join(".overbridge");
        let input =
            json!({ "tool_name": "WebFetch", "tool_input": { "url": "https://example.com/x" } });

        record(&cfg, &env, &input, 5);

        let text = fs::read_to_string(meta.join("sandbox/ws1.jsonl")).unwrap();
        let event: Value = serde_json::from_str(text.trim()).unwrap();

        assert_eq!(
            (
                event["verdict"].as_str(),
                event["class"].as_str(),
                event["target"].as_str(),
                event["tool"].as_str()
            ),
            (
                Some("would-prompt"),
                Some("net"),
                Some("example.com"),
                Some("WebFetch")
            )
        );
    }
}
