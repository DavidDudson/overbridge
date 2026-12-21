//! The usage part of a top panel's title (`usageTitle` of the TypeScript): the workspace's CPU, memory, processes and
//! running subagents, then the server's, from the sample the server writes to `<meta>/usage.json`.

use serde_json::Value;

/// A sample older than this is not shown as current: three of the server's ten-second passes.
pub const MAX_AGE_MS: f64 = 30_000.0;

/// What a group of the sample is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Workspace,
    Orchestration,
    Server,
    Other,
}

/// One group of the sample: a workspace, an orchestration tab or the server.
#[derive(Debug, Clone, PartialEq)]
struct Group {
    name: String,
    kind: Kind,
    cpu_percent: f64,
    rss_kb: f64,
    procs: u64,
    subagents: usize,
}

/// The server's last usage sample.
#[derive(Debug, Clone, PartialEq)]
pub struct Usage {
    at: f64,
    groups: Vec<Group>,
}

fn kind_of(name: &str) -> Option<Kind> {
    Some(match name {
        "workspace" => Kind::Workspace,
        "orchestration" => Kind::Orchestration,
        "server" => Kind::Server,
        "session" | "stray" | "gone" => Kind::Other,
        _ => return None,
    })
}

fn is_proc(node: &Value) -> bool {
    let number = |key: &str| node.get(key).is_some_and(Value::is_number);
    let text = |key: &str| node.get(key).is_some_and(Value::is_string);

    number("pid")
        && text("comm")
        && text("label")
        && number("cpuPercent")
        && number("rssKb")
        && number("elapsedSeconds")
        && node
            .get("children")
            .and_then(Value::as_array)
            .is_some_and(|kids| kids.iter().all(is_proc))
}

fn is_subagent(node: &Value) -> bool {
    node.get("id").is_some_and(Value::is_string)
        && node.get("type").is_some_and(Value::is_string)
        && node.get("startedMs").is_some_and(Value::is_number)
}

fn group_of(raw: &Value) -> Option<Group> {
    let number = |key: &str| raw.get(key).and_then(Value::as_f64);
    let roots = raw.get("roots")?.as_array()?;
    let subagents = raw.get("subagents")?.as_array()?;

    if !roots.iter().all(is_proc) || !subagents.iter().all(is_subagent) {
        return None;
    }

    Some(Group {
        name: raw.get("name")?.as_str()?.to_owned(),
        kind: kind_of(raw.get("kind")?.as_str()?)?,
        cpu_percent: number("cpuPercent")?,
        rss_kb: number("rssKb")?,
        procs: raw.get("procs")?.as_u64()?,
        subagents: subagents.len(),
    })
}

/// The sample in a parsed `usage.json`; none when its shape is wrong. A group that is not well formed is left out.
#[must_use]
pub fn parse_usage(raw: &Value) -> Option<Usage> {
    let at = raw.get("at")?.as_f64()?;
    let groups = raw.get("groups")?.as_array()?;

    raw.get("cpuSeconds")?.as_object()?;

    Some(Usage {
        at,
        groups: groups.iter().filter_map(group_of).collect(),
    })
}

/// The sample when it is recent enough to show at `now_ms`.
#[must_use]
pub fn fresh(usage: Option<Usage>, now_ms: f64) -> Option<Usage> {
    usage.filter(|sample| now_ms - sample.at < MAX_AGE_MS)
}

/// `toFixed(1)`: a value exactly halfway between two tenths rounds up, as JavaScript does.
fn one_decimal(value: f64) -> String {
    let tenths = value * 10.0;
    let tie =
        (value * 4.0).fract().abs() < f64::EPSILON && (tenths.fract() - 0.5).abs() < f64::EPSILON;

    if tie {
        format!("{:.1}", tenths.ceil() / 10.0)
    } else {
        format!("{value:.1}")
    }
}

/// `1.2G`, `340M`, `12K` for a size in kB.
fn format_kb(kb: f64) -> String {
    if kb >= 1024.0 * 1024.0 {
        format!("{}G", one_decimal(kb / 1024.0 / 1024.0))
    } else if kb >= 1024.0 {
        format!("{}M", (kb / 1024.0).round())
    } else {
        format!("{}K", kb.round())
    }
}

/// `12%` or `0.4%` for a CPU share.
fn format_cpu(percent: f64) -> String {
    if percent >= 10.0 {
        format!("{}%", percent.round())
    } else {
        format!("{}%", one_decimal(percent))
    }
}

/// The usage part of a panel's title for `ws`. With no recent sample the server is not sampling, which means it is down or
/// unreachable.
#[must_use]
pub fn usage_title(usage: Option<&Usage>, ws: &str) -> String {
    let Some(sample) = usage else {
        return "server not sampling".to_owned();
    };
    let mine = sample.groups.iter().find(|group| {
        group.name == ws && matches!(group.kind, Kind::Workspace | Kind::Orchestration)
    });
    let server = sample
        .groups
        .iter()
        .find(|group| group.kind == Kind::Server);
    let own = mine.map_or_else(String::new, |group| {
        let subs = match group.subagents {
            0 => String::new(),
            1 => " \u{b7} 1 subagent".to_owned(),
            many => format!(" \u{b7} {many} subagents"),
        };

        format!(
            "cpu {} \u{b7} {} \u{b7} {} procs{subs}",
            format_cpu(group.cpu_percent),
            format_kb(group.rss_kb),
            group.procs
        )
    });
    let srv = server.map_or_else(
        || "server down".to_owned(),
        |group| {
            format!(
                "server {} {}",
                format_cpu(group.cpu_percent),
                format_kb(group.rss_kb)
            )
        },
    );

    [own, srv]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}
