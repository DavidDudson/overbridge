use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

use rusqlite::Connection;

use crate::AnalyticsError;

const MIGRATIONS: [&str; 6] = [
"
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
",
"
CREATE TABLE hourly (
    hour INTEGER NOT NULL,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    count INTEGER NOT NULL,
    errors INTEGER NOT NULL,
    ms REAL NOT NULL,
    max_ms REAL NOT NULL,
    PRIMARY KEY (hour, kind, name)
) STRICT;
INSERT INTO hourly
SELECT ts - ts % 3600, 'job', job, count(*), sum(outcome != 'ok'), total(ms), coalesce(max(ms), 0) FROM job GROUP BY 1, job;
INSERT INTO hourly
SELECT ts - ts % 3600, 'call', cmd, count(*), sum(coalesce(outcome, 'ok') != 'ok'), total(ms), coalesce(max(ms), 0) FROM call GROUP BY 1, cmd;
CREATE TABLE daily (
    day INTEGER NOT NULL,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    count INTEGER NOT NULL,
    errors INTEGER NOT NULL,
    ms REAL NOT NULL,
    max_ms REAL NOT NULL,
    PRIMARY KEY (day, kind, name)
) STRICT;
INSERT INTO daily
SELECT ts - ts % 86400, 'job', job, count(*), sum(outcome != 'ok'), total(ms), coalesce(max(ms), 0) FROM job GROUP BY 1, job;
INSERT INTO daily
SELECT ts - ts % 86400, 'call', cmd, count(*), sum(coalesce(outcome, 'ok') != 'ok'), total(ms), coalesce(max(ms), 0) FROM call GROUP BY 1, cmd;
CREATE TRIGGER job_hourly AFTER INSERT ON job BEGIN
    INSERT INTO hourly (hour, kind, name, count, errors, ms, max_ms)
    VALUES (new.ts - new.ts % 3600, 'job', new.job, 1, new.outcome != 'ok', coalesce(new.ms, 0), coalesce(new.ms, 0))
    ON CONFLICT (hour, kind, name) DO UPDATE SET count = count + 1, errors = errors + excluded.errors, ms = ms + excluded.ms, max_ms = max(max_ms, excluded.max_ms);
END;
CREATE TRIGGER job_daily AFTER INSERT ON job BEGIN
    INSERT INTO daily (day, kind, name, count, errors, ms, max_ms)
    VALUES (new.ts - new.ts % 86400, 'job', new.job, 1, new.outcome != 'ok', coalesce(new.ms, 0), coalesce(new.ms, 0))
    ON CONFLICT (day, kind, name) DO UPDATE SET count = count + 1, errors = errors + excluded.errors, ms = ms + excluded.ms, max_ms = max(max_ms, excluded.max_ms);
END;
CREATE TRIGGER call_hourly AFTER INSERT ON call BEGIN
    INSERT INTO hourly (hour, kind, name, count, errors, ms, max_ms)
    VALUES (new.ts - new.ts % 3600, 'call', new.cmd, 1, coalesce(new.outcome, 'ok') != 'ok', coalesce(new.ms, 0), coalesce(new.ms, 0))
    ON CONFLICT (hour, kind, name) DO UPDATE SET count = count + 1, errors = errors + excluded.errors, ms = ms + excluded.ms, max_ms = max(max_ms, excluded.max_ms);
END;
CREATE TRIGGER call_daily AFTER INSERT ON call BEGIN
    INSERT INTO daily (day, kind, name, count, errors, ms, max_ms)
    VALUES (new.ts - new.ts % 86400, 'call', new.cmd, 1, coalesce(new.outcome, 'ok') != 'ok', coalesce(new.ms, 0), coalesce(new.ms, 0))
    ON CONFLICT (day, kind, name) DO UPDATE SET count = count + 1, errors = errors + excluded.errors, ms = ms + excluded.ms, max_ms = max(max_ms, excluded.max_ms);
END;
",
"
CREATE TABLE record (
    ts INTEGER NOT NULL,
    dir TEXT NOT NULL,
    ws TEXT NOT NULL,
    kind TEXT NOT NULL,
    line TEXT NOT NULL
) STRICT;
CREATE INDEX record_source ON record (dir, ws, ts);
CREATE INDEX record_ts ON record (ts);
CREATE TRIGGER record_hourly AFTER INSERT ON record BEGIN
    INSERT INTO hourly (hour, kind, name, count, errors, ms, max_ms)
    VALUES (new.ts - new.ts % 3600, 'record', new.kind, 1, 0, 0, 0)
    ON CONFLICT (hour, kind, name) DO UPDATE SET count = count + 1;
END;
CREATE TRIGGER record_daily AFTER INSERT ON record BEGIN
    INSERT INTO daily (day, kind, name, count, errors, ms, max_ms)
    VALUES (new.ts - new.ts % 86400, 'record', new.kind, 1, 0, 0, 0)
    ON CONFLICT (day, kind, name) DO UPDATE SET count = count + 1;
END;
",
    "DROP INDEX record_ts;",
    "
CREATE TABLE click (
    ts INTEGER NOT NULL,
    at_ms INTEGER NOT NULL,
    id TEXT NOT NULL,
    screen TEXT NOT NULL,
    input TEXT NOT NULL
) STRICT;
CREATE INDEX click_ts ON click (ts);
CREATE TABLE click_daily (
    day INTEGER NOT NULL,
    id TEXT NOT NULL,
    screen TEXT NOT NULL,
    input TEXT NOT NULL,
    count INTEGER NOT NULL,
    PRIMARY KEY (day, id, screen, input)
) STRICT;
CREATE TRIGGER click_daily_rollup AFTER INSERT ON click BEGIN
    INSERT INTO click_daily (day, id, screen, input, count)
    VALUES (new.ts - new.ts % 86400, new.id, new.screen, new.input, 1)
    ON CONFLICT (day, id, screen, input) DO UPDATE SET count = count + 1;
END;
",
    "
ALTER TABLE click_daily ADD COLUMN last_ms INTEGER NOT NULL DEFAULT 0;
UPDATE click_daily SET last_ms = coalesce(
    (SELECT max(at_ms) FROM click
     WHERE click.id = click_daily.id AND click.screen = click_daily.screen AND click.input = click_daily.input
       AND click.ts - click.ts % 86400 = click_daily.day),
    day * 1000
);
DROP TRIGGER click_daily_rollup;
CREATE TRIGGER click_daily_rollup AFTER INSERT ON click BEGIN
    INSERT INTO click_daily (day, id, screen, input, count, last_ms)
    VALUES (new.ts - new.ts % 86400, new.id, new.screen, new.input, 1, new.at_ms)
    ON CONFLICT (day, id, screen, input)
    DO UPDATE SET count = count + 1, last_ms = max(last_ms, excluded.last_ms);
END;
",
];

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

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn rows_stored_before_the_rollups_existed_are_rolled_up() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(MIGRATIONS[0]).unwrap();
        db.pragma_update(None, "user_version", 1).unwrap();
        db.execute_batch(
            "INSERT INTO job (ts, at_ms, job, ms, outcome) VALUES (3601, 0, 'a', 2, 'ok'), (3602, 0, 'a', 9, 'error')",
        )
        .unwrap();

        migrate(&mut db).unwrap();

        let rolled: (i64, i64, i64, f64, f64) = db
            .query_row(
                "SELECT hour, count, errors, ms, max_ms FROM hourly",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(rolled, (3600, 2, 1, 11.0, 9.0));
    }

    #[test]
    fn an_older_database_drops_the_index_every_ingest_rewrote_and_keeps_its_rows() {
        let mut db = Connection::open_in_memory().unwrap();
        for step in &MIGRATIONS[..3] {
            db.execute_batch(step).unwrap();
        }
        db.pragma_update(None, "user_version", 3).unwrap();
        db.execute_batch(
            "INSERT INTO record (ts, dir, ws, kind, line) VALUES (1, 'history', 'a', 'hook', '{}')",
        )
        .unwrap();

        migrate(&mut db).unwrap();

        let kept: (String, i64) = db
            .query_row(
                "SELECT (SELECT group_concat(name) FROM sqlite_schema WHERE type = 'index' AND tbl_name = 'record'),
                    (SELECT count(*) FROM record)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(kept, ("record_source".to_owned(), 1));
    }
}
