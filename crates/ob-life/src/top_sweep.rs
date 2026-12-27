//! `overbridge top sweep`: the merged-PR sweep over real state, git and obd; obd runs it every merge-sweep
//! interval (`sweep_run.rs`).
//!
//! Stale top caches refresh through obd first (`POST /refresh/top/<ws>`), in-process only for what obd cannot take.
//! Then it lifts the icebox of merged `check-wait` workspaces, decides every workspace with `ob_sweep::sweep_merged`, marks those held by unsaved work, thaws those
//! whose blocker merged and starts removing those that may go.

use crate::journal;
use ob_automation::Note;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::thread;

use ob_cli::Env;
use ob_git::Git;
use ob_proto::state::{CleanupCause, CleanupRecord, State, WorkspaceBlocker};
use ob_sweep::{
    AgentFacts, AgentSource, BlockerFacts, BlockerVerdict, PortError, Refresh, SweepFacts, Verdict,
    blocker_verdict, merged_check_waits, merged_prompt, record_blocks, record_marks,
    stale_candidates, sweep_merged,
};
use ob_ws::{agent_detail, at_rest};
use serde_json::{Map, Value, json};

use crate::args::parse;
use crate::failure::Failure;
use crate::heads::read_head_sha;
use crate::hosted::SessionApi;
use crate::hosted_net::SocketApi;
use crate::inbox_wake::tell_blocker;
use crate::layout::own_command;
use crate::merge_cancel::cancel_merged;
use crate::opening::log;
use crate::order::{is_removing, pid_alive};
use crate::rm::claims_of;
use crate::rm_begin::{Begin, BeginIo, Landing, begin_removal, worker_spawner};
use crate::rm_cache::{Record as SharedTop, claimed_cache, has_merged, held_top};
use crate::rm_types::RemoveError;
use crate::rm_unsaved::{Site, no_unsaved_work, read_again};
use crate::state::{read_state_value, update_state, workspaces_of};
use crate::{Ctx, Session};

type Record = Map<String, Value>;

fn port_error(fault: impl std::fmt::Display) -> PortError {
    PortError::new(fault.to_string())
}

/// Milliseconds as the float the agent-state reader takes; an unrepresentable one reads as far in the future.
fn millis(ms: u64) -> f64 {
    ms.to_string().parse().unwrap_or(f64::MAX)
}

/// Whether the hook wrote a turn summary with edits in it (`readTurn(ws)?.edits > 0`).
fn turn_has_edits(env: &Env, ws: &str) -> bool {
    std::fs::read_to_string(env.meta().join("agent").join(format!("{ws}.turn.json")))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|turn| turn.get("edits").and_then(Value::as_f64))
        .is_some_and(|edits| edits.is_finite() && edits > 0.0)
}

/// Whether the cache of `ws` says every claimed PR merged, unless a claim moved since it was built.
fn cache_merged(top: Option<SharedTop>, workspaces: &Record, ws: &str) -> Result<bool, PortError> {
    let record = workspaces
        .get(ws)
        .and_then(Value::as_object)
        .ok_or_else(|| port_error(format!("no workspace '{ws}'")))?;
    let claims = claims_of(ws, record).map_err(port_error)?;

    Ok(top.is_some_and(|held| has_merged(&claimed_cache(held, &claims))))
}

type Fresh = RefCell<BTreeMap<String, SharedTop>>;

/// What the sweep reads of the world, live.
struct World<'world> {
    env: &'world Env,
    now_ms: u64,
    workspaces: &'world Record,
    obd: Option<&'world SocketApi>,
    fresh: &'world Fresh,
}

impl World<'_> {
    fn top(&self, ws: &str) -> Option<SharedTop> {
        let fresh = self.fresh.borrow().get(ws).cloned();

        fresh.or_else(|| held_top(self.obd.map(|api| -> &dyn SessionApi { api }), ws))
    }
}

