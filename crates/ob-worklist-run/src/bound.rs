//! The bindings of the Tickets pane on this machine: the root config's `bindings` block, the `run` child and the `send` put in
//! a workspace's inbox.

use std::fs::File;
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use ob_bindings::{
    BINDING_TIMEOUT_MS, BindingPane, BindingTarget, ClaimedBranch, KeyBinding, Outcome,
    binding_env, pane_bindings, run_outcome, send_target_of, send_text_of, ticket_target,
    workspace_for_item,
};
use ob_cli::Env;
use ob_fs::SystemPace;
use ob_fs::inbox::Notice;
use ob_proc::tree::{is_orchestration_tab, runs_agent};

use crate::Machine;
use ob_proto::gui::WorkRow;
use ob_proto::state::State;
use ob_worklist::row_repos;

/// The most stderr a run keeps: the footer shows one line.
const STDERR_MAX: u64 = 64 * 1024;

/// The bindings as last read, and the config file's time then.
#[derive(Debug)]
struct Loaded {
    stamp: Option<SystemTime>,
    list: Vec<KeyBinding>,
    fault: Option<String>,
}

/// A `run` child going.
#[derive(Debug)]
struct Running {
    child: Child,
    began: Instant,
    label: String,
    stderr: PathBuf,
}

/// What the pane's bindings have read and started.
#[derive(Debug, Default)]
pub(crate) struct Runs {
    loaded: Option<Loaded>,
    running: Option<Running>,
    done: Option<Outcome>,
}

fn has_block(text: &str) -> bool {
    text.lines().any(|line| {
        line.strip_prefix("bindings")
            .is_some_and(|rest| rest.trim_start().starts_with(':'))
    })
}

fn read(env: &Env) -> Loaded {
    let file = env.root.join("config.yml");
    let stamp = std::fs::metadata(&file)
        .and_then(|meta| meta.modified())
        .ok();
    let text = std::fs::read_to_string(&file).unwrap_or_default();

    match ob_config::parse_yaml(&text, &file.display().to_string()) {
        Ok(config) => Loaded {
            stamp,
            list: pane_bindings(config.get("bindings"), BindingPane::Tickets),
            fault: None,
        },
        Err(error) => Loaded {
            stamp,
            list: Vec::new(),
            fault: has_block(&text).then(|| {
                let named = error
                    .to_string()
                    .replace(&file.display().to_string(), "config.yml");

                format!(
                    "bindings not loaded: {}",
                    named
                        .split('\n')
                        .map(str::trim)
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join("; ")
                )
            }),
        },
    }
}

impl Runs {
    pub(crate) fn bindings(
        &mut self,
        env: &Env,
        reload: bool,
    ) -> (Vec<KeyBinding>, Option<String>) {
        let stamp = std::fs::metadata(env.root.join("config.yml"))
            .and_then(|meta| meta.modified())
            .ok();
        let fresh = self
            .loaded
            .as_ref()
            .is_some_and(|loaded| !reload || loaded.stamp == stamp);

        if !fresh {
            self.loaded = Some(read(env));
        }

        self.loaded.as_ref().map_or_else(
            || (Vec::new(), None),
            |loaded| (loaded.list.clone(), loaded.fault.clone()),
        )
    }

    pub(crate) fn target(env: &Env, row: &WorkRow) -> BindingTarget {
        let claims = claims(env);
        let repos: Vec<String> = row_repos(row).into_iter().map(str::to_owned).collect();

        ticket_target(
            &row.id,
            &row.url,
            &row.repo,
            workspace_for_item(&claims, &row.id, &repos),
        )
    }

    pub(crate) fn begin(
        &mut self,
        host: &Machine,
        binding: &KeyBinding,
        target: &BindingTarget,
        input: Option<&str>,
    ) {
        let text = input.map(str::trim).filter(|text| !text.is_empty());

        self.done = None;

        if binding.prompt.is_some() && text.is_none() {
            self.done = Some(failed(&binding.label, "nothing typed, so nothing done"));

            return;
        }

        if let Some(run) = &binding.run {
            match start_run(host, run, target, text) {
                Ok((child, stderr)) => {
                    self.running = Some(Running {
                        child,
                        began: Instant::now(),
                        label: binding.label.clone(),
                        stderr,
                    });
                }
                Err(error) => self.done = Some(failed(&binding.label, &error.to_string())),
            }

            return;
        }

        self.done = Some(send(host, binding, target, text));
    }

