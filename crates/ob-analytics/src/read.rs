use rusqlite::Connection;

use crate::AnalyticsError;

pub(crate) fn workspaces(db: &Connection, dir: &str) -> Result<Vec<String>, AnalyticsError> {
    let found = db
        .prepare("SELECT DISTINCT ws FROM record WHERE dir = ?1 ORDER BY ws")?
        .query_map([dir], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(found)
}

pub(crate) fn lines(
    db: &Connection,
    dir: &str,
    ws: &str,
    since_ts: i64,
) -> Result<Vec<u8>, AnalyticsError> {
    // `+rowid` keeps the planner on the (dir, ws, ts) index instead of scanning in rowid order
    let mut statement = db.prepare(
        "SELECT line FROM record WHERE dir = ?1 AND ws = ?2 AND ts >= ?3 ORDER BY +rowid",
    )?;
    let mut rows = statement.query(rusqlite::params![dir, ws, since_ts])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.extend_from_slice(row.get_ref(0)?.as_str().unwrap_or_default().as_bytes());
        out.push(b'\n');
    }
    Ok(out)
}