impl AgentSource for World<'_> {
    fn agent(&self, ws: &str) -> Result<AgentFacts, PortError> {
        let alive = |pid: u32| pid_alive(u64::from(pid));
        let detail = agent_detail(&self.env.meta(), ws, millis(self.now_ms), &alive);
        let mid_turn = detail.is_some_and(|found| !at_rest(Some(&found.state)) || found.agents > 0);

        Ok(AgentFacts {
            working: mid_turn && turn_has_edits(self.env, ws),
            mid_turn,
        })
    }
}

impl SweepFacts for World<'_> {
    fn cache_at(&self, ws: &str) -> Result<Option<u64>, PortError> {
        Ok(self
            .top(ws)
            .and_then(|held| held.get("at").and_then(Value::as_u64)))
    }

    fn merged(&self, ws: &str) -> Result<bool, PortError> {
        cache_merged(self.top(ws), self.workspaces, ws)
    }

    fn clean(&self, ws: &str) -> Result<bool, PortError> {
        let record = self
            .workspaces
            .get(ws)
            .and_then(Value::as_object)
            .ok_or_else(|| port_error(format!("no workspace '{ws}'")))?;
        let claims = claims_of(ws, record).map_err(port_error)?;
        let site = Site {
            env: self.env,
            ws,
            claims: &claims,
        };

        Ok(no_unsaved_work(
            &site,
            &Git::default(),
            self.top(ws).as_ref(),
        ))
    }

    fn rm_ok(&self, ws: &str) -> Result<bool, PortError> {
        Ok(ob_guard::rm_allow::verdict(&self.env.root, &self.env.meta(), ws).is_ok())
    }
}

/// Refreshes in this process the caches obd did not take.
struct Refresher<'refresher> {
    env: &'refresher Env,
    served: BTreeSet<String>,
    obd: Option<&'refresher SocketApi>,
    fresh: &'refresher Fresh,
}

impl Refresh for Refresher<'_> {
    fn refresh(&mut self, ws: &str) {
        if self.served.contains(ws) {
            return;
        }
        // a cache that cannot be read again stays as it was
        let obd = self.obd.map(|api| -> &dyn SessionApi { api });

        if let Some(found) = read_again(self.env, ws, obd) {
            self.fresh.borrow_mut().insert(ws.to_owned(), found);
        }
    }
}

/// A workspace name that is one path segment, so it can be part of a request path unescaped.
fn is_segment(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|found| found.is_ascii_alphanumeric() || matches!(found, '-' | '_' | '.'))
}

/// The workspaces obd refreshed: all asked at once, as it caps how many run together.
fn serve_refresh(obd: Option<&SocketApi>, stale: &[String]) -> BTreeSet<String> {
    let Some(host) = obd else {
        return BTreeSet::new();
    };

    thread::scope(|scope| {
        let mut asked = Vec::new();

        for ws in stale.iter().filter(|ws| is_segment(ws)) {
            asked.push(scope.spawn(move || {
                let reply = host.call("POST", &format!("/refresh/top/{ws}"), None);

                (ws.clone(), reply.is_some_and(|answer| answer.status == 200))
            }));
        }

        asked
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .filter(|(_, served)| *served)
            .map(|(ws, _)| ws)
            .collect()
    })
}

/// Set or clear each workspace's "merged · unsaved work" mark, writing state only when a mark changes.
fn apply_blocks(ctx: &mut Ctx<'_>, state: &State, verdicts: &BTreeMap<String, Verdict>) {
    let mut next = state.clone();

    if !record_blocks(&mut next, verdicts) {
        return;
    }
    let changed: Vec<(String, bool)> = next
        .workspaces
        .iter()
        .filter(|(ws, workspace)| {
            state
                .workspaces
                .get(*ws)
                .is_some_and(|old| old.removal_blocked != workspace.removal_blocked)
        })
        .map(|(ws, workspace)| (ws.clone(), workspace.removal_blocked.is_some()))
        .collect();
    let written = update_state(&ctx.env.meta(), |root| {
        for (ws, blocked) in &changed {
            let Some(record) = root
                .get_mut("workspaces")
                .and_then(|all| all.get_mut(ws))
                .and_then(Value::as_object_mut)
            else {
                continue;
            };

            record.shift_remove("removalBlocked");
            if *blocked {
                record.insert("removalBlocked".to_owned(), json!("merged-unsaved"));
            }
        }

        Ok(())
    });

    if let Err(fault) = written {
        log(ctx, &format!("sweep: {fault}"));
        return;
    }
    for (ws, blocked) in &changed {
        let note = if *blocked {
            Note::done(("sweep", "mark"), "merged with unsaved work, so it is kept")
        } else {
            Note::done(("sweep", "unmark"), "its unsaved work is gone")
        };
        journal(ctx).note(&note.ws(ws));
    }
}

