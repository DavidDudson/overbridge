use rusqlite::{Connection, Params};

use crate::AnalyticsError;

pub(crate) fn workspaces(db: &Connection, dir: &str) -> Result<Vec<String>, AnalyticsError> {
    let found = db
        .prepare("SELECT DISTINCT ws FROM record WHERE dir = ?1 ORDER BY ws")?
        .query_map([dir], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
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

pub(crate) fn lines(db: &Connection, dir: &str, ws: &str) -> Result<Vec<u8>, AnalyticsError> {
    joined(
        db,
        "SELECT line FROM record WHERE dir = ?1 AND ws = ?2 ORDER BY rowid",
        [dir, ws],
    )
}

/// Each arm walks the `(dir, ws, ts)` index; only the last two look before the window.
pub(crate) fn lines_since(
    db: &Connection,
    dir: &str,
    ws: &str,
    since: f64,
) -> Result<Vec<u8>, AnalyticsError> {
    joined(
        db,
        "SELECT line FROM record WHERE rowid IN (
            SELECT rowid FROM record WHERE dir = ?1 AND ws = ?2 AND ts >= CAST(?3 / 1000 AS INTEGER)
            UNION ALL
            SELECT rowid FROM record
                WHERE dir = ?1 AND ws = ?2 AND ts < CAST(?3 / 1000 AS INTEGER) AND kind = 'stage'
            UNION ALL
            SELECT rowid FROM (
                SELECT rowid FROM record WHERE dir = ?1 AND ws = ?2 ORDER BY ts LIMIT 1
            )
        ) ORDER BY rowid",
        rusqlite::params![dir, ws, since],
    )
}
