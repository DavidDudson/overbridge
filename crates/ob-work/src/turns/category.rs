//! What a turn was accomplishing (`src/turn-category.ts`): one category per turn from its prompt, the labels of what it ran and what it
//! did, and the per-category totals the "Turn categories" panel shows.

/// A turn's category; `name` is the text the panel draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Plan,
    Explore,
    Implement,
    Validate,
    Review,
    Feedback,
    Sync,
    Ci,
    Ship,
    Delegate,
    Wait,
    Other,
}

impl Category {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Plan => "planning",
            Self::Explore => "exploring",
            Self::Implement => "implementing",
            Self::Validate => "validating",
            Self::Review => "reviewing",
            Self::Feedback => "feedback",
            Self::Sync => "syncing main",
            Self::Ci => "fixing CI",
            Self::Ship => "shipping",
            Self::Delegate => "delegating",
            Self::Wait => "waiting",
            Self::Other => "other",
        }
    }
}

/// The facts of a turn the classifier reads.
#[derive(Debug, Clone, Copy)]
pub struct Facts<'facts> {
    pub prompt: &'facts str,
    /// Tool name and count.
    pub tools: &'facts [(String, u64)],
    /// Skill names and Bash labels the turn ran.
    pub labels: &'facts [String],
    pub checks: u64,
    pub files: usize,
}

/// The marker the watch puts in the prompts it sends (`src/watch-turn.ts`).
const WATCH_MARKER: &str = "overbridge watch:";

const EDIT_TOOLS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];
const READ_TOOLS: [&str; 6] = ["Read", "Grep", "Glob", "LSP", "WebSearch", "WebFetch"];
const WAIT_TOOLS: [&str; 5] = [
    "Poll",
    "Monitor",
    "ScheduleWakeup",
    "TaskOutput",
    "TaskStop",
];
const PLAN_TOOLS: [&str; 4] = [
    "EnterPlanMode",
    "ExitPlanMode",
    "AskUserQuestion",
    "TodoWrite",
];
const DELEGATE_TOOLS: [&str; 3] = ["Agent", "Task", "Workflow"];
const SHIP_LABELS: [&str; 4] = ["ship", "git push", "gh pr create", "gh pr"];

const VALIDATE_WORDS: [&str; 9] = [
    "check",
    "test",
    "lint",
    "tsc",
    "typecheck",
    "build",
    "vitest",
    "nx",
    "just",
];
const CI_WORDS: [&str; 5] = ["ci", "pr-checks", "pr checks", "workflow", "run"];
const REVIEW_WORDS: [&str; 2] = ["review", "panel"];

/// A slash command's goal: the command words the watch's tasks are (`COMMAND_GOAL`).
fn command_category(command: &str) -> Option<Category> {
    match command {
        "resolve-feedback" => Some(Category::Feedback),
        "merge-main" => Some(Category::Sync),
        "ship-pr" => Some(Category::Ship),
        "mob-review" | "review-pr" => Some(Category::Review),
        _ => None,
    }
}

const fn is_word(letter: char) -> bool {
    letter.is_ascii_alphanumeric() || letter == '_'
}

const fn is_command_char(letter: char) -> bool {
    is_word(letter) || letter == '-'
}

/// `(?:[\w-]+:)?([\w-]+)` at the start of `text`: the command word, without a `plugin:` prefix.
fn command_word(text: &str) -> Option<&str> {
    let first_len = text
        .chars()
        .take_while(|letter| is_command_char(*letter))
        .count();

    if first_len == 0 {
        return None;
    }

    let first = text.get(..first_len)?;
    let rest = text.get(first_len..).unwrap_or("");
    let after = rest.strip_prefix(':').unwrap_or("");
    let second_len = after
        .chars()
        .take_while(|letter| is_command_char(*letter))
        .count();

    if second_len > 0 {
        return after.get(..second_len);
    }

    Some(first)
}

/// The slash command a prompt starts with, or the one a `<command-name>` tag names.
fn command_of(prompt: &str) -> Option<&str> {
    if let Some(found) = prompt.trim_start().strip_prefix('/').and_then(command_word) {
        return Some(found);
    }

    prompt
        .match_indices("<command-name>")
        .find_map(|(at, tag)| {
            let after = prompt.get(at.saturating_add(tag.len())..)?;

            command_word(after.trim_start().strip_prefix('/')?)
        })
}

