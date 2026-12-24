//! The store's files and its lock (`createRequest`, `readRequest`, `listRequests` and `audit` in `src/request-store.ts`).

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ob_fs::{Pace as _, SystemPace};

use serde_json::{Map, Value};

use crate::policy::{WHY_MAX, js_trim};
use crate::record::{Identity, Kind, Record, Status, argv_key, digest_of, hex};

const HOUR_MS: u64 = 3_600_000;
/// Finished requests older than this are removed when a new one is stored.
const KEEP_MS: u64 = 24 * HOUR_MS;
/// How long an argv the user denied stays blocked, for every workspace.
const BLOCK_MS: u64 = HOUR_MS;
const LOCK_WAIT: Duration = Duration::from_secs(5);
const LOCK_STALE: Duration = Duration::from_secs(10);
const LOCK_POLL: Duration = Duration::from_millis(25);

/// What the root config's `request` block limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_pending: usize,
    pub expiry_ms: u64,
    pub max_per_hour: usize,
}

/// A request to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRequest {
    pub argv: Vec<String>,
    pub cwd: String,
    pub ws: String,
    pub session: Option<String>,
    pub turn: Option<String>,
    pub why: String,
    pub tainted: bool,
    pub taint: Vec<String>,
    pub timeout_ms: u64,
    /// A sudo command: stored for the user to see, never runnable.
    pub manual: bool,
    /// A routed permission prompt: no deny block, pending cap or hourly cap applies (the agent is blocked while it waits).
    pub kind: Option<Kind>,
}

/// Why a request was not stored.
#[derive(Debug, thiserror::Error)]
pub enum Refusal {
    /// The limits or a recent denial say no; the text is for the agent.
    #[error("{0}")]
    Limit(String),
    /// Another process holds the store's lock.
    #[error(
        "the request store is locked ({0}). If no overbridge request is running, delete the lock."
    )]
    Locked(PathBuf),
    /// The store's folder or a file in it could not be written.
    #[error("the request store could not be written: {0}")]
    Io(#[from] io::Error),
}

/// The folder of one meta dir's requests.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

/// A fresh request id: 16 random bytes as 32 hex digits.
///
/// # Errors
/// The operating system has no random bytes to give.
pub fn random_id() -> io::Result<String> {
    let mut bytes = [0_u8; 16];

    getrandom::fill(&mut bytes).map_err(|err| io::Error::other(err.to_string()))?;

    Ok(hex(&bytes))
}

/// Clean text for the user to read: no control characters, bounded (`cleanText`).
fn clean_text(text: &str) -> String {
    let mut out = String::new();
    let mut in_run = false;

    for ch in text.chars() {
        if ch.is_control() && (u32::from(ch) < 0x20 || u32::from(ch) == 0x7f) {
            if !in_run {
                out.push(' ');
            }

            in_run = true;
        } else {
            out.push(ch);
            in_run = false;
        }
    }

    let trimmed = js_trim(&out);
    let mut units: usize = 0;

    trimmed
        .chars()
        .take_while(|ch| {
            units = units.saturating_add(ch.len_utf16());

            units <= WHY_MAX
        })
        .collect()
}

fn age(path: &Path) -> Option<Duration> {
    SystemTime::now()
        .duration_since(fs::metadata(path).ok()?.modified().ok()?)
        .ok()
}

impl Store {
    /// The store under `meta`.
    #[must_use]
    pub fn new(meta: &Path) -> Self {
        Self {
            dir: meta.join("requests"),
        }
    }

    fn file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    fn lock_dir(&self) -> PathBuf {
        self.dir.join(".lock")
    }

    /// One request, or `None` when it does not exist or its file fails validation or its digest (a changed file is never trusted).
    #[must_use]
    pub fn read(&self, id: &str) -> Option<Record> {
        let text = fs::read_to_string(self.file(id)).ok()?;

        Record::parse(&serde_json::from_str(&text).ok()?).filter(|record| record.id == id)
    }

    /// Every valid request, newest first.
    #[must_use]
    pub fn list(&self) -> Vec<Record> {
        let Ok(names) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut all: Vec<Record> = names
            .flatten()
            .filter_map(|entry| {
                entry
                    .file_name()
                    .to_str()?
                    .strip_suffix(".json")
                    .map(str::to_owned)
            })
            .filter_map(|id| self.read(&id))
            .collect();

        all.sort_by_key(|record| std::cmp::Reverse(record.created_at));

        all
    }

    /// Append one line to the audit log. Best effort: the request's own file is the record.
    pub fn audit(&self, event: &str, record: &Record, now: u64) {
        let mut line = Map::new();

        line.insert("at".into(), now.into());
        line.insert("event".into(), event.into());
        line.insert("id".into(), record.id.as_str().into());
        line.insert("ws".into(), record.ws.as_str().into());

        if let Some(program) = record.argv.first() {
            line.insert("program".into(), program.as_str().into());
        }

        line.insert("argvKey".into(), record.argv_key.as_str().into());
        line.insert("tainted".into(), record.tainted.into());

        let written = DirBuilder::new()
            .recursive(true)
            .mode_700()
            .create(&self.dir)
            .and_then(|()| {
                let mut file = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .mode(0o600)
                    .open(self.dir.join("audit.jsonl"))?;

                writeln!(file, "{}", Value::Object(line))
            });

        drop(written);
    }

