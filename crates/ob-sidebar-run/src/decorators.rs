//! The pane's side of the decorators (`decorateList`, `claimRun` and `startRun` of `src/decorators-run.ts`): which are due, who holds a run's lock, and the detached `overbridge decorators run` that writes the record.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use ob_decor::{MAX_ERROR_COLS, Started, clean_text, run_due};
use ob_fs::write_json;
use ob_sidebar::{DecorRecord, InputRepo, InputRow};
use serde_json::{Value, json};
use sha1::{Digest as _, Sha1};

/// A lock this much older than its decorator's time limit was left by a run that died: it is taken over.
const STALE_LOCK_MARGIN_MS: f64 = 30_000.0;
/// The detached run's own limit: the decorator's, plus time to start and to write its record.
const RUN_MARGIN_SECS: u64 = 15;
const OWNER_FILE: &str = "owner.json";

/// One configured decorator of the workspaces list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub id: String,
    pub timeout_seconds: u64,
    pub refresh_seconds: u64,
    /// The order its group view lists the groups in; groups it does not name follow.
    pub groups: Vec<String>,
}

/// The configured decorators of the workspaces list.
type Specs<'a> = dyn Fn() -> Vec<Spec> + 'a;

/// What the runs ask of the world.
pub struct Wiring<'a> {
    pub specs: Box<Specs<'a>>,
    pub alive: Box<dyn Fn(u32) -> bool + 'a>,
    /// A fresh token for a claim.
    pub token: Box<dyn Fn() -> String + 'a>,
    /// Epoch milliseconds.
    pub now_ms: Box<dyn Fn() -> f64 + 'a>,
}

impl std::fmt::Debug for Wiring<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Wiring").finish_non_exhaustive()
    }
}

/// One sidebar's decorators: starts the due ones and reads every record.
#[derive(Debug)]
pub struct Decorators<'a> {
    folder: PathBuf,
    program: Vec<String>,
    wiring: Wiring<'a>,
    runs: Vec<Child>,
}

/// A folder made only if it is not there: the one step of a lock that two claimants cannot both win.
fn mkdir(path: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new().create(path)
}

fn json_of(repo: &InputRepo) -> String {
    let mut parts = vec![format!("\"repo\":{}", Value::from(repo.repo.as_str()))];

    parts.extend(
        repo.branch
            .iter()
            .map(|branch| format!("\"branch\":{}", Value::from(branch.as_str()))),
    );
    parts.extend(repo.pr.iter().map(|pr| format!("\"pr\":{pr}")));

    format!("{{{}}}", parts.join(","))
}

/// The lowercase hex of `bytes`.
fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 0x0f])
        .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
        .collect()
}

/// What a run's input is keyed by: each workspace's name, item, title and repos, so a list that only changed its agent states
/// does not run again before the decorator's refresh time.
#[must_use]
pub fn input_key(rows: &[InputRow]) -> String {
    let each: Vec<String> = rows
        .iter()
        .map(|row| {
            let item = row
                .item
                .as_ref()
                .map_or_default(|item| format!(",\"item\":{}", Value::from(item.as_str())));
            let repos: Vec<String> = row.repos.iter().map(json_of).collect();

            format!(
                "{{\"name\":{}{item},\"title\":{},\"repos\":[{}]}}",
                Value::from(row.name.as_str()),
                Value::from(row.title.as_str()),
                repos.join(",")
            )
        })
        .collect();
    hex(&Sha1::digest(format!("[{}]", each.join(",")).as_bytes()))
}

fn number(value: &Value, field: &str) -> Option<f64> {
    value.get(field).and_then(Value::as_f64)
}

impl<'a> Decorators<'a> {
    /// The decorators whose files live in `<meta>/decorators`; `program` runs `overbridge`.
    #[must_use]
    pub fn new(meta: &Path, program: &[String], wiring: Wiring<'a>) -> Self {
        Self {
            folder: meta.join("decorators"),
            program: program.to_vec(),
            wiring,
            runs: Vec::new(),
        }
    }

