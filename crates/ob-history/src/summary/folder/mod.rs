//! One pass over a workspace's sorted records, keeping the open turn, calls and subagents.

use std::collections::{HashMap, HashSet};

use crate::asked::Turns;
use crate::prices::{Prices, usage_cost};
use crate::record::{Check, Claude, Record, Subagent, Text, Usage, measured_agents};

mod usage_fold;

use super::{
    AWAY_AFTER_MS, BLOCKING_NOTICES, CheckTally, CommandTally, CompactionRow, Folded,
    QUESTION_TOOLS, SkillCost, SubagentRow, SubagentTally, Summary, Tally, ToolSpan, TurnRow,
    WaitKind, WaitSpan, add_check, add_tokens, call_gave_up, check_failed, check_gave_up,
    context_of,
};

/// `PreToolUse` call waiting for its result.
struct OpenCall<'a> {
    at: f64,
    tool: &'a str,
    cls: Option<&'a str>,
    label: Option<&'a str>,
}

/// What one turn has gathered so far.
#[derive(Default)]
struct TurnAcc<'a> {
    calls: f64,
    failed: f64,
    skills: Vec<&'a str>,
    spans: Vec<(f64, f64)>,
    permission_ms: f64,
    question_ms: f64,
    call_rows: Vec<ToolSpan>,
    waits: Vec<WaitSpan>,
}

/// A finished turn, as far as later records read it.
struct Turn<'a> {
    end: f64,
    has_usage: bool,
    skills: Vec<&'a str>,
}

fn add_to(item: &mut CheckTally, rec: &Check) {
    item.tally.bump(rec.run_ms);
    item.failed += f64::from(u8::from(check_failed(rec)));
    item.gave_up += f64::from(u8::from(check_gave_up(rec)));
    item.queued_ms += rec.queued_ms;
}

/// A non-empty string, as a JavaScript truthiness test sees it.
fn truthy(text: Option<&Text>) -> Option<&str> {
    text.map(Text::as_str).filter(|text| !text.is_empty())
}

/// Total length covered by `spans`, counting overlapping time once.
fn union_ms(spans: &[(f64, f64)]) -> f64 {
    let mut sorted = spans.to_vec();
    sorted.sort_by(|first, second| first.0.total_cmp(&second.0));
    let mut total = 0.0;
    let mut end = f64::NEG_INFINITY;
    for (from, to) in sorted {
        if to <= end {
            continue;
        }
        total += to - from.max(end);
        end = to;
    }
    total
}

#[derive(Default)]
pub(super) struct Folder<'a> {
    totals: Summary,
    turns: Vec<Turn<'a>>,
    rows: Vec<TurnRow>,
    compactions: Vec<CompactionRow>,
    subs: Vec<SubagentRow>,
    session: Option<String>,
    before: Option<WaitSpan>,
    sub_at: HashMap<&'a str, usize>,
    started: HashMap<&'a str, (f64, Option<&'a str>)>,
    measured: HashSet<&'a str>,
    since_compact: Option<f64>,
    measured_from: usize,
    turn_start: Option<f64>,
    last_stop: Option<f64>,
    notified_at: Option<f64>,
    cur: TurnAcc<'a>,
    interrupted_before: bool,
    open: HashMap<&'a str, OpenCall<'a>>,
    spans: Vec<(f64, f64)>,
    added: HashMap<&'a str, f64>,
}

impl<'a> Folder<'a> {
    fn check(&mut self, rec: &Check, turns: &Turns<'_>) {
        add_to(self.totals.checks.entry(&rec.cls, CheckTally::default), rec);

        if let Some(mode) = &rec.mode {
            let key = match rec.detached {
                Some(true) => format!("{mode}+detached"),
                _ => mode.clone(),
            };
            add_to(
                self.totals.check_modes.entry(&key, CheckTally::default),
                rec,
            );
        }

        if !turns.is_empty() {
            let split = &mut self.totals.check_categories;
            add_to(split.entry(turns.category(rec), CheckTally::default), rec);
        }
        add_check(&mut self.totals.groups, rec);
    }

