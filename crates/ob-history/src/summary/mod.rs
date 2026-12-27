//! The per-workspace summary: the fold, the merge and the tallies they keep.
//!
//! Counters are `f64`, so sums round as in JavaScript. A keyed tally keeps its keys in insertion order.

use serde_json::{Map, Value};

use crate::human;
use crate::num::num;
use crate::prices::CostTotals;
use crate::record::{Check, Tokens, Usage};

mod keyed;
pub(crate) use keyed::Keyed;

/// A gap between turns longer than this counts as away, not waiting.
const AWAY_AFTER_MS: f64 = 30.0 * 60_000.0;

/// Notification types that ask the user for something.
const BLOCKING_NOTICES: [&str; 2] = ["permission_prompt", "elicitation_dialog"];

/// The tools that put a question or a plan to the user and wait.
const QUESTION_TOOLS: [&str; 2] = ["AskUserQuestion", "ExitPlanMode"];

/// Add each count tally of `from` into `into`.
fn merge_counts(into: &mut Keyed<Tally>, from: &Keyed<Tally>) {
    for (key_x, item) in from.iter() {
        add_tally(into, key_x, item, |first, second| {
            first.count += second.count;
            first.ms += second.ms;
        });
    }
}

/// Append the files of `from` that `into` lacks, keeping at most three.
fn add_fulls(into: &mut Vec<String>, from: &[String]) {
    for file in from {
        if !into.contains(file) {
            into.push(file.clone());
        }
    }
    into.truncate(3);
}

/// Add `t` under `key`: a copy when new, else joined into the one there.
fn add_tally<Kind: Clone>(
    into: &mut Keyed<Kind>,
    key: &str,
    item: &Kind,
    join: impl FnOnce(&mut Kind, &Kind),
) {
    match into.0.get_mut(key) {
        Some(prev) => join(prev, item),
        None => {
            into.0.insert(key.to_owned(), item.clone());
        }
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

/// How often and how long.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Tally {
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
pub(crate) struct CheckTally {
    /// Runs and their time.
    pub tally: Tally,
    /// Runs that ended non-zero on their own.
    pub failed: f64,
    /// Runs the queue gave up on (exit 75).
    pub gave_up: f64,
    /// Time waiting in the check queue.
    pub queued_ms: f64,
}

impl CheckTally {
    fn to_json(self) -> Value {
        with_gave_up(
            obj([
                ("count", num(self.tally.count)),
                ("ms", num(self.tally.ms)),
                ("failed", num(self.failed)),
                ("queuedMs", num(self.queued_ms)),
            ]),
            self.gave_up,
        )
    }
}

/// Check runs of one group.
#[derive(Debug, Clone, Default)]
pub(crate) struct GroupTally {
    /// Runs and their time.
    pub tally: Tally,
    /// Runs that ended non-zero on their own.
    pub failed: f64,
    /// Runs the queue gave up on (exit 75).
    pub gave_up: f64,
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
    #[must_use]
    pub(crate) fn to_json(&self) -> Value {
        with_gave_up(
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
            ]),
            self.gave_up,
        )
    }
}

/// The exit of a check the queue gave up on: it never ran, so it neither passed nor failed.
const GAVE_UP: f64 = 75.0;

/// Whether the queue gave up on the run (`overbridge check` exit 75).
#[must_use]
pub(crate) fn check_gave_up(rec: &Check) -> bool {
    (rec.exit - GAVE_UP).abs() < f64::EPSILON && rec.killed != Some(true)
}

/// A run that ended non-zero on its own; a killed run or one that gave up is not the command's failure.
#[must_use]
pub(crate) fn check_failed(rec: &Check) -> bool {
    rec.exit != 0.0 && rec.killed != Some(true) && !check_gave_up(rec)
}

/// Whether a Bash call failed because the queue gave up. Other commands exit 75 too, so only the queue's class counts,
/// or any `exit 75` class of an `overbridge check` call.
#[must_use]
pub(crate) fn call_gave_up(label: Option<&str>, fail: Option<&str>) -> bool {
    fail.is_some_and(|class| {
        class == "exit 75: check queue"
            || (label == Some("overbridge check") && class.starts_with("exit 75:"))
    })
}

