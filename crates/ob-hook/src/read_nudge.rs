//! After-the-call advice for a Bash command that only reads part of a named file, or has a native
//! answer. Never blocks. Pure over `shell_view` text and an injected store (`<meta>/read-nudge/<ws>.json`).

use ob_shellview::Vocabulary;
use std::fs;
use std::sync::LazyLock;

use ob_shellview::{cd_target, js};
use regress::Regex;
use serde_json::{Map, Value};

use crate::fspath::{join, normalize};
use crate::util::{plain_dir, test};

/// What `head` and `tail` print with no count.
const DEFAULT_LINES: i64 = 10;

/// `rg -C` radius when the `sed -n` range is unknown.
const DEFAULT_CONTEXT: i64 = 3;

/// How long a search stays in mind for a `sed -n` on the same file.
pub(crate) const WINDOW_MS: u64 = 5 * 60_000;

/// rg/grep flags that take a value, so the value is not the pattern or a file.
const VALUE_FLAGS: &[&str] = &[
    "-A",
    "-B",
    "-C",
    "-g",
    "-e",
    "-t",
    "-m",
    "-j",
    "-f",
    "--glob",
    "--type",
    "--regexp",
    "--max-count",
    "--context",
    "--after-context",
    "--before-context",
];

const ADVICE_ONLY: &str = "Advice only";

const RG_WHY: &str = "rg -C returns the match with its surroundings in one call";

const WRAPPER_WHY: &str = "a `bash -c` wrapper adds nothing. Bash and the REPL's `$` run pipes, `&&` and `cd` themselves, and `$`'s `.cwd(dir)` sets the folder";

const SLEEP_WHY: &str = "a sleep holds the call open and polls blind";

/// A sleep shorter than this many time units is pacing, not a poll.
const MIN_SLEEP_UNITS: f64 = 1.0;

/// A word the shell would expand or run, so it is no plain file name.
static SHELL_SYNTAX: LazyLock<Regex> = LazyLock::new(|| js::re(r"[$\x60*?{}]", ""));
static REDIRECT: LazyLock<Regex> = LazyLock::new(|| js::re(r"[<>&]", ""));
static TOKEN: LazyLock<Regex> = LazyLock::new(|| js::re(r#""(?:[^"\\]|\\.)*"|'[^']*'|\S+"#, ""));
static PRINT_PART: LazyLock<Regex> = LazyLock::new(|| js::re(r"^(?:\d+|\$)(?:,(?:\d+|\$))?p$", ""));
static PRINT_RANGE: LazyLock<Regex> = LazyLock::new(|| js::re(r"^(\d+)(?:,(\d+))?p$", ""));
static SED_IN_PLACE: LazyLock<Regex> = LazyLock::new(|| js::re(r"^-[a-zA-Z]*i", ""));
static SED_FLAGS: LazyLock<Regex> = LazyLock::new(|| js::re(r"^-[a-zA-Z]+$", ""));
static SED_EDIT_FLAG: LazyLock<Regex> = LazyLock::new(|| js::re(r"[ef]", ""));
static COUNT_N: LazyLock<Regex> = LazyLock::new(|| js::re(r"^-n(\d+)$", ""));
static COUNT_LINES: LazyLock<Regex> = LazyLock::new(|| js::re(r"^--lines=(\d+)$", ""));
static COUNT_DASH: LazyLock<Regex> = LazyLock::new(|| js::re(r"^-(\d+)$", ""));
static COUNT_VALUE: LazyLock<Regex> = LazyLock::new(|| js::re(r"^(\+?)(\d+)$", ""));
static FOLLOW: LazyLock<Regex> =
    LazyLock::new(|| js::re(r"^-[fF]$|^--follow|^-c$|^--bytes|^-[a-zA-Z]*f", ""));
static CAT_FLAGS: LazyLock<Regex> = LazyLock::new(|| js::re(r"^-[nbsAET]+$", ""));
static SHELL_C: LazyLock<Regex> = LazyLock::new(|| js::re(r"^-[a-z]*c$", ""));
static LEAD: LazyLock<Regex> = LazyLock::new(|| js::re(r"^(?:do|then|else)\s+", ""));
static SLEEP: LazyLock<Regex> =
    LazyLock::new(|| js::re(r"^sleep\s+(\d+(?:\.\d+)?)[smh]?(?:\s|$)", ""));
static PYTHON_INLINE: LazyLock<Regex> =
    LazyLock::new(|| js::re(r"^python3?\s+(?:-c\b|-(?:\s|$))", ""));
static GH_API: LazyLock<Regex> = LazyLock::new(|| js::re(r"^gh\s+api\b", ""));
static GH_API_THREADS: LazyLock<Regex> =
    LazyLock::new(|| js::re(r"reviewThreads|pulls\/[^\s/]+\/(?:reviews|comments)", ""));
static GIT_STATUS: LazyLock<Regex> = LazyLock::new(|| js::re(r"^git\s+status\b", ""));
static GIT_STATUS_SHORT: LazyLock<Regex> =
    LazyLock::new(|| js::re(r"\s(?:-[a-z]*s[a-z]*|--short|--porcelain)(?:\s|$)", ""));
static GH_RUN_VIEW: LazyLock<Regex> = LazyLock::new(|| js::re(r"^gh\s+run\s+view\b(.*)$", ""));
static GH_RUN_LOG: LazyLock<Regex> = LazyLock::new(|| js::re(r"--log(?:-failed)?\b", ""));
static GH_RUN_JSON: LazyLock<Regex> = LazyLock::new(|| js::re(r"--json\b", ""));
static OUTPUT_PATH: LazyLock<Regex> = LazyLock::new(|| js::re(r"^([^\s:]+):\d+[:-]", ""));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Cat,
    Head,
    Tail,
    SedPrint,
}

impl Kind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Cat => "cat",
            Self::Head => "head",
            Self::Tail => "tail",
            Self::SedPrint => "sed -n",
        }
    }
}

