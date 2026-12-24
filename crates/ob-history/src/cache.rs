//! `--by cache`: Nx cache use and check reuse per check command.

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

/// One check command's runs and the calls its pass or failure store answered.
struct Reuse<'a> {
    command: &'a str,
    ran: f64,
    reused: f64,
    replayed: f64,
}

/// The commands with at least one answer from the store, most answers first.
fn reuses<'a>(records: &[&'a Record]) -> Vec<Reuse<'a>> {
    let mut out: Vec<Reuse<'a>> = Vec::new();
    for record in records {
        let Record::CheckReuse(hit) = *record else {
            continue;
        };
        let at = out
            .iter()
            .position(|item| item.command == hit.command)
            .unwrap_or_else(|| {
                out.push(Reuse {
                    command: &hit.command,
                    ran: 0.0,
                    reused: 0.0,
                    replayed: 0.0,
                });
                out.len().saturating_sub(1)
            });
        let Some(item) = out.get_mut(at) else {
            continue;
        };
        if hit.outcome == "replayed" {
            item.replayed += 1.0;
        } else {
            item.reused += 1.0;
        }
    }
    for record in records {
        let Record::Check(ch) = *record else { continue };
        // a call that gave up or was stopped while it queued ran nothing
        let never_ran =
            ch.run_ms == 0.0 && ((ch.exit - 75.0).abs() < f64::EPSILON || ch.killed == Some(true));
        if never_ran {
            continue;
        }
        if let Some(item) = out.iter_mut().find(|item| item.command == ch.command) {
            item.ran += 1.0;
        }
    }
    out.sort_by(|first, second| {
        (second.reused + second.replayed).total_cmp(&(first.reused + first.replayed))
    });
    out
}

/// The store's answers as text; nothing when no check was answered from it.
fn reuse_lines(records: &[&Record], limit: usize) -> Vec<String> {
    let all = reuses(records);
    if all.is_empty() {
        return Vec::new();
    }
    let mut out = vec![
        String::new(),
        "Check reuse: calls that ran, reused a pass or replayed a failure".to_owned(),
        "   ran reused replayed  reuse%  command".to_owned(),
    ];
    for item in all.iter().take(limit) {
        let hits = item.reused + item.replayed;
        out.push(format!(
            "  {} {} {} {}%  {}",
            pad_start(&js_str(item.ran), 4),
            pad_start(&js_str(item.reused), 6),
            pad_start(&js_str(item.replayed), 8),
            pad_start(&js_str(round_js(hits / (hits + item.ran) * 100.0)), 6),
            item.command
        ));
    }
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
    let mut out = nx_lines(records, limit);
    out.extend(reuse_lines(records, limit));
    out
}

fn nx_lines(records: &[&Record], limit: usize) -> Vec<String> {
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

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{Record, lines};
    use crate::store::read_records;

    #[test]
    fn reuse_counts_each_commands_runs_passes_and_failures() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let check = r#"{"kind":"check","at":1,"repo":"r","command":"just test","cls":"test","queuedMs":0,"runMs":5,"exit":0}"#;
        let gave_up = r#"{"kind":"check","at":1,"repo":"r","command":"just test","cls":"test","queuedMs":9,"runMs":0,"exit":75}"#;
        let reused = r#"{"kind":"check-reuse","at":2,"repo":"r","command":"just test","cls":"test","outcome":"reused"}"#;
        let replayed = r#"{"kind":"check-reuse","at":3,"repo":"r","command":"just test","cls":"test","outcome":"replayed"}"#;
        std::fs::write(
            dir.path().join("w.jsonl"),
            [check, check, gave_up, reused, replayed].join("\n"),
        )?;

        let records = read_records(dir.path(), "w", 0.0);
        let text = lines(&records.iter().collect::<Vec<&Record>>(), 25);

        assert_eq!(
            text.last().map(String::as_str),
            Some("     2      1        1     50%  just test")
        );
        Ok(())
    }
}