/// Each repo's HEAD of `ws`; none when one cannot be read, so the workspace is not marked on a guess.
fn heads_of(env: &Env, workspaces: &Record, ws: &str) -> Option<BTreeMap<String, String>> {
    let record = workspaces.get(ws)?.as_object()?;
    let claims = claims_of(ws, record).ok()?;

    claims
        .iter()
        .map(|claim| {
            read_head_sha(&env.root.join(ws).join(&claim.repo)).map(|sha| (claim.repo.clone(), sha))
        })
        .collect()
}

/// Persist the removals as `markedForRemoval` (dropping marks no longer removable) in one state write before they
/// begin; `beginRemoval` consumes a mark.
fn apply_marks(
    ctx: &mut Ctx<'_>,
    state: &State,
    workspaces: &Record,
    outcome: &ob_sweep::SweepOutcome,
) {
    let heads: BTreeMap<String, BTreeMap<String, String>> = outcome
        .removals
        .iter()
        .filter_map(|removal| {
            heads_of(ctx.env, workspaces, &removal.ws).map(|found| (removal.ws.clone(), found))
        })
        .collect();
    let mut next = state.clone();

    if !record_marks(
        &mut next,
        &outcome.removals,
        &heads,
        &outcome.faulted,
        &ob_gh::iso_text(ctx.now_ms),
    ) {
        return;
    }
    let changed: Vec<(String, Option<Value>)> = next
        .workspaces
        .iter()
        .filter(|(ws, workspace)| {
            state
                .workspaces
                .get(*ws)
                .is_some_and(|old| old.marked_for_removal != workspace.marked_for_removal)
        })
        .map(|(ws, workspace)| {
            (
                ws.clone(),
                workspace
                    .marked_for_removal
                    .as_ref()
                    .and_then(|mark| serde_json::to_value(mark).ok()),
            )
        })
        .collect();
    let written = update_state(&ctx.env.meta(), |root| {
        for (ws, mark) in &changed {
            let Some(record) = root
                .get_mut("workspaces")
                .and_then(|all| all.get_mut(ws))
                .and_then(Value::as_object_mut)
            else {
                continue;
            };

            record.shift_remove("markedForRemoval");
            if let Some(mark) = mark {
                record.insert("markedForRemoval".to_owned(), mark.clone());
            }
        }

        Ok(())
    });

    if let Err(fault) = written {
        log(ctx, &format!("sweep: {fault}"));
        return;
    }
    for (ws, mark) in &changed {
        let note = if mark.is_some() {
            Note::done(("sweep", "mark"), "marked for removal")
        } else {
            Note::done(("sweep", "unmark"), "no longer removable")
        };
        journal(ctx).note(&note.ws(ws));
    }
}

