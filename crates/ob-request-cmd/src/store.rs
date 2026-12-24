//! The request store: one JSON file per request in `<meta>/requests`, the workspace grants, and the lock every change takes.
//!
//! The files are shared with the TypeScript store (`src/request-store.ts`), which still writes them until `submit` is ported, so the lock is the same
//! `mkdir` lock and a request is read only when every field checks out and its digest still matches what the file says it authorises.

use std::fs;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ob_fs::{Pace, SystemPace, write_atomic_mode};
use ob_request_policy::{WHY_MAX, argv_problem};
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

/// A permission prompt routed to the inbox: approving it allows one tool call and runs nothing.
pub(crate) const PERMISSION_KIND: &str = "permission";

/// Time past its timeout before a request still marked running is read as failed: its runner is gone.
const RUNNER_SLACK_MS: i64 = 60_000;
const LOCK_WAIT: Duration = Duration::from_secs(5);
const LOCK_STALE: Duration = Duration::from_secs(10);
const LOCK_POLL: Duration = Duration::from_millis(25);

#[derive(Debug, thiserror::Error)]
pub(crate) enum StoreError {
    #[error(
        "the request store is locked ({0}). If no overbridge request is running, delete the lock."
    )]
    Locked(PathBuf),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Pending,
    Running,
    Done,
    Failed,
    /// The user said no.
    Denied,
    Expired,
    /// The policy refused it at run time.
    Refused,
    /// A sudo command: shown to the user, never run.
    Manual,
}

impl Status {
    const ALL: [Self; 8] = [
        Self::Pending,
        Self::Running,
        Self::Done,
        Self::Failed,
        Self::Denied,
        Self::Expired,
        Self::Refused,
        Self::Manual,
    ];

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Denied => "denied",
            Self::Expired => "expired",
            Self::Refused => "refused",
            Self::Manual => "manual",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|status| status.name() == text)
    }

    pub(crate) const fn is_terminal(self) -> bool {
        !matches!(self, Self::Pending | Self::Running)
    }
}

/// What came of running a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Finished {
    pub(crate) exit: Option<i64>,
    pub(crate) timed_out: bool,
    pub(crate) truncated: bool,
    pub(crate) output: String,
    pub(crate) ms: i64,
    /// The signal that ended the command, when one did.
    pub(crate) signal: Option<String>,
}

impl Finished {
    /// The result as the request file keeps it.
    pub(crate) fn to_json(&self) -> Value {
        let mut out = json!({
            "exit": self.exit,
            "timedOut": self.timed_out,
            "truncated": self.truncated,
            "output": self.output,
            "ms": self.ms,
        });

        if let (Some(signal), Some(map)) = (&self.signal, out.as_object_mut()) {
            map.insert("signal".to_owned(), json!(signal));
        }

        out
    }
}

/// A stored request whose every field checked out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) id: String,
    pub(crate) argv: Vec<String>,
    pub(crate) cwd: String,
    pub(crate) ws: String,
    /// Written by the agent: shown to the user labelled as such, never trusted.
    pub(crate) why: String,
    pub(crate) tainted: bool,
    pub(crate) taint: Vec<String>,
    pub(crate) created_at: i64,
    pub(crate) expires_at: i64,
    pub(crate) timeout_ms: i64,
    pub(crate) status: Status,
    pub(crate) digest: String,
    pub(crate) permission: bool,
    pub(crate) started_at: Option<i64>,
    pub(crate) decided_at: Option<i64>,
    pub(crate) refusal: Option<String>,
    pub(crate) result: Option<Finished>,
}

impl Record {
    /// The status as of `now`: a pending request past its expiry is expired, and one running long past its timeout is
    /// failed (its runner died), whatever the file says.
    pub(crate) fn status_at(&self, now: i64) -> Status {
        let started = self.started_at.unwrap_or(self.created_at);
        let runner_gone = started
            .saturating_add(self.timeout_ms)
            .saturating_add(RUNNER_SLACK_MS);

        if self.status == Status::Pending && now >= self.expires_at {
            Status::Expired
        } else if self.status == Status::Running && now >= runner_gone {
            Status::Failed
        } else {
            self.status
        }
    }
}

/// A workspace grant: the same argv and folder runs again without asking, while no outside text is in play.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Grant {
    pub(crate) ws: String,
    pub(crate) argv_key: String,
    pub(crate) cwd: String,
    pub(crate) at: i64,
    pub(crate) expires_at: i64,
}

fn requests_dir(meta: &Path) -> PathBuf {
    meta.join("requests")
}