    /// Add a subagent row unless the agent has one; its index.
    fn sub_row(&mut self, agent: &'a str, ty: Option<&'a str>, end: f64) -> usize {
        if let Some(at) = self.sub_at.get(agent) {
            return *at;
        }
        self.subs.push(SubagentRow {
            agent: agent.to_owned(),
            ty: ty.filter(|item| !item.is_empty()).map(str::to_owned),
            start: None,
            end,
            duration_ms: None,
            usage: None,
            cost_usd: None,
        });
        let last = crate::num::last_index(&self.subs);
        self.sub_at.insert(agent, last);
        last
    }

    fn subagent(&mut self, rec: &'a Subagent, prices: Option<&Prices>) {
        let (usage, atype) = (&rec.usage, rec.atype.as_deref());
        let at = self.sub_row(&rec.agent, atype, rec.at);
        let cost = usage_cost(usage, prices);
        if let Some(row) = self.subs.get_mut(at) {
            row.usage = Some(usage.clone());
            row.cost_usd = cost.or(row.cost_usd);
        }
        let row_type = self.subs.get(at).and_then(|row| row.ty.clone());
        let ty = row_type.as_deref().or(atype).unwrap_or("unknown");
        let text = &mut self.totals.subagents;
        let item = text.types.entry(ty, SubagentTally::default);
        text.measured += 1.0;
        add_tokens(&mut text.tokens, &usage.tokens);
        text.cost.add(cost);
        item.tokens += context_of(&usage.tokens) + usage.tokens.output;
        if let Some(cost) = cost {
            item.usd += cost;
            item.priced += 1.0;
        }
    }

    fn usage(&mut self, at: f64, user: &Usage, prices: Option<&Prices>) {
        let cost = usage_cost(user, prices);
        let has_calls = user.tokens.calls > 0.0;
        if has_calls {
            self.totals.cost.add(cost);
        }
        let finished = self
            .turns
            .last_mut()
            .filter(|line| has_calls && !line.has_usage && at >= line.end);
        if let Some(last) = finished {
            last.has_usage = true;
            if let Some(row) = self.rows.last_mut() {
                row.usage = Some(user.clone());
                row.cost_usd = cost.or(row.cost_usd);
            }
            let size = f64::from(u32::try_from(last.skills.len()).unwrap_or(u32::MAX));
            for name in &last.skills {
                let entry = self.totals.skill_tokens.entry(name, SkillCost::default);
                usage_fold::credit_skill(entry, user, cost, size);
            }
        }
        for note in user.compactions.iter().flatten() {
            self.measure_compaction(note);
        }
        if has_calls {
            self.add_usage_tokens(user);
        }
    }

    fn pre_compact(&mut self, rec: &Claude) {
        if let Some(gap) = self.since_compact {
            self.totals.compaction.gap_turns += gap;
            self.totals.compaction.gaps += 1.0;
        }
        let ch = &mut self.totals.compaction;
        ch.count += 1.0;
        match rec.trigger.as_deref() {
            Some("auto") => ch.auto += 1.0,
            Some("manual") => ch.manual += 1.0,
            _ => {}
        }
        self.compactions.push(CompactionRow {
            at: rec.at,
            session: self.session.clone(),
            trigger: truthy(rec.trigger.as_ref()).map(str::to_owned),
            before: None,
            after: None,
            turns_since_previous: self.since_compact,
        });
        self.since_compact = Some(0.0);
    }

