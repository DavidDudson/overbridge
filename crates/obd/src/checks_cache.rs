//! The `@checks` history rows, held per view, window and workspace until that history file changes.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use ob_checks::{
    Call, Move, MoveError, PerWorkspace, QueueData, RecentCheck, Source, Ticket, Tool,
    merged_calls, merged_runs,
};
use ob_history::calls::still_listed;
use ob_history::store::{Files, Logs, file_for, safe_name};

use crate::analytics_run::AnalyticsHandle;

/// History from `analytics.db`, and from the files while it cannot catch up.
#[derive(Debug)]
pub(crate) struct Windowed {
    analytics: AnalyticsHandle,
    current: OnceLock<bool>,
}

impl Windowed {
    pub(crate) const fn new(analytics: AnalyticsHandle) -> Self {
        Self {
            analytics,
            current: OnceLock::new(),
        }
    }
}

impl Logs for Windowed {
    fn workspaces(&self, dir: &str) -> Vec<String> {
        Files(self.analytics.meta()).workspaces(dir)
    }

    fn lines(&self, dir: &str, ws: &str) -> Vec<u8> {
        Files(self.analytics.meta()).lines(dir, ws)
    }

    fn lines_since(&self, dir: &str, ws: &str, since_ms: i64) -> Vec<u8> {
        // all of history reads faster from the files than row by row
        (since_ms > 0 && *self.current.get_or_init(|| self.analytics.caught_up()))
            .then(|| {
                self.analytics
                    .try_lines_since(dir, &safe_name(ws), since_ms.div_euclid(1000))
            })
            .flatten()
            .unwrap_or_else(|| self.lines(dir, ws))
    }
}

type Stamp = (u64, Option<SystemTime>);

fn stamp(meta: &Path, ws: &str) -> Stamp {
    let found = std::fs::metadata(file_for(&meta.join("history"), ws)).ok();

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

type Held = HashMap<String, (Stamp, Rows)>;

/// Keyed by the view and the window's length, 0 for all of history; then by workspace.
#[derive(Debug, Default)]
pub(crate) struct ChecksCache(Mutex<HashMap<(Shown, i64), Held>>);

impl ChecksCache {
    /// The rows of each of `names`, read again only where its history file changed; a workspace no
    /// longer named is dropped.
    fn rows(
        &self,
        key: (Shown, i64),
        meta: &Path,
        names: Vec<String>,
        mut read: impl FnMut(&str) -> Rows,
    ) -> Vec<Rows> {
        let held = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned()
            .unwrap_or_default();
        // every stamp before the first read: that read catches the database up for all workspaces,
        // so a line written after it must still look new next time
        let stamps: Vec<Stamp> = names.iter().map(|ws| stamp(meta, ws)).collect();
        let next: Vec<(String, (Stamp, Rows))> = names
            .into_iter()
            .zip(stamps)
            .map(|(ws, at)| {
                let rows = held
                    .get(&ws)
                    .filter(|(held_at, _)| *held_at == at)
                    .map_or_else(|| read(&ws), |(_, rows)| rows.clone());

                (ws, (at, rows))
            })
            .collect();
        let rows = next.iter().map(|(_, (_, rows))| rows.clone()).collect();
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, next.into_iter().collect());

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

/// A [`Source`] whose history rows come from the cache for each workspace whose log did not change.
pub(crate) struct Cached<'a, S> {
    inner: S,
    cache: &'a ChecksCache,
    meta: &'a Path,
}

impl<'a, S: Source + PerWorkspace> Cached<'a, S> {
    pub(crate) const fn new(inner: S, cache: &'a ChecksCache, meta: &'a Path) -> Self {
        Self { inner, cache, meta }
    }
}

impl<S: Source + PerWorkspace> Source for Cached<'_, S> {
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
        let inner = &mut self.inner;
        let held = self.cache.rows(key, self.meta, names, |ws| {
            Rows::Checks(inner.checks_of(ws, since_ms).into())
        });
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
        let inner = &mut self.inner;
        let held = self.cache.rows(key, self.meta, names, |ws| {
            Rows::Calls(inner.calls_of(ws, tool, since_ms, now_ms).into())
        });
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
