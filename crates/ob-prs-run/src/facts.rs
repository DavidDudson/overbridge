//! What the machine says about the rows: the silence, the watch, the workspace behind each PR and each review request's environment
//! (`watchViewOf`, `workspacesOf` and `decorateRows` of the TypeScript pane).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use ob_cli::Env;
use ob_proto::agent::AgentState;
use ob_proto::state::State;
use ob_prs_cmd::{Facts, PrRow, ReviewEnv, Watch, WatchEntry, WatchMark, WsCell};
use ob_watch::{PrFacts, find_watch_key, watch_marks};
use serde_json::Value;

use crate::held;

/// The state file; none when it cannot be read.
pub(crate) fn read_state(env: &Env) -> Option<State> {
    serde_json::from_str(&std::fs::read_to_string(env.meta().join("state.json")).ok()?).ok()
}

fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

const fn mark_of(mark: ob_watch::WatchMark) -> WatchMark {
    match mark {
        ob_watch::WatchMark::Watching => WatchMark::Watching,
        ob_watch::WatchMark::Paused => WatchMark::Paused,
        ob_watch::WatchMark::Stuck => WatchMark::Stuck,
    }
}

/// The watch part of the view: watched rows by link and when the watch last ran.
pub(crate) fn watch_of(state: &State, rows: &[PrRow]) -> Watch {
    let facts: Vec<PrFacts> = rows
        .iter()
        .map(|row| PrFacts {
            repo: row.repo.clone(),
            number: row.number,
            url: row.url.clone(),
            ..PrFacts::default()
        })
        .collect();
    let marks = watch_marks(state, &facts)
        .into_iter()
        .map(|(url, mark)| (url, mark_of(mark)))
        .collect();
    let entries = rows
        .iter()
        .filter_map(|row| {
            let key = find_watch_key(state.watching.as_ref(), &row.repo, row.number)?;
            let entry = state.watching.as_ref()?.get(&key)?;

            Some((
                row.url.clone(),
                WatchEntry {
                    since: entry.since.clone(),
                    paused: entry.paused.clone(),
                    failure: entry.failure.clone(),
                    failed_at: entry.failed_at.clone(),
                    fired_at: entry.fired_at.clone(),
                    fired_for: entry.fired_for.clone(),
                },
            ))
        })
        .collect();

    Watch {
        marks,
        checked_at: state.watch_at.and_then(|at| i64::try_from(at).ok()),
        entries,
    }
}

/// The hotkey numbers the focused sidebar published; else the workspaces in name order, orchestration tabs left out.
fn numbers(env: &Env, state: &State) -> HashMap<String, u64> {
    let published: Option<HashMap<String, u64>> =
        std::fs::read_to_string(env.meta().join("sidebar-digits.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|found| {
                Some(
                    found
                        .as_object()?
                        .iter()
                        .filter_map(|(ws, number)| Some((ws.clone(), number.as_u64()?)))
                        .collect(),
                )
            });

    published.unwrap_or_else(|| {
        state
            .workspaces
            .keys()
            .filter(|name| !name.starts_with('@'))
            .zip(1..)
            .map(|(name, number)| (name.clone(), number))
            .collect()
    })
}

struct Lookup<'world> {
    env: &'world Env,
    state: &'world State,
    numbers: HashMap<String, u64>,
    now: f64,
}

impl Lookup<'_> {
    fn cell(
        &self,
        ws: &str,
        iceboxed: bool,
        entry: Option<&ob_proto::state::WatchEntry>,
    ) -> WsCell {
        let state = ob_ws::agent_state(&self.env.meta(), ws, self.now, &alive);
        let known: Option<AgentState> = state
            .as_ref()
            .and_then(|name| serde_json::from_value(Value::String(name.clone())).ok());
        let is_agy = self
            .state
            .workspaces
            .get(ws)
            .and_then(|found| serde_json::to_value(found.agent.as_ref()).ok())
            .and_then(|kind| kind.as_str().map(str::to_owned))
            .as_deref()
            == Some("agy");
        let watch_turn = if is_agy {
            entry.is_some_and(|found| {
                found.fired_at.is_some()
                    && found
                        .turn_started_at
                        .as_ref()
                        .is_none_or(|started| Some(started) < found.fired_at.as_ref())
            })
        } else {
            self.env
                .meta()
                .join("agent")
                .join(format!("{ws}.watch-turn"))
                .exists()
        };

        WsCell {
            ws: ws.to_owned(),
            digit: self.numbers.get(ws).copied(),
            state,
            glyph: ob_sidebar::glyph_for(known.as_ref()).to_owned(),
            iceboxed,
            asleep: false,
            watch_turn,
        }
    }
}

