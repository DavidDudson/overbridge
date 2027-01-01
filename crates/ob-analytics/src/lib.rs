//! Ingests job and call logs into `analytics.db` and reads summaries from it.
#[expect(
    clippy::result_large_err,
    reason = "rusqlite's row closures return its error"
)]
mod call_stats;
#[expect(
    clippy::result_large_err,
    reason = "rusqlite's row closures return its error"
)]
mod ingest;
#[expect(
    clippy::result_large_err,
    reason = "rusqlite's row closures return its error"
)]
mod read;
#[expect(
    clippy::result_large_err,
    reason = "rusqlite's row closures return its error"
)]
mod schema;
#[expect(
    clippy::result_large_err,
    reason = "rusqlite's row closures return its error"
)]
mod summary;
#[cfg_attr(
    test,
    expect(
        clippy::result_large_err,
        reason = "rusqlite's row closures return its error"
    )
)]
mod upkeep;

use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub use call_stats::CallStat;
pub use ingest::Resume;
pub use summary::{Clicked, Summary, Total, Used};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Jobs,
    Calls,
    Clicks,
    Lines { dir: &'static str, ws: String },
}

impl Source {
    fn key(&self) -> String {
        match self {
            Self::Jobs => "jobs".to_owned(),
            Self::Calls => "calls".to_owned(),
            Self::Clicks => "clicks".to_owned(),
            Self::Lines { dir, ws } => format!("{dir}/{ws}"),
        }
    }
}

#[derive(Debug)]
pub enum AnalyticsError {
    Sql(Box<rusqlite::Error>),
    Io(std::io::Error),
    Newer { found: i64, known: i64 },
}

impl std::fmt::Display for AnalyticsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sql(err) => write!(f, "analytics database: {err}"),
            Self::Io(err) => write!(f, "analytics log: {err}"),
            Self::Newer { found, known } => write!(
                f,
                "analytics database is at version {found}, this build knows {known}"
            ),
        }
    }
}

impl std::error::Error for AnalyticsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sql(err) => Some(err.as_ref()),
            Self::Io(err) => Some(err),
            Self::Newer { .. } => None,
        }
    }
}

impl From<rusqlite::Error> for AnalyticsError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Sql(Box::new(err))
    }
}

impl From<std::io::Error> for AnalyticsError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

#[must_use]
pub fn path(meta: &Path) -> PathBuf {
    meta.join("analytics.db")
}

#[must_use]
pub fn backup_path(meta: &Path) -> PathBuf {
    meta.join("analytics.db.bak")
}

#[derive(Debug)]
pub struct Store {
    db: rusqlite::Connection,
}

impl Store {
    /// # Errors
    /// The database cannot be created or opened, or a newer build wrote it.
    pub fn open(path: &Path) -> Result<Self, AnalyticsError> {
        schema::create_private(path)?;
        let mut db = rusqlite::Connection::open(path)?;
        schema::migrate(&mut db)?;
        // readers on their own connection go on while a log is ingested
        db.pragma_update(None, "journal_mode", "WAL")?;
        Ok(Self { db })
    }

    /// A read-only connection to a database [`Store::open`] made, apart from the one that ingests.
    ///
    /// # Errors
    /// The database cannot be opened.
    pub fn reader(path: &Path) -> Result<Self, AnalyticsError> {
        let flags =
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let db = rusqlite::Connection::open_with_flags(path, flags)?;
        Ok(Self { db })
    }

    /// # Errors
    /// The database cannot be read.
    pub fn workspaces(&self, dir: &str) -> Result<Vec<String>, AnalyticsError> {
        read::workspaces(&self.db, dir)
    }

    /// # Errors
    /// The database cannot be read.
    pub fn lines(&self, dir: &str, ws: &str) -> Result<Vec<u8>, AnalyticsError> {
        read::lines(&self.db, dir, ws, i64::MIN)
    }

    /// The lines stamped at or after `since_ts`, in epoch seconds.
    ///
    /// # Errors
    /// The database cannot be read.
    pub fn lines_since(
        &self,
        dir: &str,
        ws: &str,
        since_ts: i64,
    ) -> Result<Vec<u8>, AnalyticsError> {
        read::lines(&self.db, dir, ws, since_ts)
    }

    /// [`Store::lines_since`], with where the ingested log was read up to; none while the database
    /// holds no line of it.
    ///
    /// # Errors
    /// The database cannot be read.
    pub fn lines_to_resume(
        &self,
        source: &Source,
        since_ts: i64,
    ) -> Result<Option<(Vec<u8>, Resume)>, AnalyticsError> {
        let Source::Lines { dir, ws } = source else {
            return Ok(None);
        };
        let Some(resume) = ingest::read_cursor(&self.db, source)? else {
            return Ok(None);
        };

        Ok(Some((read::lines(&self.db, dir, ws, since_ts)?, resume)))
    }

    /// The lines that start a skill or a session, in the order they were stored.
    ///
    /// # Errors
    /// The database cannot be read.
    pub fn skill_starts(&self, dir: &str, ws: &str) -> Result<Vec<u8>, AnalyticsError> {
        read::skill_starts(&self.db, dir, ws)
    }

    /// The lines at or after `since` (epoch ms), every older `stage` and `removed` line, the last older turn and
    /// session boundaries and the oldest line, in the order they were stored.
    ///
    /// # Errors
    /// The database cannot be read.
    pub fn window(&self, dir: &str, ws: &str, since_ms: i64) -> Result<Vec<u8>, AnalyticsError> {
        read::window(&self.db, dir, ws, since_ms)
    }

    /// The highest rowid and the number of rows held for `ws`.
    ///
    /// # Errors
    /// The database cannot be read.
    pub fn stamp(&self, dir: &str, ws: &str) -> Result<(i64, i64), AnalyticsError> {
        read::stamp(&self.db, dir, ws)
    }

    /// # Errors
    /// The log cannot be read or its rows cannot be stored.
    pub fn ingest(&mut self, source: &Source, log: &Path) -> Result<u64, AnalyticsError> {
        ingest::ingest(&mut self.db, source, log)
    }

    /// # Errors
    /// Old rows cannot be dropped or the backup cannot be written.
    pub fn upkeep(&self, backup: &Path, now: SystemTime) -> Result<bool, AnalyticsError> {
        upkeep::upkeep(&self.db, backup, now)
    }

    /// # Errors
    /// The database cannot be read.
    pub fn used(&self, since: Option<i64>) -> Result<Vec<Used>, AnalyticsError> {
        summary::used(&self.db, since)
    }

    /// Each CLI command since `since` (epoch seconds), or over all of history without percentiles.
    ///
    /// # Errors
    /// The database cannot be read.
    pub fn call_stats(&self, since: Option<i64>) -> Result<Vec<CallStat>, AnalyticsError> {
        call_stats::call_stats(&self.db, since)
    }

    /// # Errors
    /// The database cannot be read.
    pub fn summary(&self) -> Result<Summary, AnalyticsError> {
        summary::summary(&self.db)
    }
}
