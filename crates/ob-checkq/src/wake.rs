//! The wake store of an agent's queued checks: the files `<meta>/check-wake/<ws>.json` that `src/check-wake-store.ts` also reads
//! and writes, so the shapes, key order and lock are the TypeScript ones.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Map, Value, json};

/// `CheckExit.GaveUp`: a check that never got its turn.
pub const GAVE_UP: i64 = 75;
/// `CheckExit.TimedOut`.
pub const TIMED_OUT: i64 = 124;
/// `CheckExit.Stalled`.
pub const STALLED: i64 = 137;
/// How long a wake entry may go unseen in the queue before it counts as lost.
pub const LOST_AFTER_MS: i64 = 120_000;
/// The `withLock` numbers of `src/progress-facts.ts`.
const LOCK_WAIT: Duration = Duration::from_millis(2_000);
const LOCK_STALE: Duration = Duration::from_millis(10_000);
const LOCK_POLL: Duration = Duration::from_millis(10);

/// How a queued check ended, as the wake report words it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    Failed,
    TimedOut,
    Stalled,
    NotRun,
    Lost,
}

impl Outcome {
    const ALL: [Self; 6] = [
        Self::Passed,
        Self::Failed,
        Self::TimedOut,
        Self::Stalled,
        Self::NotRun,
        Self::Lost,
    ];

    /// The word the files hold.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::TimedOut => "timed out",
            Self::Stalled => "stalled",
            Self::NotRun => "not run",
            Self::Lost => "lost",
        }
    }

    /// `wakeOutcomeOf`.
    #[must_use]
    pub const fn of_exit(exit: i64) -> Self {
        match exit {
            0 => Self::Passed,
            GAVE_UP => Self::NotRun,
            TIMED_OUT => Self::TimedOut,
            STALLED => Self::Stalled,
            _ => Self::Failed,
        }
    }
}

/// One check a wake waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub repo: String,
    pub command: String,
    pub stamp: String,
    pub pass_dir: String,
}

/// What a finished check left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settled {
    pub exit: i64,
    pub outcome: Outcome,
    pub tail: String,
    pub ended_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub check: Check,
    pub result: Option<Settled>,
    pub missing_since_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    pub id: String,
    pub created_at_ms: i64,
    pub entries: Vec<Entry>,
}

/// The file: its batches, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pending {
    pub batches: Vec<Batch>,
}

/// `wakeMessage`.
#[must_use]
pub fn queued_message(command: &str) -> String {
    format!(
        "overbridge check: queued behind other checks, so it keeps its place and runs detached once its turn comes. Its result is typed into this session when it ends, together with any other check queued now. End your turn now: do not rerun it, sleep, or read its output while it waits: {command}"
    )
}

/// `addWake`: the check joins batch `id` unless the batch already awaits it.
#[must_use]
pub fn add(file: &Pending, id: &str, check: &Check, now_ms: i64) -> Pending {
    let fresh = Entry {
        check: check.clone(),
        result: None,
        missing_since_ms: None,
    };
    let Some(at) = file.batches.iter().position(|batch| batch.id == id) else {
        let mut next = file.clone();
        next.batches.push(Batch {
            id: id.to_owned(),
            created_at_ms: now_ms,
            entries: vec![fresh],
        });

        return next;
    };
    let mut next = file.clone();

    if let Some(batch) = next.batches.get_mut(at) {
        if batch
            .entries
            .iter()
            .any(|entry| entry.result.is_none() && entry.check == *check)
        {
            return file.clone();
        }
        batch.entries.push(fresh);
    }

    next
}

/// `awaitsResult`: an entry takes a result while it has none, and a real one replaces `lost`.
#[must_use]
pub fn awaits_result(entry: &Entry) -> bool {
    entry
        .result
        .as_ref()
        .is_none_or(|result| result.outcome == Outcome::Lost)
}

/// `settleWake`.
#[must_use]
pub fn settle(file: &Pending, check: &Check, result: &Settled) -> Pending {
    let mut next = file.clone();

    for entry in next.batches.iter_mut().flat_map(|batch| &mut batch.entries) {
        if awaits_result(entry) && entry.check == *check {
            entry.result = Some(result.clone());
            entry.missing_since_ms = None;
        }
    }

    next
}

fn value_of(entry: &Entry) -> Value {
    let mut map = Map::new();
    map.insert("repo".into(), json!(entry.check.repo));
    map.insert("command".into(), json!(entry.check.command));
    map.insert("stamp".into(), json!(entry.check.stamp));
    map.insert("passDir".into(), json!(entry.check.pass_dir));

    if let Some(result) = &entry.result {
        map.insert(
            "result".into(),
            json!({
                "exit": result.exit,
                "outcome": result.outcome.as_str(),
                "tail": result.tail,
                "endedAtMs": result.ended_at_ms,
            }),
        );
    }
    if let Some(since) = entry.missing_since_ms {
        map.insert("missingSinceMs".into(), json!(since));
    }

    Value::Object(map)
}