fn is_id(text: &str) -> bool {
    text.len() == 32
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 0x0f])
        .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
        .collect()
}

/// The key a grant and an `allow` entry are matched by: the hash of the argv as JSON.
pub(crate) fn argv_key_of(argv: &[String]) -> String {
    sha256_hex(&json!(argv).to_string())
}

/// Covers what an approval authorises: the id, the argv, where it runs, for whom and for how long.
pub(crate) fn digest_of(record: &Record) -> String {
    let mut parts = vec![
        json!(record.id),
        json!(record.argv),
        json!(record.cwd),
        json!(record.ws),
        json!(record.timeout_ms),
    ];

    if record.permission {
        parts.push(json!(PERMISSION_KIND));
    }

    sha256_hex(&Value::Array(parts).to_string())
}

fn text_field(raw: &Map<String, Value>, key: &str) -> Option<String> {
    raw.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn number_field(raw: &Map<String, Value>, key: &str) -> Option<i64> {
    raw.get(key).and_then(Value::as_i64)
}

fn text_list(value: Option<&Value>) -> Option<Vec<String>> {
    value?
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_owned))
        .collect()
}

fn parse_finished(raw: &Map<String, Value>) -> Option<Finished> {
    let code = raw.get("exit")?;
    let exit = if code.is_null() {
        None
    } else {
        Some(code.as_i64()?)
    };

    Some(Finished {
        exit,
        timed_out: raw.get("timedOut")?.as_bool()?,
        truncated: raw.get("truncated")?.as_bool()?,
        output: text_field(raw, "output")?,
        ms: number_field(raw, "ms")?,
        signal: text_field(raw, "signal"),
    })
}

/// A request from its parsed file: every field checked, and the digest must still match what the file says it authorises.
pub(crate) fn parse_record(raw: &Value) -> Option<Record> {
    let raw = raw.as_object()?;

    let record = fields_of(raw)?;
    let key_ok = text_field(raw, "argvKey")? == argv_key_of(&record.argv);

    (key_ok && record.digest == digest_of(&record)).then_some(record)
}

/// Every field of a request file, each checked; the keys and digest are checked by the caller.
fn fields_of(raw: &Map<String, Value>) -> Option<Record> {
    if raw.get("v").and_then(Value::as_i64) != Some(1) {
        return None;
    }
    let id = text_field(raw, "id").filter(|id| is_id(id))?;
    let argv = text_list(raw.get("argv")).filter(|argv| argv_problem(argv).is_none())?;

    Some(Record {
        argv,
        status: Status::parse(raw.get("status")?.as_str()?)?,
        permission: is_permission(raw)?,
        taint: text_list(raw.get("taint"))?,
        tainted: raw.get("tainted")?.as_bool()?,
        cwd: text_field(raw, "cwd")?,
        ws: text_field(raw, "ws")?,
        why: text_field(raw, "why")?,
        digest: text_field(raw, "digest")?,
        created_at: number_field(raw, "createdAt")?,
        expires_at: number_field(raw, "expiresAt")?,
        timeout_ms: number_field(raw, "timeoutMs")?,
        started_at: number_field(raw, "startedAt"),
        decided_at: number_field(raw, "decidedAt"),
        refusal: text_field(raw, "refusal"),
        result: raw
            .get("result")
            .and_then(Value::as_object)
            .and_then(parse_finished),
        id,
    })
}

/// Whether the file is a routed permission prompt; None for a kind that is not one.
fn is_permission(raw: &Map<String, Value>) -> Option<bool> {
    raw.get("kind").map_or(Some(false), |kind| {
        (kind.as_str() == Some(PERMISSION_KIND)).then_some(true)
    })
}

/// One request, or None when it does not exist or its file fails validation or its digest (a changed file is never trusted).
pub(crate) fn read_request(meta: &Path, id: &str) -> Option<Record> {
    if !is_id(id) {
        return None;
    }
    let text = fs::read_to_string(requests_dir(meta).join(format!("{id}.json"))).ok()?;

    parse_record(&serde_json::from_str(&text).ok()?)
}

/// Every valid request, newest first.
pub(crate) fn list_requests(meta: &Path) -> Vec<Record> {
    let Ok(entries) = fs::read_dir(requests_dir(meta)) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter_map(|name| name.strip_suffix(".json").map(str::to_owned))
        .filter(|stem| is_id(stem))
        .collect();

    ids.sort();
    let mut records: Vec<Record> = ids.iter().filter_map(|id| read_request(meta, id)).collect();

    records.sort_by_key(|record| std::cmp::Reverse(record.created_at));

    records
}