#[derive(Debug)]
struct FileRead {
    kind: Kind,
    files: Vec<String>,
    /// 1-based first line, when the command names one.
    from: Option<i64>,
    /// Lines wanted, when the command names a count.
    lines: Option<i64>,
}

fn unquote(word: &str) -> String {
    let mut chars = word.chars();

    match (chars.next(), word.chars().next_back()) {
        (Some(first @ ('"' | '\'')), Some(last)) if first == last && word.chars().count() >= 2 => {
            chars.next_back();
            chars.as_str().to_owned()
        }
        _ => word.to_owned(),
    }
}

fn is_file(word: &str) -> bool {
    !word.is_empty() && word != "-" && !word.starts_with('-') && !test(&SHELL_SYNTAX, word)
}

fn tokens(segment: &str) -> Vec<String> {
    TOKEN
        .find_iter(segment)
        .map(|found| unquote(js::sub(segment, found.start(), found.end())))
        .collect()
}

fn base_name(cmd: &str) -> &str {
    cmd.rfind('/').map_or(cmd, |index| {
        cmd.get(index.saturating_add(1)..).unwrap_or("")
    })
}

fn number(text: &str) -> Option<i64> {
    text.parse().ok()
}

/// A sed script that only prints lines: `10,20p`, `5p`, `$p`, `1p;5p`. `Some((from, lines))` is one range, `Some((None, None))` is any other print.
fn print_script(script: &str) -> Option<(Option<i64>, Option<i64>)> {
    let parts: Vec<&str> = script
        .split(';')
        .map(js::trim)
        .filter(|part| !part.is_empty())
        .collect();

    if parts.is_empty() || !parts.iter().all(|part| test(&PRINT_PART, part)) {
        return None;
    }

    let first = parts.first().copied().unwrap_or("");
    let single = if parts.len() == 1 {
        PRINT_RANGE.find(first)
    } else {
        None
    };
    let Some(found) = single else {
        return Some((None, None));
    };
    let start = number(js::group(&found, first, 1).unwrap_or(""))?;
    let lines = js::group(&found, first, 2).map_or(Some(1), |end| {
        number(end).map(|err| err.saturating_sub(start).saturating_add(1))
    })?;

    // a reversed range prints one line
    Some((Some(start), Some(lines.max(1))))
}

