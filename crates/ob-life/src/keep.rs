//! `overbridge keep tick`: cleanup keepers.
//!
//! A turn removes workspaces ended for good with work pushed, and publishes the reaper's findings for sidebars. obd runs it every few
//! seconds, so it runs with no window open and never twice.

use std::cell::Cell;

use ob_automation::Note;

use ob_cli::Env;
use ob_git::Git;
use ob_sweep::{PortError, ReapCandidate, ReapPort, ReapResult, Reaper};
use serde_json::{Map, Value, json};

use crate::failure::Failure;
use crate::hosted::SessionApi;
use crate::keep_fault::{cache_fault, workspace_fault};
use crate::layout::own_command;
use crate::login_watch;
use crate::order::is_removing;
use crate::rm::{claims_of, listed_workspaces};
use crate::rm_begin::{Begin, BeginIo, begin_removal, worker_spawner};
use crate::rm_cache::held_value;
use crate::rm_types::RemoveError;
use crate::rm_unsaved::{Site, git_clean};
use crate::state::{read_state_value, workspaces_of};
use crate::{Ctx, journal};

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

/// A claim `armada rm` left when it was killed: nothing else takes it off.
fn dead_claim(record: &Record) -> bool {
    let cause = record.get("removing").and_then(|mark| mark.get("cause"));

    cause.and_then(Value::as_str) == Some("armada") && !is_removing(record, 0)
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

            !found.is_some_and(|inner| truthy(inner.get("removing")) && !dead_claim(inner))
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
            cause: Some(SESSION_ENDED),
        };
        let io = BeginIo {
            now_ms: self.now_ms,
            spawn: &spawn,
            top: &|held| held_value(self.obd, held),
        };

        let log = ob_automation::root_log(&self.env.root, &self.env.meta());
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
        Ok(u64::try_from(ob_ws::open_proposals(&self.env.meta(), ws)).unwrap_or(u64::MAX))
    }
}

fn reap_marks(result: &ReapResult, now_ms: u64) -> Value {
    json!({ "at": now_ms, "unsaved": result.unsaved, "faults": result.faults })
}

/// The turn's own entry when it did nothing; what it did is logged where it was done.
fn record_turn(ctx: &Ctx<'_>, acted: bool) {
    if !acted {
        journal(ctx).note(&Note::idle(("keep", "scan"), "nothing to remove"));
    }
}

/// `overbridge keep tick`: one turn of the keepers over the real state and git.
pub(crate) fn run(ctx: &mut Ctx<'_>, args: &[&str]) -> Result<i32, Failure> {
    if args != ["tick"] {
        return Err(Failure::say(USAGE));
    }
    let state = read_state_value(ctx)?;
    let empty = Record::new();
    let workspaces = match &state {
        Some(root) => workspaces_of(root)?,
        None => &empty,
    };
    let recovered = login_watch::turn(ctx);
    let obd = ctx.obd.map(|api| -> &dyn SessionApi { api });
    let world = World {
        env: ctx.env,
        now_ms: ctx.now_ms,
        own: own_command(ctx),
        obd,
        acted: Cell::new(false),
    };
    let found = candidates(workspaces, &|ws| cache_fault(held_value(obd, ws).as_ref()));
    let reaped = Reaper::new().reap(&found, ctx.now_ms, &world);
    record_turn(ctx, recovered | world.acted.get());
    writeln!(ctx.out, "{}", reap_marks(&reaped, ctx.now_ms))
        .map_err(|fault| Failure::say(format!("keep tick: {fault}")))?;

    Ok(0)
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
    fn candidates_skip_removing_and_iceboxed_and_carry_faults() {
        let workspaces: Record = serde_json::from_value(json!({
            "live": {"repos": {}},
            "bad": {},
            "gone": {"repos": {}, "removing": {"since": "2026-01-01T00:00:00Z"}},
            "killed": {"repos": {}, "removing": {"since": "2026-01-01T00:00:00Z", "cause": "armada", "pid": 999_999_999}},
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
                ("killed".to_owned(), None, None, false),
                ("boss".to_owned(), None, None, true),
                ("failed".to_owned(), Some("nope".to_owned()), None, false),
            ]
        );
    }
}
