//! The nudge off per-item `gh` reads: port of `src/gh-nudge.ts`.
//!
//! A loop or chain of per-item reads in one command is refused with the bulk
//! command; a second read of a kind within the window, in a separate call, is answered once and then let through. The record of recent
//! reads is `<dir>/<ws>.json`, byte-compatible with the TypeScript store.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ob_shellview::js::{group, is_match, re, replace_with, trim, words};
use regress::{Match, Regex};
use serde_json::{Map, Value, json};

/// Where the record of recent reads lives and what the window is; the guard builds one per call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nudge {
    /// The `gh-nudge` folder of the meta dir.
    pub dir: PathBuf,
    pub window_ms: u64,
    pub now_ms: u64,
}

static READ: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?:^|[\s;&|(\x60]|(?<=sh\s+-\w*c\s+['"]))gh\s+(issue|pr)\s+(view|list|checks)\b([^;&|\n]*)"#,
        "g",
    )
});
static SEARCH: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?:^|[\s;&|(\x60]|(?<=sh\s+-\w*c\s+['"]))gh\s+search\s+(issues|prs)\b([^;&|\n]*)"#,
        "g",
    )
});
static LOOP: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?:^|[;&|(\s])(?:for\s+\w+\s+in\b|while\b|until\b)|\bxargs\b|\bparallel\b",
        "",
    )
});
static SKIP_FLAGS: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?:^|\s)(?:--web|-w|--comments|-c|--watch)(?:\s|$)", ""));
static STATE_FIELDS: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\b(?:mergeable|mergeStateStatus|statusCheckRollup|reviewDecision|reviewThreads)\b",
        "",
    )
});
static FOR_LIST: LazyLock<Regex> =
    LazyLock::new(|| re(r"\bfor\s+\w+\s+in\s+([^;\n]+?)\s*(?:;|\n)\s*do\b", ""));
static SEQ: LazyLock<Regex> = LazyLock::new(|| re(r"\$\(\s*seq\s+(\d+)\s+(\d+)\s*\)", ""));
static SUBST: LazyLock<Regex> = LazyLock::new(|| re(r"\$\([^)]*\)", "g"));
static RANGE: LazyLock<Regex> = LazyLock::new(|| re(r"^\{(\d+)\.\.(\d+)\}$", ""));
static URL_NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"/(?:issues|pull)/(\d+)", ""));
static QUOTED_SEARCH: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?:--search[= ]|-S )\s*("[^"]*"|'[^']*'|\S+)"#, ""));
static SEARCH_FLAGS: LazyLock<Regex> = LazyLock::new(|| re(r"--\S+(?:\s+\S+)?", "g"));

/// One per-item read a command runs (`GhRead`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhRead {
    pub kind: String,
    pub numbers: Vec<u64>,
    pub repo: Option<String>,
    pub heads: Vec<String>,
    pub search: Option<String>,
    pub state: bool,
    pub looped: bool,
}

impl GhRead {
    /// The JSON the TypeScript store holds, keys in its order.
    fn to_json(&self) -> Value {
        let mut msg = Map::new();

        msg.insert("kind".into(), json!(self.kind));
        msg.insert("numbers".into(), json!(self.numbers));
        msg.insert("heads".into(), json!(self.heads));
        msg.insert("state".into(), json!(self.state));
        msg.insert("loop".into(), json!(self.looped));

        if let Some(repo) = &self.repo {
            msg.insert("repo".into(), json!(repo));
        }

        if let Some(search) = &self.search {
            msg.insert("search".into(), json!(search));
        }

        Value::Object(msg)
    }

