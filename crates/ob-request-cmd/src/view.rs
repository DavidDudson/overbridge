//! How a stored request reads to the person approving it. Drawn by overbridge from the stored fields, never by a model: the agent
//! writes the argv and the reason, so each is shown escaped and the reason is labelled as the agent's (`src/request-view.ts`).

use crate::store::{Record, Status};

/// `text` as one quoted token with every character outside printable ASCII written as a \u escape (per UTF-16 unit), so no
/// lookalike or direction control hides in it.
pub(crate) fn escape_arg(text: &str) -> String {
    serde_json::Value::String(text.to_owned())
        .to_string()
        .encode_utf16()
        .map(|unit| match u8::try_from(unit) {
            Ok(byte) if (0x20..=0x7e).contains(&byte) => char::from(byte).to_string(),
            _ => format!("\\u{unit:04x}"),
        })
        .collect()
}

/// The argv, one element a line, numbered, so spaces inside an argument cannot pass for a boundary between two.
fn argv_lines(argv: &[String]) -> Vec<String> {
    argv.iter()
        .enumerate()
        .map(|(at, arg)| format!("  [{at}] {}", escape_arg(arg)))
        .collect()
}

/// A span as `12s`, `3m` or `2h`, rounded the way JavaScript's `Math.round` does.
pub(crate) fn age_text(ms: i64) -> String {
    let seconds = ms.saturating_add(500).div_euclid(1000).max(0);

    if seconds < 90 {
        format!("{seconds}s")
    } else if seconds < 5400 {
        format!("{}m", seconds.saturating_add(30) / 60)
    } else {
        format!("{}h", seconds.saturating_add(1800) / 3600)
    }
}

pub(crate) fn short_id(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// The origin line: tainted requests say why, and say what cannot be done with them.
fn origin_lines(record: &Record) -> Vec<String> {
    if !record.tainted {
        return vec![
            "origin     no outside text seen this turn. Still read the command".to_owned(),
        ];
    }
    let mut lines = vec!["origin     TAINTED: approve once only".to_owned()];

    lines.extend(
        record
            .taint
            .iter()
            .map(|reason| format!("             - {}", escape_arg(reason))),
    );

    lines
}

/// Every stored string is shown through `escape_arg`: the agent writes the reason, the folder and the taint text, and none may carry a terminal
/// escape or a newline.
pub(crate) fn describe_request(record: &Record, now: i64) -> Vec<String> {
    let status = record.status_at(now);
    let left = if status == Status::Pending {
        format!(
            ", expires in {}",
            age_text(record.expires_at.saturating_sub(now))
        )
    } else {
        String::new()
    };
    let name = status.name();
    let mut lines = Vec::new();

    if record.permission {
        lines.push(
            "permission prompt (the agent's Claude asks to use this tool; allowing runs nothing here):".to_owned(),
        );
    } else {
        lines.push("command (exact argv, run with no shell):".to_owned());
    }
    lines.extend(argv_lines(&record.argv));
    lines.push(format!("folder     {}", escape_arg(&record.cwd)));
    lines.push(format!("workspace  {}", escape_arg(&record.ws)));
    lines.extend(origin_lines(record));

    if record.permission {
        lines.push(format!(
            "status     {name}{left}. If unanswered, it is declined and the agent continues with other work"
        ));
    } else {
        lines.push(format!(
            "status     {name}{left}, timeout {}s",
            record.timeout_ms.saturating_add(500).div_euclid(1000)
        ));
        lines.push("reason (written by the agent, not verified):".to_owned());
        lines.push(format!(
            "  {}",
            if record.why.is_empty() {
                "(none)".to_owned()
            } else {
                escape_arg(&record.why)
            }
        ));
    }
    lines.push(format!("request    {}", record.id));

    lines
}
