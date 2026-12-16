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
pub struct Keyed<Kind>(Vec<(String, Kind)>);

impl<Kind> Default for Keyed<Kind> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<Kind> Keyed<Kind> {
    /// The entries in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Kind)> {
        self.0.iter().map(|(key_x, val)| (key_x.as_str(), val))
    }

    /// The value of `key`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Kind> {
        self.0
            .iter()
            .find(|(key_x, _)| key_x == key)
            .map(|(_, val)| val)
    }

    /// The value of `key`, made by `make` and appended when absent.
    #[expect(
        clippy::indexing_slicing,
        reason = "the index comes from position() or from the length after a push"
    )]
    pub fn entry(&mut self, key: &str, make: impl FnOnce() -> Kind) -> &mut Kind {
        let at = self
            .0
            .iter()
            .position(|(key_x, _)| key_x == key)
            .unwrap_or_else(|| {
                self.0.push((key.to_owned(), make()));
                self.0.len() - 1
            });
        &mut self.0[at].1
    }

    /// As a JSON object.
    pub fn to_json(&self, one: impl Fn(&Kind) -> Value) -> Value {
        Value::Object(
            self.0
                .iter()
                .map(|(key_x, val)| (key_x.clone(), one(val)))
                .collect(),
        )
    }
}

/// `addTally`: add `t` under `key`, a copy when new, else joined into the one there.
fn add_tally<Kind: Clone>(
    into: &mut Keyed<Kind>,
    key: &str,
    item: &Kind,
    join: impl FnOnce(&mut Kind, &Kind),
) {
    match into.0.iter_mut().find(|(key_x, _)| key_x == key) {
        Some((_, prev)) => join(prev, item),
        None => into.0.push((key.to_owned(), item.clone())),
    }
}