/// Lift each named `check-wait` icebox, in state and in this pass's copy, so the pass removes the workspace. Returns
/// the marks it lifted; one changed since it was judged stays.
fn lift_check_waits(
    ctx: &mut Ctx<'_>,
    state: &mut State,
    merged: &[String],
) -> Vec<(String, Value)> {
    if merged.is_empty() {
        return Vec::new();
    }
    let mut lifted = Vec::new();
    let written = update_state(&ctx.env.meta(), |root| {
        for ws in merged {
            let Some(record) = root
                .get_mut("workspaces")
                .and_then(|all| all.get_mut(ws))
                .and_then(Value::as_object_mut)
            else {
                continue;
            };
            let waits = record.get("iceboxed").is_some_and(|mark| {
                mark.get("reason").and_then(Value::as_str) == Some("check-wait")
                    && mark
                        .get("dropped")
                        .and_then(Value::as_array)
                        .is_none_or(Vec::is_empty)
            });

            if waits && let Some(mark) = record.shift_remove("iceboxed") {
                lifted.push((ws.clone(), mark));
            }
        }

        Ok(())
    });

    if let Err(fault) = written {
        log(ctx, &format!("sweep: {fault}"));
        return Vec::new();
    }
    for (ws, _) in &lifted {
        if let Some(workspace) = state.workspaces.get_mut(ws) {
            workspace.iceboxed = None;
        }
        let note = Note::done(
            ("sweep", "thaw"),
            "every PR merged while it waited on a check",
        );
        journal(ctx).note(&note.ws(ws));
    }

    lifted
}

/// Put back each lifted icebox whose removal did not start: nothing else brings that workspace back.
fn restore_check_waits(ctx: &mut Ctx<'_>, lifted: &[(String, Value)], started: &BTreeSet<String>) {
    let kept: Vec<&(String, Value)> = lifted
        .iter()
        .filter(|(ws, _)| !started.contains(ws))
        .collect();

    if kept.is_empty() {
        return;
    }
    let written = update_state(&ctx.env.meta(), |root| {
        for (ws, mark) in &kept {
            if let Some(record) = root
                .get_mut("workspaces")
                .and_then(|all| all.get_mut(ws))
                .and_then(Value::as_object_mut)
                && !record.contains_key("iceboxed")
            {
                record.shift_remove("markedForRemoval");
                record.insert("iceboxed".to_owned(), mark.clone());
            }
        }

        Ok(())
    });

    if let Err(fault) = written {
        log(ctx, &format!("sweep: {fault}"));
        return;
    }
    for (ws, _) in kept {
        let note = Note::idle(
            ("sweep", "freeze"),
            "its removal did not start, so it stays iceboxed",
        );
        journal(ctx).note(&note.ws(ws));
    }
}

/// Record that `ws`'s blocker went without merging, once.
fn mark_gone(ctx: &mut Ctx<'_>, ws: &str, why: &str) {
    let at = ob_gh::iso_text(ctx.now_ms);
    let written = update_state(&ctx.env.meta(), |root| {
        if let Some(blocked) = root
            .get_mut("workspaces")
            .and_then(|all| all.get_mut(ws))
            .and_then(|record| record.get_mut("iceboxed"))
            .and_then(|frozen| frozen.get_mut("blocked"))
            .and_then(Value::as_object_mut)
            && !blocked.contains_key("gone")
        {
            blocked.insert("gone".to_owned(), json!({ "at": at, "why": why }));
        }

        Ok(())
    });

    if let Err(fault) = written {
        log(ctx, &format!("{ws}: block check failed: {fault}"));
    }
}

