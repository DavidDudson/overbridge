//! What a `Stop` decides and leaves besides the turn's end tree: the restart after an automatic
//! compaction, the block for a question asked in plain text, the session's background shells and the token and context records from the transcript.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use ob_proc::{Proc, ProcFs};
use ob_shellview::js::{self, replace_with};
use ob_spawn::Group;
use ob_turn::context;
use ob_turn::usage::{self, remember_context, take_transcript};
use regress::Regex;
use serde_json::{Map, Value};

/// Told to a session that stopped right after an automatic compaction.
pub(crate) const COMPACT_RESTART_REASON: &str = "Context was auto-compacted. Continue your task from where you left off. Do not start over or wait for the user.";

/// Told to an agent whose turn ended on a question in plain text.
pub(crate) const ASK_TOOL_REASON: &str = "Your last message asks the user a question, or waits for their go-ahead (\"ready to ship once you approve\", \"let me know if you want me to\"), in plain text. Ask with the AskUserQuestion tool instead, so the workspace shows that it is waiting on the user. Give the question and 2 to 4 options, with your recommendation first. Do not repeat the question in text. If the work is done and you would ask whether to ship it, mark it for the user\'s local review with the `local_review_ready` tool instead, and end the turn. If you are not waiting on the user, end the turn again.";

pub(crate) const ASK_TOOL_SHIP_REASON: &str = "Your last message asks the user a question, or waits for their go-ahead (\"ready to ship once you approve\", \"let me know if you want me to\"), in plain text. Ask with the AskUserQuestion tool instead, so the workspace shows that it is waiting on the user. Give the question and 2 to 4 options, with your recommendation first. Do not repeat the question in text. If the work is done and you would ask whether to ship it, do not ask: this workspace needs no local review, so ship it with the `ship-pr` skill. If you are not waiting on the user, end the turn again.";

/// Added when the question also marks the workspace unanswered.
pub(crate) const ASK_HELD_NOTE: &str =
    " Until they answer through that tool or type a prompt, commit, push and PR are refused.";

/// A compaction marker older than this is ignored.
const COMPACT_MARKER_MS: u64 = 15 * 60_000;

/// A Stop reads only this much of the transcript's end, where the last turn's message is.
const ASK_TAIL_BYTES: u64 = 256 * 1024;

const SHELLS: [&str; 6] = ["bash", "sh", "zsh", "dash", "fish", "nu"];

/// Whether the agent stopped straight after an automatic compaction. Consumes the marker.
pub(crate) fn take_compact_restart(meta: &Path, ws: &str, now: u64) -> bool {
    let file = meta.join("agent").join(format!("{ws}.compact"));
    let Ok(text) = fs::read_to_string(&file) else {
        return false;
    };

    drop(fs::remove_file(&file));

    // only a number inside the window counts; an empty string is 0 and junk is NaN
    let at = if text.trim().is_empty() {
        Some(0.0)
    } else {
        text.trim().parse::<f64>().ok()
    };

    at.is_some_and(|at| float(now) - at < float(COMPACT_MARKER_MS))
}

/// Epoch milliseconds as an f64: two exact 32-bit halves, rounded once.
fn float(millis: u64) -> f64 {
    let high = u32::try_from(millis >> 32).unwrap_or(u32::MAX);
    let low = u32::try_from(millis & u64::from(u32::MAX)).unwrap_or(u32::MAX);

    f64::from(high).mul_add(4_294_967_296.0, f64::from(low))
}

