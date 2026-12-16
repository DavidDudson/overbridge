//! The nudge half of a tick (`nudgeTick` in `src/nudge-run.ts`).
//!
//! Tell each idle workspace whose PRs have needs what they are,
//! once per need-set and cooldown, and flag the ones that stay stuck. Rules are `ob-watch`'s (`needs_of`, `decide_nudge`,
//! `route_main_fix`, `duplicates_of`, `nudge_message`).

use std::collections::{BTreeMap, BTreeSet};

use ob_gh::parse_utc;
use ob_proto::state::{NudgeRecord, State, WorkspaceState};
use ob_sweep::is_orchestration_tab;
use ob_watch::{
    Holder, MainBreak, MainCandidate, MainRole, Need, NudgeDecision, NudgeLayer, NudgeSettings,
    WatchConfig, decide_nudge, draft_hold_of, duplicates_of, find_watch_key, is_paused, is_resting,
    main_break_of, match_watch_key, need_hash, needs_of, nudge_message, record_sent,
    route_main_fix, watch_key, without_main_only,
};

use crate::reclaim_run::iso;
use crate::watch_tick::{WatchPort, WatchRows, row_of};

/// One layer of a stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackLayer {
    /// Its branch.
    pub branch: String,
    /// Its PR.
    pub pr: Option<u64>,
}

/// One nudge sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nudged {
    /// The unit's `State.nudges` key.
    pub key: String,
    /// The workspace.
    pub ws: String,
    /// What was typed.
    pub prompt: String,
    /// What happened.
    pub outcome: String,
}

/// A unit whose same need-set was sent `nudge-max` times.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stuck {
    /// The unit's key.
    pub key: String,
    /// The workspace.
    pub ws: String,
    /// What it still lacks.
    pub needs: String,
}

/// What a tick's nudges did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NudgeReport {
    /// Nudges sent.
    pub nudged: Vec<Nudged>,
    /// Units not nagged again, flagged in @prs.
    pub stuck: Vec<Stuck>,
    /// Workspaces thawed to nudge next tick.
    pub thawed: Vec<String>,
    /// Workspaces that duplicate another one's PRs, with the one they duplicate.
    pub duplicates: Vec<(String, String)>,
}

/// A workspace's PRs in one repo (a stack, bottom to top, or its one PR).
struct Unit {
    ws: String,
    item: WorkspaceState,
    slug: String,
    prs: Vec<u64>,
    key: String,
}

fn iso_ms(ms: u64) -> String {
    #[expect(
        clippy::cast_precision_loss,
        reason = "epoch milliseconds are far below 2^53"
    )]
    iso(ms as f64)
}

