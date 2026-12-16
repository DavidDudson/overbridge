//! The per-workspace summary: `foldHistory`, `mergeSummaries` and the tallies they keep (`src/history.ts`, `src/usage.ts`).
//!
//! Counters are `f64` as in JavaScript, so sums round the same way. A keyed tally keeps its keys in insertion order, as a JS object does.

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::human::HumanStats;
use crate::num::num;
use crate::prices::{CostTotals, Prices, usage_cost};
use crate::record::{Check, Claude, Record, Tokens, Usage};

/// A gap between turns longer than this counts as away, not waiting.
const AWAY_AFTER_MS: f64 = 30.0 * 60_000.0;

/// Notification types that ask the user for something.
const BLOCKING_NOTICES: [&str; 2] = ["permission_prompt", "elicitation_dialog"];

/// The tools that put a question or a plan to the user and wait.
const QUESTION_TOOLS: [&str; 2] = ["AskUserQuestion", "ExitPlanMode"];

/// An object keyed by name, in the order the keys were first inserted.
#[derive(Debug, Clone)]
pub struct Keyed<T>(Vec<(String, T)>);

impl<T> Default for Keyed<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Keyed<T> {
    /// The entries in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &T)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// The value of `key`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&T> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// The value of `key`, made by `make` and appended when absent.
    #[expect(
        clippy::indexing_slicing,
        reason = "the index comes from position() or from the length after a push"
    )]
    pub fn entry(&mut self, key: &str, make: impl FnOnce() -> T) -> &mut T {
        let at = self
            .0
            .iter()
            .position(|(k, _)| k == key)
            .unwrap_or_else(|| {
                self.0.push((key.to_owned(), make()));
                self.0.len() - 1
            });
        &mut self.0[at].1
    }

    /// As a JSON object.
    pub fn to_json(&self, one: impl Fn(&T) -> Value) -> Value {
        Value::Object(self.0.iter().map(|(k, v)| (k.clone(), one(v))).collect())
    }
}

/// `addTally`: add `t` under `key`, a copy when new, else joined into the one there.
fn add_tally<T: Clone>(into: &mut Keyed<T>, key: &str, t: &T, join: impl FnOnce(&mut T, &T)) {
    match into.0.iter_mut().find(|(k, _)| k == key) {
        Some((_, prev)) => join(prev, t),
        None => into.0.push((key.to_owned(), t.clone())),
    }
}

