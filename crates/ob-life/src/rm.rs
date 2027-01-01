//! `overbridge rm <name> [--force]`: remove a workspace; `rm <name> --background-finish` finishes a backgrounded removal (`rm_finish.rs`).
//!
//! `remove_workspace` is the library entry, with no `Ctx`, so `start` can roll back with it. A state or cache file of an unread shape
//! fails the removal with a message before anything changes.

use std::collections::HashSet;
use std::io::Write;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_cli::Env;
use ob_history::store;
use ob_prlist::Bots;
use ob_proc::tree::is_orchestration_tab;
use ob_refresh::top_port::TopProviders;
use ob_units::Millis;
use ob_ws::{Hook, HookContext};
use serde_json::{Map, Value};

use crate::add::{hooks_report, lookup_repo, read_repos};
use crate::branches_run::{candidates, cull_after_rm};
use crate::cleanup::is_orphan;
use crate::cleanup_rounds::ReadError;
use crate::config::{LifeSection, Remove};
use crate::failure::Failure;
use crate::hosted::SessionApi;
use crate::names;
use crate::rm_folder::{Folder, remove_folder, save_reports, untrust_claude};
use crate::rm_orphan::remove_orphan;
use crate::rm_sessions::reap_sessions;
use crate::rm_stop::{report_leftover, stop_agent, stop_leftover};
pub use crate::rm_types::RemoveError;
use crate::rm_types::{Claim, Guard, Plan, failed, from_failure, orchestration_refusal, tree};
use crate::rm_unsaved::{Site, refuse_unsaved};
use crate::state::{update_state, workspaces_in, workspaces_mut};

type Record = Map<String, Value>;

/// What a removal prints to and drives.
pub struct RemoveIo<'io> {
    pub bots: Bots,
    /// Where the log lines and what the hooks print go.
    pub err: &'io mut dyn Write,
    /// Reads an environment variable.
    pub var: &'io dyn Fn(&str) -> Option<String>,
    /// obd, asked to end the PTY sessions of the removed workspace; none when the server is disabled.
    pub obd: Option<&'io dyn SessionApi>,
    /// The linked trackers' top item reads, for the check that no work is unsaved.
    pub tops: TopProviders,
}

impl std::fmt::Debug for RemoveIo<'_> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("RemoveIo").finish_non_exhaustive()
    }
}

/// The root `config.yml`'s `life.remove` over the defaults (used with no file or no `life` key).
///
/// An unreadable file or ill-fitting `life` section refuses the removal before it stops anything: limits the
/// user did not set would hide the mistake.
pub(crate) fn limits(root: &std::path::Path) -> Result<Remove, RemoveError> {
    let file = root.join("config.yml");
    let text = match ob_config::read_root_text(&file) {
        Ok(text) => text,
        Err(fault) if fault.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Remove::default());
        }
        Err(fault) => {
            return Err(failed(format!(
                "cannot read {}: {fault}. Nothing was removed",
                file.display()
            )));
        }
    };
    let found = ob_cli::parse_yaml(&text, "config.yml")
        .map_err(|fault| failed(format!("{fault}. Nothing was removed")))?;

    LifeSection::from_config(&found)
        .map(|section| section.remove)
        .map_err(|fault| failed(format!("{}: {fault}. Nothing was removed", file.display())))
}

pub(crate) fn millis(value: ob_units::Duration) -> Duration {
    Duration::from_millis(u64::from(Millis::from(value)))
}

/// The workspaces `state.json` lists; none without a file.
pub(crate) fn listed_workspaces(env: &Env) -> Result<Record, RemoveError> {
    let state: Option<Value> = ob_fs::read_json(&env.meta().join("state.json"))
        .map_err(|fault| failed(format!("state.json cannot be read: {fault}")))?;

    state.map_or_else(
        || Ok(Record::new()),
        |root| {
            workspaces_in(&root)
                .map(|all| all.fields().clone())
                .ok_or_else(|| failed("state.json has no workspaces mapping"))
        },
    )
}

/// The keys of a JavaScript object in the order it lists them: canonical array indexes ascending, then the rest as written.
fn js_key_order<'keys>(keys: impl Iterator<Item = &'keys String>) -> Vec<String> {
    let mut indexes: Vec<(u32, &String)> = Vec::new();
    let mut others: Vec<&String> = Vec::new();

    for key in keys {
        let canonical = key == "0" || (!key.starts_with('0') && !key.is_empty());

        match key.parse::<u32>() {
            Ok(index) if canonical && index != u32::MAX => indexes.push((index, key)),
            Ok(_) | Err(_) => others.push(key),
        }
    }
    indexes.sort_by_key(|(index, _key)| *index);

    indexes
        .into_iter()
        .map(|(_index, key)| key)
        .chain(others)
        .cloned()
        .collect()
}

