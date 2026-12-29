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

/// How often one control was run on one screen by one kind of input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Clicked {
    pub id: String,
    pub screen: String,
    pub input: String,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    pub jobs: Vec<Total>,
    pub calls: Vec<Total>,
    pub clicks: Vec<Clicked>,
}

fn clicks(db: &Connection) -> Result<Vec<Clicked>, AnalyticsError> {
    let mut statement = db.prepare(
        "SELECT id, screen, input, sum(count) FROM click_daily GROUP BY id, screen, input ORDER BY id, screen, input",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(Clicked {
            id: row.get(0)?,
            screen: row.get(1)?,
            input: row.get(2)?,
            count: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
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
        clicks: clicks(db)?,
    })
}