/// The goal a prompt states as a category: a slash command first, else a watch task that is none of those (failed CI).
fn goal_category(prompt: &str) -> Option<Category> {
    command_of(prompt)
        .and_then(command_category)
        .or_else(|| prompt.contains(WATCH_MARKER).then_some(Category::Ci))
}

/// Whether any of `words` occurs in `text` as a whole word (`\b` on both sides).
fn has_word(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| {
        text.match_indices(word).any(|(at, hit)| {
            let before = text.get(..at).and_then(|head| head.chars().next_back());
            let after = text
                .get(at.saturating_add(hit.len())..)
                .and_then(|tail| tail.chars().next());

            !before.is_some_and(is_word) && !after.is_some_and(is_word)
        })
    })
}

/// What a finished background task's notification says it was, from its `task: <summary>` title.
fn notification_category(prompt: &str) -> Option<Category> {
    if !prompt.starts_with("task: ") {
        return None;
    }

    let text = prompt.to_lowercase();

    if has_word(&text, &VALIDATE_WORDS) {
        Some(Category::Validate)
    } else if has_word(&text, &CI_WORDS) {
        Some(Category::Ci)
    } else if has_word(&text, &REVIEW_WORDS) {
        Some(Category::Review)
    } else {
        None
    }
}

fn count(facts: &Facts<'_>, names: &[&str]) -> u64 {
    facts
        .tools
        .iter()
        .filter(|(tool, _)| names.contains(&tool.as_str()))
        .map(|(_, calls)| calls)
        .sum()
}

/// The category of a turn. A stated goal wins, then a finished task's name, then the work the turn did, strongest signal first.
#[must_use]
pub fn classify(facts: &Facts<'_>) -> Category {
    if let Some(goal) = goal_category(facts.prompt) {
        return goal;
    }

    if let Some(named) = notification_category(facts.prompt) {
        return named;
    }

    if facts.labels.iter().any(|label| label.contains("review")) {
        return Category::Review;
    }

    if facts
        .labels
        .iter()
        .any(|label| SHIP_LABELS.iter().any(|head| label.starts_with(head)))
    {
        return Category::Ship;
    }

    if facts.checks > 0 {
        return Category::Validate;
    }

    let calls: u64 = facts.tools.iter().map(|(_, calls)| calls).sum();

    if count(facts, &EDIT_TOOLS) > 0 || facts.files > 0 {
        Category::Implement
    } else if count(facts, &PLAN_TOOLS) > 0 {
        Category::Plan
    } else if count(facts, &DELEGATE_TOOLS) > 0 {
        Category::Delegate
    } else if calls > 0 && count(facts, &WAIT_TOOLS).saturating_mul(2) >= calls {
        Category::Wait
    } else if count(facts, &READ_TOOLS) > 0 {
        Category::Explore
    } else {
        Category::Other
    }
}

/// One category's share of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Share {
    pub category: Category,
    pub turns: u64,
    pub ms: u64,
    /// Context plus output tokens of the turns that have a usage record.
    pub tokens: u64,
    pub output: u64,
}

/// What `category_totals` reads of a turn.
#[derive(Debug, Clone, Copy)]
pub struct Counted {
    pub category: Category,
    pub duration_ms: u64,
    pub tokens: Option<u64>,
    pub output: Option<u64>,
}

