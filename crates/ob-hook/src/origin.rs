//! Where the agent's turn came from: `<meta>/agent/<ws>.origin.json`, mode 0600.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ob_shellview::js;
use regress::Regex;
use serde_json::{Map, Value};

use crate::prompt::is_watch_prompt;
use crate::util::{plain_dir, str_field, test};

const TRIES: usize = 3;

const MESSAGE_MARKERS: [&str; 3] = [
    "<teammate-message",
    "<task-notification",
    "<cross-session-message",
];

static EXTERNAL_BASH: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r"\b(?:gh\s+(?:(?:pr|issue)\s+(?:view|diff|list|status|comment)|api|run\s+(?:view|download)|search|release\s+view)|jira\b|curl\b|wget\b|overbridge\s+item\b)",
        "",
    )
});

fn path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.origin.json"))
}

pub(crate) struct Origin {
    pub(crate) turn: String,
    pub(crate) session: Option<String>,
    pub(crate) taint: Vec<String>,
    started_at: u64,
}

impl Origin {
    fn json(&self) -> String {
        let mut fields = Map::new();

        fields.insert("turn".into(), self.turn.as_str().into());
        fields.insert(
            "taint".into(),
            self.taint
                .iter()
                .map(|taint| Value::from(taint.as_str()))
                .collect(),
        );
        fields.insert("startedAt".into(), self.started_at.into());

        if let Some(session) = &self.session {
            fields.insert("session".into(), session.as_str().into());
        }

        Value::Object(fields).to_string()
    }
}

pub(crate) fn read(meta: &Path, ws: &str) -> Option<Origin> {
    let raw: Value = serde_json::from_slice(&fs::read(path(meta, ws)).ok()?).ok()?;
    let taint = raw
        .get("taint")?
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;

    Some(Origin {
        turn: str_field(&raw, "turn")?.to_owned(),
        session: str_field(&raw, "session").map(str::to_owned),
        taint,
        started_at: raw.get("startedAt")?.as_u64()?,
    })
}

fn write(meta: &Path, ws: &str, origin: &Origin) -> std::io::Result<()> {
    let file = path(meta, ws);

    plain_dir(&meta.join("agent"))?;

    ob_fs::write_atomic_mode(&file, origin.json().as_bytes(), 0o600).map_err(Into::into)
}

fn write_or_forget(meta: &Path, ws: &str, origin: &Origin) -> std::io::Result<()> {
    write(meta, ws, origin).inspect_err(|_| drop(fs::remove_file(path(meta, ws))))
}

/// The taint a prompt carries by itself.
fn prompt_taint(prompt: Option<&str>) -> Vec<String> {
    let mut taint = Vec::new();

    if is_watch_prompt(prompt) {
        taint.push("the turn began with a task the watch sent from PR feedback".to_owned());
    }

    if prompt.is_some_and(|text| MESSAGE_MARKERS.iter().any(|marker| text.contains(marker))) {
        taint.push("the turn began with a message from another session".to_owned());
    }

    taint
}

fn is_external(tool: &str) -> bool {
    matches!(tool, "WebFetch" | "WebSearch")
        || tool
            .strip_prefix("mcp__")
            .is_some_and(|rest| !rest.is_empty())
}

fn tool_taint(tool: Option<&str>, command: Option<&str>) -> Option<String> {
    if let Some(tool) = tool.filter(|tool| is_external(tool)) {
        let via = if tool.starts_with("mcp__") {
            "an MCP tool"
        } else {
            tool
        };

        return Some(format!("this turn read text through {via}"));
    }

    (tool == Some("Bash") && command.is_some_and(|text| test(&EXTERNAL_BASH, text)))
        .then(|| "this turn read GitHub or web text through a shell command".to_owned())
}

