//! The wake tick's rules (`src/check-wake.ts`).
//!
//! Which finished batches are ready, what a lost run is, the text typed into the agent and stored in its inbox, and what a
//! workspace's queued checks call for now. Pure; `obd` does the I/O. Replayed from `proto/fixtures/wake/cases.json`, which was
//! recorded from the TypeScript.

use crate::wake::{Batch, Check, Entry, GAVE_UP, Outcome, Pending, Settled};

/// `LOST_AFTER_MS` is in [`crate::wake`]; a delivery refused this often gives up typing.
pub const GIVE_UP_ATTEMPTS: u64 = 8;
/// A delivery older than this since the batch finished gives up typing.
pub const GIVE_UP_AFTER_MS: u64 = 60 * 60_000;
/// The first gap after a refused delivery.
pub const REFUSED_RETRY_MS: u64 = 30_000;
/// The longest gap between two refused deliveries.
pub const REFUSED_RETRY_MAX_MS: u64 = 15 * 60_000;

/// `pendingEntries`: the entries with no result yet.
#[must_use]
pub fn pending_entries(file: &Pending) -> Vec<&Entry> {
    file.batches
        .iter()
        .flat_map(|batch| &batch.entries)
        .filter(|entry| entry.result.is_none())
        .collect()
}

/// `readyBatches`: the batches whose every entry has a result.
#[must_use]
pub fn ready_batches(file: &Pending) -> Vec<Batch> {
    file.batches
        .iter()
        .filter(|batch| batch.entries.iter().all(|entry| entry.result.is_some()))
        .cloned()
        .collect()
}

/// `sweepLost`: an entry no live holder runs for [`crate::wake::LOST_AFTER_MS`] ends as lost; one that is live again is not missing.
#[must_use]
pub fn sweep_lost(file: &Pending, live: &dyn Fn(&Check) -> bool, now_ms: i64) -> Pending {
    let mut next = file.clone();

    for entry in next.batches.iter_mut().flat_map(|batch| &mut batch.entries) {
        if entry.result.is_some() {
            continue;
        }
        if live(&entry.check) {
            entry.missing_since_ms = None;

            continue;
        }
        let since = entry.missing_since_ms.unwrap_or(now_ms);

        if now_ms.saturating_sub(since) >= crate::wake::LOST_AFTER_MS {
            entry.missing_since_ms = None;
            entry.result = Some(Settled {
                exit: GAVE_UP,
                outcome: Outcome::Lost,
                tail: String::new(),
                ended_at_ms: now_ms,
            });
        } else {
            entry.missing_since_ms = Some(since);
        }
    }

    next
}

/// `withoutDelivered`: what was delivered leaves `file`; a batch that took another check after the read keeps it.
#[must_use]
pub fn without_delivered(file: &Pending, delivered: &[Batch]) -> Pending {
    let batches = file
        .batches
        .iter()
        .filter_map(|batch| {
            let entries: Vec<Entry> = delivered
                .iter()
                .find(|sent| sent.id == batch.id)
                .map_or_else(
                    || batch.entries.clone(),
                    |sent| {
                        batch
                            .entries
                            .iter()
                            .filter(|entry| {
                                sent.entries.iter().all(|done| done.check != entry.check)
                            })
                            .cloned()
                            .collect()
                    },
                );

            (!entries.is_empty()).then(|| Batch {
                entries,
                ..batch.clone()
            })
        })
        .collect();

    Pending { batches }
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

fn not_passed<'a>(entries: &[&'a Entry]) -> Vec<&'a Entry> {
    entries
        .iter()
        .filter(|entry| {
            entry
                .result
                .as_ref()
                .is_none_or(|result| result.outcome != Outcome::Passed)
        })
        .copied()
        .collect()
}