static FENCE: LazyLock<Regex> = LazyLock::new(|| js::re(r"```[\s\S]*?(```|$)", ""));
static INLINE: LazyLock<Regex> = LazyLock::new(|| js::re(r"`[^`\n]*`", ""));
static BLANK_LINE: LazyLock<Regex> = LazyLock::new(|| js::re(r"\n\s*\n", ""));
static NOT_WAITING: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r"\b(?:no longer|not (?:waiting|awaiting|pending)|no need to wait|(?:merged|pushed|shipped|opened|landed|released|deployed|approved)\b[^.]*\b(?:with|after|on|per) your)\b",
        "i",
    )
});
static GO_AHEAD: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"\b(?:do you |would you )?(?:want|like) me to\b",
        r"\b(?:i can|i could|i'll|i will|we can|we could)\b[^.]*\bif you(?:'d| would| do)? (?:like|want|prefer|wish)\b",
        r"\bif you(?:'d| would| do)? (?:like|want|prefer|wish)\b[^.]*\b(?:i can|i could|i'll|i will|we can|we could)\b",
        r"\blet me know (?:if you(?:'d| would)? (?:like|want|prefer|approve|are happy|'re happy|are ok|'re ok)|when|whether|which|what you think|how you(?:'d| would)? like)\b",
        r"\bsay (?:the word|go|yes)\b",
        r"\bready to (?:ship|merge|push|submit|open|go|proceed|raise)\b[^.]*\b(?:approv|confirm|go-ahead|sign-off)",
        r"\bready for your (?:approval|go-ahead|sign-off)\b",
        r"\b(?:awaiting|waiting (?:for|on)|pending) (?:your|the user'?s?)\b[^.]*\b(?:approval|go-ahead|confirmation|decision|ok|okay|word|say|input|answer|reply)\b",
        r"\b(?:once|when|as soon as) you(?:'ve| have)? (?:approved?|confirm(?:ed)?|said|given|okay(?:ed)?|signed off|told me)\b",
        r"\b(?:once|when|as soon as) you(?:'re| are) (?:ready|happy|good|ok|okay)\b",
        r"\b(?:on|with|after|pending) your (?:go-ahead|approval|say-so|ok|okay|confirmation|word|signal)\b",
    ]
    .iter()
    .map(|text| js::re(text, "i"))
    .collect()
});

fn without_code(text: &str) -> String {
    let fenced = replace_with(&FENCE, text, true, |_| String::new());

    replace_with(&INLINE, &fenced, true, |_| String::new())
}

/// The last paragraph of `text` outside code.
fn last_paragraph(text: &str) -> Option<String> {
    let plain = without_code(text);
    let mut parts = Vec::new();
    let mut last = 0;

    for found in BLANK_LINE.find_iter(&plain) {
        parts.push(js::sub(&plain, last, found.start()).to_owned());
        last = found.end();
    }

    parts.push(js::from(&plain, last).to_owned());

    parts
        .into_iter()
        .map(|text| js::trim(&text).to_owned())
        .rfind(|text| !text.is_empty())
}

fn ends_with_question(text: &str) -> bool {
    last_paragraph(text).is_some_and(|last| {
        last.split('\n').any(|line| {
            js::trim(line)
                .trim_end_matches(['*', '_', ')', ']', '"', '\'', '”', '’'])
                .ends_with('?')
        })
    })
}

fn awaits_go_ahead(text: &str) -> bool {
    last_paragraph(text)
        .map(|line| line.replace('’', "'"))
        .is_some_and(|last| {
            !js::is_match(&NOT_WAITING, &last) && GO_AHEAD.iter().any(|re| js::is_match(re, &last))
        })
}

fn is_user_prompt(raw: &Value) -> bool {
    raw.get("type").and_then(Value::as_str) == Some("user")
        && raw.get("message").is_some_and(Value::is_object)
        && match raw
            .get("message")
            .and_then(|message| message.get("content"))
        {
            Some(Value::Array(blocks)) => !blocks
                .iter()
                .any(|block| block.get("type").and_then(Value::as_str) == Some("tool_result")),
            _ => true,
        }
}

fn assistant_blocks(raw: &Value) -> Option<&Vec<Value>> {
    (raw.get("type")?.as_str()? == "assistant")
        .then(|| raw.get("message")?.get("content")?.as_array())
        .flatten()
}

/// The last assistant message in a transcript JSONL tail; `None` when its last block is a tool call or there is none.
fn last_assistant_text(transcript: &str) -> Option<String> {
    for line in transcript
        .split('\n')
        .filter(|line| !js::trim(line).is_empty())
        .rev()
    {
        let Ok(raw) = serde_json::from_str::<Value>(line) else {
            continue;
        };

        if is_user_prompt(&raw) {
            return None;
        }

        let Some(blocks) = assistant_blocks(&raw) else {
            continue;
        };
        let Some(last) = blocks.iter().rfind(|block| {
            matches!(
                block.get("type").and_then(Value::as_str),
                Some("text" | "tool_use")
            )
        }) else {
            continue;
        };

        return if last.get("type").and_then(Value::as_str) == Some("text") {
            last.get("text").and_then(Value::as_str).map(str::to_owned)
        } else {
            None
        };
    }

    None
}

