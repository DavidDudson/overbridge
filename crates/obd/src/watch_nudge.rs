//! The nudge half of a tick.
//!
//! Tell each idle workspace what its PRs need, once per need-set and cooldown, and flag the ones
//! that stay stuck. The rules are `ob-watch`'s (`needs_of`, `decide_nudge`, `route_main_fix`,
//! `duplicates_of`, `nudge_message`).

use ob_fs::inbox::WakeClass;
use std::collections::{BTreeMap, BTreeSet};

use ob_automation::Note;
use ob_proto::state::{NudgeRecord, State, Workspace};
use ob_sweep::is_orchestration_tab;
use ob_time::parse_utc;
use ob_watch::{
    Holder, MainBreak, MainCandidate, MainRole, Need, NudgeDecision, NudgeLayer, NudgeSettings,
    WatchConfig, causes_of_layers, decide_nudge, draft_hold_of, duplicates_of, find_watch_key,
    is_paused, is_resting, main_break_of, match_watch_key, need_hash, needs_of, nudge_about,
    nudge_label, nudge_message, record_sent, route_main_fix, watch_key, without_main_only,
};
use tracing::Level;

use crate::watch_tick::{WatchPort, WatchRows, row_of};
use ob_machine::reclaim_run::iso;

/// One layer of a stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackLayer {
    pub branch: String,
    pub pr: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nudged {
    /// The unit's `State.nudges` key.
    pub key: String,
    pub ws: String,
    /// What was typed.
    pub prompt: String,
    pub outcome: String,
}

/// A unit whose same need-set was sent `nudge-max` times.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stuck {
    pub key: String,
    pub ws: String,
    /// What it still lacks.
    pub needs: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NudgeReport {
    pub nudged: Vec<Nudged>,
    /// Units not nagged again, flagged in @prs.
    pub stuck: Vec<Stuck>,
    /// Workspaces that duplicate another one's PRs, with the one they duplicate.
    pub duplicates: Vec<(String, String)>,
}

/// A workspace's PRs in one repo (a stack, bottom to top, or its one PR).
struct Unit {
    ws: String,
    item: Workspace,
    slug: String,
    prs: Vec<u64>,
    key: String,
}

fn iso_ms(ms: u64) -> String {
    iso(ob_history::num::to_f64(ms))
}

const fn same(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

/// The `State.nudges` key of a workspace's PRs in one repo.
fn nudge_key(ws: &str, slug: &str, bottom: u64) -> String {
    format!("{ws}:{}", watch_key(slug, bottom))
}

/// One unit per claim of every workspace the watch may talk to; stack layers widen it, bottom to
/// top.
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
            let prs: Vec<u64> = layers.map_or_else(
                || entry.pr.into_iter().collect(),
                |layers| layers.iter().filter_map(|line| line.pr).collect(),
            );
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

/// The units no other workspace covers; a duplicate holder is reported, never nudged.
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
        // one holder per workspace and repo: two units of one repo in one workspace are no
        // duplicate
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

/// False when paused from @prs or stopped with `watch rm`.
fn nudgeable(state: &State, slug: &str, pr: u64) -> bool {
    let entry = find_watch_key(state.watching.as_ref(), slug, pr)
        .and_then(|key| state.watching.as_ref()?.get(&key));
    !entry.is_some_and(is_paused)
        && match_watch_key(state.unwatched.iter().flatten(), slug, pr).is_none()
}

/// The newest `firedAt` (ms) among the watch entries of `unit`'s PRs.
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

/// What a tick reads: the workspaces' state and the open PR rows.
#[derive(Clone, Copy)]
struct Facts<'a> {
    state: &'a State,
    rows: &'a WatchRows,
}

struct Ctx<'a> {
    red: &'a BTreeMap<String, MainBreak>,
    fixers: &'a BTreeMap<String, String>,
    config: &'a WatchConfig,
    sent: &'a BTreeSet<String>,
    now: u64,
    now_iso: String,
}

/// The list, the config, the workspaces a trigger already messaged and the main breaks the tick
/// found.
#[derive(Debug, Clone, Copy)]
pub struct NudgeInput<'a> {
    pub rows: &'a WatchRows,
    pub config: &'a WatchConfig,
    pub sent: &'a BTreeSet<String>,
    pub tick_red: Option<&'a BTreeMap<String, MainBreak>>,
}

