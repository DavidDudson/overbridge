//! The writer and the files. Appends are one `O_APPEND` write, so writers need no lock; only the open no-op runs are
//! behind one, taken briefly and given up on. Nothing here returns an error: a log never blocks or fails the action.

use crate::note::Note;
use ob_ids::{RepoName, WorkspaceName};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use ob_fs::{LockPolicy, StateLock, SystemPace};
use ob_units::{Bytes, Millis};

use crate::config::AutomationSection;
use crate::entry::{Entry, Outcome, Record, now};
use crate::read::{self, Page, Query};

const DIR: &str = "automation";
/// Files per stream at full size.
const SEGMENTS: u64 = 8;
/// The open runs a lock holder keeps before it closes the oldest.
const OPEN_RUNS: usize = 256;

pub(crate) type Runs = BTreeMap<String, Entry>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stream {
    Events,
    Idle,
}

impl Stream {
    /// One part in this many of the size bound is for no-op runs.
    const IDLE_SHARE: u64 = 4;

    const fn name(self) -> &'static str {
        match self {
            Self::Events => "events",
            Self::Idle => "idle",
        }
    }

    fn budget(self, limits: AutomationSection) -> u64 {
        let total = u64::from(limits.max_size.bytes());

        match self {
            Self::Events => total.saturating_sub(total.checked_div(Self::IDLE_SHARE).unwrap_or(0)),
            Self::Idle => total.checked_div(Self::IDLE_SHARE).unwrap_or(0),
        }
    }
}

/// The automation log of one workspaces root.
#[derive(Debug, Clone)]
pub struct Log {
    dir: PathBuf,
    limits: AutomationSection,
}

impl Log {
    /// Touches nothing: the folder is made by the first record.
    #[must_use]
    pub fn new(meta: &Path, limits: AutomationSection) -> Self {
        Self {
            dir: meta.join(DIR),
            limits,
        }
    }

    /// Append what happened now. A write that fails is dropped.
    pub fn record(&self, record: &Record<'_>) {
        self.record_at(record, now());
    }

    pub(crate) fn record_at(&self, record: &Record<'_>, at: Millis) {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let id = format!(
            "{}-{}-{:010}",
            u64::from(at),
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let entry = Entry::new(record, at, id);

        if entry.outcome == Outcome::NoOp {
            self.collapse(entry);
        } else {
            self.end_run(&entry.subject());
            self.append(Stream::Events, &[entry]);
        }
    }

    pub fn note(&self, note: &Note<'_>) {
        let ws = note.ws.and_then(|name| name.parse::<WorkspaceName>().ok());
        let repo = note.repo.and_then(|name| name.parse::<RepoName>().ok());

        self.record(&Record {
            trigger: note.trigger,
            action: note.action,
            outcome: note.outcome,
            workspace: ws.as_ref(),
            repo: repo.as_ref(),
            target: note.target,
            reason: note.reason,
        });
    }

    /// One page of the entries `query` asks for. A missing log is an empty page.
    #[must_use]
    pub fn page(&self, query: &Query) -> Page {
        read::page(self, query, now())
    }

    #[cfg(test)]
    pub(crate) fn page_at(&self, query: &Query, at: Millis) -> Page {
        read::page(self, query, at)
    }

    /// The cut-off below which an entry is past retention.
    pub(crate) fn oldest_kept(&self, at: Millis) -> u64 {
        u64::from(
            at.checked_sub(self.limits.max_age.millis())
                .unwrap_or_default(),
        )
    }

    pub(crate) fn open_runs(&self) -> Runs {
        ob_fs::read_json(&self.runs_path())
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    /// The segments of a stream, oldest first.
    pub(crate) fn segments(&self, stream: Stream) -> Vec<(u64, PathBuf)> {
        let prefix = format!("{}.", stream.name());
        let mut found: Vec<(u64, PathBuf)> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|file| {
                let name = file.file_name();
                let seq = name
                    .to_str()?
                    .strip_prefix(&prefix)?
                    .strip_suffix(".jsonl")?
                    .parse()
                    .ok()?;

                Some((seq, file.path()))
            })
            .collect();
        found.sort_unstable();
        found
    }