/// Why a prefix names no single request.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PrefixError {
    #[error("give at least 6 characters of the id")]
    TooShort,
    #[error("no request starts with {0}")]
    NoMatch(String),
    #[error("{count} requests start with {prefix}. Give more of the id.")]
    Ambiguous { count: usize, prefix: String },
}

/// The record named by `id_or_prefix`: a full id, or a prefix of at least 6 characters that only one request has.
pub(crate) fn find_by_prefix(meta: &Path, id_or_prefix: &str) -> Result<Record, PrefixError> {
    if id_or_prefix.encode_utf16().count() < 6 {
        return Err(PrefixError::TooShort);
    }
    let mut hits: Vec<Record> = list_requests(meta)
        .into_iter()
        .filter(|record| record.id.starts_with(id_or_prefix))
        .collect();

    match (hits.pop(), hits.len()) {
        (Some(only), 0) => Ok(only),
        (None, _) => Err(PrefixError::NoMatch(id_or_prefix.to_owned())),
        (Some(_), more) => Err(PrefixError::Ambiguous {
            count: more.saturating_add(1),
            prefix: id_or_prefix.to_owned(),
        }),
    }
}

fn parse_grant(raw: &Value) -> Option<Grant> {
    let raw = raw.as_object()?;

    Some(Grant {
        ws: text_field(raw, "ws")?,
        argv_key: text_field(raw, "argvKey")?,
        cwd: text_field(raw, "cwd")?,
        at: number_field(raw, "at")?,
        expires_at: number_field(raw, "expiresAt")?,
    })
}

fn grants_file(meta: &Path) -> PathBuf {
    requests_dir(meta).join("grants.json")
}

/// The grants still in force.
pub(crate) fn list_grants(meta: &Path, now: i64) -> Vec<Grant> {
    let parsed = fs::read_to_string(grants_file(meta))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());

    parsed
        .as_ref()
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |items| {
            items.iter().filter_map(parse_grant).collect()
        })
        .into_iter()
        .filter(|grant| grant.expires_at > now)
        .collect()
}

fn grant_value(grant: &Grant) -> Value {
    json!({
        "ws": grant.ws,
        "argvKey": grant.argv_key,
        "cwd": grant.cwd,
        "at": grant.at,
        "expiresAt": grant.expires_at,
    })
}

fn io_error(path: &Path) -> impl FnOnce(std::io::Error) -> StoreError {
    let path = path.to_path_buf();

    move |source| StoreError::Io { path, source }
}

fn write_grants(meta: &Path, grants: &[Grant]) -> Result<(), StoreError> {
    let values: Vec<Value> = grants.iter().map(grant_value).collect();
    let mut text = serde_json::to_string_pretty(&values).unwrap_or_default();

    text.push('\n');
    let file = grants_file(meta);

    write_atomic_mode(&file, text.as_bytes(), 0o600).map_err(|err| StoreError::Io {
        path: file,
        source: std::io::Error::other(err.to_string()),
    })
}

fn millis_since(now: SystemTime, then: SystemTime) -> Duration {
    now.duration_since(then).unwrap_or_default()
}

/// Remove a lock a dead process left. It is renamed away first, so of two waiters only one gets it, and put back when the one
/// that was renamed turns out to be a fresh lock another waiter just took.
fn break_stale(dir: &Path, pace: &impl Pace) {
    let stamp = millis_since(pace.now(), SystemTime::UNIX_EPOCH).as_millis();
    let aside = PathBuf::from(format!(
        "{}.stale.{}.{stamp}",
        dir.display(),
        std::process::id()
    ));
    let age = |path: &Path| {
        fs::metadata(path)
            .and_then(|meta| meta.modified())
            .map(|mtime| millis_since(pace.now(), mtime))
    };

    // gone already, or another waiter has it: every failure below means somebody else is handling it
    let Ok(first) = age(dir) else {
        return;
    };

    if first <= LOCK_STALE || fs::rename(dir, &aside).is_err() {
        return;
    }

    if age(&aside).is_ok_and(|second| second <= LOCK_STALE) {
        drop(fs::rename(&aside, dir));

        return;
    }
    drop(fs::remove_dir_all(&aside));
}