/// Nudge each idle workspace whose PRs have needs.
///
/// One message per workspace and repo, listing every layer of a stack bottom to top. A busy,
/// departing or just-woken workspace, an iceboxed one without `watch.nudge-thaw`, a paused or
/// opted-out PR and a need-set sent lately are left alone.
pub fn nudge_tick<Param: WatchPort>(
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
    if !config.nudge.enabled {
        return;
    }
    let state = port.state();
    let now = port.now();
    let now_iso = iso_ms(now);
    let units = units_of(&*port, &state);
    let units = dedupe(&*port, &state, units, report);

    let failing_slugs = failing_slugs_of(&units, &state, rows);
    let broken: BTreeMap<String, MainBreak> = match tick_red {
        Some(known) => known.clone(),
        None if failing_slugs.is_empty() => BTreeMap::new(),
        None => port.main_red(&failing_slugs),
    };
    let planned: Vec<Planned> = units
        .into_iter()
        .map(|unit| {
            plan_unit(
                unit,
                &broken,
                &Facts {
                    state: &state,
                    rows,
                },
                (config, now),
            )
        })
        .collect();

    let (fixers, main_fix) = route_fixers(&*port, &planned, &broken, (&state, config));
    let held = state.main_fix.clone().unwrap_or_default();
    if main_fix != held && (!failing_slugs.is_empty() || !held.is_empty()) {
        port.update(&mut |text| text.main_fix = (!main_fix.is_empty()).then(|| main_fix.clone()));
    }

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

/// The PRs of `user` with their rows: not paused, not opted out, listed and not merged.
fn nudge_rows<'a>(
    state: &State,
    rows: &'a WatchRows,
    user: &Unit,
) -> Vec<(u64, &'a ob_watch::PrFacts)> {
    user.prs
        .iter()
        .filter(|pr| nudgeable(state, &user.slug, **pr))
        .filter_map(|pr| {
            row_of(rows, &user.slug, *pr)
                .filter(|reply| !reply.merged)
                .map(|reply| (*pr, reply))
        })
        .collect()
}

/// The repos with a PR whose checks failed, each once, in the order the units list them.
fn failing_slugs_of(units: &[Unit], state: &State, rows: &WatchRows) -> Vec<String> {
    let mut failing_slugs: Vec<String> = Vec::new();
    for user in units {
        let failing = nudge_rows(state, rows, user).iter().any(|(_, reply)| {
            reply.ci.as_deref() == Some("failure")
                && reply.failing.as_ref().is_some_and(|file| !file.is_empty())
        });
        if failing && !failing_slugs.contains(&user.slug) {
            failing_slugs.push(user.slug.clone());
        }
    }
    failing_slugs
}

/// One unit's layers with their needs, and the checks of its PRs that are also red on the default
/// branch.
fn plan_unit(
    unit: Unit,
    broken: &BTreeMap<String, MainBreak>,
    facts: &Facts<'_>,
    (config, now): (&WatchConfig, u64),
) -> Planned {
    let Facts { state, rows } = *facts;
    let main = main_break_of(broken, &unit.slug);
    let reds: BTreeSet<&String> =
        main.map_or_else(BTreeSet::new, |item| item.failing.iter().collect());
    let rows = nudge_rows(state, rows, &unit);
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
        .map(|(pr, reply)| PlannedLayer {
            pr: *pr,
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
        })
        .collect();
    Planned {
        unit,
        layers,
        shared,
    }
}

/// Whether a nudge cannot reach the workspace: iceboxed, and `watch.nudge-thaw` does not let one in.
fn unreachable(item: &Workspace, config: &WatchConfig) -> bool {
    item.iceboxed
        .as_ref()
        .is_some_and(|ice| !(config.nudge.thaw && ob_watch::thaws(&ice.reason(), WakeClass::Task)))
}

/// Whether the workspace routed earlier can still fix the repo. It keeps the fix while its own PR
/// shows nothing, as when it is on the fix branch.
fn still_fixes(
    port: &impl WatchPort,
    (state, config): (&State, &WatchConfig),
    ws: &str,
    slug: &str,
) -> bool {
    state.workspaces.get(ws).is_some_and(|item| {
        item.review.is_none()
            && !port.is_removing(item)
            && !unreachable(item, config)
            && item
                .repos
                .keys()
                .any(|repo| port.slug(repo).is_some_and(|held| same(&held, slug)))
    })
}