    /// A read from a stored record; one that is not shaped like it reads as an empty one of its kind.
    fn from_json(value: &Value) -> Self {
        let strings = |key_k: &str| -> Vec<String> {
            value
                .get(key_k)
                .and_then(Value::as_array)
                .map_or_default(|line| {
                    line.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
        };

        Self {
            kind: value
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            numbers: value
                .get("numbers")
                .and_then(Value::as_array)
                .map_or_default(|line| line.iter().filter_map(Value::as_u64).collect()),
            repo: value.get("repo").and_then(Value::as_str).map(str::to_owned),
            heads: strings("heads"),
            search: value
                .get("search")
                .and_then(Value::as_str)
                .map(str::to_owned),
            state: value.get("state").and_then(Value::as_bool).unwrap_or(false),
            looped: value.get("loop").and_then(Value::as_bool).unwrap_or(false),
        }
    }
}

fn unquote(text_s: &str) -> &str {
    let mut chars = text_s.chars();

    match (chars.next(), chars.next_back()) {
        (Some(arg @ ('"' | '\'')), Some(other)) if arg == other && text_s.len() >= 2 => text_s
            .get(1..text_s.len().saturating_sub(1))
            .unwrap_or(text_s),
        _ => text_s,
    }
}

fn digits(text_s: &str) -> Option<u64> {
    (!text_s.is_empty() && text_s.bytes().all(|other| other.is_ascii_digit()))
        .then(|| text_s.parse().ok())
        .flatten()
}

/// Push `from..=to` when both ends parsed, stopping at 200 numbers in all.
fn push_span(out: &mut Vec<u64>, from: Option<u64>, to: Option<u64>) {
    let (Some(from), Some(to)) = (from, to) else {
        return;
    };
    let mut count = from;
    while count <= to && out.len() < 200 {
        out.push(count);
        count = count.saturating_add(1);
    }
}

/// The numbers a loop's list names: `for n in 1 2 3`, `{4..9}`, `$(seq 4 9)`.
#[must_use]
pub fn loop_numbers(cmd: &str) -> Vec<u64> {
    let Some(msg) = FOR_LIST.find(cmd) else {
        return vec![];
    };
    let list = group(&msg, cmd, 1).unwrap_or_default();
    let mut out: Vec<u64> = Vec::new();
    let spaced = replace_with(&SUBST, list, true, |_| " ".to_owned());

    for tok in words(&spaced) {
        if let Some(result) = RANGE.find(tok) {
            let from = group(&result, tok, 1).and_then(digits);
            let to = group(&result, tok, 2).and_then(digits);
            push_span(&mut out, from, to);
        } else if let Some(count) = digits(tok.strip_prefix('#').unwrap_or(tok)) {
            out.push(count);
        }
    }

    if let Some(text_s) = SEQ.find(list) {
        let from = group(&text_s, list, 1).and_then(digits);
        let to = group(&text_s, list, 2).and_then(digits);
        push_span(&mut out, from, to);
    }

    out
}

/// What a token's key names, when it is one of the `--repo`, `--head`, `--search` spellings, and the value it carries.
fn named_option<'a>(ticket: &'a str, next: Option<&'a str>) -> Option<(&'static str, &'a str)> {
    for (name, short) in [("repo", "-R"), ("head", "-H"), ("search", "-S")] {
        let long = format!("--{name}");

        if ticket == long || ticket == short {
            return Some((name, next.unwrap_or_default()));
        }

        if let Some(value) = ticket.strip_prefix(&format!("{long}=")) {
            return Some((name, value));
        }
    }

    None
}

/// What the tokens of one read's arguments name.
#[derive(Default)]
struct ReadArgs {
    numbers: Vec<u64>,
    heads: Vec<String>,
    repo: Option<String>,
    search: Option<String>,
}

/// The number a ticket token names: `12`, `#12` or an issue or pull URL.
fn ticket_number(ticket: &str) -> Option<u64> {
    digits(ticket.strip_prefix('#').unwrap_or(ticket)).or_else(|| {
        URL_NUMBER
            .find(ticket)
            .and_then(|unit| group(&unit, ticket, 1))
            .and_then(digits)
    })
}

impl ReadArgs {
    /// Reads one token of the arguments, with the token after it.
    fn take(&mut self, ticket: &str, next: Option<&str>, list: bool) {
        match named_option(ticket, next) {
            Some(("repo", value)) => self.repo = Some(unquote(value).to_owned()),
            Some(("head", value)) => self.heads.push(unquote(value).to_owned()),
            Some((_, value)) => self.search = Some(unquote(value).to_owned()),
            None if !ticket.starts_with('-') && self.numbers.is_empty() && !list => {
                self.numbers.extend(ticket_number(ticket));
            }
            None => {}
        }
    }
}

/// The arguments of one read. `raw` is the command as typed, for quoted search text.
fn parse_read_args(args: &str, raw: &str, list: bool) -> ReadArgs {
    let tokens: Vec<&str> = words(trim(args))
        .map(|ticket| ticket.trim_end_matches(['\'', '"']))
        .collect();
    let mut parsed = ReadArgs::default();

    for (idx, ticket) in tokens.iter().enumerate() {
        parsed.take(ticket, tokens.get(idx.saturating_add(1)).copied(), list);
    }

    // a quoted search has spaces the word split above cut: read it from the command as typed
    if parsed.search.is_some()
        && let Some(query) = QUOTED_SEARCH
            .find(raw)
            .and_then(|query| group(&query, raw, 1))
    {
        parsed.search = Some(unquote(query).to_owned());
    }

    parsed
}

/// The read one `gh issue|pr` match runs, or `None` for one that only opens a browser, comments or watches.
fn read_of(msg: &Match, view: &str, raw: &str, loop_nums: Option<&[u64]>) -> Option<GhRead> {
    let kind = format!(
        "{} {}",
        group(msg, view, 1).unwrap_or_default(),
        group(msg, view, 2).unwrap_or_default()
    );
    let args = group(msg, view, 3).unwrap_or_default();

    if is_match(&SKIP_FLAGS, &format!(" {args} ")) {
        return None;
    }

    let list = kind == "pr list" || kind == "issue list";
    let parsed = parse_read_args(args, raw, list);
    let numbers = match loop_nums {
        Some(nums) if parsed.numbers.is_empty() => nums.to_vec(),
        _ => parsed.numbers,
    };

    Some(GhRead {
        kind,
        numbers,
        repo: parsed.repo.filter(|result| !result.is_empty()),
        heads: parsed
            .heads
            .into_iter()
            .filter(|handle| !handle.is_empty())
            .collect(),
        search: parsed.search.filter(|text_s| !text_s.is_empty()),
        state: is_match(&STATE_FIELDS, args),
        looped: loop_nums.is_some(),
    })
}

/// The read one `gh search` match runs.
fn search_read(msg: &Match, view: &str, looped: bool) -> GhRead {
    let rest = group(msg, view, 2).unwrap_or_default();
    let stripped = replace_with(&SEARCH_FLAGS, rest, true, |_| String::new());

    GhRead {
        kind: "search".to_owned(),
        numbers: vec![],
        repo: None,
        heads: vec![],
        search: Some(trim(&stripped).to_owned()).filter(|text_s| !text_s.is_empty()),
        state: false,
        looped,
    }
}

/// The per-item reads `view` (the command with its data dropped) runs. `raw` is the command as typed, for quoted search text.
#[must_use]
pub fn gh_reads(view: &str, raw: &str) -> Vec<GhRead> {
    let looped = is_match(&LOOP, view);
    let loop_nums = looped.then(|| loop_numbers(view));
    let mut out: Vec<GhRead> = READ
        .find_iter(view)
        .filter_map(|msg| read_of(&msg, view, raw, loop_nums.as_deref()))
        .collect();

    out.extend(
        SEARCH
            .find_iter(view)
            .map(|msg| search_read(&msg, view, looped)),
    );
    out
}

fn shown(repo: Option<&String>) -> String {
    repo.map_or_else(String::new, |result| format!(" --repo {result}"))
}

fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

/// The items of `items` once each, in first-seen order.
fn distinct<T: PartialEq>(items: impl Iterator<Item = T>) -> Vec<T> {
    let mut seen: Vec<T> = Vec::new();

    for item in items {
        if !seen.contains(&item) {
            seen.push(item);
        }
    }

    seen
}

/// The item references of `reads`: bare numbers for one repo, `owner/repo#n` for several.
fn bulk_refs(reads: &[GhRead], single: bool) -> Vec<String> {
    distinct(reads.iter().flat_map(|result| {
        result.numbers.iter().map(move |count| {
            if single {
                count.to_string()
            } else {
                format!(
                    "{}#{count}",
                    result.repo.as_deref().unwrap_or("<owner/repo>")
                )
            }
        })
    }))
}

/// The command for `pr list` reads: by head branch when any is named, else by search text.
fn pr_list_command(reads: &[GhRead], repo: &str) -> String {
    let heads = distinct(reads.iter().flat_map(|result| &result.heads));

    if !heads.is_empty() {
        let flags: Vec<String> = heads
            .iter()
            .map(|handle| format!("--head {handle}"))
            .collect();

        return format!("overbridge gh prs {}{repo}", flags.join(" "));
    }

    let search = reads
        .iter()
        .find_map(|result| result.search.as_deref())
        .unwrap_or("<words>");

    format!("overbridge gh prs --search {}{repo}", quoted(search))
}

/// The command for a `pr checks` read.
fn checks_command(first: &GhRead) -> String {
    first
        .numbers
        .first()
        .filter(|count| **count != 0)
        .map_or_else(
            || "overbridge pr checks".to_owned(),
            |count| format!("overbridge pr checks --pr {count}"),
        )
}

/// The one `overbridge` command that replaces `reads`, which are all one kind.
#[must_use]
pub fn bulk_command(reads: &[GhRead]) -> String {
    let Some(first) = reads.first() else {
        return String::new();
    };
    let single = distinct(reads.iter().map(|result| result.repo.as_ref())).len() <= 1;
    let refs = bulk_refs(reads, single);
    let nums = if refs.is_empty() {
        "<n>...".to_owned()
    } else {
        refs.join(" ")
    };
    let repo = if single {
        shown(first.repo.as_ref())
    } else {
        String::new()
    };

    match first.kind.as_str() {
        "pr view" if reads.iter().any(|result| result.state) => {
            format!("overbridge gh pr-state {}{repo}", refs.join(" "))
        }
        "issue view" | "pr view" => format!("overbridge gh issues {nums}{repo}"),
        "pr checks" => checks_command(first),
        "pr list" => pr_list_command(reads, &repo),
        "issue list" => format!(
            "overbridge gh search --type issues {}{repo}",
            quoted(first.search.as_deref().unwrap_or("<words>"))
        ),
        _ => format!(
            "overbridge gh search {}",
            quoted(first.search.as_deref().unwrap_or("<words>"))
        ),
    }
}

const WHY: &str = "one GraphQL call for any number of issues and PRs, served from the server's shared cache with its age shown (--fresh reads live), instead of a network round trip, rate-limit points and transcript space per item";

/// The refusal for per-item reads run in one command, or `None`.
#[must_use]
pub fn loop_refusal(reads: &[GhRead]) -> Option<String> {
    let mut kinds: Vec<&str> = Vec::new();

    for result in reads {
        if !kinds.contains(&result.kind.as_str()) {
            kinds.push(&result.kind);
        }
    }

    for kind in kinds {
        let rs: Vec<GhRead> = reads
            .iter()
            .filter(|result| result.kind == kind)
            .cloned()
            .collect();
        let looped = rs.iter().any(|result| result.looped);
        let per_item = matches!(kind, "issue view" | "pr view" | "pr checks");

        // a loop of lists or a chain of two lists asks for different things: only per-item kinds repeat
        if (looped && kind != "search") || (rs.len() >= 2 && per_item) {
            let how = if looped {
                "in a loop".to_owned()
            } else {
                format!("called {} times in one command", rs.len())
            };

            return Some(format!(
                "gh {kind} {how} is one round trip per item. Read them together: `{}` ({WHY})",
                bulk_command(&rs)
            ));
        }
    }

    None
}

fn file_of(count: &Nudge, ws: &str) -> PathBuf {
    count.dir.join(format!("{ws}.json"))
}

/// The stored record: its read entries and its `nudged` times; one that cannot be read is empty.
fn load(file: &Path) -> (Vec<Value>, Map<String, Value>) {
    let state = std::fs::read_to_string(file)
        .ok()
        .and_then(|ticket| serde_json::from_str::<Value>(&ticket).ok());
    let reads = state
        .as_ref()
        .and_then(|text_s| text_s.get("reads"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let nudged = state
        .as_ref()
        .and_then(|text_s| text_s.get("nudged"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    (reads, nudged)
}

/// Best effort: a record that cannot be written means no nudge next time, never an error.
fn save(file: &Path, reads: &[Value], nudged: &Map<String, Value>) {
    let body = json!({ "reads": reads, "nudged": nudged }).to_string();
    let _written = file
        .parent()
        .is_some_and(|data| std::fs::create_dir_all(data).is_ok())
        && ob_fs::write_atomic(file, body.as_bytes()).is_ok();
}

/// A second per-item read of a kind within the window, in a separate call, is answered once with the bulk command; the retry (and any
/// further call in that window) goes through. Records `reads` either way.
fn sequential_nudge(reads: &[GhRead], ws: &str, count: &Nudge) -> Option<String> {
    let file = file_of(count, ws);
    let (stored, mut nudged) = load(&file);
    let now = count.now_ms;
    let within = |at: u64| now.abs_diff(at) <= count.window_ms || now < at;
    let live: Vec<Value> = stored
        .into_iter()
        .filter(|result| result.get("at").and_then(Value::as_u64).is_some_and(within))
        .collect();
    let prior: Vec<(String, GhRead)> = live
        .iter()
        .map(|result| {
            (
                result
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                GhRead::from_json(result.get("read").unwrap_or(&Value::Null)),
            )
        })
        .collect();
    let mut message: Option<String> = None;

    for read in reads {
        let same: Vec<&GhRead> = prior
            .iter()
            .filter(|(key_k, pred)| *key_k == read.kind && pred.repo == read.repo)
            .map(|(_, pred)| pred)
            .collect();
        let fresh = nudged
            .get(&read.kind)
            .and_then(Value::as_u64)
            .is_none_or(|at| now > at && now.saturating_sub(at) > count.window_ms);

        if !same.is_empty() && fresh && message.is_none() {
            let mut all: Vec<GhRead> = same.into_iter().cloned().collect();

            all.push(read.clone());
            message = Some(format!(
                "a second gh {} within {}s: ask for them together. `{}` ({WHY}). Run the same gh call again if you need exactly that output; this is said once",
                read.kind,
                count.window_ms.saturating_add(500).div_euclid(1000),
                bulk_command(&all)
            ));
            nudged.insert(read.kind.clone(), json!(now));
        }
    }

    let mut kept = live;

    kept.extend(
        reads
            .iter()
            .map(|result| json!({ "kind": result.kind, "at": now, "read": result.to_json() })),
    );

    let from = kept.len().saturating_sub(60);

    save(&file, kept.get(from..).unwrap_or_default(), &nudged);

    message
}

/// The guard's whole decision for `view` (the command with its data dropped) in workspace `ws`: a refusal text, or `None` to allow.
#[must_use]
pub fn gh_nudge(view: &str, raw: &str, ws: &str, count: &Nudge) -> Option<String> {
    let reads = gh_reads(view, raw);

    if reads.is_empty() {
        return None;
    }

    loop_refusal(&reads).or_else(|| sequential_nudge(&reads, ws, count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn nudge(dir: &Path, now_ms: u64) -> Nudge {
        Nudge {
            dir: dir.to_path_buf(),
            window_ms: 120_000,
            now_ms,
        }
    }

    fn read(cmd: &str) -> Vec<GhRead> {
        gh_reads(cmd, cmd)
    }

    #[test]
    fn a_read_names_its_item_repo_and_flags() {
        let result = read("gh pr view #12 --repo o/r --json mergeable");

        assert_eq!(result.len(), 1);
        assert_eq!(result[0].kind, "pr view");
        assert_eq!(result[0].numbers, vec![12]);
        assert_eq!(result[0].repo.as_deref(), Some("o/r"));
        assert!(result[0].state);
        assert_eq!(read("gh pr view 12 --web"), Vec::<GhRead>::new());
        assert_eq!(
            read("gh issue view https://github.com/o/r/issues/7")[0].numbers,
            vec![7]
        );
        assert_eq!(read("gh pr list --head a -H b")[0].heads, vec!["a", "b"]);
    }

    #[test]
    fn a_loop_names_the_numbers_it_runs_over() {
        assert_eq!(
            loop_numbers("for n in 1 2 #3; do gh issue view $n; done"),
            vec![1, 2, 3]
        );
        assert_eq!(loop_numbers("for n in {4..6}; do :; done"), vec![4, 5, 6]);
        assert_eq!(loop_numbers("for n in $(seq 7 8); do :; done"), vec![7, 8]);
        assert_eq!(loop_numbers("for n in {1..999}; do :; done").len(), 200);
        assert_eq!(
            read("for n in 1 2; do gh issue view $n; done")[0].numbers,
            vec![1, 2]
        );
    }

    #[test]
    fn the_bulk_command_replaces_the_reads() {
        let cases = [
            (
                "gh issue view 1; gh issue view 2",
                "overbridge gh issues 1 2",
            ),
            (
                "gh issue view 1 -R o/r; gh issue view 2 -R o/r",
                "overbridge gh issues 1 2 --repo o/r",
            ),
            (
                "gh issue view 1 -R a/b; gh issue view 2 -R c/d",
                "overbridge gh issues a/b#1 c/d#2",
            ),
            (
                "gh pr view 1 --json reviewDecision; gh pr view 2",
                "overbridge gh pr-state 1 2",
            ),
            (
                "gh pr checks 5; gh pr checks 6",
                "overbridge pr checks --pr 5",
            ),
            (
                "gh pr list --head x; gh pr list --head y",
                "overbridge gh prs --head x --head y",
            ),
            (
                "gh pr list --search 'a b'",
                "overbridge gh prs --search \"a b\"",
            ),
            (
                "gh issue list",
                "overbridge gh search --type issues \"<words>\"",
            ),
            (
                "gh search prs foo --limit 3",
                "overbridge gh search \"foo\"",
            ),
        ];

        for (cmd, bulk) in cases {
            assert_eq!(bulk_command(&gh_reads(cmd, cmd)), bulk, "{cmd}");
        }
    }

    #[test]
    fn a_loop_or_a_chain_is_refused_with_the_bulk_command() {
        let looped = loop_refusal(&read("for n in 1 2; do gh issue view $n; done"));
        let chain = loop_refusal(&read("gh pr view 1; gh pr view 2"));

        assert_eq!(
            looped.as_deref(),
            Some(format!("gh issue view in a loop is one round trip per item. Read them together: `overbridge gh issues 1 2` ({WHY})").as_str())
        );
        assert!(chain.is_some_and(|ch| ch.starts_with("gh pr view called 2 times in one command")));
        assert_eq!(loop_refusal(&read("gh pr list; gh pr list")), None);
        assert_eq!(loop_refusal(&read("gh pr view 1")), None);
    }

    #[test]
    fn a_second_read_is_answered_once() {
        let dir = tempfile::tempdir().unwrap();
        let first = gh_nudge(
            "gh issue view 1",
            "gh issue view 1",
            "ws1",
            &nudge(dir.path(), 1_000),
        );
        let second = gh_nudge(
            "gh issue view 2",
            "gh issue view 2",
            "ws1",
            &nudge(dir.path(), 5_000),
        );
        let third = gh_nudge(
            "gh issue view 3",
            "gh issue view 3",
            "ws1",
            &nudge(dir.path(), 9_000),
        );

        assert_eq!(first, None);
        assert_eq!(
            second.as_deref(),
            Some(format!("a second gh issue view within 120s: ask for them together. `overbridge gh issues 1 2` ({WHY}). Run the same gh call again if you need exactly that output; this is said once").as_str())
        );
        assert_eq!(third, None);
    }

    /// The record the TypeScript guard would hold: one `issue view` read at `at`, and the last nudge at `nudged`.
    fn seed(dir: &Path, at: u64, nudged: Option<u64>) {
        let nudged = nudged.map_or_else(|| json!({}), |count| json!({ "issue view": count }));
        let read = json!({ "kind": "issue view", "numbers": [1], "heads": [], "state": false, "loop": false });
        let record = json!({ "reads": [{ "kind": "issue view", "at": at, "read": read }], "nudged": nudged });

        std::fs::write(dir.join("ws1.json"), record.to_string()).unwrap();
    }

    #[rstest]
    #[case::read_on_the_edge(80_000, None, true)]
    #[case::read_just_outside(79_999, None, false)]
    #[case::nudge_on_the_edge(150_000, Some(80_000), false)]
    #[case::nudge_just_outside(150_000, Some(79_999), true)]
    fn the_window_and_the_said_once_cooldown_end_at_the_millisecond(
        #[case] read_at: u64,
        #[case] nudged: Option<u64>,
        #[case] says: bool,
    ) {
        let dir = tempfile::tempdir().unwrap();

        seed(dir.path(), read_at, nudged);

        assert_eq!(
            gh_nudge(
                "gh issue view 2",
                "gh issue view 2",
                "ws1",
                &nudge(dir.path(), 200_000)
            )
            .is_some(),
            says
        );
    }

    #[test]
    fn the_window_forgets_old_reads() {
        let dir = tempfile::tempdir().unwrap();

        assert_eq!(
            gh_nudge(
                "gh pr view 1",
                "gh pr view 1",
                "ws1",
                &nudge(dir.path(), 1_000),
            ),
            None
        );

        assert_eq!(
            gh_nudge(
                "gh pr view 2",
                "gh pr view 2",
                "ws1",
                &nudge(dir.path(), 200_000)
            ),
            None
        );
        assert_eq!(
            gh_nudge(
                "gh pr view 3",
                "gh pr view 3",
                "ws2",
                &nudge(dir.path(), 201_000)
            ),
            None
        );
    }

    #[test]
    fn the_store_is_the_file_the_typescript_guard_writes() {
        let dir = tempfile::tempdir().unwrap();

        assert_eq!(
            gh_nudge(
                "gh pr view 4 --repo o/r",
                "gh pr view 4 --repo o/r",
                "ws1",
                &nudge(dir.path(), 1_000),
            ),
            None
        );

        assert_eq!(
            std::fs::read_to_string(dir.path().join("ws1.json")).unwrap(),
            r#"{"reads":[{"kind":"pr view","at":1000,"read":{"kind":"pr view","numbers":[4],"heads":[],"state":false,"loop":false,"repo":"o/r"}}],"nudged":{}}"#
        );
    }

    #[test]
    fn a_record_that_cannot_be_read_means_no_nudge() {
        let dir = tempfile::tempdir().unwrap();

        std::fs::write(dir.path().join("ws1.json"), "{not json").unwrap();

        assert_eq!(
            gh_nudge("gh pr view 1", "gh pr view 1", "ws1", &nudge(dir.path(), 1)),
            None
        );
    }
}
