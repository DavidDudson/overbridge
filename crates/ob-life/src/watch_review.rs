//! `watch effect reviews`: refresh the reviews list through obd, then open, re-prepare and finish review
//! environments per `ob_sweep::review_tick`.

use crate::journal;
use ob_automation::{Log, Note};
use ob_ws::LaunchRole;
use std::cell::RefCell;

use ob_fs::inbox::Notice;
use ob_gh::{PrListCache, PrListKind};
use ob_mux::TabFocus;
use ob_proto::state::State;
use ob_sweep::{
    PortError, ReviewEnvConfig, ReviewOpen, ReviewPort, ReviewReport, ReviewRow, ReviewTick,
    fresh_review_rows, review_tick,
};
use serde_json::{Value, json};

use crate::add::scaffold;
use crate::checkout::{Options, checkout};
use crate::failure::Failure;
use crate::hosted::SessionApi as _;
use crate::names::{self, free_name};
use crate::new::{Origin, create_workspace};
use crate::opening::{Opening, open_tab};
use crate::order::pid_alive;
use crate::rm::remove_workspace;
use crate::send::tell;
use crate::state::{read_state_value, read_workspace, with_state, workspace};
use crate::watch_fault::{remove_because, said};
use crate::{Ctx, RemoveError, RemoveIo, Session};

/// Why the removal of a finished review environment is recorded.
const CAUSE: &str = "cleanup";

/// The registered repo whose remote is GitHub `slug` (lower-cased), if any.
fn repo_of(root: &std::path::Path) -> impl Fn(&str) -> Option<String> {
    let registry = ob_config::registry(root);

    move |slug| {
        let want = slug.to_lowercase();

        registry
            .iter()
            .find(|(_name, held)| *held == want)
            .map(|(name, _held)| name.clone())
    }
}

/// The root `review-env` block.
fn config_of(ctx: &Ctx<'_>) -> Result<ReviewEnvConfig, Failure> {
    let layers = ob_cli::load_root_layers(&ctx.env.root.join("config.yml"))
        .map_err(|error| Failure::say(error.to_string()))?;

    serde_json::from_value(
        layers
            .to_json()
            .get("reviewEnv")
            .cloned()
            .unwrap_or(Value::Null),
    )
    .map_err(|fault| Failure::say(format!("review-env: {fault}")))
}

pub(crate) fn held_list(ctx: &Ctx<'_>, kind: PrListKind) -> Option<PrListCache> {
    let reply = ctx
        .obd?
        .call("GET", &format!("/view/prlist/{}", kind.name()), None)?;

    serde_json::from_str(&reply.body)
        .ok()
        .filter(|_| reply.status == 200)
}

/// Ask obd to refresh the reviews list; whether it did. Without obd the cache's own age decides.
fn refresh_list(ctx: &Ctx<'_>) -> bool {
    ctx.obd
        .and_then(|api| api.call("POST", "/refresh/prlist/reviews", None))
        .is_some_and(|answer| answer.status == 200)
}

/// The world a review tick acts in. The rule asks through `&self`, so the context sits in a cell.
struct World<'run, 'ctx> {
    ctx: RefCell<&'run mut Ctx<'ctx>>,
    session: &'run dyn Session,
}

impl World<'_, '_> {
    /// Put the new environment on the PR's branch and start its agent; the caller undoes it on failure.
    fn build(ctx: &mut Ctx<'_>, open: &ReviewOpen, prompt: &str) -> Result<(), Failure> {
        let ReviewOpen { row, repo, ws } = open;

        // creating the workspace just fetched the repo
        let options = Options {
            fetch: false,
            ..Options::plain()
        };

        checkout(ctx, (ws, repo), &format!("#{}", row.number), &options)?;
        let since = i64::try_from(ctx.now_ms)
            .ok()
            .and_then(ob_cli::prlist_rows::iso)
            .ok_or_else(|| Failure::say("the clock is outside the range of timestamps"))?;

        with_state(ctx, |_ctx, state| {
            let review = review_record(row, &since);

            workspace(state, ws)?.insert("review".to_owned(), review);

            Ok(())
        })?;
        scaffold(ctx, ws)?;
        let record = read_workspace(ctx, ws)?;
        let opened = open_tab(
            ctx,
            &Opening {
                ws,
                record: &record,
                prompt: Some(prompt),
                resume: false,
                focus: TabFocus::Background,
                role: LaunchRole::Implementer,
            },
        )?;

        if opened.ok {
            return Ok(());
        }

        Err(Failure::say(format!(
            "could not open {ws}'s tab: {}",
            opened.error.as_deref().unwrap_or("no reason given")
        )))
    }
}