/// Run `work` holding the store's lock; a lock older than 10 seconds belongs to a dead process and is broken.
pub(crate) fn locked<Out>(
    meta: &Path,
    pace: &impl Pace,
    work: impl FnOnce() -> Out,
) -> Result<Out, StoreError> {
    let folder = requests_dir(meta);

    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)
        .map_err(io_error(&folder))?;
    let dir = folder.join(".lock");
    let deadline = pace
        .now()
        .checked_add(LOCK_WAIT)
        .unwrap_or_else(|| pace.now());

    loop {
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => break,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                break_stale(&dir, pace);

                if pace.now() > deadline {
                    return Err(StoreError::Locked(dir));
                }
                pace.pause(LOCK_POLL);
            }
            Err(err) => return Err(io_error(&dir)(err)),
        }
    }
    let out = work();

    drop(fs::remove_dir_all(&dir));

    Ok(out)
}

/// Grant `ws` the same argv in the same folder for `grant_ms`, replacing an earlier grant for it.
pub(crate) fn add_grant(
    meta: &Path,
    (ws, argv_key, cwd): (&str, &str, &str),
    grant_ms: i64,
    now: i64,
) -> Result<(), StoreError> {
    locked(meta, &SystemPace, || {
        let mut grants: Vec<Grant> = list_grants(meta, now)
            .into_iter()
            .filter(|grant| !(grant.ws == ws && grant.argv_key == argv_key && grant.cwd == cwd))
            .collect();

        grants.push(Grant {
            ws: ws.to_owned(),
            argv_key: argv_key.to_owned(),
            cwd: cwd.to_owned(),
            at: now,
            expires_at: now.saturating_add(grant_ms),
        });

        write_grants(meta, &grants)
    })?
}

/// The grant for this workspace, argv and folder, when one is still in force.
pub(crate) fn find_grant(
    meta: &Path,
    (ws, argv_key, cwd): (&str, &str, &str),
    now: i64,
) -> Option<Grant> {
    list_grants(meta, now)
        .into_iter()
        .find(|grant| grant.ws == ws && grant.argv_key == argv_key && grant.cwd == cwd)
}

/// Finished requests are kept this long.
const KEEP_MS: i64 = 24 * HOUR_MS;
/// A command the user denied is blocked this long, for everyone.
const BLOCK_MS: i64 = HOUR_MS;
/// The window the per-hour cap counts over.
const RATE_WINDOW_MS: i64 = HOUR_MS;
pub(crate) const HOUR_MS: i64 = 3_600_000;

/// What the store caps: pending requests, how long one waits for the user, requests per hour.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub(crate) max_pending: i64,
    pub(crate) expiry_ms: i64,
    pub(crate) max_per_hour: i64,
}

/// Why a new request was not stored.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Refusal(pub(crate) String);

/// What an agent asked for.
#[derive(Debug)]
pub(crate) struct NewRequest<'a> {
    pub(crate) argv: &'a [String],
    pub(crate) cwd: &'a str,
    pub(crate) ws: &'a str,
    pub(crate) session: Option<&'a str>,
    pub(crate) turn: Option<&'a str>,
    pub(crate) why: &'a str,
    pub(crate) taint: &'a [String],
    pub(crate) timeout_ms: i64,
    /// A sudo command: stored for the user to see, never runnable.
    pub(crate) manual: bool,
}

/// Each run of control characters becomes one space; the text is trimmed and cut to `max` UTF-16 units.
fn clean_text(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut in_run = false;

    for letter in text.chars() {
        let control = letter <= '\u{1f}' || letter == '\u{7f}';

        if !control {
            out.push(letter);
        } else if !in_run {
            out.push(' ');
        }
        in_run = control;
    }
    let mut used = 0_usize;

    js_trim(&out)
        .chars()
        .take_while(|letter| {
            used = used.saturating_add(letter.len_utf16());

            used <= max
        })
        .collect()
}

/// JavaScript's `trim`: white space and line terminators, with the byte order mark and without U+0085.
fn js_trim(text: &str) -> &str {
    text.trim_matches(|letter: char| {
        letter == '\u{feff}' || (letter != '\u{85}' && letter.is_whitespace())
    })
}