    fn subagent_stop(&mut self, rec: &'a Claude) {
        let Some(agent) = truthy(rec.agent.as_ref()) else {
            return;
        };
        let begun = self.started.remove(agent);
        if rec.is_phantom_stop(begun.is_some(), &self.measured) {
            return;
        }
        let type0 = rec
            .atype
            .as_deref()
            .or_else(|| begun.and_then(|second| second.1));
        let at = self.sub_row(agent, type0, rec.at);
        let Some(row) = self.subs.get_mut(at) else {
            return;
        };
        if row.ty.is_none() {
            row.ty = type0.filter(|item| !item.is_empty()).map(str::to_owned);
        }
        if let Some((start, _)) = begun {
            row.start = Some(start);
            row.duration_ms = Some((rec.at - start).max(0.0));
        }
        let duration = row.duration_ms;
        let ty = row.ty.clone().unwrap_or_else(|| "unknown".to_owned());
        let ty = ty.as_str();
        let text = &mut self.totals.subagents;
        let item = text.types.entry(ty, SubagentTally::default);
        text.tally.count += 1.0;
        item.tally.count += 1.0;
        if let Some(ms) = duration {
            text.tally.ms += ms;
            item.tally.ms += ms;
        }
    }

    fn prompt(&mut self, rec: &Claude) {
        let interrupted = self.turn_start.is_some();
        if interrupted {
            self.totals.interrupted += 1.0;
        }
        if let Some(stop) = self.last_stop {
            let gap = rec.at - stop;
            if gap <= AWAY_AFTER_MS {
                self.totals.idle_ms += gap;
            } else {
                self.totals.away_ms += gap;
            }
        }
        self.before = self.last_stop.map(|stop| {
            let gap = rec.at - stop;
            WaitSpan {
                kind: if gap <= AWAY_AFTER_MS {
                    WaitKind::Idle
                } else {
                    WaitKind::Away
                },
                start: stop,
                end: rec.at,
                tool: None,
            }
        });
        if rec.session.is_some() {
            self.session = rec.session.as_deref().map(str::to_owned);
        }
        self.totals
            .human
            .add_prompt(rec.chars, rec.auto == Some(true));
        self.turn_start = Some(rec.at);
        self.last_stop = None;
        self.notified_at = None;
        self.cur = TurnAcc::default();
        self.interrupted_before = interrupted;
        self.open.clear();
    }

    fn tool_result(&mut self, rec: &'a Claude) {
        let Some(id) = truthy(rec.id.as_ref()) else {
            return;
        };
        let Some(started) = self.open.remove(id) else {
            return;
        };
        let failed = rec.event == "PostToolUseFailure";
        self.cur.calls += 1.0;
        if failed {
            self.cur.failed += 1.0;
        }
        if let (true, Some(label)) = (started.tool == "Skill", started.label) {
            self.cur.skills.push(label);
        }
        self.cur.call_rows.push(ToolSpan {
            tool: started.tool.to_owned(),
            start: started.at,
            end: rec.at,
            failed,
            cls: started.cls.map(str::to_owned),
            label: started.label.map(str::to_owned),
            out_chars: rec.out.filter(|_| !failed),
            err_chars: rec.err.filter(|_| !failed),
            out_lines: rec.lines.filter(|_| !failed),
            fail: rec.fail.as_deref().map(str::to_owned),
        });
        if QUESTION_TOOLS.contains(&started.tool) {
            let ms = (rec.at - started.at).max(0.0);
            if self.notified_at.is_some_and(|size| size >= started.at) {
                self.totals.human.permissions_asked -= 1.0;
            }
            self.notified_at = None;
            self.totals.question_ms += ms;
            self.totals.questions += 1.0;
            if failed {
                self.totals.human.questions_declined += 1.0;
            } else {
                self.totals.human.questions_answered += 1.0;
            }
            self.cur.question_ms += ms;
            self.cur.waits.push(WaitSpan {
                kind: WaitKind::Question,
                start: started.at,
                end: rec.at,
                tool: Some(started.tool.to_owned()),
            });
            self.totals
                .tools
                .entry(started.tool, Tally::default)
                .bump(0.0);
            return;
        }
        let raised = self.notified_at.filter(|size| *size >= started.at);
        let wait = raised.map_or(0.0, |size| rec.at - size);
        if raised.is_some() {
            self.totals.permissions += 1.0;
            if failed {
                self.totals.human.permissions_declined += 1.0;
            } else {
                self.totals.human.permissions_answered += 1.0;
            }
            self.totals.permission_ms += wait;
            self.cur.permission_ms += wait;
            self.cur.waits.push(WaitSpan {
                kind: WaitKind::Permission,
                start: raised.unwrap_or(started.at),
                end: rec.at,
                tool: Some(started.tool.to_owned()),
            });
        }
        self.notified_at = None;
        let ms = (rec.at - started.at - wait).max(0.0);
        let span = (started.at, started.at + ms);
        self.spans.push(span);
        self.cur.spans.push(span);
        self.totals
            .tools
            .entry(started.tool, Tally::default)
            .bump(ms);
        if let Some(cls) = started.cls {
            self.totals.bash.entry(cls, Tally::default).bump(ms);
            let grew = self.added.get(id).copied();
            let key = started
                .label
                .map_or_else(|| format!("({cls})"), str::to_owned);
            let ch = self.totals.commands.entry(&key, CommandTally::default);
            ch.tally.bump(ms);
            ch.cls.clear();
            ch.cls.push_str(cls);
            let gave_up = failed && call_gave_up(started.label, rec.fail.as_deref());
            ch.failed += f64::from(u8::from(failed && !gave_up));
            ch.gave_up += f64::from(u8::from(gave_up));
            ch.max_ms = ch.max_ms.max(ms);
            ch.ctx += grew.unwrap_or(0.0);
            ch.ctx_n += f64::from(u8::from(grew.is_some()));
        }
        if let (true, Some(label)) = (started.tool == "Skill", started.label) {
            self.totals.skills.entry(label, Tally::default).bump(ms);
        }
    }

