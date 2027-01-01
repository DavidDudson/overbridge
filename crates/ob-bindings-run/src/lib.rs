//! Runs a root-config key binding on this machine, for the Tickets pane and obd.

use std::fs::File;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use ob_bindings::{
    BINDING_TIMEOUT_MS, BindingPane, BindingTarget, ClaimedBranch, KeyBinding, Outcome,
    binding_env, pane_bindings, run_outcome, send_target_of, send_text_of, ticket_target,
    workspace_for_item,
};
use ob_fs::SystemPace;
use ob_proc::tree::{is_orchestration_tab, runs_agent};
use ob_proto::state::Workspace;
use ob_proto::state_view::{self, StateError, Workspaces};
use serde_json::Value;
use sha1::{Digest as _, Sha1};

// The footer shows one line.
const STDERR_MAX: u64 = 64 * 1024;
const POLL: Duration = Duration::from_millis(50);
const ENV_NAMES: [&str; 7] = [
    "OVERBRIDGE_NAME",
    "OVERBRIDGE_ITEM",
    "OVERBRIDGE_ITEM_URL",
    "OVERBRIDGE_REPO",
    "OVERBRIDGE_PR",
    "OVERBRIDGE_PR_URL",
    "OVERBRIDGE_INPUT",
];

#[derive(Debug, Clone, Copy)]
pub struct Host<'a> {
    pub root: &'a Path,
    pub own: &'a [String],
}

impl Host<'_> {
    fn meta(&self) -> PathBuf {
        self.root.join(".overbridge")
    }
}

#[must_use]
pub fn load(root: &Path, pane: BindingPane) -> (Vec<KeyBinding>, Option<String>) {
    let file = root.join("config.yml");
    let text = ob_config::read_root_text(&file).unwrap_or_default();

    match ob_config::parse_yaml(&text, &file.display().to_string()) {
        Ok(config) => (pane_bindings(config.get("bindings"), pane), None),
        Err(error) => (
            Vec::new(),
            has_block(&text).then(|| {
                let named = error
                    .to_string()
                    .replace(&file.display().to_string(), "config.yml");
                let lines: Vec<&str> = named
                    .split('\n')
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .collect();

                format!("bindings not loaded: {}", lines.join("; "))
            }),
        ),
    }
}

fn has_block(text: &str) -> bool {
    text.lines().any(|line| {
        line.strip_prefix("bindings")
            .is_some_and(|rest| rest.trim_start().starts_with(':'))
    })
}

#[must_use]
// ties a run to the command shown, so a config edit after the row was drawn refuses it
pub fn digest(binding: &KeyBinding) -> String {
    let parts = serde_json::json!([
        binding.key,
        binding.label,
        binding.run,
        binding.send,
        binding.prompt,
        binding.to,
        binding.press,
    ]);

    ob_fs::hex(&Sha1::digest(parts.to_string().as_bytes()))
}

/// # Errors
/// `state.json` is damaged.
pub fn row_target(
    root: &Path,
    id: &str,
    url: &str,
    repo: &str,
    repos: &[String],
) -> Result<BindingTarget, StateError> {
    let claims = claims(&root.join(".overbridge"))?;

    Ok(ticket_target(
        id,
        url,
        repo,
        workspace_for_item(&claims, id, repos),
    ))
}

/// A PR's target names the workspace that claims its branch.
///
/// # Errors
/// `state.json` is damaged.
pub fn pr_row_target(
    root: &Path,
    number: u64,
    url: &str,
    repo: &str,
    branch: &str,
) -> Result<BindingTarget, StateError> {
    let name = repo.rsplit('/').next().unwrap_or(repo);
    let ws = claims(&root.join(".overbridge"))?
        .into_iter()
        .find(|claim| claim.repo == name && claim.branch == branch)
        .map(|claim| claim.ws);

    Ok(ob_bindings::pr_target(number, url, repo, ws.as_deref()))
}

#[derive(Debug)]
pub struct Run {
    child: Child,
    began: Instant,
    label: String,
    stderr: PathBuf,
}

#[derive(Debug)]
pub enum Started {
    Done(Outcome),
    Running(Run),
}

#[must_use]
pub fn start(
    host: Host<'_>,
    binding: &KeyBinding,
    target: &BindingTarget,
    input: Option<&str>,
) -> Started {
    let text = input.map(str::trim).filter(|text| !text.is_empty());

    if binding.prompt.is_some() && text.is_none() {
        return Started::Done(failed(&binding.label, "nothing typed, so nothing done"));
    }

    let Some(run) = &binding.run else {
        return Started::Done(send(host, binding, target, text));
    };

    match spawn(host, run, target, text) {
        Ok((child, stderr)) => Started::Running(Run {
            child,
            began: Instant::now(),
            label: binding.label.clone(),
            stderr,
        }),
        Err(error) => Started::Done(failed(&binding.label, &error.to_string())),
    }
}