/// The workspace each row's PR belongs to, by link: the one claiming it, else the one a watch entry names (asleep when removed).
pub(crate) fn workspaces_of(
    env: &Env,
    state: &State,
    rows: &[PrRow],
    now_ms: u64,
) -> HashMap<String, WsCell> {
    let raw: Value = std::fs::read_to_string(env.meta().join("state.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let watching = raw
        .get("watching")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let claims = ob_work::pr_claims(env, &raw, &watching, now_ms);
    // milliseconds as the agent files count them
    let lookup = Lookup {
        env,
        state,
        numbers: numbers(env, state),
        now: u32::try_from(now_ms / 1000).map_or(0.0, |secs| f64::from(secs) * 1000.0),
    };
    let mut out = HashMap::new();

    for row in rows {
        let claim = claims.iter().find(|found| {
            found.slug.eq_ignore_ascii_case(&row.repo) && found.prs.contains(&row.number)
        });
        let entry = find_watch_key(state.watching.as_ref(), &row.repo, row.number)
            .and_then(|key| state.watching.as_ref()?.get(&key));

        if let Some(found) = claim {
            let own = entry.filter(|held| held.ws == found.ws);

            out.insert(row.url.clone(), lookup.cell(&found.ws, found.iceboxed, own));
        } else if let Some(held) = entry {
            let cell = if state.workspaces.contains_key(&held.ws) {
                lookup.cell(&held.ws, false, Some(held))
            } else {
                WsCell {
                    ws: held.ws.clone(),
                    asleep: true,
                    glyph: ob_sidebar::glyph_for(None).to_owned(),
                    ..WsCell::default()
                }
            };

            out.insert(row.url.clone(), cell);
        }
    }

    out
}

/// The silence, watch and workspace facts of `rows`.
pub(crate) fn facts(env: &Env, rows: &[PrRow], now_ms: u64) -> Facts {
    let urls: Vec<String> = rows.iter().map(|row| row.url.clone()).collect();
    let silenced = ob_work::silenced_among(&env.meta(), &urls);

    let Some(state) = read_state(env) else {
        return Facts {
            silenced,
            ..Facts::default()
        };
    };

    Facts {
        silenced,
        watch: Some(watch_of(&state, rows)),
        workspaces: workspaces_of(env, &state, rows, now_ms),
    }
}

/// `rows` with each request's review environment status and held counts attached.
pub(crate) fn with_reviews(env: &Env, rows: Vec<PrRow>) -> Vec<PrRow> {
    let Some(state) = read_state(env) else {
        return rows;
    };
    let found: BTreeMap<&String, _> = state
        .workspaces
        .iter()
        .filter_map(|(ws, workspace)| Some((ws, workspace.review.as_ref()?)))
        .collect();

    rows.into_iter()
        .map(|mut row| {
            let hit = found.iter().find(|(_, review)| {
                review.slug.eq_ignore_ascii_case(&row.repo) && review.pr == row.number
            });

            if let Some((ws, review)) = hit {
                let held = held::read(&env.meta(), ws);

                row.review = Some(ReviewEnv {
                    status: serde_json::to_value(&review.status)
                        .ok()
                        .and_then(|status| status.as_str().map(str::to_owned))
                        .unwrap_or_default(),
                    kept: held.as_ref().map_or(0, |held| {
                        u64::try_from(held.findings.iter().filter(|found| found.keep).count())
                            .unwrap_or(0)
                    }),
                    total: held
                        .as_ref()
                        .map_or(0, |held| u64::try_from(held.findings.len()).unwrap_or(0)),
                });
            }

            row
        })
        .collect()
}

/// The review environment of `row`'s PR, if one is open.
pub(crate) fn review_ws(state: &State, row: &PrRow) -> Option<String> {
    state
        .workspaces
        .iter()
        .find(|(_, workspace)| {
            workspace.review.as_ref().is_some_and(|review| {
                review.slug.eq_ignore_ascii_case(&row.repo) && review.pr == row.number
            })
        })
        .map(|(ws, _)| ws.clone())
}
