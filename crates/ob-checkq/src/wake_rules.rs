//! What a wake does with the checks an agent queued (`src/check-wake.ts`).
//!
//! Which batches are ready, which entries were lost, what the agent is told and what the inbox records, and whether a tick delivers, thaws,
//! freezes or waits.

use sha2::{Digest as _, Sha256};

use crate::wake::{Batch, Check, Entry, GAVE_UP, LOST_AFTER_MS, Outcome, Pending, Settled};

/// `WATCH_MARKER` of `src/watch-turn.ts`: what a watch-typed message starts with.
const WATCH_MARKER: &str = "overbridge watch:";

/// Entries with no result yet.
#[must_use]
pub fn pending_entries(file: &Pending) -> Vec<&Entry> {
    file.batches
        .iter()
        .flat_map(|batch| batch.entries.iter().filter(|entry| entry.result.is_none()))
        .collect()
}

/// `readyBatches`: those whose every entry has a result.
#[must_use]
pub fn ready_batches(file: &Pending) -> Vec<Batch> {
    file.batches
        .iter()
        .filter(|batch| batch.entries.iter().all(|entry| entry.result.is_some()))
        .cloned()
        .collect()
}

/// `sweepLost`: an entry no live run holds for `LOST_AFTER_MS` is settled as lost.
#[must_use]
pub fn sweep_lost(file: &Pending, live: impl Fn(&Check) -> bool, now_ms: i64) -> Pending {
    let sweep = |entry: &Entry| -> Entry {
        if entry.result.is_some() {
            return entry.clone();
        }
        if live(&entry.check) {
            return Entry {
                missing_since_ms: None,
                ..entry.clone()
            };
        }
        let since = entry.missing_since_ms.unwrap_or(now_ms);

        if now_ms.saturating_sub(since) >= LOST_AFTER_MS {
            return Entry {
                check: entry.check.clone(),
                missing_since_ms: None,
                result: Some(Settled {
                    exit: GAVE_UP,
                    outcome: Outcome::Lost,
                    tail: String::new(),
                    ended_at_ms: now_ms,
                }),
            };
        }

        Entry {
            missing_since_ms: Some(since),
            ..entry.clone()
        }
    };

    Pending {
        batches: file
            .batches
            .iter()
            .map(|batch| Batch {
                entries: batch.entries.iter().map(sweep).collect(),
                ..batch.clone()
            })
            .collect(),
    }
}

/// `withoutDelivered`: what was delivered leaves `file`; a batch that took another check after the read keeps it.
#[must_use]
pub fn without_delivered(file: &Pending, delivered: &[Batch]) -> Pending {
    Pending {
        batches: file
            .batches
            .iter()
            .filter_map(|batch| {
                let left: Vec<Entry> = delivered
                    .iter()
                    .find(|sent| sent.id == batch.id)
                    .map_or_else(
                        || batch.entries.clone(),
                        |sent| {
                            batch
                                .entries
                                .iter()
                                .filter(|entry| {
                                    !sent.entries.iter().any(|done| done.check == entry.check)
                                })
                                .cloned()
                                .collect()
                        },
                    );

                (!left.is_empty()).then(|| Batch {
                    entries: left,
                    ..batch.clone()
                })
            })
            .collect(),
    }
}

fn entries_of(batches: &[Batch]) -> Vec<&Entry> {
    batches.iter().flat_map(|batch| &batch.entries).collect()
}

fn label(entry: &Entry) -> String {
    match &entry.result {
        None => "pending".to_owned(),
        Some(result) if result.outcome == Outcome::Failed => {
            format!("failed (exit {})", result.exit)
        }
        Some(result) => result.outcome.as_str().to_owned(),
    }
}