fn sed_read(args: &[String]) -> Option<FileRead> {
    let mut quiet = false;
    let mut script: Option<&String> = None;
    let mut rest: Vec<String> = Vec::new();

    for arg in args {
        if matches!(arg.as_str(), "-n" | "--quiet" | "--silent") {
            quiet = true;
        } else if test(&SED_IN_PLACE, arg)
            || arg == "--in-place"
            || arg.starts_with("--in-place=")
            || matches!(arg.as_str(), "-f" | "-e" | "-s")
        {
            return None;
        } else if test(&SED_FLAGS, arg) {
            // -n combined with other flags that do not edit, such as -nE
            if !arg.contains('n') || test(&SED_EDIT_FLAG, arg) {
                return None;
            }

            quiet = true;
        } else if arg.starts_with('-') {
            return None;
        } else if script.is_none() {
            script = Some(arg);
        } else {
            rest.push(arg.clone());
        }
    }

    let files: Vec<String> = rest.iter().filter(|fmt| is_file(fmt)).cloned().collect();
    let script = script?;

    if !quiet || files.is_empty() || files.len() != rest.len() {
        return None;
    }

    let (from, lines) = print_script(script)?;

    Some(FileRead {
        kind: Kind::SedPrint,
        files,
        from,
        lines,
    })
}

/// The line window of a `head` or `tail`: how many lines, and the line a `tail -n +N` starts at.
#[derive(Default)]
struct Window {
    lines: Option<i64>,
    from: Option<i64>,
}

impl Window {
    /// Reads the value after `-n`; `None` when it is not a count.
    fn set_count(&mut self, kind: Kind, next: &str) -> Option<()> {
        let found = COUNT_VALUE.find(next)?;
        let value = number(js::group(&found, next, 2).unwrap_or(""))?;

        // `tail -n +N` starts at line N
        if js::group(&found, next, 1).is_some_and(|part| !part.is_empty()) && kind == Kind::Tail {
            self.from = Some(value);
        } else {
            self.lines = Some(value);
        }

        Some(())
    }
}

/// The count an argument like `-5` or `--lines=5` carries.
fn inline_count(arg: &str) -> Option<i64> {
    [&COUNT_N, &COUNT_LINES, &COUNT_DASH].iter().find_map(|re| {
        re.find(arg)
            .and_then(|found| js::group(&found, arg, 1).and_then(number))
    })
}

/// Whether a flag changes what `head` or `tail` reads beyond the window.
fn is_other_flag(arg: &str) -> bool {
    test(&FOLLOW, arg) || (arg.starts_with('-') && arg != "-q" && arg != "-v")
}

fn head_tail(kind: Kind, args: &[String]) -> Option<FileRead> {
    let mut window = Window::default();
    let mut files: Vec<String> = Vec::new();
    let mut iter = args.iter();

    while let Some(arg) = iter.next() {
        if arg == "-n" || arg == "--lines" {
            window.set_count(kind, iter.next().map_or("", String::as_str))?;
        } else if let Some(count) = inline_count(arg) {
            window.lines = Some(count);
        } else if is_other_flag(arg) {
            return None;
        } else if !arg.starts_with('-') {
            files.push(arg.clone());
        }
    }

    if files.is_empty() || !files.iter().all(|fmt| is_file(fmt)) {
        return None;
    }

    Some(FileRead {
        kind,
        files,
        from: if kind == Kind::Head {
            Some(1)
        } else {
            window.from
        },
        lines: window
            .from
            .is_none()
            .then(|| window.lines.unwrap_or(DEFAULT_LINES)),
    })
}

/// The plain file read one simple command (no pipes) makes, or `None`.
fn file_read(segment: &str) -> Option<FileRead> {
    if test(&REDIRECT, segment) || segment.contains('|') {
        return None;
    }

    let words = tokens(segment);
    let (cmd, args) = words.split_first()?;

    match base_name(cmd) {
        "cat" => {
            let flags: Vec<&String> = args.iter().filter(|arg| arg.starts_with('-')).collect();
            let files: Vec<String> = args
                .iter()
                .filter(|arg| !arg.starts_with('-'))
                .cloned()
                .collect();

            (!files.is_empty()
                && files.iter().all(|fmt| is_file(fmt))
                && flags.iter().all(|fmt| test(&CAT_FLAGS, fmt)))
            .then_some(FileRead {
                kind: Kind::Cat,
                files,
                from: None,
                lines: None,
            })
        }
        "head" => head_tail(Kind::Head, args),
        "tail" => head_tail(Kind::Tail, args),
        "sed" => sed_read(args),
        _ => None,
    }
}