fn obj<const N: usize>(pairs: [(&str, Value); N]) -> Value {
    Value::Object(pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// `Tally`: how often and how long.
#[derive(Debug, Clone, Copy, Default)]
pub struct Tally {
    /// Calls.
    pub count: f64,
    /// Time in them.
    pub ms: f64,
}

impl Tally {
    fn bump(&mut self, ms: f64) {
        self.count += 1.0;
        self.ms += ms;
    }

    fn to_json(self) -> Value {
        obj([("count", num(self.count)), ("ms", num(self.ms))])
    }
}

/// Check runs of one class.
#[derive(Debug, Clone, Copy, Default)]
pub struct CheckTally {
    /// Runs and their time.
    pub tally: Tally,
    /// Runs that ended non-zero on their own.
    pub failed: f64,
    /// Time waiting in the check queue.
    pub queued_ms: f64,
}

impl CheckTally {
    fn to_json(self) -> Value {
        obj([
            ("count", num(self.tally.count)),
            ("ms", num(self.tally.ms)),
            ("failed", num(self.failed)),
            ("queuedMs", num(self.queued_ms)),
        ])
    }
}

/// `GroupTally`: check runs of one group.
#[derive(Debug, Clone, Default)]
pub struct GroupTally {
    /// Runs and their time.
    pub tally: Tally,
    /// Runs that ended non-zero on their own.
    pub failed: f64,
    /// Time waiting in the check queue.
    pub queued_ms: f64,
    /// The class of the latest run.
    pub cls: String,
    /// The slowest single run.
    pub max_ms: f64,
    /// The distinct full command lines, newest first, at most three.
    pub fulls: Vec<String>,
}

impl GroupTally {
    /// As `JSON.stringify` writes it.
    #[must_use]
    pub fn to_json(&self) -> Value {
        obj([
            ("count", num(self.tally.count)),
            ("ms", num(self.tally.ms)),
            ("failed", num(self.failed)),
            ("queuedMs", num(self.queued_ms)),
            ("cls", Value::String(self.cls.clone())),
            ("maxMs", num(self.max_ms)),
            (
                "fulls",
                Value::Array(self.fulls.iter().cloned().map(Value::String).collect()),
            ),
        ])
    }
}

/// `checkFailed`: a run that ended non-zero on its own; a killed run is not the command's failure.
#[must_use]
pub fn check_failed(r: &Check) -> bool {
    r.exit != 0.0 && r.killed != Some(true)
}

/// `addCheck`: add a check run to `groups`.
pub fn add_check(groups: &mut Keyed<GroupTally>, r: &Check) {
    let key = r.group.as_deref().unwrap_or(&r.command);
    let full = r.full.as_deref().unwrap_or(&r.command);
    let g = groups.entry(key, GroupTally::default);
    g.tally.count += 1.0;
    g.tally.ms += r.run_ms;
    g.failed += f64::from(u8::from(check_failed(r)));
    g.queued_ms += r.queued_ms;
    g.cls.clone_from(&r.cls);
    g.max_ms = g.max_ms.max(r.run_ms);
    g.fulls.retain(|f| f != full);
    g.fulls.insert(0, full.to_owned());
    g.fulls.truncate(3);
}

/// Claude Bash calls of one command label.
#[derive(Debug, Clone, Default)]
pub struct CommandTally {
    /// Calls and their time.
    pub tally: Tally,
    /// Context the calls added, summed over the `ctx_n` calls that were measured.
    pub ctx: f64,
    /// Calls whose context growth was measured.
    pub ctx_n: f64,
    /// The command class.
    pub cls: String,
    /// Calls that failed.
    pub failed: f64,
    /// The slowest single call.
    pub max_ms: f64,
}

impl CommandTally {
    /// As `JSON.stringify` writes it.
    #[must_use]
    pub fn to_json(&self) -> Value {
        obj([
            ("count", num(self.tally.count)),
            ("ms", num(self.tally.ms)),
            ("cls", Value::String(self.cls.clone())),
            ("failed", num(self.failed)),
            ("maxMs", num(self.max_ms)),
            ("ctx", num(self.ctx)),
            ("ctxN", num(self.ctx_n)),
        ])
    }
}

/// `TokenTotals`: the token counts as `JSON.stringify` writes them.
fn tokens_json(t: &Tokens) -> Map<String, Value> {
    let mut m = Map::new();
    for (key, value) in [
        ("input", t.input),
        ("output", t.output),
        ("cacheCreate", t.cache_create),
        ("cacheCreate1h", t.cache_create_1h),
        ("cacheRead", t.cache_read),
        ("thinking", t.thinking),
        ("calls", t.calls),
        ("webSearch", t.web_search),
        ("webFetch", t.web_fetch),
    ] {
        m.insert(key.to_owned(), num(value));
    }
    m
}

/// `addTokens`: add `t`'s token counts into `into`.
pub fn add_tokens(into: &mut Tokens, t: &Tokens) {
    into.input += t.input;
    into.output += t.output;
    into.cache_create += t.cache_create;
    into.cache_create_1h += t.cache_create_1h;
    into.cache_read += t.cache_read;
    into.thinking += t.thinking;
    into.calls += t.calls;
    into.web_search += t.web_search;
    into.web_fetch += t.web_fetch;
}

/// `contextOf`: every input token the model read for a call.
#[must_use]
pub fn context_of(t: &Tokens) -> f64 {
    t.input + t.cache_create + t.cache_read
}

/// Token totals with the context sizes of the turns.
#[derive(Debug, Clone, Default)]
pub struct SummaryTokens {
    /// The totals.
    pub totals: Tokens,
    /// Turns that have a usage record.
    pub turns: f64,
    /// The largest context any turn reached.
    pub peak_context: f64,
    /// The sum of each turn's last-call context.
    pub context_sum: f64,
    /// Calls made by subagents.
    pub sidechain_calls: f64,
    /// API calls by model.
    pub models: Keyed<f64>,
}

impl SummaryTokens {
    fn to_json(&self) -> Value {
        let mut m = tokens_json(&self.totals);
        m.insert("turns".to_owned(), num(self.turns));
        m.insert("peakContext".to_owned(), num(self.peak_context));
        m.insert("contextSum".to_owned(), num(self.context_sum));
        m.insert("sidechainCalls".to_owned(), num(self.sidechain_calls));
        m.insert("models".to_owned(), self.models.to_json(|n| num(*n)));
        Value::Object(m)
    }

    fn merge(&mut self, t: &Self) {
        add_tokens(&mut self.totals, &t.totals);
        self.turns += t.turns;
        self.context_sum += t.context_sum;
        self.sidechain_calls += t.sidechain_calls;
        self.peak_context = self.peak_context.max(t.peak_context);
        for (m, n) in t.models.iter() {
            *self.models.entry(m, Default::default) += *n;
        }
    }
}

/// Compactions of Claude's context.
#[derive(Debug, Clone, Copy, Default)]
pub struct CompactionStats {
    /// Compactions.
    pub count: f64,
    /// Of them, automatic.
    pub auto: f64,
    /// Of them, manual.
    pub manual: f64,
    /// Context tokens before, summed over the measured ones.
    pub before_sum: f64,
    /// Context tokens after, summed over the measured ones.
    pub after_sum: f64,
    /// Compactions with both sizes.
    pub measured: f64,
    /// Finished turns between compactions, summed over `gaps`.
    pub gap_turns: f64,
    /// Gaps counted.
    pub gaps: f64,
}

impl CompactionStats {
    fn to_json(self) -> Value {
        obj([
            ("count", num(self.count)),
            ("auto", num(self.auto)),
            ("manual", num(self.manual)),
            ("beforeSum", num(self.before_sum)),
            ("afterSum", num(self.after_sum)),
            ("measured", num(self.measured)),
            ("gapTurns", num(self.gap_turns)),
            ("gaps", num(self.gaps)),
        ])
    }

    fn merge(&mut self, c: &Self) {
        self.count += c.count;
        self.auto += c.auto;
        self.manual += c.manual;
        self.before_sum += c.before_sum;
        self.after_sum += c.after_sum;
        self.measured += c.measured;
        self.gap_turns += c.gap_turns;
        self.gaps += c.gaps;
    }
}

/// Subagents of one type.
#[derive(Debug, Clone, Copy, Default)]
pub struct SubagentTally {
    /// Runs and their time.
    pub tally: Tally,
    /// Input (with cache) plus output tokens of the runs that kept their transcript.
    pub tokens: f64,
    /// Cost of the priced runs.
    pub usd: f64,
    /// Runs priced.
    pub priced: f64,
}

impl SubagentTally {
    fn to_json(self) -> Value {
        obj([
            ("count", num(self.tally.count)),
            ("ms", num(self.tally.ms)),
            ("tokens", num(self.tokens)),
            ("usd", num(self.usd)),
            ("priced", num(self.priced)),
        ])
    }
}

/// The fan-out: subagent runs, their time, tokens and cost.
#[derive(Debug, Clone, Default)]
pub struct SubagentStats {
    /// Runs and their time.
    pub tally: Tally,
    /// Runs whose transcript was read for tokens.
    pub measured: f64,
    /// Their tokens.
    pub tokens: Tokens,
    /// Their cost.
    pub cost: CostTotals,
    /// By agent type.
    pub types: Keyed<SubagentTally>,
}

impl SubagentStats {
    fn to_json(&self) -> Value {
        obj([
            ("count", num(self.tally.count)),
            ("ms", num(self.tally.ms)),
            ("measured", num(self.measured)),
            ("tokens", Value::Object(tokens_json(&self.tokens))),
            ("cost", self.cost.to_json()),
            ("types", self.types.to_json(|t| t.to_json())),
        ])
    }

    fn merge(&mut self, s: &Self) {
        self.tally.count += s.tally.count;
        self.tally.ms += s.tally.ms;
        self.measured += s.measured;
        add_tokens(&mut self.tokens, &s.tokens);
        self.cost.merge(&s.cost);
        for (k, t) in s.types.iter() {
            add_tally(&mut self.types, k, t, |a, b| {
                a.tally.count += b.tally.count;
                a.tally.ms += b.tally.ms;
                a.tokens += b.tokens;
                a.usd += b.usd;
                a.priced += b.priced;
            });
        }
    }
}

/// What the turns that invoked a skill spent.
#[derive(Debug, Clone, Copy, Default)]
pub struct SkillCost {
    /// Turns.
    pub turns: f64,
    /// Input (with cache) plus output tokens.
    pub tokens: f64,
    /// Output tokens.
    pub output: f64,
    /// Cost of the priced turns.
    pub usd: f64,
    /// Turns priced.
    pub priced: f64,
}

impl SkillCost {
    fn to_json(self) -> Value {
        obj([
            ("turns", num(self.turns)),
            ("tokens", num(self.tokens)),
            ("output", num(self.output)),
            ("usd", num(self.usd)),
            ("priced", num(self.priced)),
        ])
    }
}

/// A workspace's folded history (`Summary`).
#[derive(Debug, Clone, Default)]
pub struct Summary {
    /// `SessionStart` events.
    pub sessions: f64,
    /// Finished turns.
    pub turns: f64,
    /// Prompt to stop, summed.
    pub turn_ms: f64,
    /// Turn time not spent in a tool or blocked on the user.
    pub model_ms: f64,
    /// Tool time, apart from the time blocked on the user.
    pub tool_ms: f64,
    /// Blocked on a permission or elicitation prompt.
    pub permission_ms: f64,
    /// Such prompts raised.
    pub permissions: f64,
    /// Blocked on a question or plan approval.
    pub question_ms: f64,
    /// Questions asked.
    pub questions: f64,
    /// How often a person got involved.
    pub human: HumanStats,
    /// `permission_ms + question_ms`.
    pub blocked_ms: f64,
    /// Stop to the next prompt, when the gap is short.
    pub idle_ms: f64,
    /// The same as `idle_ms`, under its first name.
    pub user_ms: f64,
    /// Gaps between turns longer than the away limit.
    pub away_ms: f64,
    /// Tool calls in finished turns.
    pub tool_calls: f64,
    /// The most tool calls in one turn.
    pub max_calls_per_turn: f64,
    /// Tool calls that failed or were denied.
    pub tool_failures: f64,
    /// Turns cut short.
    pub interrupted: f64,
    /// By tool.
    pub tools: Keyed<Tally>,
    /// Bash tool time by command class.
    pub bash: Keyed<Tally>,
    /// Bash tool time by command label.
    pub commands: Keyed<CommandTally>,
    /// Skill invocations by name.
    pub skills: Keyed<Tally>,
    /// Check runs by class.
    pub checks: Keyed<CheckTally>,
    /// Check runs by group.
    pub groups: Keyed<GroupTally>,
    /// Token totals.
    pub tokens: SummaryTokens,
    /// Cost of the turns' tokens.
    pub cost: CostTotals,
    /// Compactions.
    pub compaction: CompactionStats,
    /// Subagents.
    pub subagents: SubagentStats,
    /// Tokens and cost by skill name.
    pub skill_tokens: Keyed<SkillCost>,
}

impl Summary {
    /// The summary as `JSON.stringify` writes it.
    #[must_use]
    pub fn to_json(&self) -> Value {
        obj([
            ("sessions", num(self.sessions)),
            ("turns", num(self.turns)),
            ("turnMs", num(self.turn_ms)),
            ("modelMs", num(self.model_ms)),
            ("toolMs", num(self.tool_ms)),
            ("permissionMs", num(self.permission_ms)),
            ("permissions", num(self.permissions)),
            ("questionMs", num(self.question_ms)),
            ("questions", num(self.questions)),
            ("human", self.human.to_json()),
            ("blockedMs", num(self.blocked_ms)),
            ("idleMs", num(self.idle_ms)),
            ("userMs", num(self.user_ms)),
            ("awayMs", num(self.away_ms)),
            ("toolCalls", num(self.tool_calls)),
            ("maxCallsPerTurn", num(self.max_calls_per_turn)),
            ("toolFailures", num(self.tool_failures)),
            ("interrupted", num(self.interrupted)),
            ("tools", self.tools.to_json(|t| t.to_json())),
            ("bash", self.bash.to_json(|t| t.to_json())),
            ("commands", self.commands.to_json(CommandTally::to_json)),
            ("skills", self.skills.to_json(|t| t.to_json())),
            ("checks", self.checks.to_json(|t| t.to_json())),
            ("groups", self.groups.to_json(GroupTally::to_json)),
            ("tokens", self.tokens.to_json()),
            ("cost", self.cost.to_json()),
            ("compaction", self.compaction.to_json()),
            ("subagents", self.subagents.to_json()),
            ("skillTokens", self.skill_tokens.to_json(|t| t.to_json())),
        ])
    }
}

/// What a wait was for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitKind {
    Permission,
    Question,
    Idle,
    Away,
}

/// A stretch spent waiting on the user.
#[derive(Debug, Clone)]
pub struct WaitSpan {
    pub kind: WaitKind,
    pub start: f64,
    pub end: f64,
    pub tool: Option<String>,
}

/// One tool call: `ToolSpan`.
#[derive(Debug, Clone)]
pub struct ToolSpan {
    pub tool: String,
    pub start: f64,
    pub end: f64,
    pub failed: bool,
    pub cls: Option<String>,
    pub label: Option<String>,
    pub out_chars: Option<f64>,
    pub err_chars: Option<f64>,
    pub out_lines: Option<f64>,
    pub fail: Option<String>,
}

/// One finished turn: prompt to stop (`TurnRow`).
#[derive(Debug, Clone)]
pub struct TurnRow {
    pub index: f64,
    pub session: Option<String>,
    pub start: f64,
    pub end: f64,
    pub duration_ms: f64,
    pub tool_ms: f64,
    pub permission_ms: f64,
    pub question_ms: f64,
    pub working_ms: f64,
    pub calls: Vec<ToolSpan>,
    pub waits: Vec<WaitSpan>,
    pub before: Option<WaitSpan>,
    pub interrupted_before: bool,
    pub usage: Option<Usage>,
    pub cost_usd: Option<f64>,
}

/// One compaction (`CompactionRow`).
#[derive(Debug, Clone)]
pub struct CompactionRow {
    pub at: f64,
    pub session: Option<String>,
    pub trigger: Option<String>,
    pub before: Option<f64>,
    pub after: Option<f64>,
    pub turns_since_previous: Option<f64>,
}

/// One subagent run (`SubagentRow`).
#[derive(Debug, Clone)]
pub struct SubagentRow {
    pub agent: String,
    pub ty: Option<String>,
    pub start: Option<f64>,
    pub end: f64,
    pub duration_ms: Option<f64>,
    pub usage: Option<Usage>,
    pub cost_usd: Option<f64>,
}

/// A workspace's records, folded (`Folded`).
#[derive(Debug, Clone, Default)]
pub struct Folded {
    pub summary: Summary,
    pub turns: Vec<TurnRow>,
    pub compactions: Vec<CompactionRow>,
    pub subagents: Vec<SubagentRow>,
}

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
fn truthy(s: Option<&String>) -> Option<&str> {
    s.map(String::as_str).filter(|s| !s.is_empty())
}

/// Total length covered by `spans`, counting overlapping time once.
fn union_ms(spans: &[(f64, f64)]) -> f64 {
    let mut sorted = spans.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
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
struct Folder<'a> {
    s: Summary,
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
    fn check(&mut self, r: &Check) {
        let t = self.s.checks.entry(&r.cls, CheckTally::default);
        t.tally.bump(r.run_ms);
        t.failed += f64::from(u8::from(check_failed(r)));
        t.queued_ms += r.queued_ms;
        add_check(&mut self.s.groups, r);
    }

    /// `addSubagentRow` unless the agent has one; its index.
    fn sub_row(&mut self, agent: &'a str, ty: Option<&'a str>, end: f64) -> usize {
        if let Some(at) = self.sub_at.get(agent) {
            return *at;
        }
        self.subs.push(SubagentRow {
            agent: agent.to_owned(),
            ty: ty.filter(|t| !t.is_empty()).map(str::to_owned),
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
        let s = &mut self.s.subagents;
        let t = s.types.entry(ty, SubagentTally::default);
        s.measured += 1.0;
        add_tokens(&mut s.tokens, &usage.tokens);
        s.cost.add(cost);
        t.tokens += context_of(&usage.tokens) + usage.tokens.output;
        if let Some(cost) = cost {
            t.usd += cost;
            t.priced += 1.0;
        }
    }

    fn usage(&mut self, at: f64, u: &Usage, prices: Option<&Prices>) {
        let cost = usage_cost(u, prices);
        let has_calls = u.tokens.calls > 0.0;
        if has_calls {
            self.s.cost.add(cost);
        }
        let finished = self
            .turns
            .last_mut()
            .filter(|l| has_calls && !l.has_usage && at >= l.end);
        if let Some(last) = finished {
            last.has_usage = true;
            if let Some(row) = self.rows.last_mut() {
                row.usage = Some(u.clone());
                if cost.is_some() {
                    row.cost_usd = cost;
                }
            }
            let n = f64::from(u32::try_from(last.skills.len()).unwrap_or(u32::MAX));
            for name in &last.skills {
                let k = self.s.skill_tokens.entry(name, SkillCost::default);
                k.turns += 1.0;
                k.tokens += (context_of(&u.tokens) + u.tokens.output) / n;
                k.output += u.tokens.output / n;
                if let Some(cost) = cost {
                    k.usd += cost / n;
                    k.priced += 1.0;
                }
            }
        }
        for note in u.compactions.iter().flatten() {
            let found = self.compactions.get(self.measured_from..).and_then(|rest| {
                rest.iter()
                    .position(|c| c.before.is_none() && c.after.is_none())
            });
            if let Some(i) = found {
                let idx = self.measured_from + i;
                self.measured_from = idx + 1;
                if let Some(row) = self.compactions.get_mut(idx) {
                    row.before = note.before.or(row.before);
                    row.after = note.after.or(row.after);
                    if row.trigger.is_none() {
                        row.trigger = note.trigger.clone().filter(|t| !t.is_empty());
                    }
                }
            }
            if let (Some(before), Some(after)) = (note.before, note.after) {
                self.s.compaction.before_sum += before;
                self.s.compaction.after_sum += after;
                self.s.compaction.measured += 1.0;
            }
        }
        if has_calls {
            let t = &mut self.s.tokens;
            add_tokens(&mut t.totals, &u.tokens);
            t.turns += 1.0;
            t.context_sum += u.last_context;
            t.peak_context = t.peak_context.max(u.peak_context);
            t.sidechain_calls += u.sidechain_calls;
            for (m, n) in u.models.iter() {
                *t.models.entry(m, Default::default) += *n;
            }
        }
    }

    fn pre_compact(&mut self, r: &Claude) {
        if let Some(gap) = self.since_compact {
            self.s.compaction.gap_turns += gap;
            self.s.compaction.gaps += 1.0;
        }
        let c = &mut self.s.compaction;
        c.count += 1.0;
        match r.trigger.as_deref() {
            Some("auto") => c.auto += 1.0,
            Some("manual") => c.manual += 1.0,
            _ => {}
        }
        self.compactions.push(CompactionRow {
            at: r.at,
            session: self.session.clone(),
            trigger: truthy(r.trigger.as_ref()).map(str::to_owned),
            before: None,
            after: None,
            turns_since_previous: self.since_compact,
        });
        self.since_compact = Some(0.0);
    }

    fn subagent_stop(&mut self, r: &'a Claude) {
        let Some(agent) = truthy(r.agent.as_ref()) else {
            return;
        };
        let begun = self.started.remove(agent);
        let type0 = r.atype.as_deref().or_else(|| begun.and_then(|b| b.1));
        let at = self.sub_row(agent, type0, r.at);
        let Some(row) = self.subs.get_mut(at) else {
            return;
        };
        if row.ty.is_none() {
            row.ty = type0.filter(|t| !t.is_empty()).map(str::to_owned);
        }
        if let Some((start, _)) = begun {
            row.start = Some(start);
            row.duration_ms = Some((r.at - start).max(0.0));
        }
        let duration = row.duration_ms;
        let ty = row.ty.clone().unwrap_or_else(|| "unknown".to_owned());
        let ty = ty.as_str();
        let s = &mut self.s.subagents;
        let t = s.types.entry(ty, SubagentTally::default);
        s.tally.count += 1.0;
        t.tally.count += 1.0;
        if let Some(ms) = duration {
            s.tally.ms += ms;
            t.tally.ms += ms;
        }
    }

    fn prompt(&mut self, r: &Claude) {
        let interrupted = self.turn_start.is_some();
        if interrupted {
            self.s.interrupted += 1.0;
        }
        if let Some(stop) = self.last_stop {
            let gap = r.at - stop;
            if gap <= AWAY_AFTER_MS {
                self.s.idle_ms += gap;
            } else {
                self.s.away_ms += gap;
            }
        }
        self.before = self.last_stop.map(|stop| {
            let gap = r.at - stop;
            WaitSpan {
                kind: if gap <= AWAY_AFTER_MS {
                    WaitKind::Idle
                } else {
                    WaitKind::Away
                },
                start: stop,
                end: r.at,
                tool: None,
            }
        });
        if r.session.is_some() {
            self.session.clone_from(&r.session);
        }
        self.s.human.add_prompt(r.chars, r.auto == Some(true));
        self.turn_start = Some(r.at);
        self.last_stop = None;
        self.notified_at = None;
        self.cur = TurnAcc::default();
        self.interrupted_before = interrupted;
        self.open.clear();
    }

    fn tool_result(&mut self, r: &'a Claude) {
        let Some(id) = truthy(r.id.as_ref()) else {
            return;
        };
        let Some(started) = self.open.remove(id) else {
            return;
        };
        let failed = r.event == "PostToolUseFailure";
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
            end: r.at,
            failed,
            cls: started.cls.map(str::to_owned),
            label: started.label.map(str::to_owned),
            out_chars: r.out.filter(|_| !failed),
            err_chars: r.err.filter(|_| !failed),
            out_lines: r.lines.filter(|_| !failed),
            fail: r.fail.clone(),
        });
        if QUESTION_TOOLS.contains(&started.tool) {
            let ms = (r.at - started.at).max(0.0);
            if self.notified_at.is_some_and(|n| n >= started.at) {
                self.s.human.permissions_asked -= 1.0;
            }
            self.notified_at = None;
            self.s.question_ms += ms;
            self.s.questions += 1.0;
            if failed {
                self.s.human.questions_declined += 1.0;
            } else {
                self.s.human.questions_answered += 1.0;
            }
            self.cur.question_ms += ms;
            self.cur.waits.push(WaitSpan {
                kind: WaitKind::Question,
                start: started.at,
                end: r.at,
                tool: Some(started.tool.to_owned()),
            });
            self.s.tools.entry(started.tool, Tally::default).bump(0.0);
            return;
        }
        let raised = self.notified_at.filter(|n| *n >= started.at);
        let wait = raised.map_or(0.0, |n| r.at - n);
        if raised.is_some() {
            self.s.permissions += 1.0;
            if failed {
                self.s.human.permissions_declined += 1.0;
            } else {
                self.s.human.permissions_answered += 1.0;
            }
            self.s.permission_ms += wait;
            self.cur.permission_ms += wait;
            self.cur.waits.push(WaitSpan {
                kind: WaitKind::Permission,
                start: raised.unwrap_or(started.at),
                end: r.at,
                tool: Some(started.tool.to_owned()),
            });
        }
        self.notified_at = None;
        let ms = (r.at - started.at - wait).max(0.0);
        let span = (started.at, started.at + ms);
        self.spans.push(span);
        self.cur.spans.push(span);
        self.s.tools.entry(started.tool, Tally::default).bump(ms);
        if let Some(cls) = started.cls {
            self.s.bash.entry(cls, Tally::default).bump(ms);
            let grew = self.added.get(id).copied();
            let key = started
                .label
                .map_or_else(|| format!("({cls})"), str::to_owned);
            let c = self.s.commands.entry(&key, CommandTally::default);
            c.tally.bump(ms);
            c.cls.clear();
            c.cls.push_str(cls);
            c.failed += f64::from(u8::from(failed));
            c.max_ms = c.max_ms.max(ms);
            c.ctx += grew.unwrap_or(0.0);
            c.ctx_n += f64::from(u8::from(grew.is_some()));
        }
        if let (true, Some(label)) = (started.tool == "Skill", started.label) {
            self.s.skills.entry(label, Tally::default).bump(ms);
        }
    }

    fn stop(&mut self, r: &Claude) {
        if let Some(start) = self.turn_start {
            let duration = r.at - start;
            self.s.turns += 1.0;
            self.s.turn_ms += duration;
            self.last_stop = Some(r.at);
            if let Some(n) = self.since_compact.as_mut() {
                *n += 1.0;
            }
            self.s.tool_calls += self.cur.calls;
            self.s.max_calls_per_turn = self.s.max_calls_per_turn.max(self.cur.calls);
            self.s.tool_failures += self.cur.failed;
            let mut skills: Vec<&'a str> = Vec::new();
            for name in &self.cur.skills {
                if !skills.contains(name) {
                    skills.push(name);
                }
            }
            let tool_ms = union_ms(&self.cur.spans);
            let cur = std::mem::take(&mut self.cur);
            let session = r.session.clone().or_else(|| self.session.clone());
            self.rows.push(TurnRow {
                index: f64::from(u32::try_from(self.rows.len() + 1).unwrap_or(u32::MAX)),
                session,
                start,
                end: r.at,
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
                end: r.at,
                has_usage: false,
                skills,
            });
        }
        self.before = None;
        self.turn_start = None;
        self.notified_at = None;
        self.open.clear();
    }

    fn claude(&mut self, r: &'a Claude) {
        match r.event.as_str() {
            "PreCompact" => self.pre_compact(r),
            "SubagentStart" => {
                if let Some(agent) = truthy(r.agent.as_ref()) {
                    self.started.insert(agent, (r.at, truthy(r.atype.as_ref())));
                }
            }
            "SubagentStop" => self.subagent_stop(r),
            "SessionStart" | "SessionEnd" => {
                if r.event == "SessionStart" {
                    self.s.sessions += 1.0;
                    if matches!(r.source.as_deref(), Some("startup" | "clear")) {
                        self.since_compact = None;
                    }
                }
                self.turn_start = None;
                self.last_stop = None;
                self.notified_at = None;
                self.before = None;
                if r.session.is_some() {
                    self.session.clone_from(&r.session);
                }
                self.open.clear();
            }
            "UserPromptSubmit" => self.prompt(r),
            "PreToolUse" => {
                if self.turn_start.is_some() {
                    if let Some(id) = truthy(r.id.as_ref()) {
                        self.open.insert(
                            id,
                            OpenCall {
                                at: r.at,
                                tool: r.tool.as_deref().unwrap_or("?"),
                                cls: truthy(r.cls.as_ref()),
                                label: truthy(r.label.as_ref()),
                            },
                        );
                    }
                    if r.tool
                        .as_deref()
                        .is_some_and(|t| QUESTION_TOOLS.contains(&t))
                    {
                        self.s.human.questions_asked += 1.0;
                    }
                }
            }
            "Notification" => {
                let blocking = r
                    .ntype
                    .as_deref()
                    .is_none_or(|n| BLOCKING_NOTICES.contains(&n));
                if self.turn_start.is_some() && self.notified_at.is_none() && blocking {
                    self.notified_at = Some(r.at);
                    self.s.human.permissions_asked += 1.0;
                }
            }
            "PostToolUse" | "PostToolUseFailure" => self.tool_result(r),
            "Stop" => self.stop(r),
            _ => {}
        }
    }
}

/// `summarize(records, undefined, prices)`: the records need not be sorted.
#[must_use]
pub fn fold(records: &[&Record], prices: Option<&Prices>) -> Summary {
    fold_rows(records, prices).summary
}

/// `foldHistory(records, undefined, prices)`: the summary and the turn, compaction and subagent rows.
#[must_use]
pub fn fold_rows(records: &[&Record], prices: Option<&Prices>) -> Folded {
    let mut f = Folder::default();
    for r in records {
        if let Record::Context(c) = r {
            for call in &c.calls {
                if let Some(added) = call.added {
                    f.added.insert(&call.id, added);
                }
            }
        }
    }
    let mut sorted: Vec<&Record> = records.to_vec();
    sorted.sort_by(|a, b| a.at().total_cmp(&b.at()));
    for r in sorted {
        match r {
            Record::Check(c) => f.check(c),
            Record::Subagent(r) => f.subagent(&r.agent, r.atype.as_deref(), &r.usage, prices, r.at),
            Record::Usage(u) => f.usage(u.at, &u.usage, prices),
            Record::Claude(c) => f.claude(c),
            _ => {}
        }
    }
    let mut s = f.s;
    s.tool_ms = union_ms(&f.spans);
    s.blocked_ms = s.permission_ms + s.question_ms;
    s.user_ms = s.idle_ms;
    s.model_ms = (s.turn_ms - s.tool_ms - s.blocked_ms).max(0.0);
    Folded {
        summary: s,
        turns: f.rows,
        compactions: f.compactions,
        subagents: f.subs,
    }
}

/// `mergeSummaries`: every workspace's summary added up. Tool time adds across workspaces, which run side by side.
#[must_use]
pub fn merge(list: &[&Summary]) -> Summary {
    let mut out = Summary::default();
    for s in list {
        out.sessions += s.sessions;
        out.turns += s.turns;
        out.turn_ms += s.turn_ms;
        out.model_ms += s.model_ms;
        out.tool_ms += s.tool_ms;
        out.permission_ms += s.permission_ms;
        out.permissions += s.permissions;
        out.question_ms += s.question_ms;
        out.questions += s.questions;
        out.human.add(&s.human);
        out.blocked_ms += s.blocked_ms;
        out.idle_ms += s.idle_ms;
        out.user_ms += s.user_ms;
        out.away_ms += s.away_ms;
        out.tool_calls += s.tool_calls;
        out.max_calls_per_turn = out.max_calls_per_turn.max(s.max_calls_per_turn);
        out.tool_failures += s.tool_failures;
        out.interrupted += s.interrupted;
        out.tokens.merge(&s.tokens);
        out.cost.merge(&s.cost);
        out.compaction.merge(&s.compaction);
        out.subagents.merge(&s.subagents);
        for (k, t) in s.skill_tokens.iter() {
            add_tally(&mut out.skill_tokens, k, t, |a, b| {
                a.turns += b.turns;
                a.tokens += b.tokens;
                a.output += b.output;
                a.usd += b.usd;
                a.priced += b.priced;
            });
        }
        for (into, from) in [
            (&mut out.tools, &s.tools),
            (&mut out.skills, &s.skills),
            (&mut out.bash, &s.bash),
        ] {
            for (k, t) in from.iter() {
                add_tally(into, k, t, |a, b| {
                    a.count += b.count;
                    a.ms += b.ms;
                });
            }
        }
        for (k, t) in s.commands.iter() {
            add_tally(&mut out.commands, k, t, |a, b| {
                a.tally.count += b.tally.count;
                a.tally.ms += b.tally.ms;
                a.failed += b.failed;
                a.max_ms = a.max_ms.max(b.max_ms);
                a.ctx += b.ctx;
                a.ctx_n += b.ctx_n;
            });
        }
        for (k, t) in s.checks.iter() {
            add_tally(&mut out.checks, k, t, |a, b| {
                a.tally.count += b.tally.count;
                a.tally.ms += b.tally.ms;
                a.failed += b.failed;
                a.queued_ms += b.queued_ms;
            });
        }
        for (k, g) in s.groups.iter() {
            add_tally(&mut out.groups, k, g, |a, b| {
                a.tally.count += b.tally.count;
                a.tally.ms += b.tally.ms;
                a.failed += b.failed;
                a.queued_ms += b.queued_ms;
                a.max_ms = a.max_ms.max(b.max_ms);
                for f in &b.fulls {
                    if !a.fulls.contains(f) {
                        a.fulls.push(f.clone());
                    }
                }
                a.fulls.truncate(3);
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn records(items: &[Value]) -> Vec<Record> {
        items
            .iter()
            .map(|v| serde_json::from_value(v.clone()).unwrap())
            .collect()
    }

    fn summary(items: &[Value]) -> Value {
        let owned = records(items);
        let refs: Vec<&Record> = owned.iter().collect();
        fold(&refs, None).to_json()
    }

    fn claude(at: u64, event: &str, extra: &Value) -> Value {
        let mut v = json!({"kind": "claude", "at": at, "event": event});
        if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        v
    }

    #[test]
    fn overlapping_calls_count_once_and_an_unfinished_turn_is_interrupted() {
        let call = |id: &str, label: Option<&str>| json!({"id": id, "tool": "Bash", "cls": "test", "label": label});
        let s = summary(&[
            claude(0, "UserPromptSubmit", &json!({"chars": 10})),
            claude(1000, "PreToolUse", &call("a", None)),
            claude(1500, "PreToolUse", &call("b", Some("bun test"))),
            claude(3000, "PostToolUse", &json!({"id": "b"})),
            claude(4000, "PostToolUse", &json!({"id": "a"})),
            claude(5000, "UserPromptSubmit", &json!({"chars": 30})),
            claude(6000, "Stop", &json!({})),
            claude(6000 + 1_800_001, "UserPromptSubmit", &json!({"auto": true})),
        ]);
        assert_eq!(s["interrupted"], 1);
        assert_eq!(s["toolMs"], 3000);
        assert_eq!(s["turns"], 1);
        assert_eq!(s["modelMs"], 0);
        assert_eq!(s["awayMs"], 1_800_001);
        assert_eq!(s["idleMs"], 0);
        assert_eq!(s["tools"], json!({"Bash": {"count": 2, "ms": 4500}}));
        assert_eq!(s["bash"], json!({"test": {"count": 2, "ms": 4500}}));
        assert_eq!(
            s["commands"].to_string(),
            r#"{"bun test":{"count":1,"ms":1500,"cls":"test","failed":0,"maxMs":1500,"ctx":0,"ctxN":0},"(test)":{"count":1,"ms":3000,"cls":"test","failed":0,"maxMs":3000,"ctx":0,"ctxN":0}}"#
        );
        assert_eq!(s["human"]["prompts"], 2);
        assert_eq!(s["human"]["auto"], 1);
    }

    #[test]
    fn compaction_gaps_restart_on_a_new_conversation_and_a_declined_question_counts() {
        let s = summary(&[
            claude(1, "SessionStart", &json!({"source": "startup"})),
            claude(2, "PreCompact", &json!({"trigger": "manual"})),
            claude(3, "UserPromptSubmit", &json!({})),
            claude(
                4,
                "PreToolUse",
                &json!({"id": "q", "tool": "AskUserQuestion"}),
            ),
            claude(10, "PostToolUseFailure", &json!({"id": "q"})),
            claude(11, "Stop", &json!({})),
            claude(12, "PreCompact", &json!({"trigger": "auto"})),
            claude(13, "SessionStart", &json!({"source": "clear"})),
            claude(14, "PreCompact", &json!({})),
        ]);
        assert_eq!(
            s["compaction"],
            json!({"count": 3, "auto": 1, "manual": 1, "beforeSum": 0, "afterSum": 0, "measured": 0, "gapTurns": 1, "gaps": 1})
        );
        assert_eq!(s["sessions"], 2);
        assert_eq!(s["questions"], 1);
        assert_eq!(s["questionMs"], 6);
        assert_eq!(s["human"]["questionsAsked"], 1);
        assert_eq!(s["human"]["questionsDeclined"], 1);
        assert_eq!(s["toolFailures"], 1);
        assert_eq!(
            s["tools"],
            json!({"AskUserQuestion": {"count": 1, "ms": 0}})
        );
    }

    #[test]
    fn a_group_keeps_its_three_newest_distinct_command_lines() {
        let run = |at: u64, full: &str, exit: u64, killed: bool| {
            json!({"kind": "check", "at": at, "repo": "r", "command": "just", "group": "check", "full": full,
                   "cls": "test", "queuedMs": 5, "runMs": 100, "exit": exit, "killed": killed})
        };
        let s = summary(&[
            run(1, "a", 0, false),
            run(2, "b", 1, false),
            run(3, "a", 1, true),
            run(4, "c", 0, false),
            run(5, "d", 0, false),
        ]);
        assert_eq!(
            s["groups"]["check"],
            json!({"count": 5, "ms": 500, "failed": 1, "queuedMs": 25, "cls": "test", "maxMs": 100, "fulls": ["d", "c", "a"]})
        );
        assert_eq!(s["checks"]["test"]["failed"], 1);
    }

    #[test]
    fn merging_sums_workspaces_and_keeps_the_first_seen_key_order() {
        let a = summary(&[
            claude(0, "UserPromptSubmit", &json!({})),
            claude(5, "Stop", &json!({})),
        ]);
        assert_eq!(a["turns"], 1);
        let one = fold(&[], None);
        let mut two = Summary::default();
        two.tools.entry("Read", Tally::default).bump(7.0);
        two.tools.entry("Bash", Tally::default).bump(1.0);
        let mut three = Summary::default();
        three.tools.entry("Bash", Tally::default).bump(2.0);
        three.tools.entry("Edit", Tally::default).bump(3.0);
        let merged = merge(&[&one, &two, &three]).to_json();
        assert_eq!(
            merged["tools"].to_string(),
            r#"{"Read":{"count":1,"ms":7},"Bash":{"count":2,"ms":3},"Edit":{"count":1,"ms":3}}"#
        );
    }
}