fn same(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

/// The `State.nudges` key of a workspace's PRs in one repo.
fn nudge_key(ws: &str, slug: &str, bottom: u64) -> String {
    format!("{ws}:{}", watch_key(slug, bottom))
}

/// Every claim of every workspace the watch may talk to, as a unit; stack layers widen it, bottom to top.
fn units_of(port: &impl WatchPort, state: &State) -> Vec<Unit> {
    let mut units = Vec::new();
    for (ws, item) in &state.workspaces {
        if item.review.is_some() || is_orchestration_tab(ws) || port.is_removing(item) {
            continue;
        }
        for (repo, entry) in &item.repos {
            let Some(slug) = port.slug(repo) else {
                continue;
            };
            let branch = entry.branch.as_deref().filter(|right| !right.is_empty());
            if branch.is_none() && entry.pr.is_none() {
                continue;
            }
            let layers = branch
                .and_then(|right| port.stack_layers(repo, right))
                .filter(|line| !line.is_empty());
            let prs: Vec<u64> = match layers {
                Some(layers) => layers.iter().filter_map(|line| line.pr).collect(),
                None => entry.pr.into_iter().collect(),
            };
            if let Some(bottom) = prs.first() {
                units.push(Unit {
                    ws: ws.clone(),
                    item: item.clone(),
                    key: nudge_key(ws, &slug, *bottom),
                    slug,
                    prs,
                });
            }
        }
    }
    units
}

/// Units no other workspace's PRs cover: a duplicate holder is reported, never nudged.
fn dedupe(
    port: &impl WatchPort,
    state: &State,
    units: Vec<Unit>,
    report: &mut NudgeReport,
) -> Vec<Unit> {
    let mut dropped: BTreeSet<usize> = BTreeSet::new();
    let slugs: BTreeSet<String> = units.iter().map(|unit| unit.slug.to_lowercase()).collect();
    for slug in slugs {
        let mine: Vec<(usize, &Unit)> = units
            .iter()
            .enumerate()
            .filter(|(_, unit)| unit.slug.to_lowercase() == slug)
            .collect();
        let holders: Vec<Holder> = mine
            .iter()
            .map(|(_, unit)| Holder {
                ws: unit.ws.clone(),
                prs: unit.prs.iter().copied().collect(),
                idle: is_resting(port.agent(&unit.ws).state.as_ref()),
                watched: state.watching.iter().flat_map(BTreeMap::values).any(|err| {
                    err.ws == unit.ws && same(&err.slug, &unit.slug) && unit.prs.contains(&err.pr)
                }),
            })
            .collect();
        // one holder per workspace and repo: the same workspace holding two units of one repo is not a duplicate of itself
        for (ws, of) in duplicates_of(&holders) {
            dropped.extend(
                mine.iter()
                    .filter(|(_, unit)| unit.ws == ws)
                    .map(|(index, _)| *index),
            );
            report.duplicates.push((ws, of));
        }
    }
    units
        .into_iter()
        .enumerate()
        .filter(|(index, _)| !dropped.contains(index))
        .map(|(_, unit)| unit)
        .collect()
}

/// Whether the watch may act on this PR: not paused from @prs, not stopped with `watch rm`.
fn nudgeable(state: &State, slug: &str, pr: u64) -> bool {
    let entry = find_watch_key(state.watching.as_ref(), slug, pr)
        .and_then(|key| state.watching.as_ref()?.get(&key));
    !entry.is_some_and(is_paused)
        && match_watch_key(state.unwatched.iter().flatten(), slug, pr).is_none()
}

/// The newest `firedAt` among the watch entries of `unit`'s PRs (ms).
fn last_fired_ms(state: &State, unit: &Unit) -> u64 {
    unit.prs
        .iter()
        .filter_map(|pr| find_watch_key(state.watching.as_ref(), &unit.slug, *pr))
        .filter_map(|key| {
            state
                .watching
                .as_ref()?
                .get(&key)?
                .fired_at
                .as_deref()
                .and_then(parse_utc)
        })
        .max()
        .unwrap_or(0)
}

/// A layer with the failing checks of its PR, which `without_main_only` reads.
struct PlannedLayer {
    pr: u64,
    url: String,
    needs: Vec<Need>,
    failing: Vec<String>,
}

struct Planned {
    unit: Unit,
    layers: Vec<PlannedLayer>,
    /// Failing checks of the unit's PRs that are also red on the default branch.
    shared: Vec<String>,
}

struct Ctx<'a> {
    red: &'a BTreeMap<String, MainBreak>,
    fixers: &'a BTreeMap<String, String>,
    config: &'a WatchConfig,
    sent: &'a BTreeSet<String>,
    now: u64,
    now_iso: String,
}

/// What a tick reads: the workspaces' state and the open PR rows.
struct Facts<'a> {
    state: &'a State,
    rows: &'a WatchRows,
}

impl<'a> Facts<'a> {
    /// The open, unmerged, nudgeable rows of a unit's PRs.
    fn rows_of(&self, user: &Unit) -> Vec<(u64, &'a ob_watch::PrFacts)> {
        user.prs
            .iter()
            .filter(|pr| nudgeable(self.state, &user.slug, **pr))
            .filter_map(|pr| {
                row_of(self.rows, &user.slug, *pr)
                    .filter(|reply| !reply.merged)
                    .map(|reply| (*pr, reply))
            })
            .collect()
    }

    /// The repos with a unit whose PR fails a check, each once.
    fn failing_slugs(&self, units: &[Unit]) -> Vec<String> {
        let mut failing_slugs: Vec<String> = Vec::new();
        for user in units {
            let failing = self.rows_of(user).iter().any(|(_, reply)| {
                reply.ci.as_deref() == Some("failure")
                    && reply.failing.as_ref().is_some_and(|file| !file.is_empty())
            });
            if failing && !failing_slugs.contains(&user.slug) {
                failing_slugs.push(user.slug.clone());
            }
        }
        failing_slugs
    }
}

