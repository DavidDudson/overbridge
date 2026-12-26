//! Pins the held parts of a perf rebuild: the same bytes as a cold fold, and no second read of an unchanged source.

#![expect(
    clippy::significant_drop_tightening,
    reason = "the fake holds its lock for a whole call"
)]

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use ob_history::deps::Deps;
use ob_history::perf::{self, Parts};
use ob_history::store::{Logs, Stamp};
use pretty_assertions::assert_eq;
use serde_json::json;

const NOW: u64 = 1_760_000_000_000;
const HOUR: u64 = 3_600_000;
const DAY: u64 = 86_400_000;

#[derive(Debug, Default)]
struct Log {
    lines: Vec<String>,
    appended: i64,
}

#[derive(Debug, Default)]
struct Fake {
    logs: Mutex<BTreeMap<(String, String), Log>>,
    reads: Mutex<Vec<String>>,
}

impl Fake {
    fn append(&self, dir: &str, ws: &str, lines: Vec<String>) {
        let mut logs = self.logs.lock().unwrap_or_else(PoisonError::into_inner);
        let log = logs.entry((dir.to_owned(), ws.to_owned())).or_default();
        for line in lines {
            log.appended = log.appended.saturating_add(1);
            log.lines.push(line);
        }
    }

    fn prune(&self, dir: &str, ws: &str, rows: usize) {
        let mut logs = self.logs.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(log) = logs.get_mut(&(dir.to_owned(), ws.to_owned())) {
            log.lines.drain(..rows.min(log.lines.len()));
        }
    }

    fn remove(&self, dir: &str, ws: &str) {
        let mut logs = self.logs.lock().unwrap_or_else(PoisonError::into_inner);
        logs.remove(&(dir.to_owned(), ws.to_owned()));
    }

    fn take_reads(&self) -> Vec<String> {
        let mut reads = self.reads.lock().unwrap_or_else(PoisonError::into_inner);
        let mut taken = std::mem::take(&mut *reads);
        taken.sort();
        taken
    }
}

impl Logs for Fake {
    fn workspaces(&self, dir: &str) -> Vec<String> {
        let logs = self.logs.lock().unwrap_or_else(PoisonError::into_inner);
        logs.keys()
            .filter(|(held, _)| held == dir)
            .map(|(_, ws)| ws.clone())
            .collect()
    }

    fn lines(&self, dir: &str, ws: &str) -> Vec<u8> {
        self.reads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(format!("{dir}/{ws}"));
        let logs = self.logs.lock().unwrap_or_else(PoisonError::into_inner);
        logs.get(&(dir.to_owned(), ws.to_owned()))
            .map_or_default(|log| log.lines.join("\n").into_bytes())
    }

    fn stamp(&self, dir: &str, ws: &str) -> Option<Stamp> {
        let logs = self.logs.lock().unwrap_or_else(PoisonError::into_inner);
        let log = logs.get(&(dir.to_owned(), ws.to_owned()));
        Some(Stamp {
            last: log.map_or(0, |log| log.appended),
            rows: log.map_or(0, |log| i64::try_from(log.lines.len()).unwrap_or(i64::MAX)),
        })
    }
}

/// A seeded linear congruential generator.
struct Seed(u64);

impl Seed {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33).checked_rem(bound).unwrap_or(0)
    }
}

fn with(mut row: serde_json::Value, key: &str, value: serde_json::Value) -> serde_json::Value {
    if let Some(fields) = row.as_object_mut() {
        fields.insert(key.to_owned(), value);
    }
    row
}

fn usage(seed: &mut Seed) -> serde_json::Value {
    let (input, output) = (seed.below(5_000), seed.below(9_000));
    let model = if seed.below(2) == 0 {
        "claude-sonnet-5-5"
    } else {
        "claude-opus-5-5"
    };
    let counts = json!({"input": input, "output": output, "cacheCreate": 700, "cacheCreate1h": 200,
        "cacheRead": seed.below(90_000), "thinking": 40, "calls": 1, "webSearch": 0, "webFetch": 0});
    let all = counts.clone();
    let all = with(all, "models", json!({model: 1}));
    with(all, "byModel", json!({model: counts}))
}

