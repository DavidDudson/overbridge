//! The fold behind `foldHistory`: one pass over a workspace's sorted records, keeping the open turn, calls and subagents.

use std::collections::HashMap;

use crate::prices::{Prices, usage_cost};
use crate::record::{Check, Claude, Record, Usage};

use super::{
    AWAY_AFTER_MS, BLOCKING_NOTICES, CheckTally, CommandTally, CompactionRow, Folded,
    QUESTION_TOOLS, SkillCost, SubagentRow, SubagentTally, Summary, Tally, ToolSpan, TurnRow,
    WaitKind, WaitSpan, add_check, add_tokens, check_failed, context_of,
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

/// A non-empty string, as a JavaScript truthiness test sees it.
fn truthy(text: Option<&String>) -> Option<&str> {
    text.map(String::as_str).filter(|text| !text.is_empty())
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
    fn check(&mut self, rec: &Check) {
        let item = self.totals.checks.entry(&rec.cls, CheckTally::default);
        item.tally.bump(rec.run_ms);
        item.failed += f64::from(u8::from(check_failed(rec)));
        item.queued_ms += rec.queued_ms;
        add_check(&mut self.totals.groups, rec);
    }

    /// `addSubagentRow` unless the agent has one; its index.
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
        self.sub_at.insert(agent, self.subs.len() - 1);
        self.subs.len() - 1
    }

    fn subagent(
        &mut self,
        agent: &'a str,
        atype: Option<&'a str>,
        usage: &Usage,
        prices: Option<&Prices>,
        end: f64,
    ) {
        let at = self.sub_row(agent, atype, end);
        let cost = usage_cost(usage, prices);
        if let Some(row) = self.subs.get_mut(at) {
            row.usage = Some(usage.clone());
            if cost.is_some() {
                row.cost_usd = cost;
            }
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
                if cost.is_some() {
                    row.cost_usd = cost;
                }
            }
            let size = f64::from(u32::try_from(last.skills.len()).unwrap_or(u32::MAX));
            for name in &last.skills {
                let key_x = self.totals.skill_tokens.entry(name, SkillCost::default);
                key_x.turns += 1.0;
                key_x.tokens += (context_of(&user.tokens) + user.tokens.output) / size;
                key_x.output += user.tokens.output / size;
                if let Some(cost) = cost {
                    key_x.usd += cost / size;
                    key_x.priced += 1.0;
                }
            }
        }
        for note in user.compactions.iter().flatten() {
            let found = self.compactions.get(self.measured_from..).and_then(|rest| {
                rest.iter()
                    .position(|ch| ch.before.is_none() && ch.after.is_none())
            });
            if let Some(pos) = found {
                let idx = self.measured_from + pos;
                self.measured_from = idx + 1;
                if let Some(row) = self.compactions.get_mut(idx) {
                    row.before = note.before.or(row.before);
                    row.after = note.after.or(row.after);
                    if row.trigger.is_none() {
                        row.trigger = note.trigger.clone().filter(|item| !item.is_empty());
                    }
                }
            }
            if let (Some(before), Some(after)) = (note.before, note.after) {
                self.totals.compaction.before_sum += before;
                self.totals.compaction.after_sum += after;
                self.totals.compaction.measured += 1.0;
            }
        }
        if has_calls {
            let item = &mut self.totals.tokens;
            add_tokens(&mut item.totals, &user.tokens);
            item.turns += 1.0;
            item.context_sum += user.last_context;
            item.peak_context = item.peak_context.max(user.peak_context);
            item.sidechain_calls += user.sidechain_calls;
            for (meta, size) in user.models.iter() {
                *item.models.entry(meta, Default::default) += *size;
            }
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
            self.session.clone_from(&rec.session);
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
            fail: rec.fail.clone(),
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
            ch.failed += f64::from(u8::from(failed));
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
            let mut skills: Vec<&'a str> = Vec::new();
            for name in &self.cur.skills {
                if !skills.contains(name) {
                    skills.push(name);
                }
            }
            let tool_ms = union_ms(&self.cur.spans);
            let cur = std::mem::take(&mut self.cur);
            let session = rec.session.clone().or_else(|| self.session.clone());
            self.rows.push(TurnRow {
                index: f64::from(u32::try_from(self.rows.len() + 1).unwrap_or(u32::MAX)),
                session,
                start,
                end: rec.at,
                duration_ms: duration,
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
            "SessionStart" | "SessionEnd" => {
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
                    self.session.clone_from(&rec.session);
                }
                self.open.clear();
            }
            "UserPromptSubmit" => self.prompt(rec),
            "PreToolUse" => {
                if self.turn_start.is_some() {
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
            }
            "Notification" => {
                let blocking = rec
                    .ntype
                    .as_deref()
                    .is_none_or(|size| BLOCKING_NOTICES.contains(&size));
                if self.turn_start.is_some() && self.notified_at.is_none() && blocking {
                    self.notified_at = Some(rec.at);
                    self.totals.human.permissions_asked += 1.0;
                }
            }
            "PostToolUse" | "PostToolUseFailure" => self.tool_result(rec),
            "Stop" => self.stop(rec),
            _ => {}
        }
    }
}

/// `summarize(records, undefined, prices)`: the records need not be sorted.
#[must_use]
pub(crate) fn fold(records: &[&Record], prices: Option<&Prices>) -> Summary {
    fold_rows(records, prices).summary
}

/// `foldHistory(records, undefined, prices)`: the summary and the turn, compaction and subagent rows.
#[must_use]
pub(crate) fn fold_rows(records: &[&Record], prices: Option<&Prices>) -> Folded {
    let mut file = Folder::default();
    for rec in records {
        if let Record::Context(ch) = rec {
            for call in &ch.calls {
                if let Some(added) = call.added {
                    file.added.insert(&call.id, added);
                }
            }
        }
    }
    let mut sorted: Vec<&Record> = records.to_vec();
    sorted.sort_by(|first, second| first.at().total_cmp(&second.at()));
    for rec in sorted {
        match rec {
            Record::Check(ch) => file.check(ch),
            Record::Subagent(rec) => {
                file.subagent(&rec.agent, rec.atype.as_deref(), &rec.usage, prices, rec.at);
            }
            Record::Usage(user) => file.usage(user.at, &user.usage, prices),
            Record::Claude(ch) => file.claude(ch),
            Record::Context(_)
            | Record::Review(_)
            | Record::ReviewOutcome(_)
            | Record::Stage(_)
            | Record::Reclaim(_)
            | Record::Denial(_)
            | Record::Audit(_)
            | Record::Request(_)
            | Record::Hook(_)
            | Record::Job(_)
            | Record::EngineError(_)
            | Record::UsageSample(_)
            | Record::MachineSample(_)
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
