//! `overbridge rm <name> [--force]`: remove a workspace (`removeWorkspace` of `src/commands.ts`).
//!
//! `remove_workspace` is the library entry, with no `Ctx`, so `start` can roll a workspace back with it. It hands the whole removal
//! back (`RemoveError::NeedsTypeScript`) only before it changes anything: no `/proc` to list processes from, or a state or cache
//! file of a shape this port does not read.

use std::io::Write;
use std::time::Duration;

use ob_cli::Env;
use ob_mux::Mux;
use ob_proc::ProcFs;
use ob_proc::tree::is_orchestration_tab;
use ob_units::Millis;
use ob_ws::{Hook, HookContext};
use serde_json::{Map, Value};

use crate::Ctx;
use crate::add::{hooks_report, lookup_repo, read_repos};
use crate::args::parse;
use crate::cleanup::is_orphan;
use crate::config::{LifeSection, Remove};
use crate::failure::Failure;
use crate::rm_folder::{Folder, remove_folder, untrust_claude};
use crate::rm_orphan::remove_orphan;
use crate::rm_stop::{report_leftover, stop_agent, stop_leftover};
pub use crate::rm_types::RemoveError;
use crate::rm_types::{Claim, Plan, failed, tree};
use crate::rm_unsaved::{Site, refuse_unsaved};
use crate::state::{agent_of, repo_names, update_state};

const USAGE: &str = "usage: overbridge rm <name> [--force]";

type Record = Map<String, Value>;

/// What a removal prints to and drives.
pub struct RemoveIo<'io> {
    /// Where the log lines and what the hooks print go.
    pub err: &'io mut dyn Write,
    /// The multiplexer whose tab of the workspace is closed.
    pub mux: &'io dyn Mux,
    /// Reads an environment variable.
    pub var: &'io dyn Fn(&str) -> Option<String>,
}

impl std::fmt::Debug for RemoveIo<'_> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("RemoveIo").finish_non_exhaustive()
    }
}

fn from_failure(failure: Failure) -> RemoveError {
    match failure {
        Failure::Message(text) => RemoveError::Failed(text),
        Failure::Fallback => RemoveError::NeedsTypeScript,
        Failure::Reported => RemoveError::Failed("the removal reported its own failure".to_owned()),
    }
}

/// The limits of a removal: the root `config.yml`'s `life.remove` over the defaults.
///
/// The defaults serve a root with no `config.yml`, or none with a `life` key. A file that cannot be read, or one whose `life` section
/// does not fit, refuses the removal before it stops anything: running with limits the user did not set would hide the mistake.
fn limits(root: &std::path::Path) -> Result<Remove, RemoveError> {
    let file = root.join("config.yml");
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(fault) if fault.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Remove::default());
        }
        Err(fault) => {
            return Err(failed(format!(
                "cannot read {}: {fault}; nothing was removed",
                file.display()
            )));
        }
    };
    let found = ob_cli::parse_yaml(&text, "config.yml")
        .map_err(|fault| failed(format!("{fault}; nothing was removed")))?;

    LifeSection::from_config(&found)
        .map(|section| section.remove)
        .map_err(|fault| failed(format!("{}: {fault}; nothing was removed", file.display())))
}

fn millis(value: ob_units::Duration) -> Duration {
    Duration::from_millis(u64::from(Millis::from(value)))
}

/// The workspaces `state.json` lists; none without a file.
fn listed_workspaces(env: &Env) -> Result<Record, RemoveError> {
    let state: Option<Value> = ob_fs::read_json(&env.meta().join("state.json"))
        .map_err(|_unreadable| RemoveError::NeedsTypeScript)?;

    state.map_or_else(
        || Ok(Record::new()),
        |root| {
            root.get("workspaces")
                .and_then(Value::as_object)
                .cloned()
                .ok_or(RemoveError::NeedsTypeScript)
        },
    )
}

/// The claims of a workspace record, in the order JavaScript lists them.
fn claims_of(record: &Record) -> Result<Vec<Claim>, RemoveError> {
    let repos = record
        .get("repos")
        .and_then(Value::as_object)
        .ok_or(RemoveError::NeedsTypeScript)?;

    repo_names(record)
        .map_err(from_failure)?
        .into_iter()
        .map(|repo| {
            let claim = repos
                .get(&repo)
                .and_then(Value::as_object)
                .ok_or(RemoveError::NeedsTypeScript)?;
            let branch = match claim.get("branch") {
                None => None,
                Some(Value::String(text)) => Some(text.clone()),
                Some(
                    Value::Null
                    | Value::Bool(_)
                    | Value::Number(_)
                    | Value::Array(_)
                    | Value::Object(_),
                ) => {
                    return Err(RemoveError::NeedsTypeScript);
                }
            };
            let pr = match claim.get("pr") {
                None | Some(Value::Null) => None,
                Some(Value::Number(number)) => number.as_u64().filter(|found| *found > 0),
                Some(Value::Bool(_) | Value::String(_) | Value::Array(_) | Value::Object(_)) => {
                    return Err(RemoveError::NeedsTypeScript);
                }
            };

            Ok(Claim { repo, branch, pr })
        })
        .collect()
}