/// The default branches that are red: the tick's own read when it has one, else a read of the repos with a failing PR.
fn broken_of<Param: WatchPort>(
    port: &Param,
    tick_red: Option<&BTreeMap<String, MainBreak>>,
    failing_slugs: &[String],
) -> BTreeMap<String, MainBreak> {
    match tick_red {
        Some(known) => known.clone(),
        None if failing_slugs.is_empty() => BTreeMap::new(),
        None => port.main_red(failing_slugs),
    }
}

fn planned_layer(
    pr: u64,
    reply: &ob_watch::PrFacts,
    main: Option<&MainBreak>,
    config: &WatchConfig,
    now: u64,
) -> PlannedLayer {
    PlannedLayer {
        pr,
        url: reply.url.clone(),
        needs: needs_of(
            reply,
            main,
            draft_hold_of(
                reply.draft,
                reply.head_pushed_at.as_deref(),
                now,
                config.draft_hold_hours,
            ),
        ),
        failing: reply.failing.clone().unwrap_or_default(),
    }
}

fn plan_unit(
    unit: Unit,
    rows: &[(u64, &ob_watch::PrFacts)],
    main: Option<&MainBreak>,
    config: &WatchConfig,
    now: u64,
) -> Planned {
    let reds: BTreeSet<&String> =
        main.map_or_else(BTreeSet::new, |item| item.failing.iter().collect());
    let mut shared: Vec<String> = rows
        .iter()
        .flat_map(|(_, reply)| reply.failing.iter().flatten())
        .filter(|file| reds.contains(file))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    shared.sort();
    let layers = rows
        .iter()
        .map(|(pr, reply)| planned_layer(*pr, reply, main, config, now))
        .collect();
    Planned {
        unit,
        layers,
        shared,
    }
}

/// The workspace that fixes a break on `slug`'s default branch: the one already doing it, else the best candidate.
fn fixer_of(planned: &[Planned], slug: &str, prior: Option<&str>) -> Option<String> {
    let candidates: Vec<MainCandidate> = planned
        .iter()
        .filter(|entry| same(&entry.unit.slug, slug) && !entry.shared.is_empty())
        .map(|entry| MainCandidate {
            ws: entry.unit.ws.clone(),
            pr: entry.unit.prs.iter().copied().min().unwrap_or(0),
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }
    route_main_fix(&candidates, prior)
}

/// One workspace per repo fixes a break on the default branch; the others leave it. Returns the fixers by lowercase slug and
/// records the choice.
fn route_fixers<Param: WatchPort>(
    port: &mut Param,
    state: &State,
    planned: &[Planned],
    broken: &BTreeMap<String, MainBreak>,
    any_failing: bool,
) -> BTreeMap<String, String> {
    let mut fixers: BTreeMap<String, String> = BTreeMap::new();
    let mut main_fix: BTreeMap<String, String> = BTreeMap::new();
    for slug in broken.keys() {
        let prior = state
            .main_fix
            .iter()
            .flatten()
            .find(|(text, _)| same(text, slug))
            .map(|(_, value)| value.as_str());
        if let Some(fixer) = fixer_of(planned, slug, prior) {
            fixers.insert(slug.to_lowercase(), fixer.clone());
            main_fix.insert(slug.clone(), fixer);
        }
    }
    let held = state.main_fix.clone().unwrap_or_default();
    if main_fix != held && (any_failing || !held.is_empty()) {
        port.update(&mut |text| text.main_fix = (!main_fix.is_empty()).then(|| main_fix.clone()));
    }
    fixers
}

/// A unit that no longer exists leaves no record behind.
fn forget_gone<Param: WatchPort>(port: &mut Param, state: &State, live: &BTreeSet<String>) {
    let gone: Vec<String> = state
        .nudges
        .iter()
        .flat_map(BTreeMap::keys)
        .filter(|kind| !live.contains(*kind))
        .cloned()
        .collect();
    if gone.is_empty() {
        return;
    }
    port.update(&mut |text| {
        if let Some(count) = text.nudges.as_mut() {
            for kind in &gone {
                count.remove(kind);
            }
        }
    });
}

/// What one nudge tick reads besides the port: the list, the config, the workspaces a trigger already messaged and the main
/// breaks the tick found.
#[derive(Debug, Clone, Copy)]
pub struct NudgeInput<'a> {
    pub rows: &'a WatchRows,
    pub config: &'a WatchConfig,
    /// The workspaces a trigger already messaged this tick.
    pub sent: &'a BTreeSet<String>,
    pub tick_red: Option<&'a BTreeMap<String, MainBreak>>,
}

