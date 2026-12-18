//! Nx cache use per check command, folded from the `nx` field of check records (`src/cache-stats.ts`).

use serde_json::{Map, Value};

use crate::call_views::secs;
use crate::num::{js_str, num, round_js};
use crate::record::Record;
use crate::report::{pad_end, pad_start};

/// One check command's Nx runs.
struct Tally<'a> {
    command: &'a str,
    runs: f64,
    hit: f64,
    miss: f64,
    replay: f64,
    run_ms: f64,
    startup_total_ms: f64,
    startups: f64,
    on: f64,
    off: f64,
    unknown: f64,
}

impl Tally<'_> {
    /// Mean ms before the first task, over the runs that recorded it.
    fn startup_ms(&self) -> f64 {
        if self.startups > 0.0 {
            round_js(self.startup_total_ms / self.startups)
        } else {
            0.0
        }
    }

    fn to_json(&self) -> Value {
        let mut daemon = Map::new();
        daemon.insert("on".to_owned(), num(self.on));
        daemon.insert("off".to_owned(), num(self.off));
        daemon.insert("unknown".to_owned(), num(self.unknown));
        let mut meta = Map::new();
        meta.insert("command".to_owned(), Value::String(self.command.to_owned()));
        meta.insert("runs".to_owned(), num(self.runs));
        meta.insert("hit".to_owned(), num(self.hit));
        meta.insert("miss".to_owned(), num(self.miss));
        meta.insert("replay".to_owned(), num(self.replay));
        meta.insert("startupMs".to_owned(), num(self.startup_ms()));
        meta.insert("runMs".to_owned(), num(self.run_ms));
        meta.insert("startupTotalMs".to_owned(), num(self.startup_total_ms));
        meta.insert("daemon".to_owned(), Value::Object(daemon));
        Value::Object(meta)
    }
}

/// Check runs that recorded Nx cache counts, one tally per command label, most runs first.
fn tallies<'a>(records: &[&'a Record]) -> Vec<Tally<'a>> {
    let mut out: Vec<Tally<'a>> = Vec::new();
    for record in records {
        let Record::Check(ch) = *record else { continue };
        let Some(nx) = &ch.nx else { continue };
        let at = out
            .iter()
            .position(|item| item.command == ch.command)
            .unwrap_or_else(|| {
                out.push(Tally {
                    command: &ch.command,
                    runs: 0.0,
                    hit: 0.0,
                    miss: 0.0,
                    replay: 0.0,
                    run_ms: 0.0,
                    startup_total_ms: 0.0,
                    startups: 0.0,
                    on: 0.0,
                    off: 0.0,
                    unknown: 0.0,
                });
                out.len().saturating_sub(1)
            });
        let Some(item) = out.get_mut(at) else {
            continue;
        };
        item.runs += 1.0;
        item.hit += nx.hit;
        item.miss += nx.miss;
        item.replay += nx.replay;
        item.run_ms += ch.run_ms;
        if let Some(startup) = nx.startup_ms {
            item.startup_total_ms += startup;
            item.startups += 1.0;
        }
        match nx.daemon {
            None => item.unknown += 1.0,
            Some(true) => item.on += 1.0,
            Some(false) => item.off += 1.0,
        }
    }
    out.sort_by(|first, second| second.runs.total_cmp(&first.runs));
    out
}

/// The tallies as the JSON the TypeScript command prints.
#[must_use]
pub(crate) fn to_json(records: &[&Record]) -> Value {
    Value::Array(tallies(records).iter().map(Tally::to_json).collect())
}

/// `--by cache` as text, at most `limit` commands.
#[must_use]
pub(crate) fn lines(records: &[&Record], limit: usize) -> Vec<String> {
    let all = tallies(records);
    let mut out = vec![
        "Nx check runs: tasks by cache result (hit restored from cache, replay cache hit with outputs already in place, miss ran), start-up before the first task, daemon on/off/unknown".to_owned(),
        "  runs   hit replay  miss  hit%  startup  of run  daemon      command".to_owned(),
    ];
    if all.is_empty() {
        out.push("  no Nx runs recorded yet (only check runs through `overbridge check` while output is not a terminal)".to_owned());
        return out;
    }
    for item in all.iter().take(limit) {
        let tasks = item.hit + item.replay + item.miss;
        let rate = if tasks > 0.0 {
            round_js((item.hit + item.replay) / tasks * 100.0)
        } else {
            0.0
        };
        let share = if item.run_ms > 0.0 {
            round_js(item.startup_total_ms / item.run_ms * 100.0)
        } else {
            0.0
        };
        let daemon = format!(
            "{}/{}/{}",
            js_str(item.on),
            js_str(item.off),
            js_str(item.unknown)
        );
        out.push(format!(
            "  {} {} {} {} {}% {} {}%  {}  {}",
            pad_start(&js_str(item.runs), 4),
            pad_start(&js_str(item.hit), 5),
            pad_start(&js_str(item.replay), 6),
            pad_start(&js_str(item.miss), 5),
            pad_start(&js_str(rate), 4),
            pad_start(&secs(item.startup_ms()), 8),
            pad_start(&js_str(share), 5),
            pad_end(&daemon, 10),
            item.command
        ));
    }
    out
}
