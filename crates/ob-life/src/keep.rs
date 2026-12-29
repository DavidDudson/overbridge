//! `overbridge keep tick`: layout and cleanup keepers no pane owns.
//!
//! A turn reopens a missing orchestration tab, restores Claude in the viewed tab, removes workspaces ended for
//! good with work pushed, and publishes the reaper's findings for sidebars. obd runs it every few seconds, so
//! it runs with no sidebar open and never twice with two.

use std::cell::Cell;

use ob_automation::Note;
use ob_ws::LaunchRole;

use ob_cli::Env;
use ob_fs::SystemPace;
use ob_git::Git;
use ob_mux::view;
use ob_sweep::{PortError, ReapCandidate, ReapPort, ReapResult, Reaper};
use ob_ws::{Conversation, Reopen, ensure_agent_pane};
use serde_json::{Map, Value, json};

use crate::failure::Failure;
use crate::hosted::SessionApi;
use crate::keep_fault::{cache_fault, workspace_fault};
use crate::keep_tabs::ensure_orchestration_tabs;
use crate::layout::{agent_dir, own_command};
use crate::login_watch;
use crate::rm::{claims_of, listed_workspaces};
use crate::rm_begin::{Begin, BeginIo, Landing, begin_removal, worker_spawner};
use crate::rm_cache::held_value;
use crate::rm_types::RemoveError;
use crate::rm_unsaved::{Site, git_clean};
use crate::state::{read_state_value, repo_names, workspaces_of};
use crate::{Ctx, Session, journal};

const USAGE: &str = "usage: overbridge keep tick";

/// The cause the cleanup log credits a removal the reaper starts.
const SESSION_ENDED: &str = "session-ended";

type Record = Map<String, Value>;

fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().is_some_and(|found| found != 0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

/// Whether Claude's pane should be brought back in `record`'s tab: the workspace is live and the user did not end the session.
fn should_keep_agent(record: Option<&Value>, ended_for_good: bool) -> bool {
    record.and_then(Value::as_object).is_some_and(|found| {
        !truthy(found.get("removing")) && !found.contains_key("iceboxed") && !ended_for_good
    })
}

/// The sidebar entries the reaper looks at: every workspace not being removed and not iceboxed.
fn candidates(
    workspaces: &Record,
    cache_fault: &dyn Fn(&str) -> Option<String>,
) -> Vec<ReapCandidate> {
    workspaces
        .iter()
        .filter(|(_tab, record)| {
            let found = record.as_object();

            !found.is_some_and(|inner| truthy(inner.get("removing")))
                && !found.is_some_and(|inner| inner.contains_key("iceboxed"))
        })
        .map(|(tab, record)| {
            let found = record.as_object();

            ReapCandidate {
                tab: tab.clone(),
                error: found
                    .and_then(|inner| inner.get("removeError"))
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned),
                fault: workspace_fault(Some(record)).or_else(|| cache_fault(tab)),
                admin: found.is_some_and(|inner| inner.contains_key("admin")),
                parked: false,
            }
        })
        .collect()
}

/// What the reaper asks of the world, read live.
struct World<'world> {
    env: &'world Env,
    mux: &'world dyn Session,
    now_ms: u64,
    own: Vec<String>,
    obd: Option<&'world dyn SessionApi>,
    /// Whether this turn tried a removal.
    acted: Cell<bool>,
}

fn port_error(fault: impl std::fmt::Display) -> PortError {
    PortError::new(fault.to_string())
}