/// Why a new request is refused, or None when it may be stored.
fn refusal_of(all: &[Record], new: &NewRequest<'_>, limits: &Limits, now: i64) -> Option<String> {
    let key = argv_key_of(new.argv);
    let denied = all.iter().find(|found| {
        !found.permission
            && found.status == Status::Denied
            && argv_key_of(&found.argv) == key
            && now.saturating_sub(found.decided_at.unwrap_or(found.created_at)) < BLOCK_MS
    });

    if let Some(found) = denied {
        let since = now.saturating_sub(found.decided_at.unwrap_or(found.created_at));
        let minutes = since.saturating_add(30_000).div_euclid(60_000).max(1);

        return Some(format!(
            "the user denied this exact command {minutes} minute(s) ago. It is blocked for an hour."
        ));
    }
    let mine: Vec<&Record> = all
        .iter()
        .filter(|found| found.ws == new.ws && !found.permission)
        .collect();
    let pending = mine
        .iter()
        .filter(|found| found.status_at(now) == Status::Pending)
        .count();

    if i64::try_from(pending).unwrap_or(i64::MAX) >= limits.max_pending {
        return Some(format!(
            "this workspace already has {} pending requests. Wait for the user to decide them.",
            limits.max_pending
        ));
    }
    let recent = mine
        .iter()
        .filter(|found| now.saturating_sub(found.created_at) < RATE_WINDOW_MS)
        .count();

    (i64::try_from(recent).unwrap_or(i64::MAX) >= limits.max_per_hour).then(|| {
        format!(
            "this workspace has made {} requests in the last hour",
            limits.max_per_hour
        )
    })
}

/// The file of a new pending (or manual) request, keys in the order the TypeScript store writes them.
fn new_file(id: &str, new: &NewRequest<'_>, limits: &Limits, now: i64) -> Map<String, Value> {
    let base = Record {
        id: id.to_owned(),
        argv: new.argv.to_vec(),
        cwd: new.cwd.to_owned(),
        ws: new.ws.to_owned(),
        why: String::new(),
        tainted: false,
        taint: Vec::new(),
        created_at: now,
        expires_at: now,
        timeout_ms: new.timeout_ms,
        status: Status::Pending,
        digest: String::new(),
        permission: false,
        started_at: None,
        decided_at: None,
        refusal: None,
        result: None,
    };
    let mut file = Map::new();
    let status = if new.manual {
        Status::Manual
    } else {
        Status::Pending
    };

    file.insert("v".to_owned(), json!(1));
    file.insert("id".to_owned(), json!(id));
    file.insert("argv".to_owned(), json!(new.argv));
    file.insert("argvKey".to_owned(), json!(argv_key_of(new.argv)));
    file.insert("cwd".to_owned(), json!(new.cwd));
    file.insert("ws".to_owned(), json!(new.ws));
    file.insert("why".to_owned(), json!(clean_text(new.why, WHY_MAX)));
    file.insert("tainted".to_owned(), json!(!new.taint.is_empty()));
    file.insert("taint".to_owned(), json!(new.taint));
    file.insert("createdAt".to_owned(), json!(now));
    file.insert(
        "expiresAt".to_owned(),
        json!(now.saturating_add(limits.expiry_ms)),
    );
    file.insert("timeoutMs".to_owned(), json!(new.timeout_ms));
    file.insert("status".to_owned(), json!(status.name()));
    file.insert("digest".to_owned(), json!(digest_of(&base)));

    if let Some(session) = new.session.filter(|text| !text.is_empty()) {
        file.insert("session".to_owned(), json!(session));
    }

    if let Some(turn) = new.turn.filter(|text| !text.is_empty()) {
        file.insert("turn".to_owned(), json!(turn));
    }

    file
}

/// Store a request, or say why not: more than `max_pending` pending for the workspace, more than `max_per_hour` in the last hour, or the same
/// argv denied within the last hour (by anyone). Finished requests older than a day are removed.
pub(crate) fn create_request(
    meta: &Path,
    new: &NewRequest<'_>,
    limits: &Limits,
    new_id: &dyn Fn() -> String,
    now: i64,
) -> Result<Result<Record, Refusal>, StoreError> {
    locked(meta, &SystemPace, || {
        let all = list_requests(meta);

        for old in all.iter().filter(|found| {
            found.status_at(now).is_terminal() && now.saturating_sub(found.created_at) > KEEP_MS
        }) {
            drop(fs::remove_file(request_file(meta, &old.id)));
        }

        if let Some(reason) = refusal_of(&all, new, limits, now) {
            return Ok(Err(Refusal(reason)));
        }
        let id = new_id();
        let file = new_file(&id, new, limits, now);

        save_raw(meta, &id, file.clone())?;
        let record = parse_record(&Value::Object(file));

        if let Some(found) = &record {
            audit(
                meta,
                if new.manual { "manual" } else { "created" },
                found,
                now,
                &[],
            );
        }

        Ok(record.ok_or_else(|| Refusal("the new request did not read back".to_owned())))
    })?
}