/// The files a `rg` or `grep` segment names (the first non-flag word is the pattern); `None` when it is no search.
fn search_of(segment: &str) -> Option<Vec<String>> {
    if test(&REDIRECT, segment) {
        return None;
    }

    let first = segment.split('|').next().unwrap_or("");
    let words = tokens(first);
    let (cmd, args) = words.split_first()?;

    if !matches!(base_name(cmd), "rg" | "grep") {
        return None;
    }

    let mut positional: Vec<&String> = Vec::new();
    // `-e`/`-f` give the pattern, so every positional word is a file
    let mut pattern_given = false;
    let mut iter = args.iter();

    while let Some(arg) = iter.next() {
        if VALUE_FLAGS.contains(&arg.as_str()) {
            if matches!(arg.as_str(), "-e" | "-f" | "--regexp") {
                pattern_given = true;
            }

            iter.next();
        } else if !arg.starts_with('-') {
            positional.push(arg);
        }
    }

    Some(
        positional
            .into_iter()
            .skip(usize::from(!pattern_given))
            .filter(|fmt| is_file(fmt))
            .cloned()
            .collect(),
    )
}

/// The files a search's output named, from `path:line:text` lines.
pub(crate) fn paths_in_output(stdout: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();

    for line in stdout.split('\n').take(200) {
        if let Some(found) = OUTPUT_PATH.find(line)
            && let Some(path) = js::group(&found, line, 1)
            && !out.iter().any(|part| part == path)
        {
            out.push(path.to_owned());
        }

        if out.len() >= 20 {
            break;
        }
    }

    out
}

/// The script a `bash -c '...'` (or `sh`, `zsh`, `-lc`) segment runs, or `None` when the segment is no such wrapper.
fn wrapped_script(segment: &str) -> Option<String> {
    let words = tokens(segment);
    let [cmd, flag, script] = words.as_slice() else {
        return None;
    };

    // anything after the script (a redirect, a pipe, `$0` and arguments) is context the unwrapped script would lose
    (matches!(base_name(cmd), "bash" | "sh" | "zsh") && test(&SHELL_C, flag) && !script.is_empty())
        .then(|| script.clone())
}

/// Advice for a segment that is a habit with a native answer, not a file read: a sleep poll, an inline python script, `gh run view` logs.
fn habit_advice(segment: &str, vocabulary: Vocabulary) -> Option<String> {
    let seg = js::replace_with(&LEAD, segment, false, |_| String::new());
    let seg = seg.as_str();

    if let Some(found) = SLEEP.find(seg)
        && js::group(&found, seg, 1)
            .and_then(|number| number.parse::<f64>().ok())
            .is_some_and(|number| number >= MIN_SLEEP_UNITS)
    {
        return Some(format!(
            "`sleep` in a Bash call: {SLEEP_WHY}. To wait for a result, use `Monitor` (a bounded loop over the `pr_checks` tool), run the work in the background, or end your turn after `overbridge wait <workspace> --until <condition>`. {ADVICE_ONLY}"
        ));
    }

    if test(&PYTHON_INLINE, seg) {
        return Some(format!(
            "inline `python3`. To change a file, use the Edit tool (several exact-string edits in one call) or `edit(path, [[old, new], ...])` in a REPL. Both fail on zero or several matches. To read JSON, use `jq`. {ADVICE_ONLY}"
        ));
    }

    if test(&GH_API, seg) && test(&GH_API_THREADS, seg) {
        return Some(format!(
            "to read a PR's review threads or reviews, use the `pr_context` tool, not `gh api`. One call returns unresolved threads (id, author, bot, text, path, line), reviews, failing checks and conflict facts from the server's cache (`fresh` re-reads GitHub). {ADVICE_ONLY}"
        ));
    }

    if test(&GIT_STATUS, seg) && test(&GIT_STATUS_SHORT, seg) {
        return Some(format!(
            "`git status --short`: the `status` tool (`mcp__overbridge__status {{}}`) lists `dirty` and, for a dirty worktree, `changed` (porcelain lines) with the claim, head and PR. {ADVICE_ONLY}"
        ));
    }

    if test(&GH_API, seg) {
        let reads: Vec<_> = ob_guard::log_reads::log_reads(seg, vocabulary)
            .into_iter()
            .map(|read| ob_guard::log_reads::LogRead { repo: None, ..read })
            .collect();

        if !reads.is_empty() {
            return Some(format!(
                "`gh api .../logs` prints the whole log. `{}` returns the failing step's end of a repo this workspace holds. {ADVICE_ONLY}",
                ob_guard::log_reads::logs_commands(&reads, "<repo>")
            ));
        }
    }

    let run = GH_RUN_VIEW.find(seg)?;
    let rest = js::group(&run, seg, 1).unwrap_or("");

    if test(&GH_RUN_LOG, rest) {
        return Some(format!(
            "`gh run view --log` prints every line of every job. `overbridge ci logs [--pr n | --run id | --job id] --failed --tail 80` returns the failing step's end. {ADVICE_ONLY}"
        ));
    }

    test(&GH_RUN_JSON, rest).then(|| format!("polling `gh run view --json` per run. the `pr_checks` tool reads every check of a PR from the server's batch (no per-run `gh` call). {ADVICE_ONLY}"))
}