/// The claims of a workspace record, in the order JavaScript lists them.
pub(crate) fn claims_of(ws: &str, record: &Record) -> Result<Vec<Claim>, RemoveError> {
    let odd = |what: &str| failed(format!("state.json: {what}"));
    let repos = record
        .get("repos")
        .and_then(Value::as_object)
        .ok_or_else(|| odd(&format!("workspace {ws} has no repos mapping")))?;

    js_key_order(repos.keys())
        .into_iter()
        .map(|repo| {
            let claim = repos
                .get(&repo)
                .and_then(Value::as_object)
                .ok_or_else(|| odd(&format!("the claim of {ws}/{repo} is not a mapping")))?;
            let branch = match claim.get("branch") {
                None | Some(Value::Null) => None,
                Some(Value::String(text)) => Some(text.clone()),
                Some(Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_)) => {
                    return Err(odd(&format!("the branch of {ws}/{repo} is not text")));
                }
            };
            let pr = match claim.get("pr") {
                None | Some(Value::Null) => None,
                Some(Value::Number(number)) => number.as_u64().filter(|found| *found > 0),
                Some(Value::Bool(_) | Value::String(_) | Value::Array(_) | Value::Object(_)) => {
                    return Err(odd(&format!("the PR of {ws}/{repo} is not a number")));
                }
            };

            Ok(Claim { repo, branch, pr })
        })
        .collect()
}

