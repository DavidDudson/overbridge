//! The text of the call views: one table per `--by` view, padded the way the TypeScript command prints it.

use crate::call_views::{
    CallRow, ScriptTally, chain_tallies, failure_tallies, gate_tallies, output_tallies,
    pattern_tallies, repl_tally, retry_tallies, script_tallies, secs,
};
use crate::num::{js_str, round_js, to_f64};
use crate::report::pad_start;

fn kilo(tokens: f64) -> String {
    if tokens >= 10_000.0 {
        format!("{}k", js_str(round_js(tokens / 1000.0)))
    } else {
        js_str(tokens)
    }
}

fn clip(string: &str) -> String {
    if string.encode_utf16().count() > 90 {
        let head: String = string.chars().take(89).collect();
        format!("{head}…")
    } else {
        string.to_owned()
    }
}

fn col(value: usize, width: usize) -> String {
    pad_start(&value.to_string(), width)
}

fn secs_col(ms: f64, width: usize) -> String {
    pad_start(&secs(ms), width)
}

fn rows_or(lines: Vec<String>, empty: &str) -> Vec<String> {
    if lines.is_empty() {
        vec![empty.to_owned()]
    } else {
        lines
    }
}

fn pattern_lines(rows: &[&CallRow], limit: usize) -> Vec<String> {
    let bash = rows.iter().filter(|rec| rec.tool == "Bash").count();
    let known = rows
        .iter()
        .filter(|rec| rec.tool == "Bash" && rec.pattern.is_some())
        .count();
    let mut out = vec![
        format!(
            "Bash calls by pattern ({known} of {bash} calls have a pattern; the rest are grouped by label)"
        ),
        "  calls   total    p50    p95  fail  repl  pattern".to_owned(),
    ];
    out.extend(pattern_tallies(rows).iter().take(limit).map(|time| {
        format!(
            "  {} {} {} {} {} {}  {}",
            col(time.count, 5),
            secs_col(time.ms, 7),
            secs_col(time.p50, 6),
            secs_col(time.p95, 6),
            col(time.failed, 5),
            col(time.in_repl, 5),
            clip(&time.pattern)
        )
    }));
    out
}

fn output_lines(rows: &[&CallRow], limit: usize) -> Vec<String> {
    let mut out = vec![
        "what came back to context, approximate tokens (calls with a recorded size only)"
            .to_owned(),
        "  calls  tokens    max chars  call".to_owned(),
    ];
    out.extend(output_tallies(rows).iter().take(limit).map(|time| {
        format!(
            "  {} {} {}  {}",
            col(time.count, 5),
            pad_start(&kilo(time.tokens), 7),
            pad_start(&kilo(time.max), 10),
            clip(&time.key)
        )
    }));
    out
}

fn retry_lines(rows: &[&CallRow], limit: usize) -> Vec<String> {
    let mut out = vec![
        "what followed a failed Bash call in the same turn".to_owned(),
        "  calls fail  same tweak other  last  program".to_owned(),
    ];
    let body = retry_tallies(rows)
        .iter()
        .take(limit)
        .map(|elem| {
            format!(
                "  {} {} {} {} {} {}  {}",
                col(elem.calls, 5),
                col(elem.failed, 4),
                col(elem.same, 5),
                col(elem.tweaked, 5),
                col(elem.other, 5),
                col(elem.last, 5),
                elem.label
            )
        })
        .collect();
    out.extend(rows_or(body, "  no failed Bash calls"));
    out
}

fn repl_lines(rows: &[&CallRow]) -> Vec<String> {
    let time = repl_tally(rows);
    let share = if time.bash_calls > 0 {
        let pct = 100.0 * to_f64(time.inner_bash) / to_f64(time.bash_calls);
        js_str(round_js(pct))
    } else {
        "0".to_owned()
    };
    let mut out = vec![
        format!(
            "REPL calls {} ({}); Bash calls {}, of which {} ({share}%) ran inside a REPL call ({}), most in one call {}",
            time.repl_calls,
            secs(time.repl_ms),
            time.bash_calls,
            time.inner_bash,
            secs(time.inner_ms),
            time.max_inner
        ),
        "  calls   total  pattern of the Bash calls made inside REPL".to_owned(),
    ];
    out.extend(time.top.iter().map(|elem| {
        format!(
            "  {} {}  {}",
            col(elem.count, 5),
            secs_col(elem.ms, 7),
            clip(&elem.pattern)
        )
    }));
    out
}