/// Run each repo's `pre-remove` hooks; a failure stops the removal unless `force`.
fn run_pre_remove(
    plan: &Plan<'_>,
    claims: &[Claim],
    err: &mut dyn Write,
) -> Result<(), RemoveError> {
    for claim in claims {
        let context = HookContext {
            ws: plan.ws,
            repo: &claim.repo,
            branch: claim.branch.as_deref().filter(|text| !text.is_empty()),
            pr: claim.pr,
        };
        let report = hooks_report(
            &plan.env.root,
            plan.var,
            &mut *err,
            Hook::PreRemove,
            &context,
        );

        if !report.ok && !plan.force {
            return Err(failed(format!(
                "a pre-remove hook for {}/{} failed; nothing was removed (use --force to remove anyway): {}",
                plan.ws, claim.repo, report.detail
            )));
        }
    }

    Ok(())
}

/// Remove each repo's worktree; the first that fails ends the removal with what is and is not gone.
fn remove_worktrees(plan: &Plan<'_>, claims: &[Claim], stopped: &str) -> Result<(), RemoveError> {
    let mut removed: Vec<&str> = Vec::new();

    for claim in claims {
        let done = lookup_repo(&plan.env.root, &claim.repo)
            .map_err(|fault| fault.to_string())
            .and_then(|spec| {
                ob_git::remove_worktree(
                    &plan.env.root,
                    &spec,
                    &tree(&plan.env.root, plan.ws, &claim.repo),
                    plan.force,
                    plan.git_limit,
                )
                .map_err(|fault| fault.to_string())
            });

        if let Err(why) = done {
            let cause = format!("removing the {} worktree failed: {why}", claim.repo);

            return Err(failed(if removed.is_empty() {
                format!(
                    "{}: {cause}; no files were removed, but {stopped} were stopped (reopen it with: overbridge tab {})",
                    plan.ws, plan.ws
                )
            } else {
                format!(
                    "{} is partly removed (the {} worktrees are gone, {stopped} stopped); {cause}",
                    plan.ws,
                    removed.join(", ")
                )
            }));
        }
        removed.push(&claim.repo);
    }

    Ok(())
}

/// Remove a workspace state lists.
fn remove_listed(
    plan: &Plan<'_>,
    record: &Record,
    io: &mut RemoveIo<'_>,
) -> Result<(), RemoveError> {
    let claims = claims_of(record)?;
    let agy = agent_of(record).map_err(from_failure)? == "agy";
    let (env, ws) = (plan.env, plan.ws);

    if !plan.force {
        refuse_unsaved(&Site {
            env,
            ws,
            claims: &claims,
        })?;
    }
    run_pre_remove(plan, &claims, &mut *io.err)?;
    let caller = env.name.clone().or_else(|| (io.var)("OVERBRIDGE_NAME"));

    stop_agent(&env.meta(), ws, io.mux, caller.as_deref() == Some(ws));
    let listed = stop_leftover(&env.root, ws, plan.grace);
    let stopped = if report_leftover(&mut *io.err, ws, &listed) {
        "its tab, agent and processes"
    } else {
        "its tab and agent"
    };
    remove_worktrees(plan, &claims, stopped)?;

    for claim in &claims {
        untrust_claude(
            env,
            plan.var,
            &mut *io.err,
            &tree(&env.root, ws, &claim.repo),
        )?;
    }
    remove_folder(
        &Folder {
            env,
            var: plan.var,
            ws,
            agy,
            git_limit: plan.git_limit,
        },
        &mut *io.err,
    )?;
    // the worktrees and the folder are gone: whatever goes wrong now is a failure to report, never a run for TypeScript to repeat
    update_state(&env.meta(), |state| {
        state
            .get_mut("workspaces")
            .and_then(Value::as_object_mut)
            .ok_or(Failure::Fallback)?
            .shift_remove(ws);

        Ok(())
    })
    .map_err(|fault| match fault {
        Failure::Message(text) => failed(text),
        Failure::Fallback | Failure::Reported => failed(format!(
            "{ws} is removed, but state.json could not be updated to drop it; run overbridge cleanup to see what is left"
        )),
    })?;
    drop(writeln!(io.err, "removed {ws}"));

    Ok(())
}