/// One workspace per repo fixes a break on the default branch; the others leave it. Returns the
/// fixers by lower-cased repo, and the same choice by repo as the state keeps it.
fn route_fixers(
    port: &impl WatchPort,
    planned: &[Planned],
    broken: &BTreeMap<String, MainBreak>,
    (state, config): (&State, &WatchConfig),
) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let mut fixers: BTreeMap<String, String> = BTreeMap::new();
    let mut main_fix: BTreeMap<String, String> = BTreeMap::new();
    for slug in broken.keys() {
        let candidates: Vec<MainCandidate> = planned
            .iter()
            .filter(|entry| same(&entry.unit.slug, slug) && !entry.shared.is_empty())
            .filter(|entry| !unreachable(&entry.unit.item, config))
            .map(|entry| MainCandidate {
                ws: entry.unit.ws.clone(),
                pr: entry.unit.prs.iter().copied().min().unwrap_or(0),
            })
            .collect();
        let prior = state
            .main_fix
            .iter()
            .flatten()
            .find(|(text, _)| same(text, slug))
            .map(|(_, value)| value.as_str())
            .filter(|ws| still_fixes(port, (state, config), ws, slug));
        if let Some(fixer) = prior
            .map(str::to_owned)
            .or_else(|| route_main_fix(&candidates, None))
        {
            fixers.insert(slug.to_lowercase(), fixer.clone());
            main_fix.insert(slug.clone(), fixer);
        }
    }
    (fixers, main_fix)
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
        let Some(count) = text.nudges.as_mut() else {
            return;
        };
        for kind in &gone {
            count.remove(kind);
        }
    });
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

fn forget_nudge(port: &mut impl WatchPort, key: &str) {
    port.update(&mut |stream| {
        if let Some(num) = stream.nudges.as_mut() {
            num.remove(key);
        }
    });
}

/// Mark the nudge record under `key` as flagged at `flagged`, over `prs`.
fn flag_nudge(
    port: &mut impl WatchPort,
    key: &str,
    flagged: &str,
    (prs, about): (&[String], &str),
) {
    port.update(&mut |stream| {
        if let Some(current) = stream.nudges.as_mut().and_then(|num| num.get_mut(key)) {
            current.flagged = Some(flagged.to_owned());
            current.prs = Some(prs.to_vec());
            current.about = Some(about.to_owned());
        }
    });
}

fn fill_about(port: &mut impl WatchPort, key: &str, about: &str) {
    port.update(&mut |stream| {
        if let Some(current) = stream.nudges.as_mut().and_then(|num| num.get_mut(key)) {
            current.about = Some(about.to_owned());
        }
    });
}

/// What one unit with needs would be nudged about.
struct Pending<'a> {
    unit: &'a Unit,
    needy: Vec<&'a NudgeLayer>,
    layers: &'a [NudgeLayer],
    role: Option<MainRole>,
    rec: Option<&'a NudgeRecord>,
    hash: String,
    /// The watch keys of the unit's PRs.
    prs: Vec<String>,
}

/// Checks only the default branch broke are not this PR's to fix, unless this workspace is routed
/// to fix it.
fn layers_of(item: &Planned, fixer: Option<&String>, main: Option<&MainBreak>) -> Vec<NudgeLayer> {
    item.layers
        .iter()
        .map(|line| NudgeLayer {
            pr: line.pr,
            url: line.url.clone(),
            // the layer carries no `checksCut`, so a cut check list still counts as whole here
            needs: if fixer == Some(&item.unit.ws) {
                line.needs.clone()
            } else {
                without_main_only(&line.needs, &line.failing, false, main)
            },
        })
        .collect()
}

/// The same needs past the most nudges allowed: flagged in @prs once, not nudged again.
fn flag_stuck<Param: WatchPort>(
    port: &mut Param,
    pending: &Pending<'_>,
    ctx: &Ctx<'_>,
    report: &mut NudgeReport,
) {
    let Pending {
        unit,
        needy,
        layers,
        rec,
        prs,
        ..
    } = pending;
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
        flag_nudge(port, &unit.key, &flagged, (prs, &nudge_about(layers)));
        port.record(
            &Note::done(
                ("watch", "flag"),
                "still needs the same after the most nudges allowed",
            )
            .ws(&unit.ws)
            .target(&unit.key),
        );
        port.log(
            Level::INFO,
            &format!(
                "{}: still needs the same after {} nudges. Flagged in @prs, not nudged again",
                unit.key,
                rec.map_or(0, |reply| reply.count)
            ),
        );
    }
}

