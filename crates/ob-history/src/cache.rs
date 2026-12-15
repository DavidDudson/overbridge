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
        let mut m = Map::new();
        m.insert("command".to_owned(), Value::String(self.command.to_owned()));
        m.insert("runs".to_owned(), num(self.runs));
        m.insert("hit".to_owned(), num(self.hit));
        m.insert("miss".to_owned(), num(self.miss));
        m.insert("replay".to_owned(), num(self.replay));
        m.insert("startupMs".to_owned(), num(self.startup_ms()));
        m.insert("runMs".to_owned(), num(self.run_ms));
        m.insert("startupTotalMs".to_owned(), num(self.startup_total_ms));
        m.insert("daemon".to_owned(), Value::Object(daemon));
        Value::Object(m)
    }
}

/// Check runs that recorded Nx cache counts, one tally per command label, most runs first.
fn tallies<'a>(records: &[&'a Record]) -> Vec<Tally<'a>> {
    let mut out: Vec<Tally<'a>> = Vec::new();
    for record in records {
        let Record::Check(c) = *record else { continue };
        let Some(nx) = &c.nx else { continue };
        let at = if let Some(i) = out.iter().position(|t| t.command == c.command) {
            i
        } else {
            out.push(Tally {
                command: &c.command,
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
        };
        let Some(t) = out.get_mut(at) else { continue };
        t.runs += 1.0;
        t.hit += nx.hit;
        t.miss += nx.miss;
        t.replay += nx.replay;
        t.run_ms += c.run_ms;
        if let Some(startup) = nx.startup_ms {
            t.startup_total_ms += startup;
            t.startups += 1.0;
        }
        match nx.daemon {
            None => t.unknown += 1.0,
            Some(true) => t.on += 1.0,
            Some(false) => t.off += 1.0,
        }
    }
    out.sort_by(|a, b| b.runs.total_cmp(&a.runs));
    out
}

/// The tallies as the JSON the TypeScript command prints.
#[must_use]
pub fn to_json(records: &[&Record]) -> Value {
    Value::Array(tallies(records).iter().map(Tally::to_json).collect())
}

/// `--by cache` as text, at most `limit` commands.
#[must_use]
pub fn lines(records: &[&Record], limit: usize) -> Vec<String> {
    let all = tallies(records);
    let mut out = vec![
        "Nx check runs: tasks by cache result (hit restored from cache, replay cache hit with outputs already in place, miss ran), start-up before the first task, daemon on/off/unknown".to_owned(),
        "  runs   hit replay  miss  hit%  startup  of run  daemon      command".to_owned(),
    ];
    if all.is_empty() {
        out.push("  no Nx runs recorded yet (only check runs through `overbridge check` while output is not a terminal)".to_owned());
        return out;
    }
    for t in all.iter().take(limit) {
        let tasks = t.hit + t.replay + t.miss;
        let rate = if tasks > 0.0 {
            round_js((t.hit + t.replay) / tasks * 100.0)
        } else {
            0.0
        };
        let share = if t.run_ms > 0.0 {
            round_js(t.startup_total_ms / t.run_ms * 100.0)
        } else {
            0.0
        };
        let daemon = format!("{}/{}/{}", js_str(t.on), js_str(t.off), js_str(t.unknown));
        out.push(format!(
            "  {} {} {} {} {}% {} {}%  {}  {}",
            pad_start(&js_str(t.runs), 4),
            pad_start(&js_str(t.hit), 5),
            pad_start(&js_str(t.replay), 6),
            pad_start(&js_str(t.miss), 5),
            pad_start(&js_str(rate), 4),
            pad_start(&secs(t.startup_ms()), 8),
            pad_start(&js_str(share), 5),
            pad_end(&daemon, 10),
            t.command
        ));
    }
    out
}