/// Whether the turn in `transcript` (a JSONL tail) ended on a plain-text question or an offer waiting on the user's go-ahead.
fn ended_on_question(transcript: &str) -> bool {
    last_assistant_text(transcript)
        .is_some_and(|text| ends_with_question(&text) || awaits_go_ahead(&text))
}

/// The newest `limit` bytes of `path` as whole lines.
pub(crate) fn read_tail(path: &Path, limit: u64) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let size = file.metadata()?.len();
    let from = size.saturating_sub(limit);
    let mut buf = Vec::new();

    file.seek(SeekFrom::Start(from))?;
    file.take(limit).read_to_end(&mut buf)?;

    let text = String::from_utf8_lossy(&buf).into_owned();

    Ok(if from > 0 {
        text.find('\n').map_or(String::new(), |index| {
            text.get(index.saturating_add(1)..)
                .unwrap_or_default()
                .to_owned()
        })
    } else {
        text
    })
}

/// The paragraph that asks, when the transcript at `path` ended on a plain-text question; an unreadable one never blocks a Stop.
pub(crate) fn asked_in_text(path: &str) -> Option<String> {
    let text = read_tail(Path::new(path), ASK_TAIL_BYTES).ok()?;

    if !ended_on_question(&text) {
        return None;
    }

    last_assistant_text(&text)
        .as_deref()
        .and_then(last_paragraph)
}

/// Every process: `/proc` where there is one, else `ps`.
const PS_TIMEOUT: Duration = Duration::from_secs(5);

/// `ps -A` output; `None` when it cannot run or outlives `PS_TIMEOUT`.
fn ps_output() -> Option<String> {
    let mut command = std::process::Command::new("ps");
    command.args(["-A", "-o", "pid=,ppid=,stat=,comm="]);
    let done = ob_spawn::run(&mut command, &[], PS_TIMEOUT, Group::Shared).ok()?;

    (!done.timed_out).then(|| String::from_utf8_lossy(&done.stdout).into_owned())
}

pub(crate) fn list_procs() -> Vec<Proc> {
    if let Some(fs) = ProcFs::system() {
        return fs.list_procs();
    }

    let Some(out) = ps_output() else {
        return Vec::new();
    };

    out.lines()
        .filter_map(|line| {
            let mut fmt = line.split_whitespace();
            let (id, parent, state) = (fmt.next()?, fmt.next()?, fmt.next()?);
            let comm: Vec<&str> = fmt.collect();

            Some(Proc {
                pid: id.parse().ok()?,
                ppid: parent.parse().ok()?,
                comm: comm.join(" "),
                state: state.to_owned(),
            })
        })
        .collect()
}

/// The background shells of the session the process `from` belongs to, from the process table as it is now.
#[must_use]
pub fn background_shells_now(from: u32, parent_only: bool) -> Vec<u32> {
    background_shells(&list_procs(), from, parent_only)
}

/// The `claude` process `from` runs under, if any.
#[must_use]
pub fn claude_ancestor(from: u32) -> Option<u32> {
    // `/proc` reads one process at a time: listing them all to follow a few parents costs a read each
    if let Some(fs) = ProcFs::system() {
        return claude_above(from, |pid| fs.read_proc(pid));
    }

    let procs = list_procs();

    claude_above(from, |pid| {
        procs.iter().find(|entry| entry.pid == pid).cloned()
    })
}

/// The first of `from` and seven of its ancestors, as `read` gives them, whose command names claude.
fn claude_above(from: u32, read: impl Fn(u32) -> Option<Proc>) -> Option<u32> {
    std::iter::successors(Some(from), |pid| read(*pid).map(|entry| entry.ppid))
        .take(8)
        .take_while(|pid| *pid > 1)
        .filter_map(&read)
        .find(|entry| entry.comm.contains("claude"))
        .map(|entry| entry.pid)
}