/// One turn starting at `at`: a prompt, tool calls of which some stay open, and what a workspace records around them.
fn turn(seed: &mut Seed, at: u64, id: &str) -> Vec<serde_json::Value> {
    let claude = |offset: u64, event: &str| json!({"kind": "claude", "at": at.saturating_add(offset), "event": event, "session": "s"});
    let tool = |offset: u64, event: &str, call: &str| {
        [
            ("id", json!(call)),
            ("tool", json!("Bash")),
            ("label", json!("cargo test")),
            ("cls", json!("test")),
        ]
        .into_iter()
        .fold(claude(offset, event), |row, (key, value)| {
            with(row, key, value)
        })
    };
    let (first, second) = (format!("{id}a"), format!("{id}b"));
    let spent = seed.below(400_000);
    let mut rows = vec![
        claude(0, "UserPromptSubmit"),
        tool(10, "PreToolUse", &first),
        tool(
            seed.below(200_000).saturating_add(20),
            "PostToolUse",
            &first,
        ),
        tool(210_000, "PreToolUse", &second),
    ];
    if seed.below(4) != 0 {
        rows.push(tool(spent.saturating_add(220_000), "PostToolUse", &second));
        rows.push(claude(700_000, "Stop"));
    }
    let spent_usage = with(usage(seed), "kind", json!("usage"));
    let spent_usage = with(spent_usage, "at", json!(at.saturating_add(700_001)));
    rows.push(spent_usage);
    rows.push(
        json!({"kind": "check", "at": at.saturating_add(300_000), "repo": "app",
        "command": "cargo test", "full": "cargo test -p a", "group": "cargo test", "cls": "test",
        "queuedMs": seed.below(9_000), "heavy": true, "runMs": seed.below(300_000),
        "exit": seed.below(2)}),
    );
    rows.extend(extras(seed, at, id));
    rows
}

fn extras(seed: &mut Seed, at: u64, id: &str) -> Option<serde_json::Value> {
    let at = at.saturating_add(400_000);
    let tree = format!("t{}", seed.below(5));
    Some(match seed.below(8) {
        0 => json!({"kind": "stage", "at": at, "stage": "plan", "cell": "active"}),
        1 => json!({"kind": "stage", "at": at, "stage": "build", "cell": "active"}),
        2 => json!({"kind": "review", "at": at, "repo": "app", "branch": "b", "tree": tree,
            "run": id, "status": "ok", "wallMs": seed.below(90_000), "costUsd": 0.7,
            "reviewers": []}),
        3 => json!({"kind": "denial", "at": at, "source": "permission", "tool": "Grep",
            "rule": "permission:net", "reason": "refused"}),
        4 => json!({"kind": "reclaim", "at": at, "reason": "memory", "cpuPercent": 61,
            "memPercent": 48, "procs": 9, "killed": ["tsc"], "told": true}),
        5 => json!({"kind": "tasks", "at": at, "counts": {"left": seed.below(5), "blocked": 0,
            "acsMet": 1, "acsSkipped": 0, "acsOpen": 2}}),
        6 => json!({"kind": "subagent", "at": at, "agent": id, "atype": "Explore",
            "usage": usage(seed)}),
        _ => return None,
    })
}

/// Turns over the nine days before `NOW`, the last ones inside its final hour.
fn history(seed: &mut Seed, ws: &str) -> Vec<String> {
    let mut at = NOW.saturating_sub(9 * DAY);
    let mut lines = Vec::new();
    for number in 0..80 {
        if at >= NOW {
            break;
        }
        let rows = turn(seed, at, &format!("{ws}{number}"));
        lines.extend(rows.iter().map(ToString::to_string));
        let left = NOW.saturating_sub(at);
        at = at.saturating_add(seed.below(left.min(8 * HOUR)).saturating_add(900_000));
    }
    lines
}