impl ReapPort for World<'_> {
    fn ended_for_good(&self, ws: &str) -> Result<bool, PortError> {
        Ok(ob_pty::supervise::ended_for_good(&self.env.meta(), ws))
    }

    fn git_clean(&self, ws: &str) -> Result<bool, PortError> {
        let listed = listed_workspaces(self.env).map_err(port_error)?;
        let record = listed
            .get(ws)
            .and_then(Value::as_object)
            .ok_or_else(|| port_error(format!("no workspace '{ws}'")))?;
        let claims = claims_of(ws, record).map_err(port_error)?;
        let site = Site {
            env: self.env,
            ws,
            claims: &claims,
        };

        Ok(git_clean(&site, &Git::default()))
    }

    fn remove(&self, ws: &str) -> Result<Option<String>, PortError> {
        let spawn = worker_spawner(self.env, self.own.clone());
        let begin = Begin {
            previous: None,
            landing: Landing::IfFocused,
            cause: Some(SESSION_ENDED),
        };
        let io = BeginIo {
            now_ms: self.now_ms,
            mux: self.mux,
            spawn: &spawn,
            top: &|held| held_value(self.obd, held),
        };

        let log = ob_cli::automation_log(&self.env.root, &self.env.meta());
        let what = ("keep", "remove");

        self.acted.set(true);
        match begin_removal(self.env, ws, &begin, &io) {
            Ok(()) => {
                let why = "its session ended for good and its work is pushed";
                log.note(&Note::done(what, why).ws(ws));

                Ok(None)
            }
            Err(RemoveError::Failed(why)) => {
                log.note(&Note::idle(what, &why).ws(ws));

                Ok(Some(why))
            }
        }
    }

    fn open_proposals(&self, ws: &str) -> Result<u64, PortError> {
        Ok(u64::try_from(obd::open_proposals(&self.env.meta(), ws)).unwrap_or(u64::MAX))
    }
}

fn reap_marks(result: &ReapResult, now_ms: u64) -> Value {
    json!({ "at": now_ms, "unsaved": result.unsaved, "faults": result.faults })
}

fn said(fault: &Failure) -> String {
    fault.to_string()
}

/// Reopens the orchestration tabs the session lost; whether any was.
fn reopen_tabs(
    ctx: &Ctx<'_>,
    mux: &dyn Session,
    tabs: &[String],
    failures: &mut Vec<String>,
) -> bool {
    match ensure_orchestration_tabs(ctx, mux, tabs, &SystemPace) {
        Ok(opened) => {
            for tab in &opened {
                let note = Note::done(("keep", "reopen-tab"), "the session had lost it");
                journal(ctx).note(&note.target(tab));
            }

            !opened.is_empty()
        }
        Err(fault) => {
            failures.push(format!("orchestration tabs: {}", said(&fault)));

            false
        }
    }
}

/// Brings Claude back into the tab in view; whether a pane was opened.
fn keep_agent(
    ctx: &Ctx<'_>,
    focused: &str,
    record: Option<&Value>,
    failures: &mut Vec<String>,
) -> bool {
    let ended = ob_pty::supervise::ended_for_good(&ctx.env.meta(), focused);
    let Some(found) = record
        .and_then(Value::as_object)
        .filter(|_| should_keep_agent(record, ended))
    else {
        return false;
    };
    let cwd = match repo_names(found).map(|repos| agent_dir(ctx, focused, &repos)) {
        Ok(cwd) => cwd,
        Err(fault) => {
            failures.push(format!("agent pane: {}", said(&fault)));

            return false;
        }
    };
    let own = own_command(ctx);
    let reopen = Reopen {
        ws: focused,
        cwd: &cwd,
        own: &own,
        role: LaunchRole::Implementer,
        now_ms: ctx.now_ms,
        prompt: None,
        conversation: Conversation::Fresh,
    };
    let opened = ensure_agent_pane(ctx.mux, &reopen, &mut None);

    if opened {
        let why = "the tab in view had no agent pane";
        journal(ctx).note(&Note::done(("keep", "reopen-pane"), why).ws(focused));
    }

    opened
}

/// The turn's own entry when it failed or did nothing; what it did is logged where it was done.
fn record_turn(ctx: &Ctx<'_>, failures: &[String], acted: bool) {
    let failed = failures.join("; ");
    let why = match (failures.is_empty(), acted) {
        (false, _) => failed.as_str(),
        (true, false) => "nothing to reopen or remove",
        (true, true) => return,
    };

    journal(ctx).note(&Note::idle(("keep", "scan"), why));
}