/// The Read call that replaces `r`.
fn read_advice(read: &FileRead) -> String {
    let target = if read.files.len() > 1 {
        "each file".to_owned()
    } else {
        format!("`{}`", read.files.first().map_or("", String::as_str))
    };
    let lines = read.lines.unwrap_or(0);

    match read.kind {
        Kind::Cat => format!("Read {target} with the Read tool (add offset and limit for a part)"),
        Kind::Head => format!("Read {target} with offset 1, limit {lines}"),
        Kind::Tail => read.from.map_or_else(
            || {
                format!(
                    "Read {target} with the Read tool: offset near the end, limit {lines} (Read reports the line count)"
                )
            },
            |from| format!("Read {target} with offset {from}"),
        ),
        Kind::SedPrint => read.from.map_or_else(
            || format!("Read {target} with the Read tool (offset, limit)"),
            |from| {
                format!(
                    "Read {target} with offset {from}, limit {}",
                    read.lines.unwrap_or(1)
                )
            },
        ),
    }
}

/// The `rg -C` radius that covers a `sed -n` range: half the range each side.
fn context_around(lines: Option<i64>) -> i64 {
    lines.map_or(DEFAULT_CONTEXT, |lines| (lines / 2).max(1))
}

/// Consume the char at `index` inside a `open` quote (plus the escaped one after a backslash in `"`); the quote still open afterwards.
fn quoted_step(chars: &[char], index: &mut usize, open: char, cur: &mut String) -> Option<char> {
    let &ch = chars.get(*index)?;
    cur.push(ch);

    if ch == '\\' && open == '"' {
        *index = index.saturating_add(1);

        if let Some(&next) = chars.get(*index) {
            cur.push(next);
        }

        return Some(open);
    }

    (ch != open).then_some(open)
}

/// `cmd` cut at the separators (`&&`, `||`, `;`, newline) that sit outside quotes; a single `|` stays, so a pipeline is one segment.
pub(crate) fn segments(cmd: &str) -> Vec<String> {
    if let Some(pieces) = ob_shellview::command_pieces(cmd, false) {
        return pieces.into_iter().map(str::to_owned).collect();
    }

    let chars: Vec<char> = cmd.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut quote: Option<char> = None;
    let mut cur = String::new();
    let mut index = 0;

    while let Some(&ch) = chars.get(index) {
        if let Some(open) = quote {
            quote = quoted_step(&chars, &mut index, open, &mut cur);
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
            cur.push(ch);
        } else if ch == ';'
            || ch == '\n'
            || (ch == '&' && chars.get(index.saturating_add(1)) == Some(&'&'))
            || (ch == '|' && chars.get(index.saturating_add(1)) == Some(&'|'))
        {
            out.push(std::mem::take(&mut cur));

            if ch == '&' || ch == '|' {
                index = index.saturating_add(1);
            }
        } else {
            cur.push(ch);
        }

        index = index.saturating_add(1);
    }

    out.push(cur);

    out.iter()
        .map(|text| js::trim(text))
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `file` as the command's directory `dir` sees it, so the same text in two directories is two files.
fn placed(dir: &str, file: &str) -> String {
    if file.starts_with('/') {
        normalize(file)
    } else {
        normalize(&join(&[if dir.is_empty() { "." } else { dir }, file]))
    }
}

/// What one command did: the advice for its plain reads, and whether (and where) it searched.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Scan {
    pub(crate) advice: Option<String>,
    /// Files this command's searches named or printed, placed in the directory each ran in.
    pub(crate) searched: Vec<String>,
    pub(crate) ran: bool,
}

