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
macro_rules! last_before {
    ($events:literal) => {
        concat!(
            "UNION ALL SELECT id FROM (SELECT id FROM tail WHERE event IN (",
            $events,
            ") ORDER BY ts DESC, id DESC LIMIT 1) "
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

/// Each arm walks the `(dir, ws, ts)` index, the stages and removals their own. Activity ends in the turn and
/// session boundaries, so `tail` searches only the newest older rows, once for all three.
pub(crate) fn window(
    db: &Connection,
    dir: &str,
    ws: &str,
    since_ms: i64,
) -> Result<Vec<u8>, AnalyticsError> {
    joined(
        db,
        concat!(
            "WITH tail AS MATERIALIZED (
                SELECT rowid AS id, ts,
                    CASE WHEN kind = 'claude' AND json_valid(line)
                        THEN json_extract(line, '$.event') END AS event
                FROM record WHERE dir = ?1 AND ws = ?2 AND ts < CAST(?3 / 1000 AS INTEGER)
                ORDER BY ts DESC, rowid DESC LIMIT 1000
            )
            SELECT line FROM record WHERE rowid IN (
            SELECT rowid FROM record WHERE dir = ?1 AND ws = ?2 AND ts >= CAST(?3 / 1000 AS INTEGER)
            UNION ALL
            SELECT rowid FROM record
                WHERE dir = ?1 AND ws = ?2 AND ts < CAST(?3 / 1000 AS INTEGER) AND kind IN ('stage', 'removed')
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