impl Pending {
    /// The JSON the TypeScript store writes.
    #[must_use]
    pub fn to_value(&self) -> Value {
        let batches: Vec<Value> = self
            .batches
            .iter()
            .map(|batch| {
                json!({
                    "id": batch.id,
                    "createdAtMs": batch.created_at_ms,
                    "entries": batch.entries.iter().map(value_of).collect::<Vec<_>>(),
                })
            })
            .collect();

        json!({ "batches": batches })
    }

    /// `parseWake`: what does not parse is dropped, as the TypeScript reader drops it.
    #[must_use]
    pub fn from_value(raw: &Value) -> Self {
        let batches = raw
            .get("batches")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(batch_of)
            .collect();

        Self { batches }
    }
}

fn text(raw: &Value, key: &str) -> Option<String> {
    raw.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn number(raw: &Value, key: &str) -> Option<i64> {
    raw.get(key).and_then(Value::as_i64)
}

fn result_of(raw: &Value) -> Option<Settled> {
    let word = raw.get("outcome").and_then(Value::as_str)?;

    Some(Settled {
        exit: number(raw, "exit")?,
        outcome: Outcome::ALL
            .into_iter()
            .find(|kind| kind.as_str() == word)?,
        tail: text(raw, "tail")?,
        ended_at_ms: number(raw, "endedAtMs")?,
    })
}

fn entry_of(raw: &Value) -> Option<Entry> {
    Some(Entry {
        check: Check {
            repo: text(raw, "repo")?,
            command: text(raw, "command")?,
            stamp: text(raw, "stamp")?,
            pass_dir: text(raw, "passDir")?,
        },
        result: raw.get("result").and_then(result_of),
        missing_since_ms: number(raw, "missingSinceMs"),
    })
}

fn batch_of(raw: &Value) -> Option<Batch> {
    Some(Batch {
        id: text(raw, "id")?,
        created_at_ms: number(raw, "createdAtMs")?,
        entries: raw
            .get("entries")?
            .as_array()?
            .iter()
            .filter_map(entry_of)
            .collect(),
    })
}

fn dir_of(meta: &Path) -> PathBuf {
    meta.join("check-wake")
}

fn file_of(meta: &Path, ws: &str) -> PathBuf {
    dir_of(meta).join(format!("{ws}.json"))
}

/// `wakeWorkspaces`: the workspaces with a wake file.
#[must_use]
pub fn workspaces(meta: &Path) -> Vec<String> {
    std::fs::read_dir(dir_of(meta)).map_or_else(
        |_| Vec::new(),
        |entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .strip_suffix(".json")
                        .map(str::to_owned)
                })
                .collect()
        },
    )
}

/// `dropWake`.
pub fn drop_file(meta: &Path, ws: &str) {
    drop(std::fs::remove_file(file_of(meta, ws)));
}

/// `readWake`.
#[must_use]
pub fn read(meta: &Path, ws: &str) -> Pending {
    std::fs::read(file_of(meta, ws))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .map_or_else(Pending::default, |raw| Pending::from_value(&raw))
}

/// One try at the mkdir lock; a lock older than the stale age is removed so the next try can take it.
fn try_lock(dir: &Path) -> bool {
    if std::fs::DirBuilder::new().create(dir).is_ok() {
        return true;
    }
    let stale = std::fs::metadata(dir)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age > LOCK_STALE);

    if stale {
        drop(std::fs::remove_dir(dir));
    }

    false
}

/// `withLock`: false, without running `run`, when the lock cannot be taken in time.
fn with_lock(dir: &Path, run: impl FnOnce()) -> bool {
    if let Some(parent) = dir.parent() {
        drop(std::fs::create_dir_all(parent));
    }
    let now = Instant::now();
    let until = now.checked_add(LOCK_WAIT).unwrap_or(now);
    let mut taken = try_lock(dir);

    while !taken && Instant::now() < until {
        ob_fs::Pace::pause(&ob_fs::SystemPace, LOCK_POLL);
        taken = try_lock(dir);
    }
    if !taken {
        return false;
    }
    run();
    drop(std::fs::remove_dir(dir));

    true
}

/// `updateWake`: false when the lock is held past the wait.
pub fn update(meta: &Path, ws: &str, change: impl FnOnce(&Pending) -> Pending) -> bool {
    let lock = dir_of(meta).join(format!("{ws}.lock"));

    with_lock(&lock, || {
        let next = change(&read(meta, ws));
        let file = file_of(meta, ws);

        if next.batches.is_empty() {
            drop(std::fs::remove_file(&file));
        } else {
            drop(ob_fs::write_atomic_mode(
                &file,
                format!("{}\n", next.to_value()).as_bytes(),
                0o600,
            ));
        }
    })
}