struct Walk<'a> {
    vocabulary: Vocabulary,
    prior: &'a [String],
    output: &'a [String],
    advice: Vec<String>,
    searched: Vec<String>,
    ran: bool,
    wrapper: bool,
}

impl Walk<'_> {
    /// Record `files` and the search output as searched from `dir`, once each.
    fn note_searched(&mut self, dir: &str, files: &[String]) {
        for fmt in files.iter().chain(self.output) {
            let at = placed(dir, fmt);

            if !self.searched.contains(&at) {
                self.searched.push(at);
            }
        }
    }

    /// The first of `files` (read from `dir`) that an earlier command or search already named.
    fn seen_file<'f>(&self, dir: &str, files: &'f [String]) -> Option<&'f String> {
        files.iter().find(|fmt| {
            let at = placed(dir, fmt);

            self.prior.contains(&at) || self.searched.contains(&at)
        })
    }

    /// Scan `list` starting in `start`; a wrapper's script runs in its own copy of the directory, so a `cd` inside it never reaches the outer commands.
    fn walk(&mut self, list: &[String], start: &str) {
        let mut dir = start.to_owned();

        for segment in list {
            if let Some(inner) = wrapped_script(segment) {
                self.walk(&segments(&inner), &dir);
                self.wrapper = true;

                continue;
            }

            if let Some(cd) = cd_target(segment) {
                dir = placed(&dir, &cd);

                continue;
            }

            if let Some(files) = search_of(segment) {
                self.ran = true;

                self.note_searched(&dir, &files);

                continue;
            }

            if let Some(habit) = habit_advice(segment, self.vocabulary) {
                self.advice.push(habit);

                continue;
            }

            let Some(read) = file_read(segment) else {
                continue;
            };
            let hit = (read.kind == Kind::SedPrint)
                .then(|| self.seen_file(&dir, &read.files))
                .flatten();

            if let Some(hit) = hit {
                self.advice.push(format!(
                    "`sed -n` on `{hit}` right after a search of it. Add context to the search instead, `rg -n -C {} <pattern> {hit}` (or -A/-B) ({RG_WHY})",
                    context_around(read.lines)
                ));
            } else {
                self.advice.push(format!(
                    "`{}` only reads {}: {}. {ADVICE_ONLY}",
                    read.kind.as_str(),
                    if read.files.len() > 1 {
                        "files"
                    } else {
                        "a file"
                    },
                    read_advice(&read)
                ));
            }
        }
    }
}

/// Scan one Bash command (`view` as `shell_view` reads it). `prior` are the files recent searches covered; `output` the paths the
/// command's output printed, which count for any read after its first search.
pub(crate) fn scan(
    view: &str,
    prior: &[String],
    output: &[String],
    vocabulary: Vocabulary,
) -> Scan {
    let mut word = Walk {
        vocabulary,
        prior,
        output,
        advice: Vec::new(),
        searched: Vec::new(),
        ran: false,
        wrapper: false,
    };

    word.walk(&segments(view), "");

    let advice = (!word.advice.is_empty()).then(|| {
        let tail = if word.wrapper {
            format!(". Also drop the wrapper: {WRAPPER_WHY}")
        } else {
            String::new()
        };

        format!("{}{tail}", word.advice.join(". "))
    });

    Scan {
        advice,
        searched: word.searched,
        ran: word.ran,
    }
}

fn trim_slash(dir: &str) -> String {
    if dir.len() > 1 {
        dir.trim_end_matches('/').to_owned()
    } else {
        dir.to_owned()
    }
}

