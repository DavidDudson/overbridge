use rusqlite::{Connection, Params};

use crate::AnalyticsError;

pub(crate) fn workspaces(db: &Connection, dir: &str) -> Result<Vec<String>, AnalyticsError> {
    let found = db
        .prepare("SELECT DISTINCT ws FROM record WHERE dir = ?1 ORDER BY ws")?
        .query_map([dir], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(found)
}

pub(crate) fn stamp(db: &Connection, dir: &str, ws: &str) -> Result<(i64, i64), AnalyticsError> {
    let found = db.query_row(
        "SELECT coalesce(max(rowid), 0), count(*) FROM record WHERE dir = ?1 AND ws = ?2",
        [dir, ws],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(found)
}

fn joined(db: &Connection, sql: &str, params: impl Params) -> Result<Vec<u8>, AnalyticsError> {
    let mut statement = db.prepare(sql)?;
    let mut rows = statement.query(params)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.extend_from_slice(row.get_ref(0)?.as_str().unwrap_or_default().as_bytes());
        out.push(b'\n');
    }
    Ok(out)
}

pub(crate) fn lines(
    db: &Connection,
    dir: &str,
    ws: &str,
    since_ts: i64,
) -> Result<Vec<u8>, AnalyticsError> {
    // `+rowid` keeps the planner on the (dir, ws, ts) index instead of scanning in rowid order
    joined(
        db,
        "SELECT line FROM record WHERE dir = ?1 AND ws = ?2 AND ts >= ?3 ORDER BY +rowid",
        rusqlite::params![dir, ws, since_ts],
    )
}

/// The last row before the window whose event is one of `events`: a turn's gap is measured from it.
/// Activity ends in these rows, so only the newest are searched and a log without one costs no scan.
macro_rules! last_before {
    ($events:literal) => {
        concat!(
            "UNION ALL SELECT rowid FROM (
                SELECT rowid FROM (
                    SELECT rowid, ts, kind, line FROM record
                    WHERE dir = ?1 AND ws = ?2 AND ts < CAST(?3 / 1000 AS INTEGER)
                    ORDER BY ts DESC, rowid DESC LIMIT 1000
                )
                WHERE kind = 'claude'
                    AND CASE WHEN json_valid(line) THEN json_extract(line, '$.event') END IN (",
            $events,
            ") ORDER BY ts DESC, rowid DESC LIMIT 1
            ) "
        )
    };
}

/// The rows that start a skill or end one, whatever their age.
pub(crate) fn skill_starts(
    db: &Connection,
    dir: &str,
    ws: &str,
) -> Result<Vec<u8>, AnalyticsError> {
    joined(
        db,
        "SELECT line FROM record WHERE dir = ?1 AND ws = ?2 AND kind = 'claude'
            AND CASE WHEN json_valid(line) THEN
                json_extract(line, '$.tool') = 'Skill' OR json_extract(line, '$.event') = 'SessionStart'
            END
        ORDER BY rowid",
        [dir, ws],
    )
}

/// Each arm walks the `(dir, ws, ts)` index.
pub(crate) fn window(
    db: &Connection,
    dir: &str,
    ws: &str,
    since_ms: i64,
) -> Result<Vec<u8>, AnalyticsError> {
    joined(
        db,
        concat!(
            "SELECT line FROM record WHERE rowid IN (
            SELECT rowid FROM record WHERE dir = ?1 AND ws = ?2 AND ts >= CAST(?3 / 1000 AS INTEGER)
            UNION ALL
            SELECT rowid FROM record
                WHERE dir = ?1 AND ws = ?2 AND ts < CAST(?3 / 1000 AS INTEGER) AND kind = 'stage'
            UNION ALL
            SELECT rowid FROM (
                SELECT rowid FROM record WHERE dir = ?1 AND ws = ?2 ORDER BY ts LIMIT 1
            ) ",
            last_before!("'Stop'"),
            last_before!("'UserPromptSubmit'"),
            last_before!("'SessionStart', 'SessionEnd'"),
            ") ORDER BY rowid"
        ),
        rusqlite::params![dir, ws, since_ms],
    )
}
