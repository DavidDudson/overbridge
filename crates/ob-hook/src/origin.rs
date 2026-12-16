//! Where the agent's turn came from (`recordOrigin`, `src/request-origin.ts`): `<meta>/agent/<ws>.origin.json`, mode 0600.

use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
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

static EXTERNAL_TOOL: LazyLock<Regex> =
    LazyLock::new(|| js::re(r"^(?:WebFetch|WebSearch|mcp__.+)$", ""));
static EXTERNAL_BASH: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r"\b(?:gh\s+(?:(?:pr|issue)\s+(?:view|diff|list|status|comment)|api|run\s+(?:view|download)|search|release\s+view)|jira\b|curl\b|wget\b|overbridge\s+item\b)",
        "",
    )
});

fn path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.origin.json"))
}

struct Origin {
    turn: String,
    session: Option<String>,
    taint: Vec<String>,
    started_at: u64,
}

impl Origin {
    fn json(&self) -> String {
        let mut m = Map::new();

        m.insert("turn".into(), self.turn.as_str().into());
        m.insert(
            "taint".into(),
            self.taint.iter().map(|t| Value::from(t.as_str())).collect(),
        );
        m.insert("startedAt".into(), self.started_at.into());

        if let Some(session) = &self.session {
            m.insert("session".into(), session.as_str().into());
        }

        Value::Object(m).to_string()
    }
}

fn read(meta: &Path, ws: &str) -> Option<Origin> {
    let raw: Value = serde_json::from_slice(&fs::read(path(meta, ws)).ok()?).ok()?;
    let taint = raw
        .get("taint")?
        .as_array()?
        .iter()
        .map(|t| t.as_str().map(str::to_owned))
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
    let tmp = PathBuf::from(format!("{}.{}.tmp", file.display(), std::process::id()));

    plain_dir(&meta.join("agent"))?;

    let result = fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| f.write_all(origin.json().as_bytes()))
        .and_then(|()| fs::rename(&tmp, &file));

    if result.is_err() {
        drop(fs::remove_file(&tmp));
    }

    result
}

fn write_or_forget(meta: &Path, ws: &str, origin: &Origin) -> std::io::Result<()> {
    write(meta, ws, origin).inspect_err(|_| drop(fs::remove_file(path(meta, ws))))
}

/// The taint a prompt carries by itself.
fn prompt_taint(prompt: Option<&str>) -> Vec<String> {
    let mut taint = Vec::new();

    if is_watch_prompt(prompt) {
        taint.push("the turn began with a task the watch typed from PR feedback".to_owned());
    }

    if prompt.is_some_and(|p| MESSAGE_MARKERS.iter().any(|m| p.contains(m))) {
        taint.push("the turn began with a message from another session".to_owned());
    }

    taint
}

fn tool_taint(tool: Option<&str>, command: Option<&str>) -> Option<String> {
    if let Some(tool) = tool.filter(|t| test(&EXTERNAL_TOOL, t)) {
        let via = if tool.starts_with("mcp__") {
            "an MCP tool"
        } else {
            tool
        };

        return Some(format!("this turn read text through {via}"));
    }

    (tool == Some("Bash") && command.is_some_and(|c| test(&EXTERNAL_BASH, c)))
        .then(|| "this turn read GitHub or web text through a shell command".to_owned())
}

/// A fresh random v4 UUID from the kernel.
fn uuid() -> String {
    let mut b = [0_u8; 16];

    drop(
        fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut b)),
    );

    if let Some(v) = b.get_mut(6) {
        *v = (*v & 0x0f) | 0x40;
    }

    if let Some(v) = b.get_mut(8) {
        *v = (*v & 0x3f) | 0x80;
    }

    let mut out = String::with_capacity(36);

    for (i, x) in b.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            out.push('-');
        }

        let _written = write!(out, "{x:02x}").is_ok();
    }

    out
}

/// On a hook event: a fresh session opens a turn, a tool call that read outside text taints it. A resumed or compacted
/// session keeps the turn it has. A prompt opens one too, tainted when the watch or another session wrote it.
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
        .filter(|s| !s.is_empty())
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

        if current.as_ref().is_some_and(|c| c.taint.contains(&reason)) {
            return Ok(());
        }

        let mut taint = current.as_ref().map_or_else(Vec::new, |c| c.taint.clone());

        taint.push(reason.clone());
        write_or_forget(
            meta,
            ws,
            &Origin {
                turn: current.as_ref().map_or_else(uuid, |c| c.turn.clone()),
                session: session
                    .clone()
                    .or_else(|| current.as_ref().and_then(|c| c.session.clone())),
                taint,
                started_at: current.as_ref().map_or(now, |c| c.started_at),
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
}