/// Remove workspace `ws`: a listed one, or an orphan folder state does not list.
///
/// Without `force` it refuses when work would be lost, and a failing `pre-remove` hook stops it. It stops the workspace's tab, agent and
/// processes first.
///
/// # Errors
/// [`RemoveError::Failed`] with TypeScript's message when the removal was refused or went wrong, partly or not at all;
/// [`RemoveError::NeedsTypeScript`] when nothing was changed and the TypeScript CLI must serve it.
pub fn remove_workspace(
    env: &Env,
    ws: &str,
    force: bool,
    io: &mut RemoveIo<'_>,
) -> Result<(), RemoveError> {
    if is_orchestration_tab(ws) {
        return Err(failed(format!(
            "{ws} is an orchestration tab, which always stays open; it can't be removed or cleaned up"
        )));
    }

    if ProcFs::system().is_none() {
        return Err(RemoveError::NeedsTypeScript);
    }
    let section = limits(&env.root)?;
    let plan = Plan {
        env,
        var: io.var,
        ws,
        force,
        git_limit: millis(section.git_timeout),
        grace: millis(section.term_grace),
    };
    let listed = listed_workspaces(env)?;

    let Some(record) = listed.get(ws) else {
        let specs = read_repos(&env.root).map_err(from_failure)?;

        return if is_orphan(&env.root, &specs, ws, &listed, plan.git_limit) {
            remove_orphan(&plan, &specs, &mut *io.err)
        } else {
            Err(failed(format!("no workspace '{ws}'")))
        };
    };
    let record = record.as_object().ok_or(RemoveError::NeedsTypeScript)?;

    remove_listed(&plan, record, io)
}

/// `-f`, `-ff`, `-fff`: a short-flag cluster of only the boolean `f`.
fn is_force_cluster(word: &str) -> bool {
    word.strip_prefix('-')
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte == b'f'))
}

/// `-f` is `--force`, until a `--`; so is a cluster of nothing but `f` (`-ff`), as Bun's `parseArgs` reads one.
fn long_force(words: &[&str]) -> Vec<String> {
    let mut after = false;

    words
        .iter()
        .map(|word| {
            after = after || *word == "--";

            if !after && is_force_cluster(word) {
                "--force".to_owned()
            } else {
                (*word).to_owned()
            }
        })
        .collect()
}

/// `overbridge rm`. `--background-finish` is TypeScript's.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let long = long_force(words);
    let refs: Vec<&str> = long.iter().map(String::as_str).collect();
    let parsed = parse(&refs, &[], &["force", "background-finish"])?;

    let [name] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };

    if parsed.flag("background-finish") {
        return Err(Failure::Fallback);
    }
    let mut io = RemoveIo {
        err: &mut *ctx.err,
        mux: ctx.mux,
        var: ctx.var,
    };

    remove_workspace(ctx.env, name, parsed.flag("force"), &mut io).map_err(|fault| match fault {
        RemoveError::Failed(text) => Failure::say(text),
        RemoveError::NeedsTypeScript => Failure::Fallback,
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;
    use crate::rm_stop::Leftover;

    #[rstest]
    #[case(&["w1", "-f"], &["w1", "--force"])]
    #[case(&["-f", "w1", "--force"], &["--force", "w1", "--force"])]
    #[case(&["w1", "--", "-f"], &["w1", "--", "-f"])]
    #[case(&["w1", "-ff"], &["w1", "--force"])]
    #[case(&["-fff", "w1", "-f"], &["--force", "w1", "--force"])]
    #[case(&["-fx"], &["-fx"])]
    #[case(&["-"], &["-"])]
    #[case(&["--", "-ff"], &["--", "-ff"])]
    fn a_short_force_is_the_long_one_until_the_separator(
        #[case] words: &[&str],
        #[case] want: &[&str],
    ) {
        assert_eq!(long_force(words), want);
    }

    #[rstest]
    #[case(json!({"repos": {"app": {"branch": "feat/x", "pr": 7}}}), Some(("app", Some("feat/x"), Some(7))))]
    #[case(json!({"repos": {"app": {"pr": 0}}}), Some(("app", None, None)))]
    #[case(json!({"repos": {"app": {"branch": null}}}), None)]
    #[case(json!({"repos": {"app": {"pr": "7"}}}), None)]
    #[case(json!({"repos": {"7": {}}}), Some(("7", None, None)))]
    #[case(json!({"repos": []}), None)]
    fn a_claim_is_read_or_left_to_typescript(
        #[case] record: Value,
        #[case] want: Option<(&str, Option<&str>, Option<u64>)>,
    ) {
        let empty = Record::new();
        let got = claims_of(record.as_object().unwrap_or(&empty))
            .ok()
            .and_then(|claims| {
                claims
                    .into_iter()
                    .next()
                    .map(|claim| (claim.repo, claim.branch, claim.pr))
            });

        assert_eq!(
            got,
            want.map(|(repo, branch, pr)| (repo.to_owned(), branch.map(str::to_owned), pr))
        );
    }

    #[rstest]
    #[case(&[], "")]
    #[case(&[4], "stopped 1 process of w1 (4)")]
    #[case(&[4, 9], "stopped 2 processes of w1 (4, 9)")]
    fn stopped_processes_are_counted_in_the_log(#[case] pids: &[u32], #[case] want: &str) {
        let mut err = Vec::new();

        assert!(report_leftover(
            &mut err,
            "w1",
            &Leftover::Stopped(pids.to_vec())
        ));
        assert_eq!(String::from_utf8_lossy(&err).trim_end(), want);
    }
}
