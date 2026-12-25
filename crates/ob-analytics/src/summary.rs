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

fn totals(db: &Connection, sql: &str) -> Result<Vec<Total>, AnalyticsError> {
    let mut statement = db.prepare(sql)?;
    let rows = statement.query_map([], |row| {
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
        jobs: totals(
            db,
            "SELECT job, count(*), sum(outcome != 'ok'), total(ms) FROM job GROUP BY job ORDER BY job",
        )?,
        calls: totals(
            db,
            "SELECT cmd, count(*), sum(coalesce(outcome, 'ok') != 'ok'), total(ms) FROM call GROUP BY cmd ORDER BY cmd",
        )?,
    })
}