/// Records the count and hash on success, the failure time on error.
fn send_nudge<Param: WatchPort>(
    port: &mut Param,
    pending: &Pending<'_>,
    ctx: &Ctx<'_>,
    report: &mut NudgeReport,
) {
    let Pending {
        unit,
        needy,
        layers,
        role,
        rec,
        hash,
        prs,
    } = pending;
    let prompt = nudge_message(layers, role.as_ref());
    let causes = causes_of_layers(layers, &unit.slug);
    let number = record_sent(*rec, hash, &ctx.now_iso).count;
    let label = nudge_label(layers, number, ctx.config.nudge.max);
    let (level, outcome) = match port.nudge(&unit.ws, (&prompt, &label), &causes) {
        Ok(()) => {
            let sent = NudgeRecord {
                prs: Some(prs.clone()),
                ..record_sent(*rec, hash, &ctx.now_iso)
            };
            port.update(&mut |stream| {
                stream
                    .nudges
                    .get_or_insert_with(BTreeMap::new)
                    .insert(unit.key.clone(), sent.clone());
            });
            let said = format!(
                "nudged {} ({} PR{} with needs)",
                unit.ws,
                needy.len(),
                if needy.len() == 1 { "" } else { "s" }
            );
            (Level::INFO, said)
        }
        Err(err) => {
            let failed = NudgeRecord {
                hash: rec.map_or_else(|| hash.clone(), |reply| reply.hash.clone()),
                at: rec.map_or_else(|| ctx.now_iso.clone(), |reply| reply.at.clone()),
                count: rec.map_or(0, |reply| reply.count),
                flagged: rec.and_then(|reply| reply.flagged.clone()),
                failed_at: Some(ctx.now_iso.clone()),
                prs: Some(prs.clone()),
                about: rec.and_then(|reply| reply.about.clone()),
                extra: ob_proto::Extra::new(),
            };
            port.update(&mut |stream| {
                stream
                    .nudges
                    .get_or_insert_with(BTreeMap::new)
                    .insert(unit.key.clone(), failed.clone());
            });
            let said = format!(
                "failed: {err}; retrying after {}m",
                ctx.config.nudge.cooldown_minutes
            );
            (Level::WARN, said)
        }
    };
    port.log(level, &format!("{}: {outcome}", unit.key));
    let needs = needy
        .iter()
        .flat_map(|line| line.needs.iter().map(|need| need.text.as_str()))
        .collect::<Vec<_>>()
        .join("; ");
    let what = ("watch", "nudge");
    let why = format!("{needs}: {outcome}");
    let note = match level {
        Level::WARN => Note::failed(what, &why),
        _ => Note::done(what, &why),
    };
    port.record(&note.ws(&unit.ws).target(&unit.key));
    report.nudged.push(Nudged {
        key: unit.key.clone(),
        ws: unit.ws.clone(),
        prompt,
        outcome,
    });
}

fn record_held(port: &impl WatchPort, unit: &Unit, why: &str) {
    port.record(
        &Note::idle(("watch", "nudge"), why)
            .ws(&unit.ws)
            .target(&unit.key),
    );
}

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
    let layers = layers_of(item, fixer, main);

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

    // with `watch.nudge-thaw` the nudge is a task in an iceboxed one's inbox, which thaws it when
    // its reason lets one in
    if unreachable(&unit.item, ctx.config) {
        record_held(port, unit, "held, and a nudge may not thaw it");
        return;
    }

    // never a busy agent, one a trigger just messaged, or one woken lately
    if ctx.sent.contains(&unit.ws) {
        record_held(port, unit, "a trigger just sent it a task");
        return;
    }
    if unit.item.iceboxed.is_none() && !is_resting(port.agent(&unit.ws).state.as_ref()) {
        record_held(port, unit, "the agent is busy");
        return;
    }
    if ctx.now.saturating_sub(last_fired_ms(state, unit))
        < ctx.config.nudge.cooldown_minutes.saturating_mul(60_000)
    {
        record_held(port, unit, "a task reached it within the nudge cooldown");
        return;
    }

    let decision = decide_nudge(
        rec,
        &hash,
        ctx.now,
        NudgeSettings {
            cooldown_minutes: ctx.config.nudge.cooldown_minutes,
            max_nudges: ctx.config.nudge.max,
        },
    );
    let pending = Pending {
        unit,
        needy,
        layers: &layers,
        role: main_role(&unit.ws, fixer, &item.shared, main),
        rec,
        hash,
        prs: unit
            .prs
            .iter()
            .map(|pr| watch_key(&unit.slug, *pr))
            .collect(),
    };
    // A record flagged by an older daemon has no reason to show yet.
    if rec.is_some_and(|reply| reply.flagged.is_some() && reply.about.is_none()) {
        fill_about(port, &unit.key, &nudge_about(pending.layers));
    }
    match decision {
        NudgeDecision::Hold { .. } => {
            record_held(port, unit, "waiting out the cooldown, or already flagged");
        }
        NudgeDecision::Flag => flag_stuck(port, &pending, ctx, report),
        NudgeDecision::Send => send_nudge(port, &pending, ctx, report),
    }
}