    fn stop(&mut self, rec: &Claude) {
        if let Some(start) = self.turn_start {
            let duration = rec.at - start;
            self.totals.turns += 1.0;
            self.totals.turn_ms += duration;
            self.last_stop = Some(rec.at);
            if let Some(size) = self.since_compact.as_mut() {
                *size += 1.0;
            }
            self.totals.tool_calls += self.cur.calls;
            self.totals.max_calls_per_turn = self.totals.max_calls_per_turn.max(self.cur.calls);
            self.totals.tool_failures += self.cur.failed;
            let skills = distinct(&self.cur.skills);
            let tool_ms = union_ms(&self.cur.spans);
            let cur = std::mem::take(&mut self.cur);
            let session = rec
                .session
                .as_deref()
                .map(str::to_owned)
                .or_else(|| self.session.clone());
            self.rows.push(TurnRow {
                index: f64::from(
                    u32::try_from(self.rows.len().saturating_add(1)).unwrap_or(u32::MAX),
                ),
                session,
                start,
                end: rec.at,
                tool_ms,
                permission_ms: cur.permission_ms,
                question_ms: cur.question_ms,
                working_ms: (duration - tool_ms - cur.permission_ms - cur.question_ms).max(0.0),
                calls: cur.call_rows,
                waits: cur.waits,
                before: self.before.take(),
                interrupted_before: self.interrupted_before,
                usage: None,
                cost_usd: None,
            });
            self.turns.push(Turn {
                end: rec.at,
                has_usage: false,
                skills,
            });
        }
        self.before = None;
        self.turn_start = None;
        self.notified_at = None;
        self.open.clear();
    }

    /// A session starting or ending closes whatever turn was open.
    fn session_boundary(&mut self, rec: &Claude) {
        if rec.event == "SessionStart" {
            self.totals.sessions += 1.0;
            if matches!(rec.source.as_deref(), Some("startup" | "clear")) {
                self.since_compact = None;
            }
        }
        self.turn_start = None;
        self.last_stop = None;
        self.notified_at = None;
        self.before = None;
        if rec.session.is_some() {
            self.session = rec.session.as_deref().map(str::to_owned);
        }
        self.open.clear();
    }

    /// A tool call opening inside a turn, and a question put to the user.
    fn pre_tool_use(&mut self, rec: &'a Claude) {
        if self.turn_start.is_none() {
            return;
        }
        if let Some(id) = truthy(rec.id.as_ref()) {
            self.open.insert(
                id,
                OpenCall {
                    at: rec.at,
                    tool: rec.tool.as_deref().unwrap_or("?"),
                    cls: truthy(rec.cls.as_ref()),
                    label: truthy(rec.label.as_ref()),
                },
            );
        }
        if rec
            .tool
            .as_deref()
            .is_some_and(|item| QUESTION_TOOLS.contains(&item))
        {
            self.totals.human.questions_asked += 1.0;
        }
    }