fn obj<const LEN: usize>(pairs: [(&str, Value); LEN]) -> Value {
    Value::Object(
        pairs
            .into_iter()
            .map(|(key_x, val)| (key_x.to_owned(), val))
            .collect(),
    )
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
pub fn check_failed(rec: &Check) -> bool {
    rec.exit != 0.0 && rec.killed != Some(true)
}

/// `addCheck`: add a check run to `groups`.
pub fn add_check(groups: &mut Keyed<GroupTally>, rec: &Check) {
    let key = rec.group.as_deref().unwrap_or(&rec.command);
    let full = rec.full.as_deref().unwrap_or(&rec.command);
    let grp = groups.entry(key, GroupTally::default);
    grp.tally.count += 1.0;
    grp.tally.ms += rec.run_ms;
    grp.failed += f64::from(u8::from(check_failed(rec)));
    grp.queued_ms += rec.queued_ms;
    grp.cls.clone_from(&rec.cls);
    grp.max_ms = grp.max_ms.max(rec.run_ms);
    grp.fulls.retain(|file| file != full);
    grp.fulls.insert(0, full.to_owned());
    grp.fulls.truncate(3);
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
fn tokens_json(item: &Tokens) -> Map<String, Value> {
    let mut meta = Map::new();
    for (key, value) in [
        ("input", item.input),
        ("output", item.output),
        ("cacheCreate", item.cache_create),
        ("cacheCreate1h", item.cache_create_1h),
        ("cacheRead", item.cache_read),
        ("thinking", item.thinking),
        ("calls", item.calls),
        ("webSearch", item.web_search),
        ("webFetch", item.web_fetch),
    ] {
        meta.insert(key.to_owned(), num(value));
    }
    meta
}

/// `addTokens`: add `t`'s token counts into `into`.
pub fn add_tokens(into: &mut Tokens, item: &Tokens) {
    into.input += item.input;
    into.output += item.output;
    into.cache_create += item.cache_create;
    into.cache_create_1h += item.cache_create_1h;
    into.cache_read += item.cache_read;
    into.thinking += item.thinking;
    into.calls += item.calls;
    into.web_search += item.web_search;
    into.web_fetch += item.web_fetch;
}

/// `contextOf`: every input token the model read for a call.
#[must_use]
pub fn context_of(item: &Tokens) -> f64 {
    item.input + item.cache_create + item.cache_read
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
        let mut meta = tokens_json(&self.totals);
        meta.insert("turns".to_owned(), num(self.turns));
        meta.insert("peakContext".to_owned(), num(self.peak_context));
        meta.insert("contextSum".to_owned(), num(self.context_sum));
        meta.insert("sidechainCalls".to_owned(), num(self.sidechain_calls));
        meta.insert("models".to_owned(), self.models.to_json(|size| num(*size)));
        Value::Object(meta)
    }

    fn merge(&mut self, item: &Self) {
        add_tokens(&mut self.totals, &item.totals);
        self.turns += item.turns;
        self.context_sum += item.context_sum;
        self.sidechain_calls += item.sidechain_calls;
        self.peak_context = self.peak_context.max(item.peak_context);
        for (meta, size) in item.models.iter() {
            *self.models.entry(meta, Default::default) += *size;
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

    fn merge(&mut self, ch: &Self) {
        self.count += ch.count;
        self.auto += ch.auto;
        self.manual += ch.manual;
        self.before_sum += ch.before_sum;
        self.after_sum += ch.after_sum;
        self.measured += ch.measured;
        self.gap_turns += ch.gap_turns;
        self.gaps += ch.gaps;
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
            ("types", self.types.to_json(|item| item.to_json())),
        ])
    }

    fn merge(&mut self, text: &Self) {
        self.tally.count += text.tally.count;
        self.tally.ms += text.tally.ms;
        self.measured += text.measured;
        add_tokens(&mut self.tokens, &text.tokens);
        self.cost.merge(&text.cost);
        for (key_x, item) in text.types.iter() {
            add_tally(&mut self.types, key_x, item, |first, second| {
                first.tally.count += second.tally.count;
                first.tally.ms += second.tally.ms;
                first.tokens += second.tokens;
                first.usd += second.usd;
                first.priced += second.priced;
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
            ("tools", self.tools.to_json(|item| item.to_json())),
            ("bash", self.bash.to_json(|item| item.to_json())),
            ("commands", self.commands.to_json(CommandTally::to_json)),
            ("skills", self.skills.to_json(|item| item.to_json())),
            ("checks", self.checks.to_json(|item| item.to_json())),
            ("groups", self.groups.to_json(GroupTally::to_json)),
            ("tokens", self.tokens.to_json()),
            ("cost", self.cost.to_json()),
            ("compaction", self.compaction.to_json()),
            ("subagents", self.subagents.to_json()),
            (
                "skillTokens",
                self.skill_tokens.to_json(|item| item.to_json()),
            ),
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
struct Folder<'a> {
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
pub fn fold(records: &[&Record], prices: Option<&Prices>) -> Summary {
    fold_rows(records, prices).summary
}

/// `foldHistory(records, undefined, prices)`: the summary and the turn, compaction and subagent rows.
#[must_use]
pub fn fold_rows(records: &[&Record], prices: Option<&Prices>) -> Folded {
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
            _ => {}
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

/// `mergeSummaries`: every workspace's summary added up. Tool time adds across workspaces, which run side by side.
#[must_use]
pub fn merge(list: &[&Summary]) -> Summary {
    let mut out = Summary::default();
    for text in list {
        out.sessions += text.sessions;
        out.turns += text.turns;
        out.turn_ms += text.turn_ms;
        out.model_ms += text.model_ms;
        out.tool_ms += text.tool_ms;
        out.permission_ms += text.permission_ms;
        out.permissions += text.permissions;
        out.question_ms += text.question_ms;
        out.questions += text.questions;
        out.human.add(&text.human);
        out.blocked_ms += text.blocked_ms;
        out.idle_ms += text.idle_ms;
        out.user_ms += text.user_ms;
        out.away_ms += text.away_ms;
        out.tool_calls += text.tool_calls;
        out.max_calls_per_turn = out.max_calls_per_turn.max(text.max_calls_per_turn);
        out.tool_failures += text.tool_failures;
        out.interrupted += text.interrupted;
        out.tokens.merge(&text.tokens);
        out.cost.merge(&text.cost);
        out.compaction.merge(&text.compaction);
        out.subagents.merge(&text.subagents);
        for (key_x, item) in text.skill_tokens.iter() {
            add_tally(&mut out.skill_tokens, key_x, item, |first, second| {
                first.turns += second.turns;
                first.tokens += second.tokens;
                first.output += second.output;
                first.usd += second.usd;
                first.priced += second.priced;
            });
        }
        for (into, from) in [
            (&mut out.tools, &text.tools),
            (&mut out.skills, &text.skills),
            (&mut out.bash, &text.bash),
        ] {
            for (key_x, item) in from.iter() {
                add_tally(into, key_x, item, |first, second| {
                    first.count += second.count;
                    first.ms += second.ms;
                });
            }
        }
        for (key_x, item) in text.commands.iter() {
            add_tally(&mut out.commands, key_x, item, |first, second| {
                first.tally.count += second.tally.count;
                first.tally.ms += second.tally.ms;
                first.failed += second.failed;
                first.max_ms = first.max_ms.max(second.max_ms);
                first.ctx += second.ctx;
                first.ctx_n += second.ctx_n;
            });
        }
        for (key_x, item) in text.checks.iter() {
            add_tally(&mut out.checks, key_x, item, |first, second| {
                first.tally.count += second.tally.count;
                first.tally.ms += second.tally.ms;
                first.failed += second.failed;
                first.queued_ms += second.queued_ms;
            });
        }
        for (key_x, grp) in text.groups.iter() {
            add_tally(&mut out.groups, key_x, grp, |first, second| {
                first.tally.count += second.tally.count;
                first.tally.ms += second.tally.ms;
                first.failed += second.failed;
                first.queued_ms += second.queued_ms;
                first.max_ms = first.max_ms.max(second.max_ms);
                for file in &second.fulls {
                    if !first.fulls.contains(file) {
                        first.fulls.push(file.clone());
                    }
                }
                first.fulls.truncate(3);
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
            .map(|val| serde_json::from_value(val.clone()).unwrap())
            .collect()
    }

    fn summary(items: &[Value]) -> Value {
        let owned = records(items);
        let refs: Vec<&Record> = owned.iter().collect();
        fold(&refs, None).to_json()
    }

    fn claude(at: u64, event: &str, extra: &Value) -> Value {
        let mut val = json!({"kind": "claude", "at": at, "event": event});
        if let (Some(opts), Some(error)) = (val.as_object_mut(), extra.as_object()) {
            opts.extend(error.clone());
        }
        val
    }

    #[test]
    fn overlapping_calls_count_once_and_an_unfinished_turn_is_interrupted() {
        let call = |id: &str, label: Option<&str>| json!({"id": id, "tool": "Bash", "cls": "test", "label": label});
        let text = summary(&[
            claude(0, "UserPromptSubmit", &json!({"chars": 10})),
            claude(1000, "PreToolUse", &call("a", None)),
            claude(1500, "PreToolUse", &call("b", Some("bun test"))),
            claude(3000, "PostToolUse", &json!({"id": "b"})),
            claude(4000, "PostToolUse", &json!({"id": "a"})),
            claude(5000, "UserPromptSubmit", &json!({"chars": 30})),
            claude(6000, "Stop", &json!({})),
            claude(6000 + 1_800_001, "UserPromptSubmit", &json!({"auto": true})),
        ]);
        assert_eq!(text["interrupted"], 1);
        assert_eq!(text["toolMs"], 3000);
        assert_eq!(text["turns"], 1);
        assert_eq!(text["modelMs"], 0);
        assert_eq!(text["awayMs"], 1_800_001);
        assert_eq!(text["idleMs"], 0);
        assert_eq!(text["tools"], json!({"Bash": {"count": 2, "ms": 4500}}));
        assert_eq!(text["bash"], json!({"test": {"count": 2, "ms": 4500}}));
        assert_eq!(
            text["commands"].to_string(),
            r#"{"bun test":{"count":1,"ms":1500,"cls":"test","failed":0,"maxMs":1500,"ctx":0,"ctxN":0},"(test)":{"count":1,"ms":3000,"cls":"test","failed":0,"maxMs":3000,"ctx":0,"ctxN":0}}"#
        );
        assert_eq!(text["human"]["prompts"], 2);
        assert_eq!(text["human"]["auto"], 1);
    }

    #[test]
    fn compaction_gaps_restart_on_a_new_conversation_and_a_declined_question_counts() {
        let text = summary(&[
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
            text["compaction"],
            json!({"count": 3, "auto": 1, "manual": 1, "beforeSum": 0, "afterSum": 0, "measured": 0, "gapTurns": 1, "gaps": 1})
        );
        assert_eq!(text["sessions"], 2);
        assert_eq!(text["questions"], 1);
        assert_eq!(text["questionMs"], 6);
        assert_eq!(text["human"]["questionsAsked"], 1);
        assert_eq!(text["human"]["questionsDeclined"], 1);
        assert_eq!(text["toolFailures"], 1);
        assert_eq!(
            text["tools"],
            json!({"AskUserQuestion": {"count": 1, "ms": 0}})
        );
    }

    #[test]
    fn a_group_keeps_its_three_newest_distinct_command_lines() {
        let run = |at: u64, full: &str, exit: u64, killed: bool| {
            json!({"kind": "check", "at": at, "repo": "r", "command": "just", "group": "check", "full": full,
                   "cls": "test", "queuedMs": 5, "runMs": 100, "exit": exit, "killed": killed})
        };
        let text = summary(&[
            run(1, "a", 0, false),
            run(2, "b", 1, false),
            run(3, "a", 1, true),
            run(4, "c", 0, false),
            run(5, "d", 0, false),
        ]);
        assert_eq!(
            text["groups"]["check"],
            json!({"count": 5, "ms": 500, "failed": 1, "queuedMs": 25, "cls": "test", "maxMs": 100, "fulls": ["d", "c", "a"]})
        );
        assert_eq!(text["checks"]["test"]["failed"], 1);
    }

    #[test]
    fn merging_sums_workspaces_and_keeps_the_first_seen_key_order() {
        let first = summary(&[
            claude(0, "UserPromptSubmit", &json!({})),
            claude(5, "Stop", &json!({})),
        ]);
        assert_eq!(first["turns"], 1);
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