impl Run {
    pub fn poll(&mut self) -> Option<Outcome> {
        let status = match self.child.try_wait() {
            Ok(Some(status)) => Some(status.code().unwrap_or(-1)),
            Ok(None) if self.began.elapsed() < Duration::from_millis(BINDING_TIMEOUT_MS) => {
                return None;
            }
            Ok(None) | Err(_) => {
                drop(self.child.kill());
                drop(self.child.wait());

                None
            }
        };
        let stderr = read_stderr(&self.stderr);

        drop(std::fs::remove_file(&self.stderr));

        Some(run_outcome(&self.label, status.unwrap_or(124), &stderr))
    }

    #[must_use]
    pub fn wait(mut self) -> Outcome {
        let (_held, never) = mpsc::channel::<()>();

        loop {
            if let Some(outcome) = self.poll() {
                return outcome;
            }
            let _elapsed = never.recv_timeout(POLL);
        }
    }
}

fn failed(label: &str, why: &str) -> Outcome {
    Outcome {
        ok: false,
        message: format!("{label}: {why}"),
    }
}

fn read_stderr(path: &Path) -> String {
    use std::io::Read as _;

    let mut text = String::new();

    if let Ok(file) = File::open(path) {
        drop(file.take(STDERR_MAX).read_to_string(&mut text));
    }

    text
}

fn spawn(
    host: Host<'_>,
    run: &str,
    target: &BindingTarget,
    input: Option<&str>,
) -> std::io::Result<(Child, PathBuf)> {
    let stderr = std::env::temp_dir().join(format!(
        "ob-binding-{}-{}.err",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos())
    ));
    let mut command = Command::new("sh");

    for name in ENV_NAMES {
        command.env_remove(name);
    }
    command
        .args(["-c", run])
        .current_dir(host.root)
        .env("OVERBRIDGE_ROOT", host.root)
        .env("OVERBRIDGE_SELF", host.own.join(" "))
        .envs(binding_env(target, input))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(File::create(&stderr)?)
        .process_group(0);

    Ok((command.spawn()?, stderr))
}

/// The state; none when there is no file.
fn state(meta: &Path) -> Result<Option<Value>, StateError> {
    state_view::read(std::fs::read_to_string(meta.join("state.json")))
}

