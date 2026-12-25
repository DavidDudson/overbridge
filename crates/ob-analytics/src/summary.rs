use rusqlite::Connection;
use serde::Serialize;

use crate::AnalyticsError;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Total {
    pub name: String,
    pub count: i64,
    pub errors: i64,
    pub ms: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    pub jobs: Vec<Total>,
    pub calls: Vec<Total>,
}

fn totals(db: &Connection, kind: &str) -> Result<Vec<Total>, AnalyticsError> {
    let mut statement = db.prepare(
        "SELECT name, sum(count), sum(errors), total(ms) FROM daily WHERE kind = ?1 GROUP BY name ORDER BY name",
    )?;
    let rows = statement.query_map([kind], |row| {
        Ok(Total {
            name: row.get(0)?,
            count: row.get(1)?,
            errors: row.get(2)?,
            ms: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn summary(db: &Connection) -> Result<Summary, AnalyticsError> {
    Ok(Summary {
        jobs: totals(db, "job")?,
        calls: totals(db, "call")?,
    })
}