    /// Run `work` holding the store's lock; a lock older than 10 seconds belongs to a dead process and is broken.
    fn locked<Output>(
        &self,
        work: impl FnOnce() -> Result<Output, Refusal>,
    ) -> Result<Output, Refusal> {
        DirBuilder::new()
            .recursive(true)
            .mode_700()
            .create(&self.dir)?;

        let lock = self.lock_dir();
        let mut waited = Duration::ZERO;

        while let Err(err) = DirBuilder::new().create(&lock) {
            if err.kind() != io::ErrorKind::AlreadyExists {
                return Err(err.into());
            }

            break_stale(&lock);

            if waited > LOCK_WAIT {
                return Err(Refusal::Locked(lock));
            }

            SystemPace.pause(LOCK_POLL);
            waited = waited.saturating_add(LOCK_POLL);
        }

        let result = work();

        drop(fs::remove_dir_all(&lock));

        result
    }

    /// Store a request, or say why not: more than `max_pending` pending for the workspace, more than `max_per_hour` in the last hour,
    /// or the same argv denied within the last hour (by anyone). Old finished requests are removed.
    ///
    /// # Errors
    /// [`Refusal`]: a limit, a lock another process holds, or a file that cannot be written.
    pub fn create(
        &self,
        new: &NewRequest,
        id: &str,
        limits: &Limits,
        now: u64,
    ) -> Result<Record, Refusal> {
        self.locked(|| {
            let all = self.list();

            for old in all.iter().filter(|old| {
                old.effective_status(now).is_terminal()
                    && now.saturating_sub(old.created_at) > KEEP_MS
            }) {
                drop(fs::remove_file(self.file(&old.id)));
            }

            if let Some(reason) = refusal_of(&all, new, limits, now) {
                return Err(Refusal::Limit(reason));
            }

            let record = new_record(new, id, limits, now);

            ob_fs::write_atomic_mode(&self.file(&record.id), record.to_file().as_bytes(), 0o600)
                .map_err(|err| io::Error::other(err.to_string()))?;
            self.audit(if new.manual { "manual" } else { "created" }, &record, now);

            Ok(record)
        })
    }
}

trait DirMode {
    fn mode_700(&mut self) -> &mut Self;
}

impl DirMode for DirBuilder {
    fn mode_700(&mut self) -> &mut Self {
        std::os::unix::fs::DirBuilderExt::mode(self, 0o700)
    }
}

/// Remove a lock a dead process left. It is renamed away first, so of two waiters only one gets it, and put back when the one
/// that was renamed turns out to be a fresh lock another waiter just took.
fn break_stale(lock: &Path) {
    let aside = lock.with_extension(format!(
        "stale.{}.{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis())
    ));

    if age(lock).is_none_or(|held| held <= LOCK_STALE) || fs::rename(lock, &aside).is_err() {
        return;
    }

    if age(&aside).is_none_or(|held| held <= LOCK_STALE) {
        drop(fs::rename(&aside, lock));

        return;
    }

    drop(fs::remove_dir_all(&aside));
}

/// Why a new request is refused, or `None` when it may be stored; `all` is every stored request.
fn refusal_of(all: &[Record], new: &NewRequest, limits: &Limits, now: u64) -> Option<String> {
    if new.kind == Some(Kind::Permission) {
        return None;
    }

    let key = argv_key(&new.argv);
    let denied = all.iter().find(|old| {
        old.kind.is_none()
            && old.argv_key == key
            && old.status == Status::Denied
            && now.saturating_sub(old.decided_at.unwrap_or(old.created_at)) < BLOCK_MS
    });

    if let Some(denied) = denied {
        let minutes = (now
            .saturating_sub(denied.decided_at.unwrap_or(denied.created_at))
            .saturating_add(30_000)
            / 60_000)
            .max(1);

        return Some(format!(
            "the user denied this exact command {minutes} minute(s) ago. It is blocked for an hour."
        ));
    }

    let mine: Vec<&Record> = all
        .iter()
        .filter(|old| old.ws == new.ws && old.kind.is_none())
        .collect();

    if mine
        .iter()
        .filter(|old| old.effective_status(now) == Status::Pending)
        .count()
        >= limits.max_pending
    {
        return Some(format!(
            "this workspace already has {} pending requests. Wait for the user to decide them.",
            limits.max_pending
        ));
    }

    if mine
        .iter()
        .filter(|old| now.saturating_sub(old.created_at) < HOUR_MS)
        .count()
        >= limits.max_per_hour
    {
        return Some(format!(
            "this workspace has made {} requests in the last hour",
            limits.max_per_hour
        ));
    }

    None
}

/// A new pending (or manual) request for `new`, with its digest.
fn new_record(new: &NewRequest, id: &str, limits: &Limits, now: u64) -> Record {
    Record {
        id: id.to_owned(),
        argv: new.argv.clone(),
        argv_key: argv_key(&new.argv),
        cwd: new.cwd.clone(),
        ws: new.ws.clone(),
        session: new.session.clone().filter(|session| !session.is_empty()),
        turn: new.turn.clone().filter(|turn| !turn.is_empty()),
        why: clean_text(&new.why),
        tainted: new.tainted,
        taint: new.taint.clone(),
        created_at: now,
        expires_at: now.saturating_add(limits.expiry_ms),
        timeout_ms: new.timeout_ms,
        status: if new.manual {
            Status::Manual
        } else {
            Status::Pending
        },
        digest: digest_of(&Identity {
            id,
            argv: &new.argv,
            cwd: &new.cwd,
            ws: &new.ws,
            timeout_ms: new.timeout_ms,
            kind: new.kind,
        }),
        kind: new.kind,
        started_at: None,
        decided_at: None,
    }
}