/// Nudge each idle workspace whose PRs have needs: one message per workspace and repo, listing every layer of a stack bottom to
/// top. A busy, iceboxed, departing or just-woken workspace, a paused or opted-out PR and a need-set sent lately are left alone.
pub(crate) fn nudge_tick<Param: WatchPort>(
    port: &mut Param,
    input: &NudgeInput<'_>,
    report: &mut NudgeReport,
) {
    let NudgeInput {
        rows,
        config,
        sent,
        tick_red,
    } = *input;
    if !config.nudge {
        return;
    }
    let state = port.state();
    let now = port.now();
    let now_iso = iso_ms(now);
    let units = units_of(&*port, &state);
    let units = dedupe(&*port, &state, units, report);

    let facts = Facts {
        state: &state,
        rows,
    };
    let failing_slugs = facts.failing_slugs(&units);
    let broken = broken_of(&*port, tick_red, &failing_slugs);

    let planned: Vec<Planned> = units
        .into_iter()
        .map(|unit| {
            let main = main_break_of(&broken, &unit.slug);
            let unit_rows = facts.rows_of(&unit);
            plan_unit(unit, &unit_rows, main, config, now)
        })
        .collect();

    let fixers = route_fixers(port, &state, &planned, &broken, !failing_slugs.is_empty());

    let ctx = Ctx {
        red: &broken,
        fixers: &fixers,
        config,
        sent,
        now,
        now_iso,
    };
    let mut live: BTreeSet<String> = BTreeSet::new();
    for entry in &planned {
        live.insert(entry.unit.key.clone());
        nudge_unit(port, &state, entry, &ctx, report);
    }
    forget_gone(port, &state, &live);
}

fn main_role(
    ws: &str,
    fixer: Option<&String>,
    shared: &[String],
    main: Option<&MainBreak>,
) -> Option<MainRole> {
    let (fixer, main) = (fixer?, main?);
    if shared.is_empty() {
        return None;
    }
    Some(if fixer == ws {
        MainRole::Fixer {
            checks: shared.to_vec(),
            branch: main.branch.clone(),
        }
    } else {
        MainRole::Other {
            fixer: fixer.clone(),
            checks: shared.to_vec(),
            branch: main.branch.clone(),
        }
    })
}

/// Drop the nudge record under `key`.
fn forget_nudge(port: &mut impl WatchPort, key: &str) {
    port.update(&mut |stream| {
        if let Some(num) = stream.nudges.as_mut() {
            num.remove(key);
        }
    });
}

/// Mark the nudge record under `key` as flagged at `flagged`, over `prs`.
fn flag_nudge(port: &mut impl WatchPort, key: &str, flagged: &str, prs: &[String]) {
    port.update(&mut |stream| {
        if let Some(current) = stream.nudges.as_mut().and_then(|num| num.get_mut(key)) {
            current.flagged = Some(flagged.to_owned());
            current.prs = Some(prs.to_vec());
        }
    });
}