/// Drop every grant of `ws` (or only `argv_key`'s); returns how many went.
pub(crate) fn revoke_grants(
    meta: &Path,
    ws: &str,
    argv_key: Option<&str>,
    now: i64,
) -> Result<usize, StoreError> {
    locked(meta, &SystemPace, || {
        let all = list_grants(meta, now);
        let kept: Vec<Grant> = all
            .iter()
            .filter(|grant| !(grant.ws == ws && argv_key.is_none_or(|key| grant.argv_key == key)))
            .cloned()
            .collect();

        write_grants(meta, &kept).map(|()| all.len().saturating_sub(kept.len()))
    })?
}

fn request_file(meta: &Path, id: &str) -> PathBuf {
    requests_dir(meta).join(format!("{id}.json"))
}

fn save_raw(meta: &Path, id: &str, raw: Map<String, Value>) -> Result<(), StoreError> {
    let path = request_file(meta, id);
    let text = serde_json::to_string_pretty(&Value::Object(raw)).unwrap_or_default();

    write_atomic_mode(&path, format!("{text}\n").as_bytes(), 0o600).map_err(|err| StoreError::Io {
        path: path.clone(),
        source: std::io::Error::other(err.to_string()),
    })
}

/// Append one line to `audit.jsonl` with the keys `at`, `event`, `id` and `ws`, then `fields`. Best effort: the request's own file is the record.
pub(crate) fn audit_line(
    meta: &Path,
    (event, id, ws): (&str, &str, &str),
    now: i64,
    fields: &[(&str, Value)],
) {
    let mut line = json!({ "at": now, "event": event, "id": id, "ws": ws });

    if let Some(map) = line.as_object_mut() {
        for (key, value) in fields {
            map.insert((*key).to_owned(), value.clone());
        }
    }

    drop(ob_fs::append(
        &requests_dir(meta).join("audit.jsonl"),
        &[line],
    ));
}

/// Append one line about `record` to `audit.jsonl`, with `extra` fields after the usual ones.
pub(crate) fn audit(meta: &Path, event: &str, record: &Record, now: i64, extra: &[(&str, Value)]) {
    let mut fields = vec![
        ("program", json!(record.argv.first())),
        ("argvKey", json!(argv_key_of(&record.argv))),
        ("tainted", json!(record.tainted)),
    ];

    fields.extend(extra.iter().map(|(key, value)| (*key, value.clone())));
    audit_line(meta, (event, &record.id, &record.ws), now, &fields);
}