/// Writes `gaveUp` only when some run did, so output without one is unchanged.
fn with_gave_up(mut value: Value, gave_up: f64) -> Value {
    if gave_up > 0.0
        && let Value::Object(meta) = &mut value
    {
        meta.insert("gaveUp".to_owned(), num(gave_up));
    }
    value
}

/// Add a check run to `groups`.
pub(crate) fn add_check(groups: &mut Keyed<GroupTally>, rec: &Check) {
    let key = rec.group.as_deref().unwrap_or(&rec.command);
    let full = rec.full.as_deref().unwrap_or(&rec.command);
    let grp = groups.entry(key, GroupTally::default);
    grp.tally.count += 1.0;
    grp.tally.ms += rec.run_ms;
    grp.failed += f64::from(u8::from(check_failed(rec)));
    grp.gave_up += f64::from(u8::from(check_gave_up(rec)));
    grp.queued_ms += rec.queued_ms;
    grp.cls.clone_from(&rec.cls);
    grp.max_ms = grp.max_ms.max(rec.run_ms);
    grp.fulls.retain(|file| file != full);
    grp.fulls.insert(0, full.to_owned());
    grp.fulls.truncate(3);
}

/// Claude Bash calls of one command label.
#[derive(Debug, Clone, Default)]
pub(crate) struct CommandTally {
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
    /// Calls the check queue gave up on (exit 75), not counted in `failed`.
    pub gave_up: f64,
    /// The slowest single call.
    pub max_ms: f64,
}

impl CommandTally {
    #[must_use]
    pub(crate) fn to_json(&self) -> Value {
        with_gave_up(
            obj([
                ("count", num(self.tally.count)),
                ("ms", num(self.tally.ms)),
                ("cls", Value::String(self.cls.clone())),
                ("failed", num(self.failed)),
                ("maxMs", num(self.max_ms)),
                ("ctx", num(self.ctx)),
                ("ctxN", num(self.ctx_n)),
            ]),
            self.gave_up,
        )
    }
}

/// The token counts of a tally.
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

