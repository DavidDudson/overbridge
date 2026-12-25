use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

use rusqlite::Connection;

use crate::AnalyticsError;

const MIGRATIONS: [&str; 1] = ["
CREATE TABLE cursor (
    source TEXT PRIMARY KEY,
    offset INTEGER NOT NULL,
    len INTEGER NOT NULL,
    hash BLOB NOT NULL
) STRICT;
CREATE TABLE job (
    ts INTEGER NOT NULL,
    at_ms INTEGER NOT NULL,
    job TEXT NOT NULL,
    ms REAL,
    outcome TEXT NOT NULL,
    exit INTEGER,
    cpu_ms REAL,
    children INTEGER,
    gh INTEGER
) STRICT;
CREATE INDEX job_ts ON job (ts);
CREATE TABLE call (
    ts INTEGER NOT NULL,
    at_ms INTEGER NOT NULL,
    ws TEXT,
    cmd TEXT NOT NULL,
    flags TEXT NOT NULL,
    argc INTEGER NOT NULL,
    ms REAL,
    surface TEXT NOT NULL,
    caller TEXT NOT NULL,
    route TEXT,
    outcome TEXT,
    exit INTEGER
) STRICT;
CREATE INDEX call_ts ON call (ts);
"];

pub(crate) fn create_private(path: &Path) -> std::io::Result<()> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
        .map(drop)
}

pub(crate) fn migrate(db: &mut Connection) -> Result<(), AnalyticsError> {
    let found: i64 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let done = usize::try_from(found)
        .ok()
        .filter(|done| *done <= MIGRATIONS.len());
    let Some(done) = done else {
        return Err(AnalyticsError::Newer {
            found,
            known: i64::try_from(MIGRATIONS.len()).unwrap_or(i64::MAX),
        });
    };
    for (version, step) in (1_i64..).zip(MIGRATIONS).skip(done) {
        let tx = db.transaction()?;
        tx.execute_batch(step)?;
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
    }
    Ok(())
}