/// `wakeReport`: each result, with why it did not run and the tail of its output.
#[must_use]
pub fn report(batches: &[Batch]) -> String {
    entries_of(batches)
        .into_iter()
        .map(|entry| {
            let pass = if entry.check.pass_dir.is_empty() {
                String::new()
            } else {
                format!(" (in {})", entry.check.pass_dir)
            };
            let head = format!(
                "{}: overbridge check {} -- {}{pass}",
                label(entry),
                entry.check.repo,
                entry.check.command
            );
            let outcome = entry.result.as_ref().map(|result| result.outcome);
            let why = match outcome {
                Some(Outcome::NotRun) => {
                    "\nit never ran: the queue stayed busy past wait-seconds, or files changed before its turn; run it again"
                }
                Some(Outcome::Lost) => "\nits detached run ended without a result; run it again",
                _ => "",
            };
            let tail = entry
                .result
                .as_ref()
                .filter(|result| !result.tail.trim().is_empty())
                .map_or_else(String::new, |result| format!("\n{}", result.tail.trim_end()));

            format!("{head}{why}{tail}")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The not-passed entries worded as label and command, five at most, with how many there are.
fn not_passed(entries: &[&Entry]) -> (String, usize) {
    let bad: Vec<&&Entry> = entries
        .iter()
        .filter(|entry| entry.result.as_ref().map(|result| result.outcome) != Some(Outcome::Passed))
        .collect();
    let list = bad
        .iter()
        .take(5)
        .map(|entry| format!("{} `{}`", label(entry), entry.check.command))
        .collect::<Vec<_>>()
        .join("; ");

    (list, bad.len())
}

fn more_of(bad: usize) -> String {
    if bad > 5 {
        format!(" and {} more", bad.saturating_sub(5))
    } else {
        String::new()
    }
}

/// `wakePrompt`: what the agent is typed.
#[must_use]
pub fn prompt(batches: &[Batch], report_path: &str) -> String {
    let entries = entries_of(batches);
    let (list, bad) = not_passed(&entries);
    let head = format!(
        "{WATCH_MARKER} queued checks finished: {}/{} passed",
        entries.len().saturating_sub(bad),
        entries.len()
    );
    let next = if bad > 0 {
        format!(
            ". Not passed: {list}{}. Read {report_path} for their output, fix what failed and rerun only those checks.",
            more_of(bad)
        )
    } else {
        format!(". Every result is in {report_path}. Carry on from where you stopped.")
    };

    format!(
        "{head}{next} When a check says it is queued, end your turn again: the result is typed in here."
    )
}

/// The line of a task list for the inbox event.
#[must_use]
pub fn summary(batches: &[Batch]) -> String {
    let entries = entries_of(batches);
    let (list, bad) = not_passed(&entries);
    let head = format!(
        "queued checks finished: {}/{} passed",
        entries.len().saturating_sub(bad),
        entries.len()
    );

    if bad > 0 {
        format!("{head}. Not passed: {list}{}", more_of(bad))
    } else {
        head
    }
}

/// `hashOf`: djb2 over the code points, in 32-bit wrapping arithmetic, as base 36.
fn hash_of(text: &str) -> String {
    let mut hash: i32 = 5381;

    for ch in text.chars() {
        hash = hash
            .wrapping_mul(33)
            .wrapping_add(i32::try_from(u32::from(ch)).unwrap_or(0));
    }
    let mut rest = u32::from_le_bytes(hash.to_le_bytes());

    if rest == 0 {
        return "0".to_owned();
    }
    let mut digits = Vec::new();

    while rest > 0 {
        digits.push(char::from_digit(rest % 36, 36).unwrap_or('0'));
        rest /= 36;
    }

    digits.iter().rev().collect()
}

/// `wakeEventId`: stable for the same finished entries, so a retried delivery never adds a second event.
#[must_use]
pub fn event_id(batches: &[Batch]) -> String {
    let ids: Vec<&str> = batches.iter().map(|batch| batch.id.as_str()).collect();
    let keyed: Vec<String> = entries_of(batches)
        .iter()
        .map(|entry| {
            format!(
                "{}\0{}\0{}\0{}",
                entry.check.repo,
                entry.check.command,
                entry.check.stamp,
                entry
                    .result
                    .as_ref()
                    .map_or("", |result| result.outcome.as_str())
            )
        })
        .collect();

    format!(
        "check-result:{}:{}",
        ids.join("+"),
        hash_of(&keyed.join("\n"))
    )
}

/// The name of the report file of `batches`: 24 hex digits of the SHA-256 of their ids.
#[must_use]
pub fn report_name(batches: &[Batch]) -> String {
    let ids: Vec<&str> = batches.iter().map(|batch| batch.id.as_str()).collect();
    let digest = Sha256::digest(ids.join("_").as_bytes());
    let hex: String = digest
        .iter()
        .take(12)
        .flat_map(|byte| [byte >> 4, byte & 0x0f])
        .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
        .collect();

    format!("{hex}.txt")
}

/// What a tick may do for a workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Deliver,
    Thaw,
    Icebox,
    Wait,
}

/// What `step` reads.
#[derive(Debug, Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one fact per flag, as `WakeFacts` has them"
)]
pub struct Facts {
    pub ready: bool,
    pub pending: bool,
    pub iceboxed_for_checks: bool,
    pub iceboxed_otherwise: bool,
    pub ordinary: bool,
    pub focused: bool,
    pub agent_busy: bool,
    pub resting_ms: Option<i64>,
    pub icebox_after_minutes: i64,
}

