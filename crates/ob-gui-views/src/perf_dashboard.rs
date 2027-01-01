use ob_gui_api::Resource;
use ob_proto::gui::perf::{
    Perf, PerfCommand, PerfDashboard, PerfPressure, PerfStage, PerfSummary, PerfTally,
};

use ob_proto::gui::Figure;
use ob_proto::gui::Labels;

use crate::cost_words;
use crate::labels::named;
use crate::perf_fmt::{ago, counted, duration, number, percent, split_tokens, tokens, usd};
use crate::perf_pane::PerfView;

const TOOLS: usize = 10;
const SKILLS: usize = 8;
const CHECKS: usize = 6;
const DENIALS: usize = 8;
const ROWS: usize = 12;
const SLOWEST: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tile {
    pub label: &'static str,
    pub value: String,
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DashItem {
    pub name: String,
    /// What the name stands for, shown on hover.
    pub hover: Option<String>,
    pub value: String,
    pub detail: String,
    pub failed: String,
    pub share: Option<u8>,
    pub muted: bool,
    /// Figures drawn ahead of `detail`, each after its resource's icon.
    pub used: Vec<(Resource, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashSection {
    pub title: String,
    pub opens: Option<Opens>,
    pub wide: bool,
    pub items: Vec<DashItem>,
    pub notes: Vec<String>,
}

/// The window's CI and token totals; the card opens them by workspace.
fn totals_section(perf: &Perf) -> Option<DashSection> {
    let found = perf
        .cost_totals
        .as_ref()
        .filter(|found| !found.rows.is_empty())?;
    let items = cost_words::rows(Some(&found.total))
        .map(|(name, value)| item(name, value, ""))
        .to_vec();

    Some(section(
        "CI and token totals",
        Some(opens(PerfView::CostTotals, "Cost")),
        items,
    ))
}

/// The table a card opens, sorted by the card's measure, largest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opens {
    pub view: PerfView,
    pub column: &'static str,
}

const fn opens(view: PerfView, column: &'static str) -> Opens {
    Opens { view, column }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dashboard {
    pub tiles: Vec<Tile>,
    pub sections: Vec<DashSection>,
}

fn tool_time(summary: &PerfSummary) -> DashSection {
    let mut found = section(
        "Time per tool",
        Some(opens(PerfView::Calls, "Took")),
        tallies(&summary.tools, TOOLS),
    );
    if found.items.is_empty() {
        found.notes.push("None yet".to_owned());
    }

    found
}

fn section(title: impl Into<String>, opens: Option<Opens>, items: Vec<DashItem>) -> DashSection {
    DashSection {
        title: title.into(),
        opens,
        wide: false,
        items,
        notes: Vec::new(),
    }
}

const fn wide(mut found: DashSection) -> DashSection {
    found.wide = true;
    found
}

fn item(name: impl Into<String>, value: impl Into<String>, detail: impl Into<String>) -> DashItem {
    DashItem {
        name: clean(&name.into()),
        value: value.into(),
        detail: clean(&detail.into()),
        ..DashItem::default()
    }
}

fn clean(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_control()).collect()
}

fn share_of(part: f64, whole: f64) -> Option<u8> {
    (0..=100_u8)
        .rev()
        .find(|step| whole > 0.0 && part / whole * 100.0 >= f64::from(*step))
}

fn timed(name: &str, count: f64, ms: f64, mean_ms: f64, total: f64) -> DashItem {
    DashItem {
        share: share_of(ms, total),
        ..item(
            name,
            duration(ms),
            format!(
                "{}× · {} · mean {}",
                number(count),
                percent(ms, total),
                duration(mean_ms)
            ),
        )
    }
}

fn tallies(rows: &[PerfTally], limit: usize) -> Vec<DashItem> {
    let total: f64 = rows.iter().map(|row| row.ms.get()).sum();

    rows.iter()
        .take(limit)
        .map(|row| {
            timed(
                &row.name,
                row.count.get(),
                row.ms.get(),
                row.mean_ms.get(),
                total,
            )
        })
        .collect()
}

fn tiles(summary: &PerfSummary, workspaces: Figure) -> Vec<Tile> {
    let tile = |label, value, note| Tile { label, value, note };
    let found = &summary.tokens;
    let cached = found.hit_pct.map_or_else(
        || "none read from cache".to_owned(),
        |hit| format!("{}% read from cache", number(hit.get())),
    );

    vec![
        tile(
            "Sessions",
            number(summary.sessions.get()),
            format!("across {}", counted(workspaces.get(), "workspace")),
        ),
        tile(
            "Turns",
            number(summary.turns.get()),
            format!("{} in turns", duration(summary.turn_ms.get())),
        ),
        tile(
            "Checks run",
            number(summary.check_runs.get()),
            duration(summary.check_ms.get()),
        ),
        tile(
            "Real tokens",
            tokens(found.input.get() + found.output.get()),
            format!(
                "in {} · out {}",
                tokens(found.input.get()),
                tokens(found.output.get())
            ),
        ),
        tile(
            "Cache tokens",
            tokens(found.cache_create.get() + found.cache_read.get()),
            cached,
        ),
    ]
}

fn time(summary: &PerfSummary) -> DashSection {
    let active = summary.active_ms.get();
    let items = [
        ("Model", summary.model_ms),
        ("Tools", summary.tool_ms),
        ("Permission", summary.permission_ms),
        ("Question", summary.question_ms),
        ("Idle", summary.idle_ms),
    ]
    .into_iter()
    .map(|(name, ms)| DashItem {
        share: share_of(ms.get(), active),
        ..item(name, duration(ms.get()), percent(ms.get(), active))
    })
    .collect();
    let mut found = section(
        "Claude's time",
        Some(opens(PerfView::Sessions, "In turns")),
        items,
    );

    if let Some(human) = &summary.human
        && (human.prompts > 0 || human.questions_asked > 0 || human.permissions_asked > 0)
    {
        let automated = if human.auto == 0 {
            String::new()
        } else {
            format!(" (+{} automated)", human.auto)
        };
        let lengths = human.mean_chars.map_or_else(String::new, |mean| {
            format!(
                ", {} chars, mean {}, longest {}",
                human.chars,
                number(mean.get()),
                human.max_chars
            )
        });
        found.notes.push(format!(
            "{} prompt{}{automated}{lengths}",
            human.prompts,
            if human.prompts == 1 { "" } else { "s" }
        ));
        if human.measured > 0 {
            let buckets: Vec<String> = ["≤20", "≤100", "≤500", "≤2000", ">2000"]
                .iter()
                .zip(&human.buckets)
                .map(|(label, count)| format!("{label} {count}"))
                .collect();
            found.notes.push(format!("lengths {}", buckets.join("  ")));
        }
        found.notes.push(format!(
            "asked: questions {} ({} answered, {} declined), permissions {} ({} allowed, {} declined)",
            human.questions_asked,
            human.questions_answered,
            human.questions_declined,
            human.permissions_asked,
            human.permissions_answered,
            human.permissions_declined
        ));
    }

    found.notes.push(format!(
        "blocked on you {} ({}, {}); idle is a finished turn waiting for more work",
        duration(summary.blocked_ms.get()),
        counted(summary.permissions.get(), "prompt"),
        counted(summary.questions.get(), "question"),
    ));
    if summary.away_ms.get() > 0.0 {
        found.notes.push(format!(
            "away {} (gaps over 30m, not counted)",
            duration(summary.away_ms.get())
        ));
    }
    let per_turn = if summary.turns.get() > 0.0 {
        format!("{:.1}", summary.tool_calls.get() / summary.turns.get())
    } else {
        "0".to_owned()
    };
    found.notes.push(format!(
        "{}, {per_turn} per turn, most {} in one turn",
        counted(summary.tool_calls.get(), "tool call"),
        number(summary.max_calls_per_turn.get()),
    ));

    found
}

fn token_section(summary: &PerfSummary) -> Option<DashSection> {
    let found = &summary.tokens;
    if found.calls.get() <= 0.0 {
        return None;
    }
    let items = [
        ("Input", found.input),
        ("Output", found.output),
        ("Thinking", found.thinking),
        ("Cache write", found.cache_create),
        ("Cache read", found.cache_read),
    ]
    .into_iter()
    .map(|(name, count)| item(name, tokens(count.get()), ""))
    .collect();
    let mut out = section(
        "Tokens",
        Some(opens(PerfView::Tokens, "Real tokens")),
        items,
    );
    let hit = found
        .hit_pct
        .map_or_else(|| "n/a".to_owned(), |hit| format!("{:.1}%", hit.get()));
    let sidechain = if found.sidechain_calls.get() > 0.0 {
        format!(", {} by subagents", number(found.sidechain_calls.get()))
    } else {
        String::new()
    };
    out.notes.push(format!("cache hit rate {hit}"));
    out.notes.push(format!(
        "context mean {} per turn, peak {}; {} in {}{sidechain}",
        tokens(found.mean_context.get()),
        tokens(found.peak_context.get()),
        counted(found.calls.get(), "API call"),
        counted(found.turns.get(), "turn"),
    ));

    Some(out)
}

fn money(priced: f64, unpriced: f64, value: f64) -> String {
    if priced <= 0.0 {
        "n/a".to_owned()
    } else if unpriced > 0.0 {
        format!("{} (+{} unpriced)", usd(value), number(unpriced))
    } else {
        usd(value)
    }
}

fn costs(summary: &PerfSummary) -> Option<DashSection> {
    let mut items = Vec::new();
    let cost = &summary.cost;
    let turns = cost.priced.get() + cost.unpriced.get();

    if turns > 0.0 {
        let per_turn = cost.usd_per_turn.map_or_else(String::new, |each| {
            format!(", ${:.3} per priced turn", each.get())
        });
        items.push(item(
            "Cost",
            money(cost.priced.get(), cost.unpriced.get(), cost.usd.get()),
            format!("over {}{per_turn}", counted(turns, "turn")),
        ));
    }
    if let Some(found) = summary
        .compaction
        .as_ref()
        .filter(|found| found.count.get() > 0.0)
    {
        let mean = |value: Option<Figure>| {
            value.map_or_else(|| "n/a".to_owned(), |value| tokens(value.get()))
        };
        let gap = found.turns_between.map_or_else(
            || "no gap yet".to_owned(),
            |gap| format!("{:.1} turns between", gap.get()),
        );
        items.push(item(
            "Compaction",
            format!("{}×", number(found.count.get())),
            format!(
                "{} auto, {} manual, context {} → {} mean, {gap}",
                number(found.auto.get()),
                number(found.manual.get()),
                mean(found.mean_before),
                mean(found.mean_after),
            ),
        ));
    }
    if let Some(found) = summary
        .subagents
        .as_ref()
        .filter(|found| found.count.get() > 0.0)
    {
        items.push(item(
            "Subagents",
            counted(found.count.get(), "run"),
            format!(
                "{} side by side, {} real · {} cache tokens over {} measured, cost {}",
                duration(found.ms.get()),
                split_tokens(found.real_tokens()),
                split_tokens(found.cache_tokens.map(Figure::get)),
                number(found.measured.get()),
                money(
                    found.cost.priced.get(),
                    found.cost.unpriced.get(),
                    found.cost.usd.get()
                ),
            ),
        ));
    }

    (!items.is_empty()).then(|| {
        section(
            "Cost, compaction, subagents",
            Some(opens(PerfView::Tokens, "Cost")),
            items,
        )
    })
}

pub(crate) fn stage_label(stage: &str) -> &str {
    match stage {
        "check" => "local check",
        "check-fix" => "check fixes",
        "mob-review" => "mob review",
        "review-fix" => "review fixes",
        "pr" => "PR",
        "ci" => "CI",
        "ci-fix" => "CI fixes",
        "ai-review" => "AI review",
        "ai-fix" => "AI fixes",
        "human-review" => "human review",
        "human-fix" => "human fixes",
        "sync-main" => "sync main",
        other => other,
    }
}

fn stages(rows: &[PerfStage]) -> DashSection {
    let wall: f64 = rows.iter().map(|row| row.wall_ms.get()).sum();
    let items = rows
        .iter()
        .map(|row| {
            let again = if row.reentries.get() > 0.0 {
                format!(" (+{})", number(row.reentries.get()))
            } else {
                String::new()
            };
            let cost = row.cost_usd.get() + row.subagent_cost_usd.get();
            let spent = if cost > 0.0 {
                format!(" · {}", usd(cost))
            } else {
                String::new()
            };
            let checks = if row.checks.get() > 0.0 {
                format!(" · {}", counted(row.checks.get(), "check"))
            } else {
                String::new()
            };
            let failed = if row.check_failures.get() > 0.0 {
                format!("{} failed", number(row.check_failures.get()))
            } else {
                String::new()
            };
            DashItem {
                share: share_of(row.wall_ms.get(), wall),
                failed,
                ..item(
                    stage_label(&row.stage),
                    duration(row.wall_ms.get()),
                    format!(
                        "{}×{again} · {} · {} turns {} · {} real · {} cache{spent}{checks} · wait {}",
                        number(row.entries.get()),
                        percent(row.wall_ms.get(), wall),
                        number(row.turns.get()),
                        duration(row.turn_ms.get()),
                        split_tokens(row.real_tokens()),
                        split_tokens(row.cache_tokens()),
                        duration(row.external_wait_ms.get()),
                    ),
                )
            }
        })
        .collect();

    wide(section(
        "Time per lifecycle stage",
        Some(opens(PerfView::Stages, "Wall")),
        items,
    ))
}

fn pressure(found: &PerfPressure) -> Option<DashSection> {
    if found.runs.get() <= 0.0 {
        return None;
    }
    let split = found.max_parallel.map_or_else(
        || "; set check-queue.max-parallel for the cap/gate split".to_owned(),
        |cap| {
            format!(
                "; cap (max-parallel {}) {}, gate (load/CPU/order) {}",
                number(cap.get()),
                duration(found.cap_ms.get()),
                duration(found.gate_ms.get())
            )
        },
    );
    let waits = &found.waits_ms;
    let mut causes: Vec<(&str, f64)> = [
        ("queue order", Some(waits.queue)),
        ("behind a waiting heavy check", Some(waits.head_of_line)),
        ("max-parallel", Some(waits.parallel)),
        ("heavy slot (heavy-max-parallel)", Some(waits.heavy)),
        ("load", Some(waits.load)),
        ("CPU", Some(waits.cpu)),
        ("memory floor", waits.memory),
        ("queue bookkeeping", Some(waits.overhead)),
        ("detached run's inherited wait", Some(waits.detached)),
    ]
    .into_iter()
    .filter_map(|(label, ms)| Some((label, ms?.get())))
    .collect();
    causes.sort_by(|(_, first), (_, second)| second.total_cmp(first));
    causes.push(("unattributed", found.unattributed_ms.get()));
    causes.push(("recorded before causes", found.untracked_ms.get()));
    let causes: Vec<String> = causes
        .into_iter()
        .filter(|(_, ms)| *ms > 0.0)
        .map(|(label, ms)| format!("{label} {}", duration(ms)))
        .collect();

    let most = found
        .hours
        .iter()
        .map(|hour| hour.queued_ms.get())
        .fold(0.0, f64::max);
    let hours = found
        .hours
        .iter()
        .map(|hour| {
            let depth = if hour.waited.get() > 0.0 {
                format!("{:.1}", hour.depth_sum.get() / hour.waited.get())
            } else {
                "0".to_owned()
            };
            let cap = if found.max_parallel.is_some() {
                format!(
                    " · cap {} gate {}",
                    duration(hour.cap_ms.get()),
                    duration(hour.gate_ms.get())
                )
            } else {
                String::new()
            };
            let held = hour.waits_ms.heavy.get() + hour.waits_ms.head_of_line.get();
            let heavy = if held > 0.0 {
                format!(" · heavy-held {}", duration(held))
            } else {
                String::new()
            };

            DashItem {
                share: share_of(hour.queued_ms.get(), most),
                ..item(
                    format!("{:0>2}h", number(hour.hour.get())),
                    duration(hour.queued_ms.get()),
                    format!(
                        "{} runs, {} waited, depth {depth} (max {}){cap}{heavy}",
                        number(hour.runs.get()),
                        number(hour.waited.get()),
                        number(hour.max_depth.get()),
                    ),
                )
            }
        })
        .collect();
    let mut out = wide(section(
        "Check queue pressure",
        Some(opens(PerfView::QueueHours, "Queued")),
        hours,
    ));
    out.notes.push(format!(
        "{} runs, {} waited {}, deepest queue {}{split}",
        number(found.runs.get()),
        number(found.waited.get()),
        duration(found.queued_ms.get()),
        number(found.max_depth.get()),
    ));
    if !causes.is_empty() {
        out.notes
            .push(format!("wait by cause: {}", causes.join(", ")));
    }

    Some(out)
}

fn slowest(rows: &[PerfCommand]) -> DashSection {
    let worst = rows.iter().map(|row| row.max_ms).max().unwrap_or_default();
    let ms = |value: i64| value.to_string().parse::<f64>().unwrap_or_default();
    let items = rows
        .iter()
        .take(SLOWEST)
        .map(|row| DashItem {
            share: share_of(ms(row.max_ms), ms(worst)),
            ..item(
                &row.label,
                duration(ms(row.max_ms)),
                format!("{} · {} · {}×", row.source, row.kind, row.count),
            )
        })
        .collect();

    section(
        "Slowest commands (by worst run)",
        Some(opens(PerfView::Commands, "Worst")),
        items,
    )
}

fn span(value: Option<Figure>) -> String {
    value.map_or_else(|| "n/a".to_owned(), |value| duration(value.get()))
}

/// An item named by its workspace's title.
fn of_workspace(
    labels: &Labels,
    ws: &str,
    value: impl Into<String>,
    detail: impl Into<String>,
) -> DashItem {
    let title = labels.of(ws);

    DashItem {
        hover: (title != ws).then(|| clean(ws)),
        ..item(title, value, detail)
    }
}

fn reclaims(found: &PerfDashboard, labels: &Labels) -> Vec<DashItem> {
    found
        .reclaims
        .iter()
        .take(ROWS)
        .map(|row| {
            let mut parts = Vec::new();
            if row.slept.get() > 0.0 {
                parts.push(format!(
                    "{} asleep {}m",
                    number(row.slept.get()),
                    number(row.slept_ms.get() / 60_000.0)
                ));
            }
            if row.reniced.get() > 0.0 {
                parts.push(format!("{} reniced", number(row.reniced.get())));
            }
            parts.push(format!("last: {}", row.last));

            DashItem {
                used: vec![
                    (Resource::Cpu, number(row.cpu.get())),
                    (Resource::Memory, number(row.memory.get())),
                ],
                ..of_workspace(
                    labels,
                    &row.ws,
                    counted(row.count.get(), "reclaim"),
                    parts.join(" · "),
                )
            }
        })
        .collect()
}

fn denials(perf: &Perf) -> Vec<DashItem> {
    perf.denials
        .iter()
        .take(DENIALS)
        .map(|row| {
            let last = perf.at.map_or_else(String::new, |now| {
                let at = row.last_at.to_string().parse::<f64>().unwrap_or_default();
                format!(" · last {}", ago(now.get() - at))
            });

            item(
                &row.rule,
                format!("{}×", row.count),
                format!("{} · {} ws{last}", row.source, row.workspaces.len()),
            )
        })
        .collect()
}

fn prs(found: &PerfDashboard, labels: &Labels) -> Vec<DashItem> {
    found
        .prs
        .iter()
        .take(ROWS)
        .map(|row| {
            let cost = row
                .cost_usd
                .map_or_else(|| "n/a".to_owned(), |cost| format!("${:.2}", cost.get()));
            let unpriced = if row.unpriced_turns.get() > 0.0 {
                format!(" (+{} unpriced)", number(row.unpriced_turns.get()))
            } else {
                String::new()
            };
            let after = row
                .commits_after_open
                .map_or_else(|| "n/a".to_owned(), |count| number(count.get()));

            item(
                format!("{}#{}", row.repo, number(row.number.get())),
                row.state.clone(),
                format!(
                    "{}: {} turns, cost {cost}{unpriced}, reruns {}, loops {}, commits after open {after}; open→green {}, green→merge {}, open→merge {}; review wait {}, resolve {}",
                    named(labels, &row.ws),
                    number(row.turns.get()),
                    number(row.check_reruns.get()),
                    row.loops
                        .map_or_else(|| "n/a".to_owned(), |loops| number(loops.get())),
                    span(row.open_to_green_ms),
                    span(row.green_to_merge_ms),
                    span(row.open_to_merge_ms),
                    span(row.review_wait_ms),
                    span(row.review_resolve_ms),
                ),
            )
        })
        .collect()
}

fn cycles(found: &PerfDashboard, labels: &Labels) -> Vec<DashItem> {
    found
        .cycles
        .iter()
        .take(ROWS)
        .map(|row| {
            let items = if row.items.is_empty() {
                String::new()
            } else {
                format!("({}) ", row.items.join(", "))
            };

            of_workspace(
                labels,
                &row.ws,
                span(row.total_ms),
                format!(
                    "{items}created→first commit {}, →PR {}, →merge {}",
                    span(row.to_first_commit_ms),
                    span(row.to_pr_ms),
                    span(row.to_merge_ms),
                ),
            )
        })
        .collect()
}

fn idle(found: &PerfDashboard, labels: &Labels) -> Vec<DashItem> {
    found
        .idle
        .iter()
        .take(ROWS)
        .map(|row| {
            let never = if row.last_turn_at.is_none() {
                "never had a turn"
            } else {
                ""
            };

            of_workspace(
                labels,
                &row.ws,
                format!("idle {}d", number(row.idle_days.get())),
                never,
            )
        })
        .collect()
}

fn picks(perf: &Perf) -> Vec<DashItem> {
    perf.picks
        .iter()
        .flat_map(|found| std::iter::once(&found.total).chain(&found.skills))
        .filter_map(|row| {
            let rate = row.rate?;

            Some(item(
                &row.skill,
                format!("{rate}%"),
                format!(
                    "{} of {}",
                    row.recommended,
                    row.recommended
                        .saturating_add(row.other)
                        .saturating_add(row.custom)
                ),
            ))
        })
        .take(ROWS)
        .collect()
}

fn extras(perf: &Perf, labels: &Labels) -> Vec<DashSection> {
    let found = &perf.dashboard;

    [
        Some(stages(&found.stages)),
        Some(wide(section(
            "Reclaimed (a workspace held most of the machine, so its builds were stopped)",
            Some(opens(PerfView::Reclaimed, "Reclaims")),
            reclaims(found, labels),
        ))),
        Some(wide(section(
            "Tool denials",
            Some(opens(PerfView::Denials, "Count")),
            denials(perf),
        ))),
        Some(wide(section(
            "PRs",
            Some(opens(PerfView::Prs, "Open\u{2192}merge")),
            prs(found, labels),
        ))),
        Some(wide(section(
            "Cycle time per item",
            Some(opens(PerfView::Cycles, "Total")),
            cycles(found, labels),
        ))),
        pressure(&found.pressure),
        Some(section(
            format!(
                "Idle claims (no turn in {}+ days): icebox candidates",
                number(found.idle_days.get())
            ),
            Some(opens(PerfView::Idle, "Idle days")),
            idle(found, labels),
        )),
        Some(slowest(&found.slowest)),
        Some(section(
            "Recommended option picked",
            Some(opens(PerfView::Picks, "Rate")),
            picks(perf),
        )),
    ]
    .into_iter()
    .flatten()
    .collect()
}

#[must_use]
pub fn dashboard(perf: &Perf, labels: &Labels) -> Dashboard {
    let found = &perf.dashboard;
    let summary = &found.summary;

    if summary.turns.get() <= 0.0
        && summary.sessions.get() <= 0.0
        && summary.tool_ms.get() <= 0.0
        && summary.check_runs.get() <= 0.0
        && found.slowest.is_empty()
        && found.stages.is_empty()
        && found.reclaims.is_empty()
        && perf.denials.is_empty()
    {
        return Dashboard::default();
    }

    let skill_tokens = summary
        .skill_tokens
        .iter()
        .take(SKILLS)
        .map(|row| {
            item(
                &row.name,
                split_tokens(row.real_tokens()),
                format!(
                    "{} turns · {} cache · {}",
                    number(row.turns.get()),
                    split_tokens(row.cache_tokens.map(Figure::get)),
                    row.usd
                        .map_or_else(|| "n/a".to_owned(), |cost| usd(cost.get()))
                ),
            )
        })
        .collect();
    let check_ms = summary.check_ms.get();
    let checks = summary
        .checks
        .iter()
        .take(CHECKS)
        .map(|row| {
            let mut out = timed(
                &row.name,
                row.count.get(),
                row.ms.get(),
                row.mean_ms.get(),
                check_ms,
            );
            if row.failed.get() > 0.0 {
                out.failed = format!("{} failed", number(row.failed.get()));
            }
            if row.queued_ms.get() > 0.0 {
                out.detail = format!("{} · queued {}", out.detail, duration(row.queued_ms.get()));
            }
            out
        })
        .collect();
    let skills = summary
        .skills
        .iter()
        .take(SKILLS)
        .map(|row| item(&row.name, format!("{}×", number(row.count.get())), ""))
        .collect();

    let mut sections: Vec<DashSection> = [
        Some(time(summary)),
        token_section(summary),
        costs(summary),
        totals_section(perf),
        Some(section(
            "Top skills by real tokens",
            Some(opens(PerfView::Skills, "Real tokens")),
            skill_tokens,
        )),
        Some(tool_time(summary)),
        Some(section(
            "Bash by kind",
            Some(opens(PerfView::Commands, "Total")),
            tallies(&summary.bash, usize::MAX),
        )),
        Some(section(
            "Checks",
            Some(opens(PerfView::CheckRuns, "Took")),
            checks,
        )),
        Some(section(
            "Skills used",
            Some(opens(PerfView::Skills, "Uses")),
            skills,
        )),
    ]
    .into_iter()
    .flatten()
    .collect();
    sections.extend(extras(perf, labels));
    sections.retain(|found| !found.items.is_empty() || !found.notes.is_empty());

    Dashboard {
        tiles: tiles(summary, perf.dashboard.workspace_count),
        sections,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const FULL: &str = include_str!("../../../proto/fixtures/gui/gui-perf.full.json");
    const EMPTY: &str = include_str!("../../../proto/fixtures/gui/gui-perf.empty.json");

    fn built(text: &str) -> Dashboard {
        dashboard(
            &serde_json::from_str(text).unwrap_or_else(|error| panic!("{error}")),
            &Labels::default(),
        )
    }

    #[test]
    fn a_titled_workspace_is_listed_by_its_title_with_its_name_on_hover() {
        let labels = Labels {
            labels: [("alpha".to_owned(), "Add dark mode".to_owned())].into(),
        };
        let perf = serde_json::from_str(FULL).unwrap_or_else(|error| panic!("{error}"));

        let named = dashboard(&perf, &labels)
            .sections
            .into_iter()
            .flat_map(|section| section.items)
            .find(|item| item.hover.as_deref() == Some("alpha"));

        assert_eq!(
            named.map(|item| item.name),
            Some("Add dark mode".to_owned())
        );
    }

    #[test]
    fn recorded_totals_get_a_section_that_opens_them_by_workspace() {
        let mut perf: serde_json::Value = serde_json::from_str(FULL).expect("json");
        perf["costTotals"] = serde_json::from_str(r#"{"total":{"ciUsd":0.5,"tokenUsd":3.0,"usd":3.5,"ciMs":60000,"agentMs":120000,"ms":180000},"rows":[{"ws":"a","cost":{"tokenUsd":3.0,"usd":3.0,"costPartial":true}}]}"#).expect("json");

        let section = built(&perf.to_string())
            .sections
            .into_iter()
            .find(|section| section.title == "CI and token totals")
            .expect("section");

        assert_eq!(
            section.opens.map(|opens| opens.view),
            Some(PerfView::CostTotals)
        );
        assert_eq!(
            section
                .items
                .iter()
                .map(|item| item.value.as_str())
                .collect::<Vec<_>>(),
            ["$0.50", "$3.00", "$3.50", "3m00s"]
        );
    }

    #[test]
    fn the_tiles_count_cache_tokens_apart_from_real_ones() {
        let tiles: Vec<(&str, String)> = built(FULL)
            .tiles
            .into_iter()
            .filter(|tile| tile.label.ends_with("tokens"))
            .map(|tile| (tile.label, tile.value))
            .collect();

        assert_eq!(
            tiles,
            [
                ("Real tokens", "150".into()),
                ("Cache tokens", "900".into())
            ]
        );
    }

    #[test]
    fn the_sessions_tile_counts_the_workspaces_the_server_counted() {
        let mut perf: serde_json::Value = serde_json::from_str(FULL).expect("json");
        perf["dashboard"]["workspaceCount"] = 1500.into();

        let note = built(&perf.to_string()).tiles.swap_remove(0).note;

        assert_eq!(note, "across 1500 workspaces");
    }

    #[test]
    fn every_section_of_the_pane_is_drawn_and_headed_to_its_full_view() {
        let found = built(FULL);
        let heads: Vec<(&str, Option<(PerfView, &str)>)> = found
            .sections
            .iter()
            .map(|section| {
                let opens = section.opens.map(|opens| (opens.view, opens.column));
                (section.title.as_str(), opens)
            })
            .collect();

        assert_eq!(
            heads,
            [
                ("Claude's time", Some((PerfView::Sessions, "In turns"))),
                ("Tokens", Some((PerfView::Tokens, "Real tokens"))),
                (
                    "Cost, compaction, subagents",
                    Some((PerfView::Tokens, "Cost"))
                ),
                ("CI and token totals", Some((PerfView::CostTotals, "Cost"))),
                (
                    "Top skills by real tokens",
                    Some((PerfView::Skills, "Real tokens"))
                ),
                ("Time per tool", Some((PerfView::Calls, "Took"))),
                ("Bash by kind", Some((PerfView::Commands, "Total"))),
                ("Checks", Some((PerfView::CheckRuns, "Took"))),
                ("Skills used", Some((PerfView::Skills, "Uses"))),
                ("Time per lifecycle stage", Some((PerfView::Stages, "Wall"))),
                (
                    "Reclaimed (a workspace held most of the machine, so its builds were stopped)",
                    Some((PerfView::Reclaimed, "Reclaims"))
                ),
                ("Tool denials", Some((PerfView::Denials, "Count"))),
                ("PRs", Some((PerfView::Prs, "Open\u{2192}merge"))),
                ("Cycle time per item", Some((PerfView::Cycles, "Total"))),
                (
                    "Check queue pressure",
                    Some((PerfView::QueueHours, "Queued"))
                ),
                (
                    "Idle claims (no turn in 3+ days): icebox candidates",
                    Some((PerfView::Idle, "Idle days"))
                ),
                (
                    "Slowest commands (by worst run)",
                    Some((PerfView::Commands, "Worst"))
                ),
                ("Recommended option picked", Some((PerfView::Picks, "Rate"))),
            ]
        );
    }

    #[test]
    fn a_tool_row_shows_its_time_share_and_fill() {
        let found = built(FULL);
        let tool = found
            .sections
            .iter()
            .find(|section| section.title == "Time per tool")
            .and_then(|section| section.items.first());

        assert_eq!(
            tool,
            Some(&DashItem {
                name: "Bash".to_owned(),
                value: "50ms".to_owned(),
                detail: "2× · 71.4% · mean 25ms".to_owned(),
                share: Some(71),
                ..DashItem::default()
            })
        );
    }

    #[test]
    fn a_reclaim_row_names_cpu_and_memory_by_resource() {
        let used: Vec<(Resource, String)> = built(FULL)
            .sections
            .into_iter()
            .filter(|section| section.title.starts_with("Reclaimed"))
            .flat_map(|section| section.items)
            .take(1)
            .flat_map(|item| item.used)
            .collect();

        let resources: Vec<Resource> = used.iter().map(|(resource, _)| *resource).collect();

        assert_eq!(resources, [Resource::Cpu, Resource::Memory]);
    }

    #[test]
    fn no_history_draws_nothing() {
        assert_eq!(built(EMPTY), Dashboard::default());
    }
}