/// `overbridge keep tick`: one turn of the keepers over the real state, multiplexer and git.
pub(crate) fn run(ctx: &mut Ctx<'_>, mux: &dyn Session, args: &[&str]) -> Result<i32, Failure> {
    if args != ["tick"] {
        return Err(Failure::say(USAGE));
    }
    let meta = ctx.env.meta();
    let state = read_state_value(ctx)?;
    let empty = Record::new();
    let workspaces = match &state {
        Some(root) => workspaces_of(root)?,
        None => &empty,
    };
    let view = view::read(
        &meta,
        ctx.mux,
        i64::try_from(ctx.now_ms).unwrap_or(i64::MAX),
    );
    let mut failures: Vec<String> = Vec::new();

    let mut acted = login_watch::turn(ctx);
    acted |= reopen_tabs(ctx, mux, &view.order, &mut failures);

    if let Some(focused) = view.focused.as_deref() {
        let record = workspaces.get(focused);

        acted |= keep_agent(ctx, focused, record, &mut failures);
    }
    let obd = ctx.obd.map(|api| -> &dyn SessionApi { api });
    let world = World {
        env: ctx.env,
        mux,
        now_ms: ctx.now_ms,
        own: own_command(ctx),
        obd,
        acted: Cell::new(false),
    };
    let found = candidates(workspaces, &|ws| cache_fault(held_value(obd, ws).as_ref()));
    let reaped = Reaper::new().reap(&found, ctx.now_ms, &world);
    record_turn(ctx, &failures, acted || world.acted.get());
    writeln!(ctx.out, "{}", reap_marks(&reaped, ctx.now_ms))
        .map_err(|fault| Failure::say(format!("keep tick: {fault}")))?;

    if failures.is_empty() {
        Ok(0)
    } else {
        Err(Failure::say(format!("keep tick: {}", failures.join("; "))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    #[test]
    fn marks_carry_the_unsaved_and_the_faults() {
        let result = ReapResult {
            unsaved: vec!["a".to_owned()],
            faults: [("b".to_owned(), "boom".to_owned())].into(),
        };

        assert_eq!(
            reap_marks(&result, 5).to_string(),
            r#"{"at":5,"unsaved":["a"],"faults":{"b":"boom"}}"#
        );
    }

    #[test]
    fn the_agent_is_kept_only_in_a_live_workspace() {
        let live = json!({"repos": {}});
        let frozen = json!({"repos": {}, "iceboxed": {"reason": "frozen"}});
        let going = json!({"repos": {}, "removing": {"since": "x"}});

        assert_eq!(
            [
                should_keep_agent(Some(&live), false),
                should_keep_agent(Some(&live), true),
                should_keep_agent(Some(&frozen), false),
                should_keep_agent(Some(&going), false),
                should_keep_agent(None, false),
            ],
            [true, false, false, false, false]
        );
    }

    #[test]
    fn candidates_skip_removing_and_iceboxed_and_carry_faults() {
        let workspaces: Record = serde_json::from_value(json!({
            "live": {"repos": {}},
            "bad": {},
            "gone": {"repos": {}, "removing": {"since": "2026-01-01T00:00:00Z"}},
            "cold": {"repos": {}, "iceboxed": {}},
            "boss": {"repos": {}, "admin": {}},
            "failed": {"repos": {}, "removeError": "nope"}
        }))
        .expect("workspaces");
        let cache = |ws: &str| (ws == "live").then(|| "top cache: bad".to_owned());
        let found: Vec<(String, Option<String>, Option<String>, bool)> =
            candidates(&workspaces, &cache)
                .into_iter()
                .map(|cand| (cand.tab, cand.error, cand.fault, cand.admin))
                .collect();

        assert_eq!(
            found,
            vec![
                (
                    "live".to_owned(),
                    None,
                    Some("top cache: bad".to_owned()),
                    false
                ),
                (
                    "bad".to_owned(),
                    None,
                    Some("state record has no repos".to_owned()),
                    false
                ),
                ("boss".to_owned(), None, None, true),
                ("failed".to_owned(), Some("nope".to_owned()), None, false),
            ]
        );
    }
}