fn asked_of_me(row: &Value) -> bool {
    row.get("reviewRequested").and_then(Value::as_bool) != Some(false)
}

fn review_record(row: &ReviewRow, since: &str) -> Value {
    let mut review =
        json!({"slug": row.repo, "pr": row.number, "status": "preparing", "since": since});

    for (key, value) in [("head", &row.head), ("base", &row.base)] {
        if let (Some(value), Some(fields)) = (value, review.as_object_mut()) {
            fields.insert(key.to_owned(), json!(value));
        }
    }

    review
}

fn fault(failure: Failure) -> PortError {
    PortError::new(said(failure).to_string())
}

impl ReviewPort for World<'_, '_> {
    fn name(&self, wanted: &str) -> Result<String, PortError> {
        free_name(&self.ctx.borrow(), wanted).map_err(fault)
    }

    fn open(&self, open: &ReviewOpen, prompt: &str) -> Result<(), PortError> {
        let mut held = self.ctx.borrow_mut();
        let ctx: &mut Ctx<'_> = &mut held;

        if !ctx.mux.in_session() {
            return Err(PortError::new(
                "no multiplexer session to open the review in",
            ));
        }

        // a failed create undoes itself, and the name it lost may be another's
        create_workspace(
            ctx,
            &open.ws,
            std::slice::from_ref(&open.repo),
            None,
            Origin::Fresh(None),
        )
        .map_err(fault)?;

        Self::build(ctx, open, prompt).map_err(|failure| {
            // a half-opened environment would hold its name and a slot, and no tick would retry it: undo all of it
            let mut io = RemoveIo {
                err: &mut *ctx.err,
                mux: ctx.mux,
                var: ctx.var,
                obd: ctx.obd.map(|api| -> &dyn crate::SessionApi { api }),
            };

            match remove_workspace(ctx.env, &open.ws, true, &mut io) {
                // nothing is left of it, so the next tick may ask for the name again
                Ok(()) => drop(names::forget(&ctx.env.meta(), &open.ws)),
                Err(RemoveError::Failed(_)) => {}
            }

            fault(failure)
        })
    }

    fn tell(&self, ws: &str, prompt: &str) -> Result<(), PortError> {
        tell(&self.ctx.borrow(), ws, Notice::Task, prompt).map_err(fault)
    }

    fn mark_preparing(&self, ws: &str, head: &str) -> Result<(), PortError> {
        with_state(&mut self.ctx.borrow_mut(), |_ctx, state| {
            if let Some(review) = workspace(state, ws)?
                .get_mut("review")
                .and_then(Value::as_object_mut)
            {
                review.insert("status".to_owned(), json!("preparing"));
                review.insert("head".to_owned(), json!(head));
            }

            Ok(())
        })
        .map_err(fault)
    }

    fn remove(&self, ws: &str) -> Result<Option<String>, PortError> {
        Ok(remove_because(&self.ctx.borrow(), self.session, ws, CAUSE))
    }

    fn focused(&self) -> Option<String> {
        let held = self.ctx.borrow();

        held.mux
            .in_session()
            .then(|| held.mux.current_tab())
            .flatten()
    }
}

fn record(log: &Log, report: &ReviewReport) {
    let done = [
        ("open", &report.opened, "a review was asked of you"),
        ("prepare", &report.refreshed, "the PR under review moved"),
        ("finish", &report.removed, "its review is done"),
    ];

    for (action, names, why) in done {
        for ws in names {
            log.note(&Note::done(("review-env", action), why).ws(ws));
        }
    }
    for failure in &report.failed {
        let why = format!("failed: {}", failure.error);
        log.note(&Note::idle(("review-env", "scan"), &why).ws(&failure.ws));
    }
    if done.iter().all(|(_, names, _)| names.is_empty()) && report.failed.is_empty() {
        log.note(&Note::idle(
            ("review-env", "scan"),
            "no review environment to change",
        ));
    }
}