fn chain_lines(rows: &[&CallRow], limit: usize) -> Vec<String> {
    let mut out = vec![
        "runs of 3+ Bash calls with the same pattern in one turn: candidates for one call"
            .to_owned(),
        "  runs calls  max   total  pattern".to_owned(),
    ];
    let body = chain_tallies(rows, 3)
        .iter()
        .take(limit)
        .map(|elem| {
            format!(
                "  {} {} {} {}  {}",
                col(elem.runs, 4),
                col(elem.calls, 5),
                col(elem.max, 4),
                secs_col(elem.ms, 7),
                clip(&elem.pattern)
            )
        })
        .collect();
    out.extend(rows_or(body, "  none"));
    out
}

fn failure_lines(rows: &[&CallRow], limit: usize) -> Vec<String> {
    let mut out = vec![
        "failed calls by program and class".to_owned(),
        "  count  program / class".to_owned(),
    ];
    let body = failure_tallies(rows)
        .iter()
        .take(limit)
        .map(|elem| format!("  {}  {}: {}", col(elem.count, 5), elem.label, elem.fail))
        .collect();
    out.extend(rows_or(body, "  none"));
    out
}

fn script_line(elem: &ScriptTally) -> String {
    let imports = if elem.imports.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = elem
            .imports
            .iter()
            .map(|(size, kind)| format!("{size} {kind}"))
            .collect();
        format!(": {}", list.join(", "))
    };
    format!(
        "  {} {} {} {} {} {} {} {} {} {}  {}{imports}",
        col(elem.calls, 5),
        col(elem.workspaces, 4),
        col(elem.json, 5),
        col(elem.json_rewrites, 7),
        col(elem.json_reads, 6),
        col(elem.writes, 5),
        col(elem.unprofiled, 6),
        col(elem.failed, 5),
        secs_col(elem.p50, 6),
        secs_col(elem.p95, 6),
        elem.interp
    )
}

fn script_lines(rows: &[&CallRow], limit: usize) -> Vec<String> {
    let mut out = vec![
        "interpreter calls: how many handle JSON and how many of those rewrite files (from the script profile, never the script)".to_owned(),
        "  calls   ws  json rewrite  reads write noprof  fail    p50    p95  interpreter: imports".to_owned(),
    ];
    let body = script_tallies(rows)
        .iter()
        .take(limit)
        .map(script_line)
        .collect();
    out.extend(rows_or(body, "  no interpreter calls"));
    out
}

fn gate_lines(rows: &[&CallRow]) -> Vec<String> {
    let mut out = vec![
        "Bash calls that commit or push, alone or in a chain. A chained call counts under each (whole-call time. A hook's share is not separable. After check ignores edits since the check)".to_owned(),
        "  calls   total    p50    p95  after check  time after  call".to_owned(),
    ];
    let body = gate_tallies(rows)
        .iter()
        .map(|time| {
            format!(
                "  {} {} {} {} {} {}  {}",
                col(time.calls, 5),
                secs_col(time.ms, 7),
                secs_col(time.p50, 6),
                secs_col(time.p95, 6),
                col(time.after_check, 12),
                secs_col(time.after_check_ms, 10),
                time.gate
            )
        })
        .collect();
    out.extend(rows_or(body, "  none"));
    out
}

/// The text of one view, at most limit rows.
#[must_use]
pub(crate) fn call_lines(view: &str, rows: &[&CallRow], limit: usize) -> Vec<String> {
    if rows.is_empty() {
        return vec!["no calls recorded yet".to_owned()];
    }
    match view {
        "patterns" => pattern_lines(rows, limit),
        "output" => output_lines(rows, limit),
        "retries" => retry_lines(rows, limit),
        "repl" => repl_lines(rows),
        "chains" => chain_lines(rows, limit),
        "failures" => failure_lines(rows, limit),
        "scripts" => script_lines(rows, limit),
        _ => gate_lines(rows),
    }
}
