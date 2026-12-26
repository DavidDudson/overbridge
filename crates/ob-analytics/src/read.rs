use rusqlite::Connection;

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

pub(crate) fn lines(db: &Connection, dir: &str, ws: &str) -> Result<Vec<u8>, AnalyticsError> {
    let mut statement =
        db.prepare("SELECT line FROM record WHERE dir = ?1 AND ws = ?2 ORDER BY rowid")?;
    let mut rows = statement.query([dir, ws])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.extend_from_slice(row.get_ref(0)?.as_str().unwrap_or_default().as_bytes());
        out.push(b'\n');
    }
    Ok(out)
}