#[expect(
    clippy::too_many_lines,
    reason = "one unit's whole decision reads top to bottom"
)]
fn nudge_unit<Param: WatchPort>(
    port: &mut Param,
    state: &State,
    item: &Planned,
    ctx: &Ctx<'_>,
    report: &mut NudgeReport,
) {
    let unit = &item.unit;
    let fixer = ctx.fixers.get(&unit.slug.to_lowercase());
    let main = main_break_of(ctx.red, &unit.slug);

    // the checks only the default branch broke are not this PR's to fix, unless this is the workspace routed to fix it
    let layers: Vec<NudgeLayer> = item
        .layers
        .iter()
        .map(|line| NudgeLayer {
            pr: line.pr,
            url: line.url.clone(),
            // as in TypeScript, the layer carries no `checksCut`, so a cut check list still counts as whole here
            needs: if fixer == Some(&unit.ws) {
                line.needs.clone()
            } else {
                without_main_only(&line.needs, &line.failing, false, main)
            },
        })
        .collect();

    let hash = need_hash(
        &layers
            .iter()
            .map(|line| (line.pr, line.needs.clone()))
            .collect::<Vec<_>>(),
    );
    let needy: Vec<&NudgeLayer> = layers
        .iter()
        .filter(|line| !line.needs.is_empty())
        .collect();
    let rec = state.nudges.as_ref().and_then(|num| num.get(&unit.key));

    if needy.is_empty() {
        if rec.is_some() {
            forget_nudge(port, &unit.key);
        }
        return;
    }

    if unit.item.iceboxed.is_some() {
        if ctx.config.nudge_thaw && !report.thawed.contains(&unit.ws) {
            match port.thaw(&unit.ws) {
                Ok(()) => {
                    report.thawed.push(unit.ws.clone());
                    port.log(&format!(
                        "{}: thawed {} to nudge it next tick",
                        unit.key, unit.ws
                    ));
                }
                Err(err) => port.log(&format!("{}: could not thaw {}: {err}", unit.key, unit.ws)),
            }
        }
        return;
    }

    // never a busy agent, one a trigger just messaged, or one woken lately
    if ctx.sent.contains(&unit.ws)
        || !is_resting(port.agent(&unit.ws).state.as_ref())
        || ctx.now.saturating_sub(last_fired_ms(state, unit))
            < ctx.config.nudge_cooldown_minutes * 60_000
    {
        return;
    }

    let decision = decide_nudge(
        rec,
        &hash,
        ctx.now,
        NudgeSettings {
            cooldown_minutes: ctx.config.nudge_cooldown_minutes,
            max_nudges: ctx.config.nudge_max,
        },
    );
    let prs: Vec<String> = unit
        .prs
        .iter()
        .map(|pr| watch_key(&unit.slug, *pr))
        .collect();

    match decision {
        NudgeDecision::Hold { .. } => {}
        NudgeDecision::Flag => {
            report.stuck.push(Stuck {
                key: unit.key.clone(),
                ws: unit.ws.clone(),
                needs: needy
                    .iter()
                    .flat_map(|line| line.needs.iter().map(|num| num.text.as_str()))
                    .collect::<Vec<_>>()
                    .join("; "),
            });
            if rec.is_some_and(|reply| reply.flagged.is_none()) {
                let flagged = ctx.now_iso.clone();
                flag_nudge(port, &unit.key, &flagged, &prs);
                port.log(&format!(
                    "{}: still needs the same after {} nudges; flagged in @prs, not nudged again",
                    unit.key,
                    rec.map_or(0, |reply| reply.count)
                ));
            }
        }
        NudgeDecision::Send => {
            let role = main_role(&unit.ws, fixer, &item.shared, main);
            let prompt = nudge_message(&layers, role.as_ref());
            let outcome = match port.nudge(&unit.ws, &prompt) {
                Ok(()) => {
                    let sent = NudgeRecord {
                        prs: Some(prs.clone()),
                        ..record_sent(rec, &hash, &ctx.now_iso)
                    };
                    port.update(&mut |stream| {
                        stream
                            .nudges
                            .get_or_insert_with(BTreeMap::new)
                            .insert(unit.key.clone(), sent.clone());
                    });
                    format!(
                        "nudged {} ({} PR{} with needs)",
                        unit.ws,
                        needy.len(),
                        if needy.len() == 1 { "" } else { "s" }
                    )
                }
                Err(err) => {
                    let failed = NudgeRecord {
                        hash: rec.map_or_else(|| hash.clone(), |reply| reply.hash.clone()),
                        at: rec.map_or_else(|| ctx.now_iso.clone(), |reply| reply.at.clone()),
                        count: rec.map_or(0, |reply| reply.count),
                        flagged: rec.and_then(|reply| reply.flagged.clone()),
                        failed_at: Some(ctx.now_iso.clone()),
                        prs: Some(prs.clone()),
                        extra: ob_proto::Extra::new(),
                    };
                    port.update(&mut |stream| {
                        stream
                            .nudges
                            .get_or_insert_with(BTreeMap::new)
                            .insert(unit.key.clone(), failed.clone());
                    });
                    format!(
                        "failed: {err}; retrying after {}m",
                        ctx.config.nudge_cooldown_minutes
                    )
                }
            };
            port.log(&format!("{}: {outcome}", unit.key));
            report.nudged.push(Nudged {
                key: unit.key.clone(),
                ws: unit.ws.clone(),
                prompt,
                outcome,
            });
        }
    }
}
