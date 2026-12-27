//! The `@checks` history rows, held per view, window and workspace. A log that grew has only its
//! appended lines folded in.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use ob_analytics::{Resume, Source as Log};
use ob_checks::{
    Call, Move, MoveError, PerWorkspace, QueueData, RecentCheck, Source, Ticket, Tool, WsHistory,
    merged_calls, merged_runs,
};
use ob_history::calls::still_listed;
use ob_history::store::{file_for, safe_name};

use crate::analytics_run::AnalyticsHandle;

const HISTORY: &str = "history";

fn log_of(meta: &Path, ws: &str) -> PathBuf {
    file_for(&meta.join(HISTORY), ws)
}

/// A workspace's history from the start of its window, and where the next read resumes.
pub(crate) trait Whole {
    fn whole(&mut self, ws: &str, since_ms: i64) -> (Vec<u8>, Resume);
}

/// History from `analytics.db`, and from the files while it cannot catch up.
#[derive(Debug)]
pub(crate) struct Windowed {
    meta: PathBuf,
    analytics: Option<AnalyticsHandle>,
    current: OnceLock<bool>,
}

impl Windowed {
    pub(crate) fn new(meta: &Path, analytics: Option<AnalyticsHandle>) -> Self {
        Self {
            meta: meta.to_path_buf(),
            analytics,
            current: OnceLock::new(),
        }
    }
}

impl Whole for Windowed {
    fn whole(&mut self, ws: &str, since_ms: i64) -> (Vec<u8>, Resume) {
        // all of history reads faster from the files than row by row
        self.analytics
            .as_ref()
            .filter(|analytics| since_ms > 0 && *self.current.get_or_init(|| analytics.caught_up()))
            .and_then(|analytics| {
                let log = Log::Lines {
                    dir: HISTORY,
                    ws: safe_name(ws),
                };

                analytics.try_lines_to_resume(&log, since_ms.div_euclid(1000))
            })
            .unwrap_or_else(|| Resume::read(&log_of(&self.meta, ws)))
    }
}

type Stamp = (u64, Option<SystemTime>);

fn stamp(meta: &Path, ws: &str) -> Stamp {
    let found = std::fs::metadata(log_of(meta, ws)).ok();

    (
        found.as_ref().map_or(0, std::fs::Metadata::len),
        found.and_then(|meta| meta.modified().ok()),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Shown {
    Runs,
    Bash,
    Repl,
    Poll,
    Tools,
}

#[derive(Debug, Clone)]
enum Rows {
    Checks(Arc<[RecentCheck]>),
    Calls(Arc<[Call]>),
}

#[derive(Debug)]
struct Kept {
    at: Stamp,
    resume: Resume,
    history: WsHistory,
    rows: Rows,
}

type Held = Arc<Mutex<HashMap<String, Kept>>>;

/// Keyed by the view and the window's length, 0 for all of history; then by workspace. A view is
/// locked while it is read, so two readers of it never fold the same lines.
#[derive(Debug, Default)]
pub(crate) struct ChecksCache(Mutex<HashMap<(Shown, i64), Held>>);

/// How one view reads a workspace's log and builds its rows.
struct Reading<'a, W, N, R> {
    meta: &'a Path,
    since_ms: i64,
    source: &'a mut W,
    new: N,
    rows: R,
}

impl<W: Whole, N: Fn(&str) -> WsHistory, R: Fn(&WsHistory) -> Rows> Reading<'_, W, N, R> {
    /// `found` as of `at`: kept while the log did not change, else with its new lines folded in.
    fn kept(&mut self, ws: &str, at: Stamp, found: Option<Kept>) -> Kept {
        match found {
            Some(kept) if kept.at == at => kept,
            stale => self.read(ws, at, stale),
        }
    }

    fn read(&mut self, ws: &str, at: Stamp, found: Option<Kept>) -> Kept {
        let log = log_of(self.meta, ws);
        let appended = found.and_then(|kept| {
            let (bytes, resume) = kept.resume.appended(&log)?;

            Some((bytes, resume, kept.history))
        });
        let (bytes, resume, mut history) = appended.unwrap_or_else(|| {
            let (bytes, resume) = self.source.whole(ws, self.since_ms);

            (bytes, resume, (self.new)(ws))
        });
        history.push(&bytes, self.since_ms);
        let rows = (self.rows)(&history);

        Kept {
            at,
            resume,
            history,
            rows,
        }
    }
}

