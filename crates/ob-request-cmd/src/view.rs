//! How a stored request reads to the person approving it.
//!
//! Drawn from stored fields, never by a model: the agent writes the argv and reason, so both are escaped and the reason
//! is labelled.

use ob_request::shown;
pub(crate) use ob_request::shown::escape_arg;
use ob_units::{Millis, ShortAge};

use crate::store::{Record, Status};

pub(crate) fn age_text(ms: i64) -> String {
    ShortAge::from(Millis::from(u64::try_from(ms).unwrap_or_default())).to_string()
}

pub(crate) fn short_id(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

fn origin_lines(record: &Record) -> Vec<String> {
    shown::origin_lines(record.tainted, &record.taint)
        .into_iter()
        .enumerate()
        .map(|(at, line)| {
            if at == 0 {
                format!("origin     {line}")
            } else {
                format!("             {line}")
            }
        })
        .collect()
}

/// Every stored string goes through `escape_arg`: the agent writes them, so none may carry a terminal escape or
/// newline.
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

    lines.push(shown::heading(record.permission).to_owned());
    lines.extend(
        shown::argv_lines(&record.argv)
            .iter()
            .map(|line| format!("  {line}")),
    );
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
        lines.push(format!("  {}", shown::reason(&record.why)));
    }
    lines.push(format!("request    {}", record.id));

    lines
}