/// Shells still running under `from`'s Claude session, apart from `from`'s ancestors (the hook's
/// shell). `parent_only` (`OVERBRIDGE_BG_SESSION=parent`) skips the walk for the `claude` process.
pub(crate) fn background_shells(procs: &[Proc], from: u32, parent_only: bool) -> Vec<u32> {
    let by_pid: HashMap<u32, &Proc> = procs
        .iter()
        .map(|proc_entry| (proc_entry.pid, proc_entry))
        .collect();
    let first = by_pid.get(&from).map(|proc_entry| proc_entry.ppid);
    let mut root = first;

    if !parent_only {
        let mut pid = from;

        for _ in 0..8 {
            let Some(proc_entry) = by_pid.get(&pid).filter(|_| pid > 1) else {
                break;
            };

            if proc_entry.comm.contains("claude") {
                root = Some(proc_entry.pid);
                break;
            }

            pid = proc_entry.ppid;
        }
    }

    let Some(root) = root else {
        return Vec::new();
    };
    let mut ancestors = HashSet::new();
    let mut proc_entry = from;

    while proc_entry > 1 && ancestors.insert(proc_entry) {
        proc_entry = by_pid
            .get(&proc_entry)
            .map_or(0, |proc_entry| proc_entry.ppid);
    }

    procs
        .iter()
        .filter(|proc_entry| {
            proc_entry.ppid == root
                && SHELLS.contains(&proc_entry.comm.trim_start_matches('-'))
                && !ancestors.contains(&proc_entry.pid)
        })
        .map(|proc_entry| proc_entry.pid)
        .collect()
}

fn record(kind: &str, at: u64, body: Value) -> Value {
    let mut out = Map::new();

    out.insert("kind".into(), kind.into());
    out.insert("at".into(), at.into());

    if let Value::Object(fields) = body {
        out.extend(fields);
    }

    Value::Object(out)
}

/// A Stop's history records: the turn's token cost and context growth, from the transcript lines it appended.
pub(crate) fn transcript_records(
    meta: &Path,
    ws: &str,
    transcript: &str,
    at: u64,
    home: Option<&str>,
) -> Vec<Value> {
    let Ok(Some(taken)) = take_transcript(meta, ws, transcript) else {
        return Vec::new();
    };
    let mut out = Vec::new();

    if let Some(usage) = usage::parse(&taken.text) {
        out.push(record("usage", at, usage.to_json()));
    }

    if let Some(context) = context::parse(&taken.text, taken.carry, home) {
        out.push(record("context", at, context.to_json()));
        drop(remember_context(meta, ws, transcript, context.end));
    }

    out
}