/// `wakeStep`: deliver ready results, thaw a workspace frozen for them, freeze an idle one that still waits, or wait.
#[must_use]
pub fn step(facts: &Facts) -> Step {
    if facts.ready {
        if facts.iceboxed_for_checks {
            return Step::Thaw;
        }

        return if facts.iceboxed_otherwise || facts.agent_busy {
            Step::Wait
        } else {
            Step::Deliver
        };
    }
    let idle = facts.resting_ms.is_some_and(|ms| {
        facts.icebox_after_minutes > 0 && ms >= facts.icebox_after_minutes.saturating_mul(60_000)
    });

    if facts.pending
        && idle
        && facts.ordinary
        && !facts.focused
        && !facts.iceboxed_for_checks
        && !facts.iceboxed_otherwise
    {
        Step::Icebox
    } else {
        Step::Wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn check(command: &str) -> Check {
        Check {
            repo: "app".to_owned(),
            command: command.to_owned(),
            stamp: "s".to_owned(),
            pass_dir: String::new(),
        }
    }

    fn done(command: &str, exit: i64) -> Entry {
        Entry {
            check: check(command),
            result: Some(Settled {
                exit,
                outcome: Outcome::of_exit(exit),
                tail: "tail\n".to_owned(),
                ended_at_ms: 9,
            }),
            missing_since_ms: None,
        }
    }

    fn batch(id: &str, entries: Vec<Entry>) -> Batch {
        Batch {
            id: id.to_owned(),
            created_at_ms: 1,
            entries,
        }
    }

    #[test]
    fn a_failed_check_is_worded_for_the_agent_and_the_inbox() {
        let batches = [batch("b1", vec![done("lint", 0), done("test", 1)])];

        assert_eq!(
            prompt(&batches, "/t/r.txt"),
            "overbridge watch: queued checks finished: 1/2 passed. Not passed: failed (exit 1) `test`. Read /t/r.txt for their output, fix what failed and rerun only those checks. When a check says it is queued, end your turn again: the result is typed in here."
        );
        assert_eq!(
            summary(&batches),
            "queued checks finished: 1/2 passed. Not passed: failed (exit 1) `test`"
        );
        assert_eq!(
            report(&batches),
            "passed: overbridge check app -- lint\ntail\n\nfailed (exit 1): overbridge check app -- test\ntail"
        );
    }

    #[test]
    fn event_ids_match_the_typescript_ones() {
        let batches = [batch("1-2", vec![done("lint", 0)])];

        assert_eq!(event_id(&batches), "check-result:1-2:1i1gwwg");
    }

    #[test]
    fn an_entry_no_run_holds_is_lost_after_two_minutes() {
        let file = Pending {
            batches: vec![batch(
                "b",
                vec![Entry {
                    check: check("lint"),
                    result: None,
                    missing_since_ms: None,
                }],
            )],
        };
        let first = sweep_lost(&file, |_| false, 1_000);
        let later = sweep_lost(&first, |_| false, 1_000 + LOST_AFTER_MS);
        let seen = sweep_lost(&first, |_| true, 2_000);

        assert_eq!(first.batches[0].entries[0].missing_since_ms, Some(1_000));
        assert_eq!(
            later.batches[0].entries[0]
                .result
                .as_ref()
                .map(|result| result.outcome),
            Some(Outcome::Lost)
        );
        assert_eq!(seen.batches[0].entries[0].missing_since_ms, None);
    }

    #[test]
    fn what_was_delivered_leaves_but_a_late_check_stays() {
        let file = Pending {
            batches: vec![batch("b", vec![done("lint", 0), done("late", 0)])],
        };
        let sent = [batch("b", vec![done("lint", 0)])];

        assert_eq!(without_delivered(&file, &sent).batches[0].entries.len(), 1);
        assert_eq!(without_delivered(&file, &file.batches).batches, vec![]);
    }

    /// (ready, iceboxed for checks, iceboxed otherwise, agent busy, focused)
    type Case = (bool, bool, bool, bool, bool);

    #[rstest]
    #[case::deliver((true, false, false, false, false), None, Step::Deliver)]
    #[case::thaw((true, true, false, false, false), None, Step::Thaw)]
    #[case::busy((true, false, false, true, false), None, Step::Wait)]
    #[case::elsewhere((true, false, true, false, false), None, Step::Wait)]
    #[case::idle_freezes((false, false, false, false, false), Some(31 * 60_000), Step::Icebox)]
    #[case::focused_waits((false, false, false, false, true), Some(31 * 60_000), Step::Wait)]
    #[case::not_idle_yet((false, false, false, false, false), Some(60_000), Step::Wait)]
    fn what_a_tick_does(#[case] given: Case, #[case] resting_ms: Option<i64>, #[case] want: Step) {
        let (ready, for_checks, otherwise, busy, focused) = given;
        let facts = Facts {
            ready,
            pending: true,
            iceboxed_for_checks: for_checks,
            iceboxed_otherwise: otherwise,
            ordinary: true,
            focused,
            agent_busy: busy,
            resting_ms,
            icebox_after_minutes: 30,
        };

        assert_eq!(step(&facts), want);
    }
}