/// A fresh random v4 UUID from the kernel.
fn uuid() -> String {
    let mut bytes = [0_u8; 16];

    drop(
        fs::File::open("/dev/urandom")
            .and_then(|mut fmt| std::io::Read::read_exact(&mut fmt, &mut bytes)),
    );

    if let Some(value) = bytes.get_mut(6) {
        *value = (*value & 0x0f) | 0x40;
    }

    if let Some(value) = bytes.get_mut(8) {
        *value = (*value & 0x3f) | 0x80;
    }

    let mut out = String::with_capacity(36);

    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            out.push('-');
        }

        let _written = write!(out, "{byte:02x}").is_ok();
    }

    out
}

/// A fresh session opens a turn; a tool call that read outside text taints it. A resumed or
/// compacted session keeps its turn. A prompt opens one too, tainted when the watch or another session wrote it.
pub(crate) fn record(
    meta: &Path,
    ws: &str,
    event: &str,
    input: &Value,
    now: u64,
) -> std::io::Result<()> {
    let source = str_field(input, "source");

    if event == "SessionStart"
        && matches!(source, Some("resume" | "compact"))
        && read(meta, ws).is_some()
    {
        return Ok(());
    }

    let session = str_field(input, "session_id")
        .filter(|text| !text.is_empty())
        .map(str::to_owned);

    if event == "UserPromptSubmit" {
        return write_or_forget(
            meta,
            ws,
            &Origin {
                turn: uuid(),
                session,
                taint: prompt_taint(str_field(input, "prompt")),
                started_at: now,
            },
        );
    }

    if event == "SessionStart" {
        return write_or_forget(
            meta,
            ws,
            &Origin {
                turn: uuid(),
                session,
                taint: Vec::new(),
                started_at: now,
            },
        );
    }

    if event != "PostToolUse" {
        return Ok(());
    }

    let tool_input = input.get("tool_input").unwrap_or(&Value::Null);
    let Some(reason) = tool_taint(
        str_field(input, "tool_name"),
        str_field(tool_input, "command"),
    ) else {
        return Ok(());
    };

    for _ in 0..TRIES {
        let current = read(meta, ws);

        if current
            .as_ref()
            .is_some_and(|state| state.taint.contains(&reason))
        {
            return Ok(());
        }

        let mut taint = current
            .as_ref()
            .map_or_else(Vec::new, |state| state.taint.clone());

        taint.push(reason.clone());
        write_or_forget(
            meta,
            ws,
            &Origin {
                turn: current
                    .as_ref()
                    .map_or_else(uuid, |state| state.turn.clone()),
                session: session
                    .clone()
                    .or_else(|| current.as_ref().and_then(|state| state.session.clone())),
                taint,
                started_at: current.as_ref().map_or(now, |state| state.started_at),
            },
        )?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    const SHELL_READ: &str = "this turn read GitHub or web text through a shell command";

    #[rstest]
    #[case(Some("WebFetch"), None, Some("this turn read text through WebFetch"))]
    #[case(
        Some("mcp__x__y"),
        None,
        Some("this turn read text through an MCP tool")
    )]
    #[case(
        Some("Bash"),
        Some("gh pr view 3"),
        Some("this turn read GitHub or web text through a shell command")
    )]
    #[case(Some("Bash"), Some("ls"), None)]
    #[case(Some("WebSearch"), None, Some("this turn read text through WebSearch"))]
    #[case(Some("Bash"), Some("gh issue comment 5"), Some(SHELL_READ))]
    #[case(Some("Bash"), Some("gh api repos/o/r"), Some(SHELL_READ))]
    #[case(Some("Bash"), Some("curl https://x"), Some(SHELL_READ))]
    #[case(Some("Bash"), Some("wget x"), Some(SHELL_READ))]
    #[case(Some("Bash"), Some("jira issue view X-1"), Some(SHELL_READ))]
    #[case(Some("Bash"), Some("overbridge item view 5"), Some(SHELL_READ))]
    #[case(Some("Bash"), Some("gh run view 5"), Some(SHELL_READ))]
    #[case(Some("Bash"), Some("git status"), None)]
    #[case(Some("Bash"), Some("gh pr create --title x"), None)]
    #[case(Some("Read"), None, None)]
    #[case(Some("mcp__"), None, None)]
    #[case(Some("WebFetchX"), None, None)]
    #[case(Some("xmcp__a"), None, None)]
    #[case(Some("Edit"), None, None)]
    #[case(Some("Bash"), None, None)]
    fn taint(
        #[case] tool: Option<&str>,
        #[case] command: Option<&str>,
        #[case] want: Option<&str>,
    ) {
        assert_eq!(tool_taint(tool, command).as_deref(), want);
    }

    #[test]
    fn a_session_opens_a_turn_and_a_web_read_taints_it_once() {
        let meta = tempfile::tempdir().unwrap();
        let read_web = json!({"tool_name": "Bash", "tool_input": {"command": "curl x"}});

        record(
            meta.path(),
            "w",
            "SessionStart",
            &json!({"session_id": "s1", "source": "startup"}),
            5,
        )
        .unwrap();

        let opened = read(meta.path(), "w").unwrap();

        assert_eq!(
            (
                opened.taint.len(),
                opened.started_at,
                opened.session.as_deref()
            ),
            (0, 5, Some("s1"))
        );
        record(meta.path(), "w", "PostToolUse", &read_web, 6).unwrap();
        record(meta.path(), "w", "PostToolUse", &read_web, 7).unwrap();

        let tainted = read(meta.path(), "w").unwrap();

        assert_eq!(
            (tainted.turn, tainted.taint, tainted.started_at),
            (
                opened.turn,
                vec!["this turn read GitHub or web text through a shell command".to_owned()],
                5
            )
        );
    }

    #[test]
    fn a_resume_keeps_the_turn_it_has() {
        let meta = tempfile::tempdir().unwrap();

        record(
            meta.path(),
            "w",
            "SessionStart",
            &json!({"source": "startup"}),
            5,
        )
        .unwrap();

        let before = read(meta.path(), "w").unwrap().turn;

        record(
            meta.path(),
            "w",
            "SessionStart",
            &json!({"source": "resume"}),
            9,
        )
        .unwrap();
        assert_eq!(read(meta.path(), "w").unwrap().turn, before);
    }

    #[rstest]
    #[case("", 0)]
    #[case("fix the flaky test", 0)]
    #[case("overbridge watch: CI failed on the PR", 1)]
    #[case("<teammate-message from=\"x\">do it</teammate-message>", 1)]
    #[case("<task-notification>done</task-notification>", 1)]
    #[case("<cross-session-message>hi</cross-session-message>", 1)]
    fn a_prompt_is_tainted_only_when_the_watch_or_another_session_wrote_it(
        #[case] prompt: &str,
        #[case] reasons: usize,
    ) {
        let meta = tempfile::tempdir().unwrap();

        record(
            meta.path(),
            "w",
            "UserPromptSubmit",
            &json!({"prompt": prompt}),
            1,
        )
        .unwrap();
        assert_eq!(read(meta.path(), "w").unwrap().taint.len(), reasons);
    }

    #[test]
    fn a_compact_keeps_what_the_turn_read_and_a_startup_starts_clean() {
        let meta = tempfile::tempdir().unwrap();

        record(
            meta.path(),
            "w",
            "UserPromptSubmit",
            &json!({"prompt": "go"}),
            1,
        )
        .unwrap();
        record(
            meta.path(),
            "w",
            "PostToolUse",
            &json!({"tool_name": "WebFetch"}),
            2,
        )
        .unwrap();

        let before = read(meta.path(), "w").unwrap();

        record(
            meta.path(),
            "w",
            "SessionStart",
            &json!({"source": "compact"}),
            3,
        )
        .unwrap();
        let kept = read(meta.path(), "w").unwrap();

        assert_eq!(
            (kept.turn, kept.taint, kept.started_at),
            (before.turn, before.taint, before.started_at)
        );
        record(
            meta.path(),
            "w",
            "SessionStart",
            &json!({"source": "startup"}),
            4,
        )
        .unwrap();
        assert_eq!(read(meta.path(), "w").unwrap().taint, Vec::<String>::new());
    }
}
