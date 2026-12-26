//! The `@checks` history rows, held per view and window until a history file changes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use ob_checks::{Call, Move, MoveError, QueueData, RecentCheck, Source, Ticket, Tool};
use ob_history::calls::still_listed;
use ob_history::store::{Files, Logs, file_for, safe_name, workspaces};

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

type Stamp = Vec<(PathBuf, u64, Option<SystemTime>)>;

fn stamp(meta: &Path) -> Stamp {
    let dir = meta.join("history");

    workspaces(&dir)
        .into_iter()
        .map(|ws| {
            let file = file_for(&dir, &ws);
            let found = std::fs::metadata(&file).ok();

            (
                file,
                found.as_ref().map_or(0, std::fs::Metadata::len),
                found.and_then(|meta| meta.modified().ok()),
            )
        })
        .collect()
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

/// Keyed by the view and the window's length, 0 for all of history.
#[derive(Debug, Default)]
pub(crate) struct ChecksCache(Mutex<HashMap<(Shown, i64), (Stamp, Rows)>>);

impl ChecksCache {
    fn rows(&self, key: (Shown, i64), stamp: &Stamp, read: impl FnOnce() -> Rows) -> Rows {
        let held = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .filter(|(at, _)| at == stamp)
            .map(|(_, rows)| rows.clone());

        held.unwrap_or_else(|| {
            let rows = read();
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key, (stamp.clone(), rows.clone()));

            rows
        })
    }
}

const fn span(since_ms: i64, now_ms: i64) -> i64 {
    if since_ms == 0 {
        0
    } else {
        now_ms.saturating_sub(since_ms)
    }
}

/// A [`Source`] whose history rows come from the cache while no history file changed.
pub(crate) struct Cached<'a, S> {
    inner: S,
    cache: &'a ChecksCache,
    meta: &'a Path,
}

impl<'a, S: Source> Cached<'a, S> {
    pub(crate) const fn new(inner: S, cache: &'a ChecksCache, meta: &'a Path) -> Self {
        Self { inner, cache, meta }
    }
}

impl<S: Source> Source for Cached<'_, S> {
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
        // stamped before the read, so a line written during it is read next time
        let at = stamp(self.meta);
        let inner = &mut self.inner;
        let rows = self.cache.rows(key, &at, || {
            Rows::Checks(inner.checks(since_ms, now_ms).into())
        });
        let since = u64::try_from(since_ms).unwrap_or(0);

        match rows {
            Rows::Checks(found) => found
                .iter()
                .filter(|run| run.record.at >= since)
                .cloned()
                .collect(),
            Rows::Calls(_) => Vec::new(),
        }
    }

    fn calls(&mut self, tool: Tool, since_ms: i64, now_ms: i64) -> Vec<Call> {
        let shown = match tool {
            Tool::Bash => Shown::Bash,
            Tool::Repl => Shown::Repl,
            Tool::Poll => Shown::Poll,
            Tool::All => Shown::Tools,
        };
        let key = (shown, span(since_ms, now_ms));
        let at = stamp(self.meta);
        let inner = &mut self.inner;
        let rows = self.cache.rows(key, &at, || {
            Rows::Calls(inner.calls(tool, since_ms, now_ms).into())
        });
        let (since, now) = (
            ob_history::num::to_f64(since_ms),
            ob_history::num::to_f64(now_ms),
        );

        match rows {
            Rows::Calls(found) => found
                .iter()
                .filter(|call| still_listed(call, since, now))
                .cloned()
                .collect(),
            Rows::Checks(_) => Vec::new(),
        }
    }
}

#[cfg(test)]
#[path = "checks_cache_tests.rs"]
mod tests;