/// The branches the claims of every workspace but `skip` hold on `repo`.
pub(crate) fn claimed_by_others(
    env: &Env,
    repo: &str,
    skip: Option<&str>,
) -> Result<HashSet<String>, ReadError> {
    let listed = listed_workspaces(env).map_err(|fault| ReadError::new(fault.to_string()))?;
    let mut held = HashSet::new();

    for (ws, record) in &listed {
        if skip == Some(ws.as_str()) {
            continue;
        }
        let claims = record
            .as_object()
            .ok_or_else(|| ReadError::new(format!("state.json: workspace {ws} is not a mapping")))
            .and_then(|found| {
                claims_of(ws, found).map_err(|fault| ReadError::new(fault.to_string()))
            })?;

        held.extend(
            claims
                .into_iter()
                .filter(|claim| claim.repo == repo)
                .filter_map(|claim| claim.branch),
        );
    }

    Ok(held)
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
            (&plan.env.root, plan.env.vocabulary),
            plan.var,
            &mut *err,
            Hook::PreRemove,
            &context,
        );

        if !report.ok && !matches!(plan.guard, Guard::Force) {
            return Err(failed(format!(
                "a pre-remove hook for {}/{} failed. Nothing was removed (use --force to remove anyway): {}",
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
                    plan.guard.discards(),
                    plan.git_limit,
                )
                .map_err(|fault| fault.to_string())
            });

        if let Err(why) = done {
            let cause = format!("removing the {} worktree failed: {why}", claim.repo);

            return Err(failed(if removed.is_empty() {
                format!(
                    "{}: {cause}. No files were removed, but {stopped} were stopped (reopen it with: overbridge tab {})",
                    plan.ws, plan.ws
                )
            } else {
                format!(
                    "{} is partly removed (the {} worktrees are gone, {stopped} stopped). Cause: {cause}",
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
    let claims = claims_of(plan.ws, record)?;
    let (env, ws) = (plan.env, plan.ws);

    if matches!(plan.guard, Guard::Check) {
        refuse_unsaved(
            io.bots,
            &Site {
                env,
                ws,
                claims: &claims,
            },
            io.tops,
            io.obd,
            &mut *io.err,
        )?;
    }
    run_pre_remove(plan, &claims, &mut *io.err)?;
    stop_agent(&env.meta(), ws);
    // with the agent: no session of the workspace may outlive a removal that goes wrong later
    reap_sessions(env, io.obd, ws, &mut *io.err);
    let listed = stop_leftover(&env.root, ws, plan.grace);
    let stopped = if report_leftover(&mut *io.err, ws, &listed) {
        "its agent and processes"
    } else {
        "its agent"
    };
    let leftovers = candidates(&env.root, &claims);

    if let Guard::Backed(verify) = plan.guard {
        verify()?;
    }
    let forced = matches!(plan.guard, Guard::Force);
    save_reports(&env.meta(), ws, forced, &mut *io.err)?;
    remove_worktrees(plan, &claims, stopped)?;
    cull_after_rm(
        plan,
        &|repo| claimed_by_others(env, repo, Some(ws)),
        &leftovers,
        &mut *io.err,
    );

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
            git_limit: plan.git_limit,
        },
        &mut *io.err,
    )?;
    // the worktrees and the folder are gone: whatever goes wrong now is a failure to report
    update_state(&env.meta(), |state| {
        workspaces_mut(state)
            .ok_or_else(|| Failure::say("state.json has no workspaces mapping"))?
            .shift_remove(ws);

        Ok(())
    })
    .map_err(|fault| match fault {
        Failure::Message(text) => failed(text),
        Failure::Fallback | Failure::Reported => failed(format!(
            "{ws} is removed, but state.json could not be updated to drop it. Run overbridge cleanup to see what is left"
        )),
    })?;
    drop(writeln!(io.err, "removed {ws}"));

    Ok(())
}

/// Remove workspace `ws`: a listed one, or an orphan folder state does not list.
///
/// Stops its tab, agent and processes first; with no `/proc` to list processes, says so and goes on. Without `force` it refuses when work
/// would be lost, and a failing `pre-remove` hook stops it.
///
/// # Errors
/// [`RemoveError::Failed`] with a message when the removal was refused or went wrong, partly or not at all, or when
/// `state.json` is of a shape it does not read (before anything is changed).
pub fn remove_workspace(
    env: &Env,
    ws: &str,
    force: bool,
    io: &mut RemoveIo<'_>,
) -> Result<(), RemoveError> {
    let guard = if force { Guard::Force } else { Guard::Check };

    remove_guarded(env, ws, guard, io)
}

/// [`remove_workspace`] with the guard spelt out.
pub(crate) fn remove_guarded(
    env: &Env,
    ws: &str,
    guard: Guard<'_>,
    io: &mut RemoveIo<'_>,
) -> Result<(), RemoveError> {
    if is_orchestration_tab(ws) {
        return Err(failed(orchestration_refusal(ws)));
    }
    let section = limits(&env.root)?;
    let plan = Plan {
        env,
        var: io.var,
        ws,
        guard,
        git_limit: millis(section.git_timeout),
        grace: millis(section.term_grace),
    };
    let listed = listed_workspaces(env)?;

    let Some(record) = listed.get(ws) else {
        let specs = read_repos(&env.root).map_err(from_failure)?;

        return if is_orphan(&env.root, &specs, ws, &listed, plan.git_limit) {
            names::remember(&env.meta(), ws).map_err(|fault| failed(fault.to_string()))?;
            reap_sessions(env, io.obd, ws, &mut *io.err);

            remove_orphan(&plan, &specs, &mut *io.err)?;
            note_removed(env, ws, &mut *io.err);

            Ok(())
        } else {
            Err(failed(format!("no workspace '{ws}'")))
        };
    };
    let record = record
        .as_object()
        .ok_or_else(|| failed(format!("state.json: workspace {ws} is not a mapping")))?;

    // a workspace older than the ledger is listed as it goes, so its name is not handed out again
    names::remember(&env.meta(), ws).map_err(|fault| failed(fault.to_string()))?;

    remove_listed(&plan, record, io)?;
    note_removed(env, ws, &mut *io.err);

    Ok(())
}

/// End the lifecycle timing of `ws`: a record in its history, when it has one. A failed write is only reported.
fn note_removed(env: &Env, ws: &str, err: &mut dyn Write) {
    ob_fs::login::forget(&env.meta(), ws);
    ob_fs::planning::clear(&env.meta(), ws);
    let file = store::file_for(&env.meta().join("history"), ws);

    if !file.exists() {
        return;
    }
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        });
    let record = serde_json::json!({ "kind": "removed", "at": at });

    if let Err(fault) = store::append_record(&file, &record) {
        drop(writeln!(
            err,
            "{ws}: cannot end its lifecycle timing: {fault}"
        ));
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;
    use crate::rm_stop::Leftover;

    #[rstest]
    #[case(json!({"repos": {"app": {"branch": "feat/x", "pr": 7}}}), Some(("app", Some("feat/x"), Some(7))))]
    #[case(json!({"repos": {"app": {"pr": 0}}}), Some(("app", None, None)))]
    #[case(json!({"repos": {"app": {"branch": null}}}), Some(("app", None, None)))]
    #[case(json!({"repos": {"app": {"branch": 3}}}), None)]
    #[case(json!({"repos": {"app": {"pr": "7"}}}), None)]
    #[case(json!({"repos": {"7": {}}}), Some(("7", None, None)))]
    #[case(json!({"repos": []}), None)]
    fn a_claim_is_read_or_refused_by_name(
        #[case] record: Value,
        #[case] want: Option<(&str, Option<&str>, Option<u64>)>,
    ) {
        let empty = Record::new();
        let got = claims_of("w1", record.as_object().unwrap_or(&empty))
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

    #[test]
    fn repos_come_in_the_order_javascript_lists_them() {
        let record = json!({"repos": {"b": {}, "10": {}, "a": {}, "2": {}, "01": {}}});
        let empty = Record::new();
        let names: Vec<String> = claims_of("w1", record.as_object().unwrap_or(&empty))
            .unwrap_or_default()
            .into_iter()
            .map(|claim| claim.repo)
            .collect();

        assert_eq!(names, ["2", "10", "b", "a", "01"]);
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