/// Add `t`'s token counts into `into`.
pub(crate) fn add_tokens(into: &mut Tokens, item: &Tokens) {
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

/// Every input token the model read for a call.
#[must_use]
pub(crate) fn context_of(item: &Tokens) -> f64 {
    item.input + item.cache_create + item.cache_read
}

/// Token totals with the context sizes of the turns.
#[derive(Debug, Clone, Default)]
pub(crate) struct TokenTotals {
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

impl TokenTotals {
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
pub(crate) struct CompactionStats {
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
pub(crate) struct SubagentTally {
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
pub(crate) struct SubagentStats {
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
pub(crate) struct SkillCost {
    /// Turns.
    pub turns: f64,
    /// Input (with cache) plus output tokens.
    pub tokens: f64,
    /// Cache write and read tokens, a part of `tokens`.
    pub cache_tokens: f64,
    /// Output tokens.
    pub output: f64,
    /// Cost of the priced turns.
    pub usd: f64,
    /// Turns priced.
    pub priced: f64,
}

impl SkillCost {
    /// Input plus output tokens, without cache.
    pub(crate) fn real_tokens(self) -> f64 {
        (self.tokens - self.cache_tokens).max(0.0)
    }

    fn to_json(self) -> Value {
        obj([
            ("turns", num(self.turns)),
            ("tokens", num(self.tokens)),
            ("cacheTokens", num(self.cache_tokens)),
            ("output", num(self.output)),
            ("usd", num(self.usd)),
            ("priced", num(self.priced)),
        ])
    }
}

/// A workspace's folded history.
#[derive(Debug, Clone, Default)]
pub(crate) struct Summary {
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
    pub human: human::Stats,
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
    /// Check runs by run mode.
    pub check_modes: Keyed<CheckTally>,
    /// Check runs by the category of the turn that asked for them.
    pub check_categories: Keyed<CheckTally>,
    /// Token totals.
    pub tokens: TokenTotals,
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
    #[must_use]
    pub(crate) fn to_json(&self) -> Value {
        let mut value = obj([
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
        ]);

        // written only when recorded, so a history from before these fields reads as it did
        if let Value::Object(fields) = &mut value {
            let splits = [
                ("checkModes", &self.check_modes),
                ("checkCategories", &self.check_categories),
            ];

            fields.extend(
                splits
                    .into_iter()
                    .filter(|(_, split)| !split.is_empty())
                    .map(|(name, split)| (name.to_owned(), split.to_json(|item| item.to_json()))),
            );
        }
        value
    }
}

fn merge_checks(into: &mut Keyed<CheckTally>, from: &Keyed<CheckTally>) {
    for (key_x, item) in from.iter() {
        add_tally(into, key_x, item, |first, second| {
            first.tally.count += second.tally.count;
            first.tally.ms += second.tally.ms;
            first.failed += second.failed;
            first.gave_up += second.gave_up;
            first.queued_ms += second.queued_ms;
        });
    }
}

/// What a wait was for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WaitKind {
    Permission,
    Question,
    Idle,
    Away,
}

/// A stretch spent waiting on the user.
#[derive(Debug, Clone)]
pub(crate) struct WaitSpan {
    pub kind: WaitKind,
    pub start: f64,
    pub end: f64,
    pub tool: Option<String>,
}

/// One tool call.
#[derive(Debug, Clone)]
pub(crate) struct ToolSpan {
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

/// One finished turn: prompt to stop.
#[derive(Debug, Clone)]
pub(crate) struct TurnRow {
    pub index: f64,
    pub session: Option<String>,
    pub start: f64,
    pub end: f64,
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

/// One compaction.
#[derive(Debug, Clone)]
pub(crate) struct CompactionRow {
    pub at: f64,
    pub session: Option<String>,
    pub trigger: Option<String>,
    pub before: Option<f64>,
    pub after: Option<f64>,
    pub turns_since_previous: Option<f64>,
}

/// One subagent run.
#[derive(Debug, Clone)]
pub(crate) struct SubagentRow {
    pub agent: String,
    pub ty: Option<String>,
    pub start: Option<f64>,
    pub end: f64,
    pub duration_ms: Option<f64>,
    pub usage: Option<Usage>,
    pub cost_usd: Option<f64>,
}

/// A workspace's records, folded.
#[derive(Debug, Clone, Default)]
pub(crate) struct Folded {
    pub summary: Summary,
    pub turns: Vec<TurnRow>,
    pub compactions: Vec<CompactionRow>,
    pub subagents: Vec<SubagentRow>,
}

mod folder;
pub(crate) use folder::{fold, fold_rows};

/// Every workspace's summary added up. Tool time adds across workspaces, which run side by side.
#[must_use]
pub(crate) fn merge(list: &[&Summary]) -> Summary {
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
                first.cache_tokens += second.cache_tokens;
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
            merge_counts(into, from);
        }
        for (key_x, item) in text.commands.iter() {
            add_tally(&mut out.commands, key_x, item, |first, second| {
                first.tally.count += second.tally.count;
                first.tally.ms += second.tally.ms;
                first.failed += second.failed;
                first.gave_up += second.gave_up;
                first.max_ms = first.max_ms.max(second.max_ms);
                first.ctx += second.ctx;
                first.ctx_n += second.ctx_n;
            });
        }
        for (into, from) in [
            (&mut out.checks, &text.checks),
            (&mut out.check_modes, &text.check_modes),
            (&mut out.check_categories, &text.check_categories),
        ] {
            merge_checks(into, from);
        }
        for (key_x, grp) in text.groups.iter() {
            add_tally(&mut out.groups, key_x, grp, |first, second| {
                first.tally.count += second.tally.count;
                first.tally.ms += second.tally.ms;
                first.failed += second.failed;
                first.gave_up += second.gave_up;
                first.queued_ms += second.queued_ms;
                first.max_ms = first.max_ms.max(second.max_ms);
                add_fulls(&mut first.fulls, &second.fulls);
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Record;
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
    fn a_stop_with_no_type_start_or_usage_is_not_a_subagent_run() {
        let usage = json!({"calls": 1, "input": 2, "output": 3});
        let text = summary(&[
            claude(1, "SubagentStart", &json!({"agent": "started"})),
            claude(2, "SubagentStop", &json!({"agent": "started"})),
            claude(
                3,
                "SubagentStop",
                &json!({"agent": "typed", "atype": "Explore"}),
            ),
            claude(4, "SubagentStop", &json!({"agent": "measured"})),
            json!({"kind": "subagent", "at": 4, "agent": "measured", "usage": usage}),
            claude(5, "SubagentStop", &json!({"agent": "phantom", "atype": ""})),
        ]);
        let subagents = &text["subagents"];
        assert_eq!(subagents["count"], 3);
        assert_eq!(subagents["types"]["unknown"]["count"], 2);
        assert_eq!(subagents["types"]["Explore"]["count"], 1);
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
        assert_overlap_times(&text);
        assert_overlap_commands(&text);
    }

    fn assert_overlap_times(text: &Value) {
        assert_eq!(text["interrupted"], 1);
        assert_eq!(text["toolMs"], 3000);
        assert_eq!(text["turns"], 1);
        assert_eq!(text["modelMs"], 0);
        assert_eq!(text["awayMs"], 1_800_001);
        assert_eq!(text["idleMs"], 0);
    }

    fn assert_overlap_commands(text: &Value) {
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
                   "cls": "test", "classifier": 1, "queuedMs": 5, "runMs": 100, "exit": exit, "killed": killed})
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
    fn exit_75_counts_as_gave_up_not_failed() {
        let run = |at: u64, exit: u64| {
            json!({"kind": "check", "at": at, "repo": "r", "command": "t", "cls": "test",
                   "queuedMs": 0, "runMs": 0, "exit": exit})
        };
        let call = |at: u64, event: &str, fail: Option<&str>| {
            claude(
                at,
                event,
                &json!({"tool": "Bash", "id": "a", "cls": "test", "label": "overbridge check", "fail": fail}),
            )
        };
        let text = summary(&[
            run(1, 1),
            run(2, 75),
            claude(2, "UserPromptSubmit", &json!({})),
            call(3, "PreToolUse", None),
            call(4, "PostToolUseFailure", Some("exit 75: check queue")),
            call(5, "PreToolUse", None),
            call(6, "PostToolUseFailure", Some("exit 1: other")),
            claude(
                7,
                "PreToolUse",
                &json!({"tool": "Bash", "id": "b", "cls": "other", "label": "overbridge request"}),
            ),
            claude(
                8,
                "PostToolUseFailure",
                &json!({"tool": "Bash", "id": "b", "fail": "exit 75: other"}),
            ),
        ]);
        assert_eq!(text["commands"]["overbridge request"]["failed"], 1);
        for tally in [
            &text["checks"]["test"],
            &text["groups"]["t"],
            &text["commands"]["overbridge check"],
        ] {
            assert_eq!(tally["failed"], 1, "{tally}");
            assert_eq!(tally["gaveUp"], 1, "{tally}");
        }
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

    #[test]
    fn checks_split_by_run_mode_and_by_the_turn_that_asked() {
        let check = |at: u32, exit: u8, extra: Value| {
            let mut line = json!({"kind": "check", "at": at, "repo": "r", "command": "t", "cls": "test",
                "queuedMs": 100, "runMs": 100, "exit": exit});
            line.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            line
        };
        let text = summary(&[
            json!({"kind": "turn", "at": 2000, "startedAt": 1000, "category": "implementing"}),
            json!({"kind": "turn", "at": 3000, "startedAt": 1000, "category": "fixing CI"}),
            // asked at 2500, ends long after its turn
            check(
                9000,
                1,
                json!({"mode": "changed", "detached": true, "queuedMs": 6400}),
            ),
            check(2000, 0, json!({"mode": "single"})),
            // asked between turns
            check(5000, 0, json!({})),
        ]);
        let split = |name: &str| {
            text[name]
                .as_object()
                .unwrap()
                .iter()
                .map(|(key, tally)| {
                    (
                        key.as_str(),
                        tally["count"].as_u64(),
                        tally["failed"].as_u64(),
                    )
                })
                .collect::<Vec<_>>()
        };

        assert_eq!(
            split("checkModes"),
            [
                ("single", Some(1), Some(0)),
                ("changed+detached", Some(1), Some(1))
            ]
        );
        assert_eq!(
            split("checkCategories"),
            [
                ("fixing CI", Some(2), Some(1)),
                ("unknown", Some(1), Some(0))
            ]
        );
    }
}