impl ChecksCache {
    /// The rows of each of `names`: a log that did not change keeps them, one that was appended to
    /// has only the new lines folded in, and any other is read whole. A workspace no longer named is
    /// dropped.
    fn rows(
        &self,
        key: (Shown, i64),
        names: Vec<String>,
        mut reading: Reading<
            '_,
            impl Whole,
            impl Fn(&str) -> WsHistory,
            impl Fn(&WsHistory) -> Rows,
        >,
    ) -> Vec<Rows> {
        let view = Arc::clone(
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key)
                .or_default(),
        );
        let mut held = view.lock().unwrap_or_else(PoisonError::into_inner);
        // every stamp before the first read: that read catches the database up for all workspaces,
        // so a line written after it must still look new next time
        let stamps: Vec<Stamp> = names.iter().map(|ws| stamp(reading.meta, ws)).collect();
        let next: Vec<(String, Kept)> = names
            .into_iter()
            .zip(stamps)
            .map(|(ws, at)| {
                let kept = reading.kept(&ws, at, held.remove(&ws));

                (ws, kept)
            })
            .collect();
        let rows = next.iter().map(|(_, kept)| kept.rows.clone()).collect();
        *held = next.into_iter().collect();

        rows
    }
}

const fn span(since_ms: i64, now_ms: i64) -> i64 {
    if since_ms == 0 {
        0
    } else {
        now_ms.saturating_sub(since_ms)
    }
}

/// A [`Source`] whose history rows come from the cache.
pub(crate) struct Cached<'a, S, W> {
    inner: S,
    cache: &'a ChecksCache,
    meta: &'a Path,
    history: W,
}

impl<'a, S: Source + PerWorkspace, W: Whole> Cached<'a, S, W> {
    pub(crate) const fn new(inner: S, cache: &'a ChecksCache, meta: &'a Path, history: W) -> Self {
        Self {
            inner,
            cache,
            meta,
            history,
        }
    }
}

impl<S: Source + PerWorkspace, W: Whole> Source for Cached<'_, S, W> {
    fn queue(&mut self, now_ms: i64) -> QueueData {
        self.inner.queue(now_ms)
    }

    fn move_check(&mut self, name: &str, step: Move) -> Result<(), MoveError> {
        self.inner.move_check(name, step)
    }

    fn kill_check(&mut self, name: &str) -> Option<Ticket> {
        self.inner.kill_check(name)
    }

    fn checks(&mut self, since_ms: i64, now_ms: i64) -> Vec<RecentCheck> {
        let key = (Shown::Runs, span(since_ms, now_ms));
        let names = self.inner.history_workspaces();
        let held = self.cache.rows(
            key,
            names,
            Reading {
                meta: self.meta,
                since_ms,
                source: &mut self.history,
                new: WsHistory::of_runs,
                rows: |history: &WsHistory| Rows::Checks(history.runs().into()),
            },
        );
        let since = u64::try_from(since_ms).unwrap_or(0);

        merged_runs(held.iter().flat_map(|rows| {
            match rows {
                Rows::Checks(found) => found
                    .iter()
                    .filter(|run| run.record.at >= since)
                    .cloned()
                    .collect(),
                Rows::Calls(_) => Vec::new(),
            }
        }))
    }

    fn calls(&mut self, tool: Tool, since_ms: i64, now_ms: i64) -> Vec<Call> {
        let shown = match tool {
            Tool::Bash => Shown::Bash,
            Tool::Repl => Shown::Repl,
            Tool::Poll => Shown::Poll,
            Tool::All => Shown::Tools,
        };
        let key = (shown, span(since_ms, now_ms));
        let names = self.inner.history_workspaces();
        let held = self.cache.rows(
            key,
            names,
            Reading {
                meta: self.meta,
                since_ms,
                source: &mut self.history,
                new: |ws: &str| WsHistory::of_calls(ws, tool),
                rows: |history: &WsHistory| Rows::Calls(history.calls(now_ms).into()),
            },
        );
        let (since, now) = (
            ob_history::num::to_f64(since_ms),
            ob_history::num::to_f64(now_ms),
        );

        merged_calls(held.iter().flat_map(|rows| {
            match rows {
                Rows::Calls(found) => found
                    .iter()
                    .filter(|call| still_listed(call, since, now))
                    .cloned()
                    .collect(),
                Rows::Checks(_) => Vec::new(),
            }
        }))
    }
}

#[cfg(test)]
#[path = "checks_cache_tests.rs"]
mod tests;