#[cfg(test)]
mod tests {
    use ob_history::record::Record;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn assistant(text: &str) -> String {
        serde_json::json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}}).to_string()
    }

    #[rstest]
    #[case("Done. Which one do you want?", true)]
    #[case("Done.\n\nShould I ship it?**", true)]
    #[case("Done. Let me know if you want me to ship it.", true)]
    #[case("Ready to ship once you approve.", true)]
    #[case("The check `a?` passed.", false)]
    #[case("All done.", false)]
    #[case("Done.\n\n(Ship it?_]\"'”’)", true)]
    #[case("Done.\n\nShip it?) then", false)]
    #[case("Done.\n\nShip it? )", false)]
    #[case("It merged with your approval.", false)]
    fn the_last_message_is_judged(#[case] text: &str, #[case] want: bool) {
        assert_eq!(ended_on_question(&assistant(text)), want);
    }

    #[test]
    fn a_tool_call_or_an_earlier_turn_is_not_a_question() {
        let tool = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Which?"},{"type":"tool_use","name":"x"}]}}"#;
        let prompt = r#"{"type":"user","message":{"content":"hi"}}"#;

        assert_eq!(ended_on_question(tool), false);
        assert_eq!(
            ended_on_question(&format!("{}\n{prompt}", assistant("Which?"))),
            false
        );
    }

    #[test]
    fn a_compaction_marker_restarts_once_and_only_when_fresh() {
        let meta = tempfile::tempdir().unwrap();
        let marker = meta.path().join("agent/w.compact");

        fs::create_dir_all(meta.path().join("agent")).unwrap();
        fs::write(&marker, "1000").unwrap();
        assert_eq!(take_compact_restart(meta.path(), "w", 2000), true);
        assert_eq!(marker.exists(), false);
        fs::write(&marker, "1000").unwrap();
        assert_eq!(
            take_compact_restart(meta.path(), "w", 1000 + 15 * 60_000),
            false
        );
        assert_eq!(take_compact_restart(meta.path(), "w", 2000), false);
    }

    #[rstest]
    #[case::itself(30, Some(30))]
    #[case::a_parent(32, Some(30))]
    #[case::none_above(40, None)]
    #[case::past_eight(58, None)]
    #[case::gone(99, None)]
    fn the_claude_ancestor_is_found_along_the_parent_chain(
        #[case] from: u32,
        #[case] want: Option<u32>,
    ) {
        let read = |pid: u32| {
            let (ppid, comm) = match pid {
                30 => (1, "claude"),
                31 | 50 => (30, "sh"),
                32 => (31, "ob-hook"),
                40 => (1, "bash"),
                51..=58 => (pid.saturating_sub(1), "sh"),
                _ => return None,
            };

            Some(Proc {
                pid,
                ppid,
                comm: comm.to_owned(),
                state: "S".to_owned(),
            })
        };

        assert_eq!(claude_above(from, read), want);
    }

    #[test]
    fn background_shells_are_the_session_shells_outside_the_hooks_own_chain() {
        let proc_entry = |pid, ppid, comm: &str| Proc {
            pid,
            ppid,
            comm: comm.to_owned(),
            state: "S".to_owned(),
        };
        let procs = [
            proc_entry(10, 1, "claude"),
            proc_entry(11, 10, "bash"),
            proc_entry(12, 10, "-zsh"),
            proc_entry(13, 10, "node"),
            proc_entry(20, 11, "ob-hook"),
            proc_entry(30, 1, "bash"),
        ];

        assert_eq!(background_shells(&procs, 20, false), vec![12]);
        assert_eq!(background_shells(&procs, 20, true), Vec::<u32>::new());
    }

    #[test]
    fn a_stop_adds_a_usage_record_from_the_new_transcript_lines_once() {
        let meta = tempfile::tempdir().unwrap();
        let transcript = meta.path().join("t.jsonl");
        let line = r#"{"type":"assistant","message":{"id":"m1","model":"claude-x","usage":{"input_tokens":3,"output_tokens":5,"cache_read_input_tokens":7,"cache_creation_input_tokens":11}}}"#;

        fs::write(&transcript, format!("{line}\n")).unwrap();

        let path = transcript.to_str().unwrap();
        let first = transcript_records(meta.path(), "w", path, 9, None);

        assert!(
            first
                .first()
                .is_some_and(|record| record.to_string().starts_with(r#"{"kind":"usage","at":9,"#))
        );
        assert_eq!(
            transcript_records(meta.path(), "w", path, 10, None),
            Vec::<Value>::new()
        );
    }

    #[test]
    fn a_read_of_a_gone_transcript_blocks_nothing() {
        assert_eq!(asked_in_text("/nonexistent/transcript.jsonl"), None);
    }

    /// The usage and context records of one Stop, as the views read them.
    fn read_stop() -> (
        Box<ob_history::record::UsageRec>,
        ob_history::record::Context,
    ) {
        let meta = tempfile::tempdir().unwrap();
        let transcript = meta.path().join("t.jsonl");
        fs::write(&transcript, concat!(
        r#"{"type":"system","subtype":"compact_boundary","compactMetadata":{"trigger":"auto","preTokens":100}}"#,
        "\n",
        r#"{"type":"assistant","sessionId":"s1","message":{"id":"m1","model":"claude-x","usage":{"input_tokens":3,"output_tokens":5,"cache_read_input_tokens":7,"cache_creation_input_tokens":11,"cache_creation":{"ephemeral_1h_input_tokens":2},"output_tokens_details":{"thinking_tokens":4},"server_tool_use":{"web_search_requests":1,"web_fetch_requests":6}},"content":[{"type":"tool_use","id":"t1","name":"Read"}]}}"#,
        "\n",
        r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"done"}]}}"#,
        "\n",
        r#"{"type":"attachment","attachment":{"type":"nested_memory","path":"/r/CLAUDE.md","content":"eight ch"}}"#,
        "\n",
        r#"{"type":"assistant","sessionId":"s1","message":{"id":"m2","model":"claude-x","usage":{"input_tokens":13,"output_tokens":17,"cache_read_input_tokens":19,"cache_creation_input_tokens":23},"content":[]}}"#,
        "\n",
            r#"{"type":"assistant","sessionId":"s1","isSidechain":true,"message":{"id":"m3","model":"claude-y","usage":{"input_tokens":1,"output_tokens":1},"content":[]}}"#,
            "\n",
    )).unwrap();

        let records = transcript_records(meta.path(), "w", transcript.to_str().unwrap(), 9, None);
        let mut read = records
            .iter()
            .map(|record| serde_json::from_str(&record.to_string()).unwrap());
        let (Some(Record::Usage(usage)), Some(Record::Context(context))) =
            (read.next(), read.next())
        else {
            panic!("not read as usage and context records: {records:?}");
        };

        (usage, context)
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "the reader holds whole numbers as exact floats"
    )]
    fn a_stops_usage_is_read_back() {
        let (row, _) = read_stop();
        let tokens = row.usage.tokens;
        let note = row
            .usage
            .compactions
            .iter()
            .flatten()
            .next()
            .expect("a compaction");

        assert_eq!(row.at, 9.0);
        assert_eq!(
            [
                tokens.input,
                tokens.output,
                tokens.cache_read,
                tokens.cache_create,
                tokens.calls
            ],
            [17.0, 23.0, 26.0, 34.0, 3.0]
        );
        assert_eq!(
            [
                tokens.cache_create_1h,
                tokens.thinking,
                tokens.web_search,
                tokens.web_fetch
            ],
            [2.0, 4.0, 1.0, 6.0]
        );
        assert_eq!(note.trigger.as_deref(), Some("auto"));
        assert_eq!([note.before, note.after], [Some(100.0), Some(21.0)]);
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "the reader holds whole numbers as exact floats"
    )]
    fn a_stops_model_split_is_read_back() {
        let (row, _) = read_stop();

        assert_eq!(row.usage.models.get("claude-x"), Some(&2.0));
        assert_eq!(row.usage.sidechain_calls, 1.0);
        let by_model = row
            .usage
            .by_model
            .as_ref()
            .and_then(|models| models.get("claude-y"));
        assert_eq!(by_model.map(|model| model.input), Some(1.0));
        assert_eq!(
            [row.usage.last_context, row.usage.peak_context],
            [55.0, 55.0]
        );
        assert_eq!(row.usage.session.as_deref(), Some("s1"));
    }

    #[test]
    fn a_stops_context_is_read_back() {
        let (_, row) = read_stop();
        let call = row.calls.first().expect("a call");
        let load = row.loads.first().expect("a load");

        assert_eq!([row.start, row.end, row.added], [None, Some(72.0), None]);
        assert_eq!(
            (call.id.as_str(), call.tool.as_deref()),
            ("t1", Some("Read"))
        );
        assert_eq!(
            [call.before, call.after, call.added],
            [Some(21.0), Some(55.0), Some(26.0)]
        );
        assert_eq!(
            (load.kind.as_str(), load.src.as_str(), load.tokens),
            ("nested", "/r/CLAUDE.md", 3.0)
        );
        assert_eq!(load.call.as_deref(), Some("t1"));
    }

    #[test]
    fn a_later_stops_context_growth_is_read_back() {
        let meta = tempfile::tempdir().unwrap();
        let transcript = meta.path().join("t.jsonl");
        let call = |id: &str, input: u32| {
            format!(
                "{}\n",
                serde_json::json!({"type": "assistant", "message": {"id": id, "model": "claude-x", "usage": {"input_tokens": input, "output_tokens": 10}, "content": []}})
            )
        };
        let path = transcript.to_str().unwrap();

        fs::write(&transcript, call("m1", 50)).unwrap();
        transcript_records(meta.path(), "w", path, 9, None);
        fs::write(&transcript, call("m1", 50) + &call("m2", 90)).unwrap();
        let records = transcript_records(meta.path(), "w", path, 10, None);
        let context = records.last().map_or_default(ToString::to_string);
        let Ok(Record::Context(row)) = serde_json::from_str(&context) else {
            panic!("not read as a context record: {records:?}");
        };

        assert_eq!([row.start, row.added], [Some(60.0), Some(40.0)]);
    }
}
