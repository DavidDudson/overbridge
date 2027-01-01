use rusqlite::Connection;

use crate::AnalyticsError;

/// One CLI command's runs and times.
#[derive(Debug, Clone, PartialEq)]
pub struct CallStat {
    pub name: String,
    pub count: i64,
    pub errors: i64,
    pub ms: f64,
    pub max_ms: f64,
    /// Percentiles come from raw rows, so there are none over all of history.
    pub p50_ms: Option<f64>,
    pub p95_ms: Option<f64>,
}

const EVER: &str = "
SELECT name, sum(count), sum(errors), total(ms), max(max_ms) FROM daily WHERE kind = 'call' GROUP BY name";

/// Rows without a time count as runs and stay out of the percentiles.
const SINCE: &str = "
WITH ranked AS (
    SELECT cmd, ms, coalesce(outcome, 'ok') != 'ok' AS failed,
        row_number() OVER (PARTITION BY cmd ORDER BY ms NULLS LAST) AS place,
        count(ms) OVER (PARTITION BY cmd) AS timed
    FROM call WHERE ts >= ?1
)
SELECT cmd, count(*), sum(failed), total(ms), coalesce(max(ms), 0),
    max(CASE WHEN place = (timed * 50 + 99) / 100 THEN ms END),
    max(CASE WHEN place = (timed * 95 + 99) / 100 THEN ms END)
FROM ranked GROUP BY cmd";

/// Each command since `since` (epoch seconds, inside the days raw rows are kept), or ever.
pub(crate) fn call_stats(
    db: &Connection,
    since: Option<i64>,
) -> Result<Vec<CallStat>, AnalyticsError> {
    let mut statement = db.prepare(since.map_or(EVER, |_| SINCE))?;
    let rows = statement.query_map(rusqlite::params_from_iter(since), |row| {
        Ok(CallStat {
            name: row.get(0)?,
            count: row.get(1)?,
            errors: row.get(2)?,
            ms: row.get(3)?,
            max_ms: row.get(4)?,
            p50_ms: since.map_or(Ok(None), |_| row.get(5))?,
            p95_ms: since.map_or(Ok(None), |_| row.get(6))?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