    /// The ids of the configured decorators, in order.
    #[must_use]
    pub fn ids(&self) -> Vec<String> {
        (self.wiring.specs)()
            .into_iter()
            .map(|spec| spec.id)
            .collect()
    }

    fn file(&self, name: &str, kind: &str) -> PathBuf {
        self.folder.join(format!("{name}{kind}"))
    }

    fn read(&self, name: &str, kind: &str) -> Option<Value> {
        serde_json::from_slice(&std::fs::read(self.file(name, kind)).ok()?).ok()
    }

    fn started(&self, name: &str, record: Option<&Value>) -> Option<Started> {
        let stamp = |value: &Value| {
            Some(Started {
                key: value.get("key")?.as_str()?.to_owned(),
                at: number(value, "at")?,
            })
        };

        self.read(name, ".started.json")
            .as_ref()
            .and_then(stamp)
            .or_else(|| record.and_then(stamp))
    }

    /// Whether the run holding `lock` died: its pid is gone, or the lock is older than the run could last (or stamped ahead of now).
    fn is_stale(&self, spec: &Spec, lock: &Path, now: f64) -> bool {
        let Ok(meta) = std::fs::metadata(lock) else {
            return false;
        };
        let modified = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0.0, |span| span.as_secs_f64() * 1000.0);
        let owner = std::fs::read(lock.join(OWNER_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        let gone = owner
            .as_ref()
            .and_then(|found| found.get("pid"))
            .and_then(Value::as_u64)
            .and_then(|pid| u32::try_from(pid).ok())
            .is_some_and(|pid| !(self.wiring.alive)(pid));
        let seconds = f64::from(
            u32::try_from(spec.timeout_seconds.saturating_add(RUN_MARGIN_SECS)).unwrap_or(u32::MAX),
        );
        let limit = seconds.mul_add(1000.0, STALE_LOCK_MARGIN_MS);
        let stamp = owner
            .as_ref()
            .and_then(|found| number(found, "at"))
            .unwrap_or(modified);

        gone || (now - stamp).abs() > limit
    }

    fn claim(&self, spec: &Spec, now: f64, key: &str) -> std::io::Result<Option<String>> {
        let lock = self.file(&spec.id, ".lock");

        std::fs::create_dir_all(&self.folder)?;

        if mkdir(&lock).is_err() {
            if !self.is_stale(spec, &lock, now) {
                return Ok(None);
            }

            // only the owner file goes, then the directory itself, never recursively
            let _owner = std::fs::remove_file(lock.join(OWNER_FILE));

            // another claimant may take it between the two: it then holds it
            if std::fs::remove_dir(&lock).is_err() || mkdir(&lock).is_err() {
                return Ok(None);
            }
        }

        let token = (self.wiring.token)();

        write_json(
            &lock.join(OWNER_FILE),
            &json!({ "token": token, "at": now }),
        )
        .map_err(std::io::Error::other)?;
        write_json(
            &self.file(&spec.id, ".started.json"),
            &json!({ "key": key, "at": now }),
        )
        .map_err(std::io::Error::other)?;

        Ok(Some(token))
    }

    fn release(&self, id: &str, token: &str) {
        let lock = self.file(id, ".lock");
        let owner = std::fs::read(lock.join(OWNER_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());

        if owner
            .as_ref()
            .and_then(|found| found.get("token"))
            .and_then(Value::as_str)
            .is_some_and(|held| held != token)
        {
            return;
        }

        let _owner = std::fs::remove_file(lock.join(OWNER_FILE));
        let _lock = std::fs::remove_dir(&lock);
    }

    fn start(
        &mut self,
        spec: &Spec,
        key: &str,
        rows: &[InputRow],
        token: &str,
    ) -> std::io::Result<()> {
        let started = self.begin(spec, key, rows, token);

        if started.is_err() {
            self.release(&spec.id, token);
        }

        started
    }

    fn begin(
        &mut self,
        spec: &Spec,
        key: &str,
        rows: &[InputRow],
        token: &str,
    ) -> std::io::Result<()> {
        write_json(&self.file(&spec.id, ".input.json"), &json!({ "key": key, "input": { "workspaces": rows.iter().map(|row| serde_json::to_value(row).unwrap_or(Value::Null)).collect::<Vec<_>>() } })).map_err(std::io::Error::other)?;

        let (first, rest) = self
            .program
            .split_first()
            .ok_or_else(|| std::io::Error::other("no overbridge command"))?;
        // timeout(1) is the run's own limit, so a decorator that hangs never outlives it
        let child = Command::new("timeout")
            .args([
                "-k",
                "5",
                &spec
                    .timeout_seconds
                    .saturating_add(RUN_MARGIN_SECS)
                    .to_string(),
                first,
            ])
            .args(rest)
            .args(["decorators", "run", &spec.id, "--token", token])
            .env("OVERBRIDGE_CALLER", "tui")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let pid = child.id();

        self.runs.push(child);

        let owner = self.file(&spec.id, ".lock").join(OWNER_FILE);
        let mut held = std::fs::read(&owner)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .unwrap_or_else(|| json!({}));

        if held.get("token").and_then(Value::as_str) == Some(token)
            && let Some(map) = held.as_object_mut()
        {
            map.insert("pid".to_owned(), json!(pid));
            write_json(&owner, &held).map_err(std::io::Error::other)?;
        }

        Ok(())
    }

    /// The record of a decorator that could not start: its last rows stay, with why; the start is stamped so it is not retried every poll.
    fn failed(&self, id: &str, (key, now): (&str, f64), last: Option<&Value>, why: &str) -> Value {
        let record = json!({
            "key": last.and_then(|found| found.get("key")).cloned().unwrap_or_else(|| json!(key)),
            "at": last.and_then(|found| found.get("at")).cloned().unwrap_or_else(|| json!(now)),
            "rows": last.and_then(|found| found.get("rows")).cloned().unwrap_or_else(|| json!({})),
            "error": clean_text(&format!("could not start: {why}"), MAX_ERROR_COLS),
        });

        // the disk refusing even this leaves the footer to this poll's own copy
        let _stamped = write_json(
            &self.file(id, ".started.json"),
            &json!({ "key": key, "at": now }),
        );
        let _recorded = write_json(&self.file(id, ".json"), &record);

        record
    }

    /// One turn: starts each decorator of `ids` that is due on `rows` and returns every record as it is now. A run started now shows on a later turn.
    pub fn tick(&mut self, ids: &[String], rows: &[InputRow]) -> BTreeMap<String, DecorRecord> {
        self.runs
            .retain_mut(|run| run.try_wait().is_ok_and(|status| status.is_none()));

        let key = input_key(rows);
        let now = (self.wiring.now_ms)();
        let specs = (self.wiring.specs)();
        let mut records = BTreeMap::new();

        for spec in specs.iter().filter(|spec| ids.contains(&spec.id)) {
            let raw = self.turn(spec, rows, (&key, now));

            if let Some(record) =
                raw.and_then(|found| serde_json::from_value::<DecorRecord>(found).ok())
            {
                records.insert(spec.id.clone(), record);
            }
        }

        records
    }

    /// One decorator's turn: starts it when due and gives its record as it is now.
    fn turn(&mut self, spec: &Spec, rows: &[InputRow], (key, now): (&str, f64)) -> Option<Value> {
        let raw = self.read(&spec.id, ".json");
        let refresh = self
            .read(&spec.id, ".refresh.json")
            .and_then(|found| number(&found, "at"));
        let last = self.started(&spec.id, raw.as_ref());
        let refresh_ms =
            f64::from(u32::try_from(spec.refresh_seconds).unwrap_or(u32::MAX)) * 1000.0;

        if !run_due(last.as_ref(), key, now, refresh_ms, refresh) {
            return raw;
        }

        let outcome = self.claim(spec, now, key).and_then(|claimed| {
            claimed.map_or(Ok(()), |token| self.start(spec, key, rows, &token))
        });

        match outcome {
            Ok(()) => raw,
            Err(why) => Some(self.failed(&spec.id, (key, now), raw.as_ref(), &why.to_string())),
        }
    }
}