    /// The first blocking notification of a turn counts as a permission asked.
    fn notification(&mut self, rec: &Claude) {
        let blocking = rec
            .ntype
            .as_deref()
            .is_none_or(|size| BLOCKING_NOTICES.contains(&size));
        if self.turn_start.is_some() && self.notified_at.is_none() && blocking {
            self.notified_at = Some(rec.at);
            self.totals.human.permissions_asked += 1.0;
        }
    }

    fn claude(&mut self, rec: &'a Claude) {
        match rec.event.as_str() {
            "PreCompact" => self.pre_compact(rec),
            "SubagentStart" => {
                if let Some(agent) = truthy(rec.agent.as_ref()) {
                    self.started
                        .insert(agent, (rec.at, truthy(rec.atype.as_ref())));
                }
            }
            "SubagentStop" => self.subagent_stop(rec),
            "SessionStart" | "SessionEnd" => self.session_boundary(rec),
            "UserPromptSubmit" => self.prompt(rec),
            "PreToolUse" => self.pre_tool_use(rec),
            "Notification" => self.notification(rec),
            "PostToolUse" | "PostToolUseFailure" => self.tool_result(rec),
            "Stop" => self.stop(rec),
            _ => {}
        }
    }
}

/// The names once each, in the order they first appear.
fn distinct<'a>(names: &[&'a str]) -> Vec<&'a str> {
    let mut out: Vec<&'a str> = Vec::new();

    for name in names {
        if !out.contains(name) {
            out.push(name);
        }
    }

    out
}

/// The summary of `records`, which need not be sorted.
#[must_use]
pub(crate) fn fold(records: &[&Record], prices: Option<&Prices>) -> Summary {
    fold_rows(records, prices).summary
}

/// The summary and the turn, compaction and subagent rows.
#[must_use]
pub(crate) fn fold_rows(records: &[&Record], prices: Option<&Prices>) -> Folded {
    let mut file = Folder {
        measured: measured_agents(records),
        ..Folder::default()
    };
    for rec in records {
        let Record::Context(ch) = rec else { continue };

        for call in &ch.calls {
            if let Some(added) = call.added {
                file.added.insert(&call.id, added);
            }
        }
    }
    let mut sorted: Vec<&Record> = records.to_vec();
    sorted.sort_by(|first, second| first.at().total_cmp(&second.at()));
    let turns = Turns::of(records.iter().copied());

    for rec in sorted {
        match rec {
            Record::Check(ch) => file.check(ch, &turns),
            Record::Subagent(rec) => {
                file.subagent(rec, prices);
            }
            Record::Usage(user) => file.usage(user.at, &user.usage, prices),
            Record::Claude(ch) => file.claude(ch),
            Record::Context(_)
            | Record::CheckReuse(_)
            | Record::Review(_)
            | Record::ReviewOutcome(_)
            | Record::Stage(_)
            | Record::Removed(_)
            | Record::Tasks(_)
            | Record::Turn(_)
            | Record::Reclaim(_)
            | Record::Denial(_)
            | Record::Audit(_)
            | Record::Request(_)
            | Record::Hook(_)
            | Record::Job(_)
            | Record::EngineError(_)
            | Record::UsageSample(_)
            | Record::MachineSample(_)
            | Record::Spawns(_)
            | Record::LimitSample(_) => {}
        }
    }
    let mut text = file.totals;
    text.tool_ms = union_ms(&file.spans);
    text.blocked_ms = text.permission_ms + text.question_ms;
    text.user_ms = text.idle_ms;
    text.model_ms = (text.turn_ms - text.tool_ms - text.blocked_ms).max(0.0);
    Folded {
        summary: text,
        turns: file.rows,
        compactions: file.compactions,
        subagents: file.subs,
    }
}
