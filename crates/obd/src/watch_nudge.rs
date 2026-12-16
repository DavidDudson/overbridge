//! The nudge half of a tick (`nudgeTick` in `src/nudge-run.ts`): tell each idle workspace whose PRs have needs what they are,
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
    w: WorkspaceState,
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

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The `State.nudges` key of a workspace's PRs in one repo.
fn nudge_key(ws: &str, slug: &str, bottom: u64) -> String {
    format!("{ws}:{}", watch_key(slug, bottom))
}

/// Every claim of every workspace the watch may talk to, as a unit; stack layers widen it, bottom to top.
fn units_of(port: &impl WatchPort, state: &State) -> Vec<Unit> {
    let mut units = Vec::new();
    for (ws, w) in &state.workspaces {
        if w.review.is_some() || is_orchestration_tab(ws) || port.is_removing(w) {
            continue;
        }
        for (repo, c) in &w.repos {
            let Some(slug) = port.slug(repo) else {
                continue;
            };
            let branch = c.branch.as_deref().filter(|b| !b.is_empty());
            if branch.is_none() && c.pr.is_none() {
                continue;
            }
            let layers = branch
                .and_then(|b| port.stack_layers(repo, b))
                .filter(|l| !l.is_empty());
            let prs: Vec<u64> = match layers {
                Some(layers) => layers.iter().filter_map(|l| l.pr).collect(),
                None => c.pr.into_iter().collect(),
            };
            if let Some(bottom) = prs.first() {
                units.push(Unit {
                    ws: ws.clone(),
                    w: w.clone(),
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
    let slugs: BTreeSet<String> = units.iter().map(|u| u.slug.to_lowercase()).collect();
    for slug in slugs {
        let mine: Vec<(usize, &Unit)> = units
            .iter()
            .enumerate()
            .filter(|(_, u)| u.slug.to_lowercase() == slug)
            .collect();
        let holders: Vec<Holder> = mine
            .iter()
            .map(|(_, u)| Holder {
                ws: u.ws.clone(),
                prs: u.prs.iter().copied().collect(),
                idle: is_resting(port.agent(&u.ws).state.as_ref()),
                watched: state
                    .watching
                    .iter()
                    .flat_map(BTreeMap::values)
                    .any(|e| e.ws == u.ws && same(&e.slug, &u.slug) && u.prs.contains(&e.pr)),
            })
            .collect();
        // one holder per workspace and repo: the same workspace holding two units of one repo is not a duplicate of itself
        for (ws, of) in duplicates_of(&holders) {
            for (i, u) in &mine {
                if u.ws == ws {
                    dropped.insert(*i);
                }
            }
            report.duplicates.push((ws, of));
        }
    }
    units
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !dropped.contains(i))
        .map(|(_, u)| u)
        .collect()
}

/// Whether the watch may act on this PR: not paused from @prs, not stopped with `watch rm`.
fn nudgeable(state: &State, slug: &str, pr: u64) -> bool {
    let entry = find_watch_key(state.watching.as_ref(), slug, pr)
        .and_then(|k| state.watching.as_ref()?.get(&k));
    !entry.is_some_and(is_paused)
        && match_watch_key(state.unwatched.iter().flatten(), slug, pr).is_none()
}

/// The newest `firedAt` among the watch entries of `unit`'s PRs (ms).
fn last_fired_ms(state: &State, unit: &Unit) -> u64 {
    unit.prs
        .iter()
        .filter_map(|pr| find_watch_key(state.watching.as_ref(), &unit.slug, *pr))
        .filter_map(|k| {
            state
                .watching
                .as_ref()?
                .get(&k)?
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

/// Nudge each idle workspace whose PRs have needs: one message per workspace and repo, listing every layer of a stack bottom to
/// top. A busy, iceboxed, departing or just-woken workspace, a paused or opted-out PR and a need-set sent lately are left alone.
/// `sent` are the workspaces a trigger already messaged this tick.
#[expect(
    clippy::too_many_lines,
    reason = "the tick's phases read top to bottom"
)]
pub fn nudge_tick<P: WatchPort>(
    port: &mut P,
    rows: &WatchRows,
    config: &WatchConfig,
    report: &mut NudgeReport,
    sent: &BTreeSet<String>,
    tick_red: Option<&BTreeMap<String, MainBreak>>,
) {
    if !config.nudge {
        return;
    }
    let state = port.state();
    let now = port.now();
    let now_iso = iso_ms(now);
    let units = units_of(&*port, &state);
    let units = dedupe(&*port, &state, units, report);

    let rows_of = |u: &Unit| -> Vec<(u64, &ob_watch::PrFacts)> {
        u.prs
            .iter()
            .filter(|pr| nudgeable(&state, &u.slug, **pr))
            .filter_map(|pr| {
                row_of(rows, &u.slug, *pr)
                    .filter(|r| !r.merged)
                    .map(|r| (*pr, r))
            })
            .collect()
    };
    let mut failing_slugs: Vec<String> = Vec::new();
    for u in &units {
        let failing = rows_of(u).iter().any(|(_, r)| {
            r.ci.as_deref() == Some("failure") && r.failing.as_ref().is_some_and(|f| !f.is_empty())
        });
        if failing && !failing_slugs.contains(&u.slug) {
            failing_slugs.push(u.slug.clone());
        }
    }
    let broken: BTreeMap<String, MainBreak> = match tick_red {
        Some(known) => known.clone(),
        None if failing_slugs.is_empty() => BTreeMap::new(),
        None => port.main_red(&failing_slugs),
    };

    let planned: Vec<Planned> = units
        .into_iter()
        .map(|unit| {
            let main = main_break_of(&broken, &unit.slug);
            let reds: BTreeSet<&String> =
                main.map_or_else(BTreeSet::new, |m| m.failing.iter().collect());
            let rows = rows_of(&unit);
            let mut shared: Vec<String> = rows
                .iter()
                .flat_map(|(_, r)| r.failing.iter().flatten())
                .filter(|f| reds.contains(f))
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            shared.sort();
            let layers = rows
                .iter()
                .map(|(pr, r)| PlannedLayer {
                    pr: *pr,
                    url: r.url.clone(),
                    needs: needs_of(
                        r,
                        main,
                        draft_hold_of(
                            r.draft,
                            r.head_pushed_at.as_deref(),
                            now,
                            config.draft_hold_hours,
                        ),
                    ),
                    failing: r.failing.clone().unwrap_or_default(),
                })
                .collect();
            Planned {
                unit,
                layers,
                shared,
            }
        })
        .collect();

    // one workspace per repo fixes a break on the default branch; the others leave it
    let mut fixers: BTreeMap<String, String> = BTreeMap::new();
    let mut main_fix: BTreeMap<String, String> = BTreeMap::new();
    for slug in broken.keys() {
        let candidates: Vec<MainCandidate> = planned
            .iter()
            .filter(|p| same(&p.unit.slug, slug) && !p.shared.is_empty())
            .map(|p| MainCandidate {
                ws: p.unit.ws.clone(),
                pr: p.unit.prs.iter().copied().min().unwrap_or(0),
            })
            .collect();
        let prior = state
            .main_fix
            .iter()
            .flatten()
            .find(|(s, _)| same(s, slug))
            .map(|(_, v)| v.as_str());
        if !candidates.is_empty()
            && let Some(fixer) = route_main_fix(&candidates, prior)
        {
            fixers.insert(slug.to_lowercase(), fixer.clone());
            main_fix.insert(slug.clone(), fixer);
        }
    }
    let held = state.main_fix.clone().unwrap_or_default();
    if main_fix != held && (!failing_slugs.is_empty() || !held.is_empty()) {
        port.update(&mut |s| s.main_fix = (!main_fix.is_empty()).then(|| main_fix.clone()));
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
    for p in &planned {
        live.insert(p.unit.key.clone());
        nudge_unit(port, &state, p, &ctx, report);
    }

    // a unit that no longer exists leaves no record behind
    let gone: Vec<String> = state
        .nudges
        .iter()
        .flat_map(BTreeMap::keys)
        .filter(|k| !live.contains(*k))
        .cloned()
        .collect();
    if !gone.is_empty() {
        port.update(&mut |s| {
            if let Some(n) = s.nudges.as_mut() {
                for k in &gone {
                    n.remove(k);
                }
            }
        });
    }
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

#[expect(
    clippy::too_many_lines,
    reason = "one unit's whole decision reads top to bottom"
)]
fn nudge_unit<P: WatchPort>(
    port: &mut P,
    state: &State,
    p: &Planned,
    ctx: &Ctx<'_>,
    report: &mut NudgeReport,
) {
    let unit = &p.unit;
    let fixer = ctx.fixers.get(&unit.slug.to_lowercase());
    let main = main_break_of(ctx.red, &unit.slug);

    // the checks only the default branch broke are not this PR's to fix, unless this is the workspace routed to fix it
    let layers: Vec<NudgeLayer> = p
        .layers
        .iter()
        .map(|l| NudgeLayer {
            pr: l.pr,
            url: l.url.clone(),
            // as in TypeScript, the layer carries no `checksCut`, so a cut check list still counts as whole here
            needs: if fixer == Some(&unit.ws) {
                l.needs.clone()
            } else {
                without_main_only(&l.needs, &l.failing, false, main)
            },
        })
        .collect();

    let hash = need_hash(
        &layers
            .iter()
            .map(|l| (l.pr, l.needs.clone()))
            .collect::<Vec<_>>(),
    );
    let needy: Vec<&NudgeLayer> = layers.iter().filter(|l| !l.needs.is_empty()).collect();
    let rec = state.nudges.as_ref().and_then(|n| n.get(&unit.key));

    if needy.is_empty() {
        if rec.is_some() {
            port.update(&mut |s| {
                if let Some(n) = s.nudges.as_mut() {
                    n.remove(&unit.key);
                }
            });
        }
        return;
    }

    if unit.w.iceboxed.is_some() {
        if ctx.config.nudge_thaw && !report.thawed.contains(&unit.ws) {
            match port.thaw(&unit.ws) {
                Ok(()) => {
                    report.thawed.push(unit.ws.clone());
                    port.log(&format!(
                        "{}: thawed {} to nudge it next tick",
                        unit.key, unit.ws
                    ));
                }
                Err(e) => port.log(&format!("{}: could not thaw {}: {e}", unit.key, unit.ws)),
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
                    .flat_map(|l| l.needs.iter().map(|n| n.text.as_str()))
                    .collect::<Vec<_>>()
                    .join("; "),
            });
            if rec.is_some_and(|r| r.flagged.is_none()) {
                let flagged = ctx.now_iso.clone();
                port.update(&mut |s| {
                    if let Some(current) = s.nudges.as_mut().and_then(|n| n.get_mut(&unit.key)) {
                        current.flagged = Some(flagged.clone());
                        current.prs = Some(prs.clone());
                    }
                });
                port.log(&format!(
                    "{}: still needs the same after {} nudges; flagged in @prs, not nudged again",
                    unit.key,
                    rec.map_or(0, |r| r.count)
                ));
            }
        }
        NudgeDecision::Send => {
            let role = main_role(&unit.ws, fixer, &p.shared, main);
            let prompt = nudge_message(&layers, role.as_ref());
            let outcome = match port.nudge(&unit.ws, &prompt) {
                Ok(()) => {
                    let sent = NudgeRecord {
                        prs: Some(prs.clone()),
                        ..record_sent(rec, &hash, &ctx.now_iso)
                    };
                    port.update(&mut |s| {
                        s.nudges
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
                Err(e) => {
                    let failed = NudgeRecord {
                        hash: rec.map_or_else(|| hash.clone(), |r| r.hash.clone()),
                        at: rec.map_or_else(|| ctx.now_iso.clone(), |r| r.at.clone()),
                        count: rec.map_or(0, |r| r.count),
                        flagged: rec.and_then(|r| r.flagged.clone()),
                        failed_at: Some(ctx.now_iso.clone()),
                        prs: Some(prs.clone()),
                        extra: ob_proto::Extra::new(),
                    };
                    port.update(&mut |s| {
                        s.nudges
                            .get_or_insert_with(BTreeMap::new)
                            .insert(unit.key.clone(), failed.clone());
                    });
                    format!(
                        "failed: {e}; retrying after {}m",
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