/// `registerWake`: false when the check could not be recorded.
#[must_use]
pub fn register(meta: &Path, ws: &str, batch: &str, check: &Check, now_ms: i64) -> bool {
    update(meta, ws, |file| add(file, batch, check, now_ms))
}

/// How many times a result is retried against a held lock before it would become a lost check.
const SETTLE_ATTEMPTS: u32 = 8;

/// Whether the workspace's wake file awaits a result for `check`.
#[must_use]
pub fn awaits(meta: &Path, ws: &str, check: &Check) -> bool {
    read(meta, ws)
        .batches
        .iter()
        .flat_map(|batch| &batch.entries)
        .any(|entry| awaits_result(entry) && entry.check == *check)
}

/// `recordWakeResult`'s file half: the result of `check` settles its entries. False when none awaited it.
#[must_use]
pub fn record_result(meta: &Path, ws: &str, check: &Check, result: &Settled) -> bool {
    if !awaits(meta, ws, check) {
        return false;
    }
    for _ in 0..SETTLE_ATTEMPTS {
        if update(meta, ws, |file| settle(file, check, result)) {
            break;
        }
    }

    true
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn check(command: &str) -> Check {
        Check {
            repo: "app".to_owned(),
            command: command.to_owned(),
            stamp: "tree1".to_owned(),
            pass_dir: String::new(),
        }
    }

    #[rstest]
    #[case(0, Outcome::Passed)]
    #[case(75, Outcome::NotRun)]
    #[case(124, Outcome::TimedOut)]
    #[case(137, Outcome::Stalled)]
    #[case(1, Outcome::Failed)]
    #[case(2, Outcome::Failed)]
    fn exit_codes_name_their_outcome(#[case] exit: i64, #[case] want: Outcome) {
        assert_eq!(Outcome::of_exit(exit), want);
    }

    #[test]
    fn a_check_joins_a_batch_once() {
        let first = add(&Pending::default(), "b1", &check("lint"), 10);
        let again = add(&first, "b1", &check("lint"), 20);
        let more = add(&again, "b1", &check("test"), 30);
        let other = add(&more, "b2", &check("lint"), 40);

        assert_eq!(first, again);
        assert_eq!(more.batches.len(), 1);
        assert_eq!(
            more.batches.first().map(|batch| batch.entries.len()),
            Some(2)
        );
        assert_eq!(other.batches.len(), 2);
        assert_eq!(
            other.batches.get(1).map(|batch| batch.created_at_ms),
            Some(40)
        );
    }

    #[test]
    fn a_result_settles_every_entry_that_awaits_it_and_replaces_lost() {
        let mut file = add(&Pending::default(), "b1", &check("lint"), 10);
        let lost = Settled {
            exit: 75,
            outcome: Outcome::Lost,
            tail: String::new(),
            ended_at_ms: 99,
        };
        let done = Settled {
            exit: 1,
            outcome: Outcome::Failed,
            tail: "boom".to_owned(),
            ended_at_ms: 100,
        };
        file = settle(&file, &check("lint"), &lost);
        file = settle(&file, &check("lint"), &done);
        let kept = settle(&file, &check("lint"), &lost);

        assert_eq!(
            file.batches
                .first()
                .and_then(|batch| batch.entries.first())
                .and_then(|entry| entry.result.clone()),
            Some(done)
        );
        assert_eq!(kept, file);
    }

    #[test]
    fn the_file_is_the_json_the_typescript_store_writes() {
        let mut file = add(&Pending::default(), "1700-42", &check("lint"), 1700);
        file = settle(
            &file,
            &check("lint"),
            &Settled {
                exit: 1,
                outcome: Outcome::Failed,
                tail: "x".to_owned(),
                ended_at_ms: 1800,
            },
        );

        assert_eq!(
            file.to_value().to_string(),
            r#"{"batches":[{"id":"1700-42","createdAtMs":1700,"entries":[{"repo":"app","command":"lint","stamp":"tree1","passDir":"","result":{"exit":1,"outcome":"failed","tail":"x","endedAtMs":1800}}]}]}"#
        );
        assert_eq!(Pending::from_value(&file.to_value()), file);
    }

    #[test]
    fn a_stored_file_round_trips_through_the_lock_and_the_atomic_write() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path();

        assert!(register(meta, "ws", "b", &check("lint"), 5));
        assert!(awaits(meta, "ws", &check("lint")));
        assert!(record_result(
            meta,
            "ws",
            &check("lint"),
            &Settled {
                exit: 0,
                outcome: Outcome::Passed,
                tail: String::new(),
                ended_at_ms: 9
            }
        ));
        assert!(!awaits(meta, "ws", &check("lint")));
        assert!(!record_result(
            meta,
            "ws",
            &check("test"),
            &Settled {
                exit: 0,
                outcome: Outcome::Passed,
                tail: String::new(),
                ended_at_ms: 9
            }
        ));
        assert_eq!(read(meta, "ws").batches.len(), 1);
        assert!(!meta.join("check-wake").join("ws.lock").exists());
    }
}