fn samples(seed: &mut Seed, kind: &str) -> Vec<String> {
    (0..40_u64)
        .map(|number| {
            let at = NOW.saturating_sub(40_u64.saturating_sub(number).saturating_mul(5 * HOUR));
            json!({"kind": kind, "at": at, "rssKb": seed.below(900_000), "cpu": seed.below(100),
                "procs": 9, "load1": 3.5, "memUsedPercent": 41, "memAvailKb": 1000,
                "memTotalKb": 16_000, "swapUsedPercent": 2,
                "fiveHour": {"pct": seed.below(100), "resetsAt": 1_760_050_000}})
            .to_string()
        })
        .collect()
}

fn filled() -> (Fake, Seed) {
    let fake = Fake::default();
    let mut seed = Seed(2606);
    for ws in ["alpha", "beta", "gamma", "delta", "eps"] {
        fake.append("history", ws, history(&mut seed, ws));
    }
    fake.append("usage-history", "alpha", samples(&mut seed, "usage-sample"));
    fake.append(
        "usage-history",
        "@machine",
        samples(&mut seed, "machine-sample"),
    );
    fake.append(
        "usage-history",
        "@limits",
        samples(&mut seed, "limit-sample"),
    );
    let error = json!({"kind": "engine-error", "at": NOW - HOUR, "fp": "f", "component": "server",
        "message": "boom", "frame": "run", "count": 1});
    fake.append("engine-errors", "@engine", vec![error.to_string()]);
    (fake, seed)
}

fn deps(input_price: u64) -> Result<Deps, serde_json::Error> {
    let price = json!({"input": input_price, "output": 15, "cacheRead": 0.3});
    serde_json::from_value(json!({
        "prices": {"claude-sonnet-5-5": price, "claude-opus-5-5": price},
        "maxParallel": 4, "utcOffsetMinutes": 600, "usageGapMs": 900_000, "idleDays": 3,
        "claims": [{"ws": "beta", "created": "2025-10-01T00:00:00.000Z"}],
    }))
}

fn same(fake: &Fake, held: &Parts, deps: &Deps, now: u64) -> anyhow::Result<()> {
    let now = serde_json::from_value::<f64>(json!(now))?;
    let kept = perf::compute_held(fake, held, deps, now)?;
    let cold = perf::compute_from(fake, deps, now)?;
    assert_eq!(
        serde_json::to_string(&kept)?,
        serde_json::to_string(&cold)?,
        "held parts at {now}"
    );
    Ok(())
}

#[test]
fn held_parts_fold_to_the_bytes_of_a_cold_fold() -> anyhow::Result<()> {
    let (fake, mut seed) = filled();
    let (held, prices) = (Parts::default(), deps(3)?);
    for now in [
        NOW,
        NOW + 600_000,
        NOW + 2 * HOUR,
        NOW + 25 * HOUR,
        NOW + 8 * DAY,
    ] {
        same(&fake, &held, &prices, now)?;
    }
    same(&fake, &held, &prices, NOW - HOUR)?;

    fake.append("history", "beta", history(&mut seed, "beta2"));
    fake.prune("history", "alpha", 100);
    fake.remove("history", "gamma");
    fake.append("history", "zeta", history(&mut seed, "zeta"));
    fake.append(
        "usage-history",
        "@machine",
        samples(&mut seed, "machine-sample"),
    );
    same(&fake, &held, &prices, NOW + 2 * HOUR)?;
    same(&fake, &held, &deps(7)?, NOW + 3 * HOUR)
}

#[test]
fn an_unchanged_source_is_not_read_again() -> anyhow::Result<()> {
    let (fake, mut seed) = filled();
    let (held, prices) = (Parts::default(), deps(3)?);
    perf::compute_held(&fake, &held, &prices, 1_760_000_000_000.0)?;
    assert_eq!(fake.take_reads().len(), 9);

    // past the 1h, 24h and 7d windows of every record
    for now in [
        1_760_007_200_000.0,
        1_760_090_000_000.0,
        1_760_700_000_000.0,
    ] {
        perf::compute_held(&fake, &held, &prices, now)?;
    }
    assert_eq!(fake.take_reads(), Vec::<String>::new());

    fake.append("history", "beta", history(&mut seed, "beta2"));
    perf::compute_held(&fake, &held, &prices, 1_760_700_000_000.0)?;
    assert_eq!(fake.take_reads(), ["history/beta"]);
    Ok(())
}