/// `wakeReport`: each entry's head, why it did not run, and its tail.
#[must_use]
pub fn report(batches: &[Batch]) -> String {
    entries_of(batches)
        .into_iter()
        .map(|entry| {
            let place = if entry.check.pass_dir.is_empty() {
                String::new()
            } else {
                format!(" (in {})", entry.check.pass_dir)
            };
            let head = format!(
                "{}: overbridge check {} -- {}{place}",
                label(entry),
                entry.check.repo,
                entry.check.command
            );
            let result = entry.result.as_ref();
            let tail = result
                .filter(|result| !result.tail.trim().is_empty())
                .map_or_else(String::new, |result| {
                    format!("\n{}", result.tail.trim_end())
                });
            let why = match result.map(|result| result.outcome) {
                Some(Outcome::NotRun) => {
                    "\nit never ran: the queue stayed busy past wait-seconds, or files changed before its turn; run it again"
                }
                Some(Outcome::Lost) => "\nits detached run ended without a result; run it again",
                _ => "",
            };

            format!("{head}{why}{tail}")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The first five entries that did not pass, each as its label and command, and how many more there are.
fn bad_list(bad: &[&Entry]) -> (String, String) {
    let list = bad
        .iter()
        .take(5)
        .map(|entry| format!("{} `{}`", label(entry), entry.check.command))
        .collect::<Vec<_>>()
        .join("; ");
    let more = if bad.len() > 5 {
        format!(" and {} more", bad.len().saturating_sub(5))
    } else {
        String::new()
    };

    (list, more)
}

/// `wakePrompt`: the line typed into the agent; `marker` is the watch's turn marker.
#[must_use]
pub fn prompt(batches: &[Batch], report_path: &str, marker: &str) -> String {
    let entries = entries_of(batches);
    let bad = not_passed(&entries);
    let passed = entries.len().saturating_sub(bad.len());
    let (list, more) = bad_list(&bad);
    let head = format!(
        "{marker} queued checks finished: {passed}/{} passed",
        entries.len()
    );
    let next = if bad.is_empty() {
        format!(". Every result is in {report_path}. Carry on from where you stopped.")
    } else {
        format!(
            ". Not passed: {list}{more}. Read {report_path} for their output, fix what failed and rerun only those checks."
        )
    };

    format!(
        "{head}{next} When a check says it is queued, end your turn again: the result is typed in here."
    )
}

/// The one line of the inbox event (`wakeEvent`).
#[must_use]
pub fn summary(batches: &[Batch]) -> String {
    let entries = entries_of(batches);
    let bad = not_passed(&entries);
    let (list, more) = bad_list(&bad);
    let head = format!(
        "queued checks finished: {}/{} passed",
        entries.len().saturating_sub(bad.len()),
        entries.len()
    );

    if bad.is_empty() {
        head
    } else {
        format!("{head}. Not passed: {list}{more}")
    }
}

/// `hashOf`: the djb2 variant of the TypeScript, over code points, in base 36.
fn hash_of(text: &str) -> String {
    let mut hash: i32 = 5381;

    for ch in text.chars() {
        hash = hash
            .wrapping_mul(33)
            .wrapping_add(i32::try_from(u32::from(ch)).unwrap_or(0));
    }

    to_base36(u32::from_ne_bytes(hash.to_ne_bytes()))
}

fn to_base36(mut value: u32) -> String {
    if value == 0 {
        return "0".to_owned();
    }
    let mut digits = Vec::new();

    while value > 0 {
        let digit = u8::try_from(value % 36).unwrap_or(0);
        digits.push(if digit < 10 {
            b'0'.saturating_add(digit)
        } else {
            b'a'.saturating_add(digit.saturating_sub(10))
        });
        value /= 36;
    }
    digits.reverse();

    String::from_utf8(digits).unwrap_or_default()
}

/// `wakeEventId`: stable for the same finished entries, so a retried delivery never adds a second event.
#[must_use]
pub fn event_id(batches: &[Batch]) -> String {
    let ids = batches
        .iter()
        .map(|batch| batch.id.as_str())
        .collect::<Vec<_>>()
        .join("+");
    let facts = entries_of(batches)
        .into_iter()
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
        .collect::<Vec<_>>()
        .join("\n");

    format!("check-result:{ids}:{}", hash_of(&facts))
}

/// What a workspace's queued checks call for now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Deliver,
    Thaw,
    Icebox,
    Wait,
}

impl Step {
    /// The word the golden file holds.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Deliver => "deliver",
            Self::Thaw => "thaw",
            Self::Icebox => "icebox",
            Self::Wait => "wait",
        }
    }
}

/// What the queue holds for a workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Queued {
    /// A finished check's result waits to be typed.
    pub ready: bool,
    /// A queued check has not finished.
    pub pending: bool,
}

/// Where the workspace stands among the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seat {
    /// An ordinary workspace: not an admin, review or orchestration one.
    pub ordinary: bool,
    /// Its tab is the focused one.
    pub focused: bool,
}

/// Whether, and why, the workspace is iceboxed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ice {
    No,
    ForChecks,
    Otherwise,
}

/// `WakeFacts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    pub queued: Queued,
    pub seat: Seat,
    pub ice: Ice,
    pub agent_busy: bool,
    pub resting_ms: Option<i64>,
    pub icebox_after_minutes: i64,
}

/// `wakeStep`.
#[must_use]
pub fn step(facts: &Facts) -> Step {
    if facts.queued.ready {
        return match facts.ice {
            Ice::ForChecks => Step::Thaw,
            Ice::Otherwise => Step::Wait,
            Ice::No if facts.agent_busy => Step::Wait,
            Ice::No => Step::Deliver,
        };
    }
    let idle = facts.resting_ms.is_some_and(|rest| {
        facts.icebox_after_minutes > 0 && rest >= facts.icebox_after_minutes.saturating_mul(60_000)
    });

    if facts.queued.pending
        && idle
        && facts.seat.ordinary
        && !facts.seat.focused
        && facts.ice == Ice::No
    {
        Step::Icebox
    } else {
        Step::Wait
    }
}

/// The gap after the `attempts`-th refused delivery.
#[must_use]
pub fn retry_gap_ms(attempts: u64) -> u64 {
    let shift = u32::try_from(attempts.saturating_sub(1))
        .unwrap_or(u32::MAX)
        .min(32);

    REFUSED_RETRY_MAX_MS.min(REFUSED_RETRY_MS.saturating_mul(1_u64 << shift))
}

#[cfg(test)]
mod tests;
