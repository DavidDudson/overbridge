use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::Connection;

use crate::{AnalyticsError, schema};

const DAY: Duration = Duration::from_hours(24);
const RAW_KEPT: Duration = Duration::from_hours(720);

fn prune(db: &Connection, now: SystemTime) -> Result<(), AnalyticsError> {
    let since = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let cutoff = i64::try_from(since.saturating_sub(RAW_KEPT).as_secs()).unwrap_or(i64::MAX);
    for sql in [
        "DELETE FROM job WHERE ts < ?1",
        "DELETE FROM call WHERE ts < ?1",
    ] {
        db.execute(sql, [cutoff])?;
    }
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
    fs::remove_file(&scratch)?;
    taken
}

fn copy_out(db: &Connection, scratch: &Path, to: &Path) -> Result<(), AnalyticsError> {
    db.execute("VACUUM INTO ?1", [scratch.to_string_lossy()])?;
    let copy = fs::read(scratch)?;
    ob_fs::write_atomic_mode(to, &copy, 0o600).map_err(std::io::Error::other)?;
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