/// Thaw each workspace whose blocker merged; surface once each whose blocker went unmerged.
///
/// One failure never stops the rest; a failed thaw retries next pass. A PR blocker is the watch's: the sweep
/// reads no GitHub.
fn resolve_blocked(ctx: &mut Ctx<'_>) {
    let root = match read_state_value(ctx) {
        Ok(Some(root)) => root,
        Ok(None) => return,
        Err(fault) => {
            log(ctx, &format!("blocked workspaces not checked: {fault}"));
            return;
        }
    };
    let Ok(workspaces) = workspaces_of(&root) else {
        return;
    };
    let cleanups: Vec<CleanupRecord> = root
        .get("cleanups")
        .cloned()
        .and_then(|listed| serde_json::from_value(listed).ok())
        .unwrap_or_default();

    for (ws, record) in workspaces {
        let Some(record) = record.as_object() else {
            continue;
        };
        let frozen = record.get("iceboxed");
        let Some(blocked) = frozen
            .and_then(|mark| mark.get("blocked"))
            .and_then(Value::as_object)
        else {
            continue;
        };
        // a surfaced block is looked at again: removal deletes the workspace before it logs the merge, so a pass in between reads "gone"
        if blocked.contains_key("onPr") || is_removing(record, ctx.now_ms) {
            continue;
        }
        let Some(on) = blocked
            .get("on")
            .cloned()
            .and_then(|found| serde_json::from_value::<WorkspaceBlocker>(found).ok())
        else {
            continue;
        };
        let present = workspaces.contains_key(&on.ws);
        let merged = present
            && match cache_merged(
                held_top(ctx.obd.map(|api| -> &dyn SessionApi { api }), &on.ws),
                workspaces,
                &on.ws,
            ) {
                Ok(found) => found,
                Err(fault) => {
                    log(ctx, &format!("{ws}: block check failed: {fault}"));
                    continue;
                }
            };
        let since = frozen
            .and_then(|mark| mark.get("since"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let decision = blocker_verdict(
            &on.ws,
            &BlockerFacts {
                present,
                merged,
                cleanups: &cleanups,
                since,
            },
        );

        if blocked.contains_key("gone") && decision.verdict != BlockerVerdict::Merged {
            continue;
        }
        match decision.verdict {
            BlockerVerdict::Merged => match tell_blocker(ctx, ws, true, &merged_prompt(&on)) {
                Ok(new) => {
                    if new {
                        let note = Note::done(("sweep", "thaw"), "its blocker merged");
                        journal(ctx).note(&note.ws(ws));
                    }
                    log(ctx, &format!("told {ws} to continue: {}", decision.why));
                }
                Err(fault) => log(ctx, &format!("{ws}: block check failed: {fault}")),
            },
            BlockerVerdict::Gone => {
                mark_gone(ctx, ws, &decision.why);
                let note = Note::done(("sweep", "blocker-gone"), &decision.why);
                journal(ctx).note(&note.ws(ws));
                log(
                    ctx,
                    &format!(
                        "{ws} stays iceboxed: {}. Run `overbridge thaw {ws}` or block it on something else",
                        decision.why
                    ),
                );
            }
            BlockerVerdict::Wait => {}
        }
    }
}

/// Start removing each workspace the sweep decided to remove, logging the refusal or why it goes.
fn remove_all(
    ctx: &mut Ctx<'_>,
    session: &dyn Session,
    removals: &[ob_sweep::Removal],
    world: &World<'_>,
) -> BTreeSet<String> {
    let spawn = worker_spawner(ctx.env, own_command(ctx));
    let mut started = BTreeSet::new();

    for removal in removals {
        let why = if removal.cause == CleanupCause::Cleanup {
            "marked ready for cleanup"
        } else {
            "every PR has merged"
        };
        let begin = Begin {
            previous: None,
            landing: Landing::IfFocused,
            cause: Some(removal.cause.as_str()),
        };
        let io = BeginIo {
            now_ms: ctx.now_ms,
            mux: session,
            spawn: &spawn,
            top: &|held| world.top(held).map(Value::Object),
        };

        match begin_removal(ctx.env, &removal.ws, &begin, &io) {
            Ok(()) => {
                started.insert(removal.ws.clone());
                let note = Note::done(("sweep", "remove"), why);
                journal(ctx).note(&note.ws(&removal.ws));
                log(ctx, &format!("removing {}: {why}", removal.ws));
            }
            Err(RemoveError::Failed(refusal)) => {
                let note = Note::idle(("sweep", "remove"), &refusal);
                journal(ctx).note(&note.ws(&removal.ws));
                log(ctx, &refusal);
            }
        }
    }

    started
}

/// One line per pass: how many workspaces were considered, what became of them, and which checks failed.
fn summary(outcome: &ob_sweep::SweepOutcome) -> String {
    let all = outcome.all();
    let count = |want: Verdict| all.values().filter(|verdict| **verdict == want).count();

    format!(
        "sweep: considered {}, kept {}, unsaved {}, removing {}, failed reads {}",
        all.len(),
        count(Verdict::Keep),
        count(Verdict::MergedUnsaved),
        outcome.removals.len(),
        outcome.faulted.len(),
    )
}

/// The scan's own entry: what it decided to remove, or why it did nothing.
fn record_scan(ctx: &Ctx<'_>, outcome: &ob_sweep::SweepOutcome, started: usize) {
    let what = ("sweep", "scan");
    let line = summary(outcome);
    let note = if !outcome.faulted.is_empty() {
        Note::idle(what, "some workspaces could not be read")
    } else if outcome.removals.is_empty() {
        Note::idle(what, "no merged workspace to remove")
    } else if started == 0 {
        Note::idle(what, "every removal was refused")
    } else {
        Note::done(what, &line)
    };

    journal(ctx).note(&note);
}

/// `overbridge top sweep`: the words after `sweep`. Options are read and ignored.
pub(crate) fn run(
    ctx: &mut Ctx<'_>,
    session: &dyn Session,
    words: &[&str],
) -> Result<i32, Failure> {
    parse(words, &["ws"], &["force"])?;
    let Some(root) = read_state_value(ctx)? else {
        return Ok(0);
    };
    let mut state: State = serde_json::from_value(root.clone())
        .map_err(|fault| Failure::say(format!("state.json: {fault}")))?;
    let workspaces = workspaces_of(&root)?;
    let (env, now_ms) = (ctx.env, ctx.now_ms);
    let alive = |pid: u64| pid_alive(pid);
    let fresh = Fresh::default();
    let world = World {
        env,
        now_ms,
        workspaces,
        obd: ctx.obd,
        fresh: &fresh,
    };
    let overdue = stale_candidates(&state, now_ms, &alive, |ws| {
        world.cache_at(ws).ok().flatten()
    });
    let mut refresher = Refresher {
        env,
        served: serve_refresh(ctx.obd, &overdue),
        obd: ctx.obd,
        fresh: &fresh,
    };
    let lifted = merged_check_waits(&state, now_ms, &alive, &world, &mut refresher);
    let lifted = lift_check_waits(ctx, &mut state, &lifted);
    let outcome = sweep_merged(&state, now_ms, &alive, &world, &mut refresher);

    for fault in &outcome.faults {
        log(ctx, fault);
    }
    apply_blocks(ctx, &state, &outcome.verdicts);
    resolve_blocked(ctx);
    apply_marks(ctx, &state, workspaces, &outcome);
    cancel_merged(ctx, &state, workspaces);
    let started = remove_all(ctx, session, &outcome.removals, &world);
    restore_check_waits(ctx, &lifted, &started);
    record_scan(ctx, &outcome, started.len());
    log(ctx, &summary(&outcome));

    Ok(0)
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use std::collections::{BTreeMap, BTreeSet};

    use ob_proto::state::CleanupCause;
    use ob_sweep::{Removal, SweepOutcome, Verdict};

    use super::{is_segment, summary};

    #[test]
    fn a_pass_says_what_it_considered_kept_and_removed() {
        let verdicts = BTreeMap::from([
            ("a".to_owned(), Verdict::Remove),
            ("b".to_owned(), Verdict::Keep),
            ("c".to_owned(), Verdict::MergedUnsaved),
            ("d".to_owned(), Verdict::Keep),
        ]);
        let outcome = SweepOutcome {
            verdicts,
            marked: BTreeMap::new(),
            faults: vec!["d: merged-PR check failed: x".to_owned()],
            faulted: BTreeSet::from(["d".to_owned()]),
            removals: vec![Removal {
                ws: "a".to_owned(),
                cause: CleanupCause::Merged,
            }],
        };

        assert_eq!(
            summary(&outcome),
            "sweep: considered 4, kept 2, unsaved 1, removing 1, failed reads 1"
        );
    }

    #[rstest]
    #[case("w1", true)]
    #[case("a-b_c.d", true)]
    #[case("", false)]
    #[case("a/b", false)]
    #[case("a b", false)]
    #[case("..%2f", false)]
    fn only_a_plain_name_goes_into_a_request_path(#[case] name: &str, #[case] want: bool) {
        assert_eq!(is_segment(name), want);
    }
}