/// Every claimed branch of the workspaces not being removed, ordered by workspace then repo.
fn claims(meta: &Path) -> Result<Vec<ClaimedBranch>, StateError> {
    let Some(state) = state(meta)? else {
        return Ok(Vec::new());
    };
    let mut claims = Workspaces::of(&state)?
        .all()?
        .into_iter()
        .filter(|record| record.fields().get("removing").is_none_or(Value::is_null))
        .map(|record| {
            record
                .claims()?
                .into_iter()
                .filter_map(|claim| {
                    claim
                        .branch()
                        .map(|branch| {
                            Some(ClaimedBranch {
                                ws: record.name().to_owned(),
                                repo: claim.repo().to_owned(),
                                branch: branch?.to_owned(),
                            })
                        })
                        .transpose()
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .collect::<Result<Vec<_>, StateError>>()?
        .concat();

    claims.sort_by(|left, right| (&left.ws, &left.repo).cmp(&(&right.ws, &right.repo)));

    Ok(claims)
}

fn workspace(meta: &Path, name: &str) -> Result<Option<Workspace>, StateError> {
    let Some(state) = state(meta)? else {
        return Ok(None);
    };

    Workspaces::of(&state)?
        .record(name)?
        .map(|record| {
            serde_json::from_value(Value::Object(record.fields().clone()))
                .map_err(StateError::Syntax)
        })
        .transpose()
}

fn send(
    host: Host<'_>,
    binding: &KeyBinding,
    target: &BindingTarget,
    input: Option<&str>,
) -> Outcome {
    let label = &binding.label;
    let typed = send_text_of(binding, input);

    if typed.is_empty() {
        return failed(label, "nothing to send");
    }

    let Some(to) = send_target_of(binding, target) else {
        return failed(
            label,
            "no workspace holds this row. Set `to` on the binding",
        );
    };
    let meta = host.meta();

    if is_orchestration_tab(&to) {
        if !runs_agent(&to) {
            return failed(label, &format!("{to} runs no agent"));
        }
    } else {
        let workspace = match workspace(&meta, &to) {
            Ok(Some(workspace)) => workspace,
            Ok(None) => return failed(label, &format!("there is no workspace {to}")),
            Err(fault) => return failed(label, &fault.to_string()),
        };

        if workspace.iceboxed.is_some() {
            let held = workspace.held_phrase(|armada| ob_fs::armada_items(&meta, armada));

            return failed(
                label,
                &format!("{to} is {held}, so no agent is running. Thaw it first"),
            );
        }
    }

    if ob_inbox::push_typed(&meta, &to, &typed, &SystemPace) {
        Outcome {
            ok: true,
            message: format!("{label}: sent to {to}"),
        }
    } else {
        failed(label, &format!("could not write {to}'s inbox"))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn binding(run: Option<&str>, send: Option<&str>, to: Option<&str>) -> KeyBinding {
        KeyBinding {
            key: "T".to_owned(),
            label: "sync".to_owned(),
            run: run.map(str::to_owned),
            send: send.map(str::to_owned),
            press: None,
            prompt: None,
            to: to.map(str::to_owned),
        }
    }

    #[test]
    fn send_reaches_an_orchestration_tab_and_refuses_an_unknown_workspace() {
        let root = tempfile::tempdir().unwrap();
        let meta = root.path().join(".overbridge");
        std::fs::create_dir_all(&meta).unwrap();
        let host = Host {
            root: root.path(),
            own: &[],
        };

        for (to, ok, message) in [
            ("@root", true, "sync: sent to @root"),
            ("@prs", false, "sync: @prs runs no agent"),
            ("gone", false, "sync: there is no workspace gone"),
        ] {
            let binding = binding(None, Some("/ticket-sync"), Some(to));

            let got = send(host, &binding, &BindingTarget::default(), None);

            assert_eq!((got.ok, got.message.as_str()), (ok, message));
        }

        let inbox = std::fs::read_to_string(ob_fs::inbox::path(&meta, "@root")).unwrap();
        assert!(inbox.contains("/ticket-sync"), "{inbox}");
    }

    #[test]
    fn a_damaged_state_is_reported_by_targets_and_sends() {
        let root = tempfile::tempdir().unwrap();
        let meta = root.path().join(".overbridge");
        std::fs::create_dir_all(&meta).unwrap();
        let host = Host {
            root: root.path(),
            own: &[],
        };

        for (text, fault) in [
            (
                "{",
                "state.json: EOF while parsing an object at line 1 column 1",
            ),
            (
                r#"{"workspaces":{"a":{"repos":{"app":"x"}}}}"#,
                "state.json: workspaces.a.repos.app is a string, not a mapping",
            ),
        ] {
            std::fs::write(meta.join("state.json"), text).unwrap();

            let ticket = row_target(root.path(), "12", "", "acme/app", &[]);
            let pr = pr_row_target(root.path(), 1, "", "acme/app", "12-x");

            assert_eq!(
                (
                    ticket.map_err(|why| why.to_string()).err(),
                    pr.map_err(|why| why.to_string()).err()
                ),
                (Some(fault.to_owned()), Some(fault.to_owned()))
            );
        }

        std::fs::write(meta.join("state.json"), "{").unwrap();
        let binding = binding(None, Some("/ticket-sync"), Some("a"));

        let got = send(host, &binding, &BindingTarget::default(), None);

        assert_eq!(
            (got.ok, got.message.as_str()),
            (
                false,
                "sync: state.json: EOF while parsing an object at line 1 column 1"
            )
        );
    }

    #[test]
    fn a_run_is_told_the_row_and_reports_its_first_error_line() {
        let root = tempfile::tempdir().unwrap();
        let host = Host {
            root: root.path(),
            own: &[],
        };
        let run = binding(
            Some("echo \"$OVERBRIDGE_ITEM $OVERBRIDGE_REPO\" >&2; exit 3"),
            None,
            None,
        );
        let target = row_target(root.path(), "12", "", "acme/app", &[]).unwrap();

        let Started::Running(running) = start(host, &run, &target, None) else {
            panic!("a run starts a child");
        };

        assert_eq!(running.wait().message, "sync: 12 acme/app");
    }

    #[test]
    fn the_digest_moves_with_the_command_it_names() {
        assert_eq!(
            digest(&binding(Some("a"), None, None)) == digest(&binding(Some("b"), None, None)),
            false
        );
    }

    #[test]
    fn only_a_file_with_a_bindings_block_reports_why_it_did_not_load() {
        let root = tempfile::tempdir().unwrap();

        for (text, faulted) in [("bindings: [", true), ("other: [", false)] {
            std::fs::write(root.path().join("config.yml"), text).unwrap();

            let (list, fault) = load(root.path(), BindingPane::Tickets);

            assert_eq!((list.len(), fault.is_some()), (0, faulted), "{text}");
        }
    }
}
