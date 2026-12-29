use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::Connection;

use crate::{AnalyticsError, schema};

const DAY: Duration = Duration::from_hours(24);
const RAW_KEPT: Duration = Duration::from_hours(720);
const LINES_KEPT_BYTES: i64 = 16 * 1024 * 1024;

fn prune(db: &Connection, now: SystemTime) -> Result<(), AnalyticsError> {
    let since = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let cutoff = i64::try_from(since.saturating_sub(RAW_KEPT).as_secs()).unwrap_or(i64::MAX);
    for sql in [
        "DELETE FROM job WHERE ts < ?1",
        "DELETE FROM call WHERE ts < ?1",
        "DELETE FROM click WHERE ts < ?1",
    ] {
        db.execute(sql, [cutoff])?;
    }
    db.execute(
        "DELETE FROM record WHERE rowid IN (
            SELECT id FROM (
                SELECT rowid AS id, sum(octet_length(line)) OVER (PARTITION BY dir, ws ORDER BY ts DESC, rowid DESC) AS bytes
                FROM record
            ) WHERE bytes > ?1
        )",
        [LINES_KEPT_BYTES],
    )?;
    Ok(())
}

fn back_up(db: &Connection, to: &Path) -> Result<(), AnalyticsError> {
    let scratch = to.with_extension("tmp");
    match fs::remove_file(&scratch) {
        Err(err) if err.kind() != ErrorKind::NotFound => return Err(err.into()),
        _ => {}
    }
    schema::create_private(&scratch)?;
    let taken = copy_out(db, &scratch, to);
    if taken.is_err() {
        fs::remove_file(&scratch)?;
    }
    taken
}

fn copy_out(db: &Connection, scratch: &Path, to: &Path) -> Result<(), AnalyticsError> {
    db.execute("VACUUM INTO ?1", [scratch.to_string_lossy()])?;
    ob_fs::move_path(scratch, to).map_err(std::io::Error::from)?;
    Ok(())
}

fn due(backup: &Path, now: SystemTime) -> bool {
    fs::metadata(backup)
        .and_then(|meta| meta.modified())
        .map_or(true, |taken| {
            now.duration_since(taken).is_ok_and(|age| age >= DAY)
        })
}

pub(crate) fn upkeep(
    db: &Connection,
    backup: &Path,
    now: SystemTime,
) -> Result<bool, AnalyticsError> {
    if !due(backup, now) {
        return Ok(false);
    }
    prune(db, now)?;
    back_up(db, backup)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn history_lines_are_dropped_by_size_per_file_and_not_by_age() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE job (ts INTEGER); CREATE TABLE call (ts INTEGER); CREATE TABLE click (ts INTEGER);
             CREATE TABLE record (ts INTEGER, dir TEXT, ws TEXT, line TEXT);
             INSERT INTO record VALUES (1, 'history', 'small', 'old');
             INSERT INTO record VALUES (2, 'history', 'big', 'oldest');
             INSERT INTO record VALUES (3, 'history', 'big', printf('%.*c', 16777216, 'x'));",
        )
        .unwrap();

        prune(&db, UNIX_EPOCH + DAY * 100).unwrap();

        let kept: String = db
            .query_row("SELECT group_concat(ts) FROM record", [], |row| row.get(0))
            .unwrap();
        assert_eq!(kept, "1,3");
    }
}