/// The rows per category, longest time first (ties by tokens, then name), with a total. Categories with no turn are left out.
#[must_use]
pub fn totals(turns: &[Counted]) -> (Vec<Share>, Share) {
    let mut rows: Vec<Share> = Vec::new();
    let mut total = Share {
        category: Category::Other,
        turns: 0,
        ms: 0,
        tokens: 0,
        output: 0,
    };

    for turn in turns {
        let at = rows
            .iter()
            .position(|row| row.category == turn.category)
            .unwrap_or_else(|| {
                rows.push(Share {
                    category: turn.category,
                    turns: 0,
                    ms: 0,
                    tokens: 0,
                    output: 0,
                });
                rows.len().saturating_sub(1)
            });

        for row in rows
            .get_mut(at)
            .into_iter()
            .chain(std::iter::once(&mut total))
        {
            row.turns = row.turns.saturating_add(1);
            row.ms = row.ms.saturating_add(turn.duration_ms);
            row.tokens = row.tokens.saturating_add(turn.tokens.unwrap_or(0));
            row.output = row.output.saturating_add(turn.output.unwrap_or(0));
        }
    }

    rows.sort_by(|left, right| {
        right
            .ms
            .cmp(&left.ms)
            .then(right.tokens.cmp(&left.tokens))
            .then(left.category.name().cmp(right.category.name()))
    });

    (rows, total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    fn golden() -> Value {
        serde_json::from_str(include_str!("../../tests/golden/turns/category.json"))
            .unwrap_or(Value::Null)
    }

    fn text(value: &Value, key: &str) -> String {
        value
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    }

    fn number(value: &Value, key: &str) -> u64 {
        value.get(key).and_then(Value::as_u64).unwrap_or_default()
    }

    fn pair_of(pair: &Value) -> (String, u64) {
        (
            pair.get(0)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            pair.get(1).and_then(Value::as_u64).unwrap_or_default(),
        )
    }

    fn strings(value: &Value, key: &str) -> Vec<String> {
        value
            .get(key)
            .and_then(Value::as_array)
            .map_or_default(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
    }

    #[test]
    fn category_of_matches_the_typescript_classifier() {
        let golden = golden();
        let cases = golden
            .get("categories")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        assert_eq!(cases.len(), 28, "the golden holds every recorded case");

        for case in &cases {
            let facts = case.get("facts").cloned().unwrap_or(Value::Null);
            let tools: Vec<(String, u64)> = facts
                .get("tools")
                .and_then(Value::as_array)
                .map_or_default(|list| list.iter().map(pair_of).collect());
            let labels = strings(&facts, "labels");
            let prompt = text(&facts, "prompt");
            let got = classify(&Facts {
                prompt: &prompt,
                tools: &tools,
                labels: &labels,
                checks: number(&facts, "checks"),
                files: usize::try_from(number(&facts, "files")).unwrap_or_default(),
            });

            assert_eq!(got.name(), text(case, "category"), "prompt {prompt:?}");
        }
    }

    #[test]
    fn totals_order_by_time_then_tokens() {
        let golden = golden();
        let recorded = golden.get("totals").cloned().unwrap_or(Value::Null);
        let by_name = |name: &str| {
            [
                Category::Plan,
                Category::Explore,
                Category::Implement,
                Category::Validate,
                Category::Review,
                Category::Feedback,
                Category::Sync,
                Category::Ci,
                Category::Ship,
                Category::Delegate,
                Category::Wait,
                Category::Other,
            ]
            .into_iter()
            .find(|category| category.name() == name)
            .unwrap_or(Category::Other)
        };
        let turns: Vec<Counted> = recorded
            .get("turns")
            .and_then(Value::as_array)
            .map_or_default(|list| {
                list.iter()
                    .map(|turn| Counted {
                        category: by_name(&text(turn, "category")),
                        duration_ms: number(turn, "durationMs"),
                        tokens: turn.get("tokens").and_then(Value::as_u64),
                        output: turn.get("output").and_then(Value::as_u64),
                    })
                    .collect()
            });
        let (rows, total) = totals(&turns);
        let want = recorded.get("result").cloned().unwrap_or(Value::Null);
        let want_rows = want
            .get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        assert_eq!(
            rows.iter()
                .map(|row| (
                    row.category.name().to_owned(),
                    row.turns,
                    row.ms,
                    row.tokens,
                    row.output
                ))
                .collect::<Vec<_>>(),
            want_rows
                .iter()
                .map(|row| (
                    text(row, "category"),
                    number(row, "turns"),
                    number(row, "ms"),
                    number(row, "tokens"),
                    number(row, "output")
                ))
                .collect::<Vec<_>>(),
            "rows"
        );

        let want_total = want.get("total").cloned().unwrap_or(Value::Null);

        assert_eq!(
            (total.turns, total.ms, total.tokens, total.output),
            (
                number(&want_total, "turns"),
                number(&want_total, "ms"),
                number(&want_total, "tokens"),
                number(&want_total, "output")
            ),
            "total"
        );
    }
}
