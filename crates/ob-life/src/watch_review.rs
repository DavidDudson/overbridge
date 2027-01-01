//! `watch effect reviews`: refresh the reviews list through obd, then open, re-prepare and finish review
//! environments per `ob_sweep::review_tick`.

use crate::journal;
use ob_automation::{Log, Note};
use ob_ws::LaunchRole;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::Path;

use ob_forge::{PrListCache, PrListKind};
use ob_inbox::Notice;
use ob_proto::state::State;
use ob_sweep::{
    PortError, ReviewEnvConfig, ReviewOpen, ReviewPort, ReviewReport, ReviewRow, ReviewRows,
    ReviewTick, env_url, fresh_review_rows, review_tick,
};
use ob_view::Silence;
use serde_json::{Value, json};

use crate::add::scaffold;
use crate::checkout::{Options, checkout};
use crate::failure::Failure;
use crate::hosted::SessionApi as _;
use crate::names::{self, free_name};
use crate::new::{Origin, create_workspace};
use crate::opening::{Opening, open_tab};
use crate::order::pid_alive;
use crate::review_dismiss::forget_in;
use crate::rm::remove_workspace;
use crate::send::tell;
use crate::state::{read_state_value, with_state, workspace};
use crate::up::headless;
use crate::watch_fault::{remove_because, said};
use crate::{Ctx, RemoveError, RemoveIo};

/// Why the removal of a finished review environment is recorded.
const CAUSE: &str = "cleanup";

/// The registered repo whose remote is GitHub `slug` (lower-cased), if any.
fn repo_of(root: &Path) -> impl Fn(&str) -> Option<String> {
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
    let layers = ob_cli::load_root_layers(&ctx.env.root.join("config.yml"), ctx.env.vocabulary)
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
}

impl World<'_, '_> {
    /// Put the new environment on the PR's branch and start its agent; the caller undoes it on failure.
    fn build(ctx: &mut Ctx<'_>, open: &ReviewOpen, prompt: &str) -> Result<(), Failure> {
        let ReviewOpen { row, repo, ws } = open;

        let since = i64::try_from(ctx.now_ms)
            .ok()
            .and_then(ob_refresh::prlist_rows::iso)
            .ok_or_else(|| Failure::say("the clock is outside the range of timestamps"))?;

        // before the checkout, so no hook runs over the PR's files
        with_state(ctx, |_ctx, state| {
            let review = review_record(row, &since);

            workspace(state, ws)?.insert("review".to_owned(), review);

            Ok(())
        })?;
        // creating the workspace just fetched the repo
        let options = Options {
            fetch: false,
            ..Options::plain()
        };

        checkout(ctx, (ws, repo), &format!("#{}", row.number), &options)?;
        scaffold(ctx, ws)?;

        let opening = Opening {
            ws,
            prompt: Some(prompt),
            resume: false,
            role: LaunchRole::Implementer,
        };

        open_tab(ctx, &opening)
            .map_err(|why| Failure::say(format!("could not start {ws}'s agent: {why}")))
    }
}

fn asked_of_me(row: &Value) -> bool {
    row.get("reviewRequested").and_then(Value::as_bool) != Some(false)
}

/// The rows and environments the user silenced. A team request's silence by default does not count: `includeTeams` asked for those.
fn silenced_among(meta: &Path, read: Option<&ReviewRows>, state: &State) -> BTreeSet<String> {
    let file = |name: &str| {
        ob_fs::read_json(&meta.join(name))
            .ok()
            .flatten()
            .unwrap_or_default()
    };
    let silence = Silence::new(file("silenced.json"), file("mentions.json"));

    let listed = read
        .into_iter()
        .flat_map(|read| &read.rows)
        .map(|row| row.url.clone());
    // an environment whose request was withdrawn has no row
    let held = state
        .workspaces
        .values()
        .filter_map(|workspace| workspace.review.as_ref().map(env_url));

    listed
        .chain(held)
        .filter(|url| silence.silences(url, false, None))
        .collect()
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

        if headless(ctx).is_none() {
            return Err(PortError::new("no server to start the review's agent on"));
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
                bots: ctx.bots,
                err: &mut *ctx.err,
                var: ctx.var,
                obd: ctx.obd.map(|api| -> &dyn crate::SessionApi { api }),
                tops: ctx.tops,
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
        Ok(remove_because(&self.ctx.borrow(), ws, CAUSE))
    }

    fn forget(&self, keys: &[String]) -> Result<(), PortError> {
        with_state(&mut self.ctx.borrow_mut(), |_ctx, state| {
            forget_in(state, keys);

            Ok(())
        })
        .map_err(fault)
    }

    fn focused(&self) -> Option<String> {
        ob_fs::gui_focus::shown(&self.ctx.borrow().env.meta()).flatten()
    }

    fn holds_drafts(&self, ws: &str) -> bool {
        unsent(&self.ctx.borrow().env.meta(), ws)
    }
}

/// Review comments of `ws` not yet sent. A file that cannot be read counts, so nothing of the user's is lost.
fn unsent(meta: &Path, ws: &str) -> bool {
    let file = meta.join("review-drafts").join(format!("{ws}.json"));

    ob_fs::read_json::<Value>(&file).map_or(true, |held| {
        held.is_some_and(|held| {
            held.get("summary").is_some_and(Value::is_string)
                || held
                    .get("drafts")
                    .and_then(Value::as_array)
                    .is_some_and(|drafts| !drafts.is_empty())
        })
    })
}

fn record(log: &Log, report: &ReviewReport) {
    let done = [
        ("open", &report.opened, "a review was asked of you"),
        ("prepare", &report.refreshed, "the PR under review moved"),
        ("finish", &report.removed, "its review is done"),
        ("silence", &report.silenced, "its PR is silenced"),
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
pub(crate) fn tick(ctx: &mut Ctx<'_>) -> Result<Value, Failure> {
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
    let silenced = silenced_among(&ctx.env.meta(), read.as_ref(), &state);
    let repos = repo_of(&ctx.env.root);
    let now = ctx.now_ms;
    let world = World {
        ctx: RefCell::new(ctx),
    };
    let report = review_tick(
        &ReviewTick {
            config: &config,
            state: &state,
            rows: read.as_ref(),
            silenced: &silenced,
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
        report.removed.len().saturating_add(report.silenced.len()),
        report.failed.len()
    ));

    record(&journal(ctx), &report);

    serde_json::to_value(&report).map_err(|fault| Failure::say(fault.to_string()))
}

#[cfg(test)]
mod tests {
    #[rstest::rstest]
    #[case::comment(Some(r#"{"drafts":[{"id":1}]}"#), true)]
    #[case::overall(Some(r#"{"drafts":[],"summary":"looks good"}"#), true)]
    #[case::emptied(Some(r#"{"drafts":[]}"#), false)]
    #[case::unreadable(Some("{"), true)]
    #[case::none(None, false)]
    fn only_unsent_text_holds_an_environment(
        #[case] file: Option<&str>,
        #[case] want: bool,
    ) -> Result<(), std::io::Error> {
        let dir = tempfile::tempdir()?;
        std::fs::create_dir_all(dir.path().join("review-drafts"))?;
        if let Some(text) = file {
            std::fs::write(dir.path().join("review-drafts/review-app-1.json"), text)?;
        }

        assert_eq!(unsent(dir.path(), "review-app-1"), want);

        Ok(())
    }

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
}