/// One review tick; the report as JSON, its log lines on stderr.
pub(crate) fn tick(ctx: &mut Ctx<'_>, session: &dyn Session) -> Result<Value, Failure> {
    let config = config_of(ctx)?;

    // a review agent started during a login outage fails at once
    if !config.enabled || ob_fs::login::expired(&ctx.env.meta()) {
        return Ok(Value::Null);
    }
    refresh_list(ctx);
    let Some(root) = read_state_value(ctx)? else {
        return Ok(Value::Null);
    };
    let state: State = serde_json::from_value(root)
        .map_err(|fault| Failure::say(format!("state.json: {fault}")))?;
    let cache = held_list(ctx, PrListKind::Reviews).unwrap_or_default();
    let rows: Vec<ReviewRow> = cache
        .rows
        .iter()
        .filter(|row| asked_of_me(row))
        .filter_map(|row| serde_json::from_value(row.clone()).ok())
        .collect();
    let read = fresh_review_rows(Some(cache.at), cache.error.is_some(), rows, ctx.now_ms);
    let repos = repo_of(&ctx.env.root);
    let now = ctx.now_ms;
    let world = World {
        ctx: RefCell::new(ctx),
        session,
    };
    let report = review_tick(
        &ReviewTick {
            config: &config,
            state: &state,
            rows: read.as_ref(),
            now,
        },
        repos,
        &pid_alive,
        &world,
    );
    let ctx = world.ctx.into_inner();

    for line in &report.log {
        drop(writeln!(ctx.err, "{line}"));
    }
    drop(writeln!(
        ctx.err,
        "review: opened {}, refreshed {}, removed {}, failed {}",
        report.opened.len(),
        report.refreshed.len(),
        report.removed.len(),
        report.failed.len()
    ));

    record(&journal(ctx), &report);

    serde_json::to_value(&report).map_err(|fault| Failure::say(fault.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_automation::{AutomationSection, Outcome, Query};
    use ob_sweep::ReviewFailure;

    #[test]
    fn a_dropped_approval_nobody_asked_about_opens_no_review() {
        assert!(!asked_of_me(&json!({ "reviewRequested": false })));
        assert!(asked_of_me(&json!({ "number": 1 })));
    }

    #[test]
    fn a_review_tick_records_what_it_opened_and_what_failed() -> std::io::Result<()> {
        let meta = tempfile::tempdir()?;
        let log = Log::new(meta.path(), AutomationSection::default());
        let report = ReviewReport {
            opened: vec!["rv1".to_owned()],
            failed: vec![ReviewFailure {
                ws: "rv2".to_owned(),
                error: "no tab".to_owned(),
            }],
            ..ReviewReport::default()
        };

        record(&log, &report);

        let mut noted: Vec<_> = log
            .page(&Query::default())
            .entries
            .into_iter()
            .map(|entry| (entry.action, entry.outcome, entry.reason))
            .collect();
        noted.sort_by(|left, right| left.0.cmp(&right.0));
        assert_eq!(
            noted,
            [
                (
                    "open".to_owned(),
                    Outcome::Done,
                    "a review was asked of you".to_owned()
                ),
                (
                    "scan".to_owned(),
                    Outcome::NoOp,
                    "failed: no tab".to_owned()
                ),
            ]
        );

        Ok(())
    }

    #[test]
    fn a_review_record_keeps_the_pr_head_and_base() {
        let row = ReviewRow {
            repo: "o/r".to_owned(),
            number: 7,
            url: "u".to_owned(),
            draft: false,
            head: Some("abc".to_owned()),
            base: Some("feat/a".to_owned()),
            group: None,
        };

        assert_eq!(
            review_record(&row, "t"),
            json!({"slug": "o/r", "pr": 7, "status": "preparing", "since": "t", "head": "abc", "base": "feat/a"})
        );
    }
}