    fn runs_path(&self) -> PathBuf {
        self.dir.join("idle-open.json")
    }

    fn lock(&self) -> Option<StateLock> {
        let policy = LockPolicy::new(
            Duration::from_millis(200),
            Duration::from_secs(10),
            Duration::from_millis(5),
        );

        StateLock::acquire(&self.dir.join("lock"), policy, &SystemPace).ok()
    }

    /// Add a no-op scan to the run of its subject, closing runs that ended.
    fn collapse(&self, entry: Entry) {
        let Some(_held) = self.lock() else {
            return;
        };
        let mut runs = self.open_runs();
        let subject = entry.subject();
        let oldest = self.oldest_kept(Millis::from(entry.at));
        runs.retain(|_, run| run.at >= oldest);

        let mut closed = Vec::new();
        let run = match runs.remove(&subject) {
            Some(run) if run.reason == entry.reason => Entry {
                at: entry.at,
                count: Some(u64::from(run.times()).saturating_add(1)),
                ..run
            },
            other => {
                closed.extend(other);
                entry
            }
        };
        runs.insert(subject, run);

        while runs.len() > OPEN_RUNS {
            let stalest = runs
                .iter()
                .min_by_key(|(_, run)| run.at)
                .map(|(key, _)| key.clone());
            closed.extend(stalest.and_then(|key| runs.remove(&key)));
        }

        self.append(Stream::Idle, &closed);
        self.save_runs(&runs);
    }

    /// Something other than a no-op happened to `subject`, so its run is over.
    fn end_run(&self, subject: &str) {
        if !self.open_runs().contains_key(subject) {
            return;
        }
        let Some(_held) = self.lock() else {
            return;
        };
        let mut runs = self.open_runs();

        if let Some(run) = runs.remove(subject) {
            self.append(Stream::Idle, &[run]);
            self.save_runs(&runs);
        }
    }

    fn save_runs(&self, runs: &Runs) {
        if let Ok(text) = serde_json::to_vec(runs) {
            drop(ob_fs::write_atomic_mode(&self.runs_path(), &text, 0o600));
        }
    }

    fn append(&self, stream: Stream, entries: &[Entry]) {
        if entries.is_empty() {
            return;
        }
        let segment_limit = Bytes::from(
            stream
                .budget(self.limits)
                .checked_div(SEGMENTS)
                .unwrap_or(0),
        );
        let seq = self.segments(stream).last().map_or(1, |(seq, path)| {
            let size = fs::metadata(path).map_or(0, |meta| meta.len());

            if Bytes::from(size) < segment_limit {
                *seq
            } else {
                seq.saturating_add(1)
            }
        });
        let path = self.dir.join(format!("{}.{seq:010}.jsonl", stream.name()));

        if ob_fs::append(&path, entries).is_ok() {
            self.prune(stream);
        }
    }

    /// Drop the oldest segments past the size bound, and any past retention. The newest always stays.
    fn prune(&self, stream: Stream) {
        let budget = stream.budget(self.limits);
        let age = Duration::from_millis(u64::from(self.limits.max_age.millis()));
        let cutoff = SystemTime::now().checked_sub(age);
        let segments = self.segments(stream);
        let mut held = 0_u64;

        for (index, (_, path)) in segments.iter().rev().enumerate() {
            let Ok(meta) = fs::metadata(path) else {
                continue;
            };
            held = held.saturating_add(meta.len());
            let stale = meta
                .modified()
                .ok()
                .zip(cutoff)
                .is_some_and(|(written, cutoff)| written < cutoff);

            if index > 0 && (held > budget || stale) {
                drop(fs::remove_file(path));
            }
        }
    }
}