    pub(crate) fn poll(&mut self) -> Option<Outcome> {
        if let Some(done) = self.done.take() {
            return Some(done);
        }

        let running = self.running.as_mut()?;
        let status = match running.child.try_wait() {
            Ok(Some(status)) => Some(status.code().unwrap_or(-1)),
            Ok(None) if running.began.elapsed() < Duration::from_millis(BINDING_TIMEOUT_MS) => {
                return None;
            }
            Ok(None) | Err(_) => {
                drop(running.child.kill());
                drop(running.child.wait());

                None
            }
        };
        let finished = self.running.take()?;
        let stderr = read_stderr(&finished.stderr);

        drop(std::fs::remove_file(&finished.stderr));

        Some(run_outcome(&finished.label, status.unwrap_or(124), &stderr))
    }
}

fn failed(label: &str, why: &str) -> Outcome {
    Outcome {
        ok: false,
        message: format!("{label}: {why}"),
    }
}

fn read_stderr(path: &PathBuf) -> String {
    use std::io::Read as _;

    let mut text = String::new();

    if let Ok(file) = File::open(path) {
        drop(file.take(STDERR_MAX).read_to_string(&mut text));
    }

    text
}

fn start_run(
    host: &Machine,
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

    command
        .args(["-c", run])
        .current_dir(&host.env.root)
        .env("OVERBRIDGE_ROOT", &host.env.root)
        .env("OVERBRIDGE_SELF", host.own.join(" "))
        .envs(binding_env(target, input))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(File::create(&stderr)?)
        .process_group(0);

    Ok((command.spawn()?, stderr))
}

fn state(env: &Env) -> Option<State> {
    serde_json::from_str(&std::fs::read_to_string(env.meta().join("state.json")).ok()?).ok()
}

fn claims(env: &Env) -> Vec<ClaimedBranch> {
    let Some(state) = state(env) else {
        return Vec::new();
    };

    state
        .workspaces
        .iter()
        .filter(|(_, workspace)| workspace.removing.is_none())
        .flat_map(|(ws, workspace)| {
            workspace.repos.iter().filter_map(move |(repo, claim)| {
                Some(ClaimedBranch {
                    ws: ws.clone(),
                    repo: repo.clone(),
                    branch: claim.branch.clone()?,
                })
            })
        })
        .collect()
}

/// A `send` binding: the text put in the target workspace's inbox.
fn send(
    host: &Machine,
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
            "no workspace holds this row; set `to` on the binding",
        );
    };

    // an orchestration tab has no workspace record
    if is_orchestration_tab(&to) {
        if !runs_agent(&to) {
            return failed(label, &format!("{to} runs no agent"));
        }
    } else {
        let state = state(&host.env);
        let Some(workspace) = state.as_ref().and_then(|state| state.workspaces.get(&to)) else {
            return failed(label, &format!("there is no workspace {to}"));
        };

        if workspace.iceboxed.is_some() {
            return failed(
                label,
                &format!("{to} is iceboxed, so no agent is running; thaw it first"),
            );
        }
    }

    if ob_inbox::push(&host.env.meta(), &to, Notice::Message, &typed, &SystemPace) {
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

    #[test]
    fn send_reaches_an_orchestration_tab_and_refuses_an_unknown_workspace() {
        let root = tempfile::tempdir().unwrap();
        let env = Env {
            root: root.path().to_path_buf(),
            cwd: root.path().to_path_buf(),
            name: None,
        };
        std::fs::create_dir_all(env.meta()).unwrap();
        let host = Machine::new(env.clone(), Vec::new());

        for (to, ok, message) in [
            ("@root", true, "sync: sent to @root"),
            ("@prs", false, "sync: @prs runs no agent"),
            ("gone", false, "sync: there is no workspace gone"),
        ] {
            let binding = KeyBinding {
                key: "T".to_owned(),
                label: "sync".to_owned(),
                run: None,
                send: Some("/ticket-sync".to_owned()),
                prompt: None,
                to: Some(to.to_owned()),
            };

            let got = send(&host, &binding, &BindingTarget::default(), None);

            assert_eq!((got.ok, got.message.as_str()), (ok, message));
        }

        let inbox = std::fs::read_to_string(ob_fs::inbox::path(&env.meta(), "@root")).unwrap();
        assert!(inbox.contains("/ticket-sync"), "{inbox}");
    }
}