/// Advice for a leading `cd` into the folder the session already runs in.
pub(crate) fn cd_advice(view: &str, cwd: &str) -> Option<String> {
    let all = segments(view);
    let (first, rest) = all.split_first()?;
    let target = cd_target(first)?;

    if rest.is_empty() || !cwd.starts_with('/') {
        return None;
    }

    let here = trim_slash(&normalize(cwd));
    let dir = trim_slash(&if target.starts_with('/') {
        normalize(&target)
    } else {
        join(&[&here, &target])
    });

    (dir == here).then(|| {
        format!(
            "`cd {target}` is this session's start folder, where Bash and the REPL's `$` already run. Drop the `cd`. In a REPL, also drop `.cwd(...)` for this folder, because `$` turns it into this `cd` prefix. For another folder, give the tool the path instead: `git -C <dir>`, `overbridge check <repo> --dir <path>`, `rg <pattern> <path>`. {ADVICE_ONLY}"
        )
    })
}

/// A workspace's recent `searches` entries, kept as read so extra fields survive.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ReadState {
    pub(crate) searches: Vec<Value>,
}

impl ReadState {
    pub(crate) fn to_json(&self) -> Value {
        let mut map = Map::new();

        map.insert("searches".into(), Value::Array(self.searches.clone()));
        Value::Object(map)
    }
}

pub(crate) trait ReadDeps {
    fn load(&self) -> Option<ReadState>;
    fn save(&self, state: &ReadState);
    fn now(&self) -> u64;
    fn window_ms(&self) -> u64;
}

fn at_of(entry: &Value) -> Option<u64> {
    entry.get("at").and_then(Value::as_u64)
}

fn files_of(entry: &Value) -> Vec<String> {
    entry
        .get("files")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |files| {
            files
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
}

/// The hook's whole decision for one finished Bash command: `view` is the command with its data dropped, `stdout` its output (a
/// search's output names more files than its arguments do). Records this command's searches and returns the advice, if any.
pub(crate) fn read_advice_for(
    view: &str,
    stdout: &str,
    deps: &dyn ReadDeps,
    vocabulary: Vocabulary,
) -> Option<String> {
    let now = deps.now();
    let state = deps.load().unwrap_or_default();
    let window = deps.window_ms();
    let mut live: Vec<Value> = state
        .searches
        .iter()
        .filter(|text| at_of(text).is_some_and(|at| now.saturating_sub(at) <= window))
        .cloned()
        .collect();
    let prior: Vec<String> = live.iter().flat_map(files_of).collect();
    let found = scan(view, &prior, &paths_in_output(stdout), vocabulary);

    if found.ran {
        let files: Vec<Value> = found
            .searched
            .iter()
            .take(40)
            .map(|fmt| Value::from(fmt.as_str()))
            .collect();
        let mut entry = Map::new();

        entry.insert("at".into(), now.into());
        entry.insert("files".into(), Value::Array(files));
        live.push(Value::Object(entry));
    }

    if found.ran || live.len() != state.searches.len() {
        let keep = live.len().saturating_sub(20);

        deps.save(&ReadState {
            searches: live.split_off(keep),
        });
    }

    found.advice
}

/// One small file per workspace under `dir`. A file that cannot be read or written means no advice, never an error.
pub(crate) struct FileStore<'a> {
    pub(crate) file: std::path::PathBuf,
    pub(crate) now: &'a dyn Fn() -> u64,
}

impl ReadDeps for FileStore<'_> {
    fn load(&self) -> Option<ReadState> {
        let text = fs::read_to_string(&self.file).ok()?;
        let state: Value = serde_json::from_str(&text).ok()?;

        state
            .get("searches")
            .and_then(Value::as_array)
            .map(|searches| ReadState {
                searches: searches.clone(),
            })
    }

    fn save(&self, state: &ReadState) {
        let write = || -> std::io::Result<()> {
            if let Some(dir) = self.file.parent() {
                plain_dir(dir)?;
            }

            ob_fs::write_atomic(&self.file, state.to_json().to_string().as_bytes())
                .map_err(Into::into)
        };

        drop(write());
    }

    fn now(&self) -> u64 {
        (self.now)()
    }

    fn window_ms(&self) -> u64 {
        WINDOW_MS
    }
}