/// Move a request from one of `from` to a new state with `patch` (fields set on its file). None when it is gone, in another state, or pending
/// and past its expiry (which is then recorded as expired). Two deciders cannot both win: the check and the write share the lock.
pub(crate) fn transition(
    meta: &Path,
    id: &str,
    from: &[Status],
    patch: &[(&str, Value)],
    now: i64,
) -> Result<Option<Record>, StoreError> {
    locked(meta, &SystemPace, || {
        let Some(mut raw) = fs::read_to_string(request_file(meta, id))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| value.as_object().cloned())
        else {
            return Ok(None);
        };
        let Some(current) = parse_record(&Value::Object(raw.clone())) else {
            return Ok(None);
        };

        if current.status == Status::Pending && current.status_at(now) == Status::Expired {
            raw.insert("status".to_owned(), json!(Status::Expired.name()));
            save_raw(meta, id, raw)?;
            audit(meta, "expired", &current, now, &[]);

            return Ok(None);
        }

        if !from.contains(&current.status) {
            return Ok(None);
        }

        for (key, value) in patch {
            raw.insert((*key).to_owned(), value.clone());
        }
        let next = parse_record(&Value::Object(raw.clone()));
        save_raw(meta, id, raw)?;

        Ok(next)
    })?
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use pretty_assertions::assert_eq;

    /// A clock that only moves when the lock waits, so the 5 s wait costs no real time.
    struct FakePace {
        at: Cell<SystemTime>,
    }

    impl Pace for FakePace {
        fn now(&self) -> SystemTime {
            self.at.get()
        }

        fn pause(&self, span: Duration) {
            self.at
                .set(self.at.get().checked_add(span).expect("clock in range"));
        }
    }

    fn pace_after(skew: Duration) -> FakePace {
        FakePace {
            at: Cell::new(SystemTime::now().checked_add(skew).expect("clock in range")),
        }
    }

    #[test]
    fn a_fresh_lock_held_by_another_times_out() {
        let meta = tempfile::tempdir().expect("temp dir");
        fs::create_dir_all(requests_dir(meta.path()).join(".lock")).expect("held lock");

        let outcome = locked(meta.path(), &pace_after(Duration::ZERO), || "ran");

        assert!(
            matches!(outcome, Err(StoreError::Locked(_))),
            "got {outcome:?}"
        );
    }

    #[test]
    fn a_lock_older_than_the_stale_limit_is_broken() {
        let meta = tempfile::tempdir().expect("temp dir");
        fs::create_dir_all(requests_dir(meta.path()).join(".lock")).expect("old lock");

        let outcome = locked(meta.path(), &pace_after(Duration::from_secs(60)), || "ran");

        assert_eq!(outcome.expect("lock taken"), "ran");
        assert!(
            !requests_dir(meta.path()).join(".lock").exists(),
            "the lock is released"
        );
    }

    #[test]
    fn revoking_drops_one_workspaces_grants_and_keeps_the_rest() {
        let meta = tempfile::tempdir().expect("temp dir");
        let folder = requests_dir(meta.path());
        fs::create_dir_all(&folder).expect("requests dir");
        let grants = |ws: &str| json!({"ws": ws, "argvKey": "k", "cwd": "/r", "at": 1, "expiresAt": 9_999_999_999_999_i64});
        fs::write(
            grants_file(meta.path()),
            json!([grants("w1"), grants("w2"), grants("w1")]).to_string(),
        )
        .expect("grants file");

        let count = revoke_grants(meta.path(), "w1", None, 5).expect("revoked");
        let left: Vec<String> = list_grants(meta.path(), 5)
            .into_iter()
            .map(|grant| grant.ws)
            .collect();

        assert_eq!((count, left), (2, vec!["w2".to_owned()]));
    }
    const MIN_MS: i64 = 60_000;

    fn limits(max_pending: i64, max_per_hour: i64) -> Limits {
        Limits {
            max_pending,
            expiry_ms: 10 * MIN_MS,
            max_per_hour,
        }
    }

    /// Store a request for `ws` running `argv` at `now`; the id is `n` as 32 hex digits, so each call needs its own `n`.
    fn ask(
        meta: &Path,
        ws: &str,
        argv: &[&str],
        limits: &Limits,
        (now, seq): (i64, u128),
    ) -> Result<Record, String> {
        let argv: Vec<String> = argv.iter().map(|word| (*word).to_owned()).collect();
        let new = NewRequest {
            argv: &argv,
            cwd: "/r",
            ws,
            session: None,
            turn: None,
            why: "x",
            taint: &[],
            timeout_ms: 120_000,
            manual: false,
        };

        match create_request(meta, &new, limits, &|| format!("{seq:032x}"), now) {
            Ok(outcome) => outcome.map_err(|refusal| refusal.0),
            Err(failure) => Err(failure.to_string()),
        }
    }

    fn status_patch(status: Status, at: i64) -> [(&'static str, Value); 2] {
        [("status", json!(status.name())), ("decidedAt", json!(at))]
    }

    #[test]
    fn a_workspace_holds_at_most_the_pending_limit() {
        let meta = tempfile::tempdir().expect("temp dir");
        let caps = limits(3, 99);

        for seq in 1..=3 {
            ask(meta.path(), "w1", &["echo", "a"], &caps, (1_000, seq)).expect("stored");
        }

        assert_eq!(
            ask(meta.path(), "w1", &["echo", "a"], &caps, (1_000, 4)).map(|record| record.id),
            Err(
                "this workspace already has 3 pending requests. Wait for the user to decide them."
                    .to_owned()
            )
        );
        ask(meta.path(), "w2", &["echo", "a"], &caps, (1_000, 5)).expect("stored");
    }

    #[test]
    fn a_workspace_holds_at_most_the_hourly_limit() {
        let meta = tempfile::tempdir().expect("temp dir");
        let caps = limits(99, 2);

        ask(meta.path(), "w1", &["echo", "a"], &caps, (1_000, 1)).expect("stored");
        ask(meta.path(), "w1", &["echo", "b"], &caps, (2_000, 2)).expect("stored");

        assert_eq!(
            ask(meta.path(), "w1", &["echo", "c"], &caps, (3_000, 3)).map(|record| record.id),
            Err("this workspace has made 2 requests in the last hour".to_owned())
        );
        ask(
            meta.path(),
            "w1",
            &["echo", "c"],
            &caps,
            (HOUR_MS + 1_001, 4),
        )
        .expect("stored");
    }

    #[test]
    fn a_denied_argv_is_blocked_for_an_hour_for_every_workspace() {
        let meta = tempfile::tempdir().expect("temp dir");
        let caps = limits(9, 99);
        let first = ask(meta.path(), "w1", &["rm", "x"], &caps, (0, 1)).expect("stored");

        transition(
            meta.path(),
            &first.id,
            &[Status::Pending],
            &status_patch(Status::Denied, MIN_MS),
            MIN_MS,
        )
        .expect("lock")
        .expect("denied");

        assert_eq!(
            ask(meta.path(), "w2", &["rm", "x"], &caps, (2 * MIN_MS, 2)).map(|record| record.id),
            Err(
                "the user denied this exact command 1 minute(s) ago. It is blocked for an hour."
                    .to_owned()
            )
        );
        ask(meta.path(), "w2", &["rm", "y"], &caps, (2 * MIN_MS, 3)).expect("stored");
        ask(
            meta.path(),
            "w2",
            &["rm", "x"],
            &caps,
            (MIN_MS + HOUR_MS, 4),
        )
        .expect("stored");
    }

    #[test]
    fn finished_requests_go_after_a_day() {
        let meta = tempfile::tempdir().expect("temp dir");
        let caps = limits(9, 99);
        let old = ask(meta.path(), "w1", &["echo", "a"], &caps, (0, 1)).expect("stored");

        transition(
            meta.path(),
            &old.id,
            &[Status::Pending],
            &status_patch(Status::Done, 5),
            5,
        )
        .expect("lock")
        .expect("done");
        ask(meta.path(), "w1", &["echo", "b"], &caps, (23 * HOUR_MS, 2)).expect("stored");
        assert!(read_request(meta.path(), &old.id).is_some());
        ask(meta.path(), "w1", &["echo", "c"], &caps, (25 * HOUR_MS, 3)).expect("stored");
        assert!(read_request(meta.path(), &old.id).is_none());
    }

    #[test]
    fn an_undecided_request_expires_and_cannot_be_decided() {
        let meta = tempfile::tempdir().expect("temp dir");
        let caps = limits(9, 99);
        let made = ask(meta.path(), "w1", &["echo", "a"], &caps, (0, 1)).expect("stored");
        let just_after = made.expires_at + 1;

        assert_eq!(
            transition(
                meta.path(),
                &made.id,
                &[Status::Pending],
                &status_patch(Status::Running, just_after),
                just_after,
            )
            .expect("lock")
            .map(|record| record.id),
            None
        );
        assert_eq!(
            read_request(meta.path(), &made.id).map(|record| record.status),
            Some(Status::Expired)
        );
    }

    #[test]
    fn only_one_decider_wins() {
        let meta = tempfile::tempdir().expect("temp dir");
        let caps = limits(9, 99);
        let made = ask(meta.path(), "w1", &["echo", "a"], &caps, (0, 1)).expect("stored");
        let decide = |status: Status| {
            transition(
                meta.path(),
                &made.id,
                &[Status::Pending],
                &status_patch(status, 5),
                5,
            )
            .expect("lock")
            .map(|record| record.status)
        };

        assert_eq!(
            (decide(Status::Running), decide(Status::Denied)),
            (Some(Status::Running), None)
        );
    }

    #[test]
    fn a_running_request_past_its_timeout_reads_as_failed() {
        let meta = tempfile::tempdir().expect("temp dir");
        let caps = limits(9, 99);
        let made = ask(meta.path(), "w1", &["echo", "a"], &caps, (0, 1)).expect("stored");
        let running = transition(
            meta.path(),
            &made.id,
            &[Status::Pending],
            &[
                ("status", json!("running")),
                ("startedAt", json!(1_000)),
                ("decidedAt", json!(1_000)),
            ],
            1_000,
        )
        .expect("lock")
        .expect("running");

        assert_eq!(running.status_at(1_000 + 1_000), Status::Running);
        assert_eq!(running.status_at(1_000 + 120_000 + 61_000), Status::Failed);
    }

    #[test]
    fn an_id_that_is_not_32_hex_digits_names_no_file() {
        let meta = tempfile::tempdir().expect("temp dir");

        for id in [
            "../requests/x",
            "ABCDEF00000000000000000000000001",
            "0123456789abcdef0123456789abcde",
            "0123456789abcdef0123456789abcdefg",
        ] {
            assert_eq!(read_request(meta.path(), id), None, "{id}");
        }
    }
}
