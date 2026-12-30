//! Usage, machine, spawns and limits views.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::num::{num, to_f64, to_i64, to_usize};
use crate::record::{LimitPoint, LimitSample, MachineSample, Record, UsageSample};
use crate::store::{self, Files, Logs};

/// The store key of the machine's series.
/// `left * right` rounded as its own step: a fused multiply-add would change the last bit of the output.
fn product(left: f64, right: f64) -> f64 {
    left * right
}

const MACHINE_KEY: &str = "@machine";
/// The store key of the spawns series.
const SPAWNS_KEY: &str = "@spawns";
/// Rows a spawns breakdown lists at most.
const SPAWN_ROWS: usize = 50;
/// The store key of the limits series.
const LIMITS_KEY: &str = "@limits";
/// Buckets in a machine, spawns or limits series: one sparkline cell each.
const SERIES_BUCKETS: usize = 60;
const FIVE_HOUR_SECS: f64 = 5.0 * 3600.0;
const WEEK_SECS: f64 = 7.0 * 86400.0;
const PRESSURE_PSI_MEMORY: f64 = 10.0;
const PRESSURE_PSI_CPU: f64 = 50.0;
const PRESSURE_PSI_IO: f64 = 50.0;
const PRESSURE_MEM_PERCENT: f64 = 90.0;

/// What one kind of spawn is counted by.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SpawnKey {
    pub program: String,
    pub word: Option<String>,
    pub caller: String,
    pub bucket: String,
}

/// The spawns one record counted.
#[derive(Debug)]
pub struct SpawnSample {
    pub at: f64,
    /// Only some of overbridge's own spawns were counted.
    pub sites: bool,
    pub lost: f64,
    pub rows: Box<[(Arc<SpawnKey>, f64)]>,
}

/// Every workspace's samples, the machine's, the spawn counts and Claude's limits.
#[derive(Debug, Clone, Default)]
pub struct Series {
    /// Each workspace's samples, keys in sorted file order.
    pub workspaces: Vec<(String, Arc<[UsageSample]>)>,
    /// The machine's samples, in file order.
    pub machine: Arc<[MachineSample]>,
    /// The machine's sample lines a view may echo, by index in `machine`, with their keys in file order.
    pub machine_raw: Arc<BTreeMap<usize, Value>>,
    /// The spawn records, in file order.
    pub spawns: Arc<[SpawnSample]>,
    /// Claude's limit samples, in file order.
    pub limits: Arc<[LimitSample]>,
}

/// Read the usage store at `dir` (`<meta>/usage-history`).
#[must_use]
pub fn read(dir: &Path) -> Series {
    read_from(&Files(dir), "", 0.0)
}

#[must_use]
pub fn read_from(logs: &dyn Logs, dir: &str, since: f64) -> Series {
    let parts: Vec<(String, Part)> = logs
        .workspaces(dir)
        .into_iter()
        .map(|key| {
            let reach = if key == MACHINE_KEY || key == SPAWNS_KEY {
                since
            } else {
                since - store::LOOKBACK_MS
            };
            let lines = logs.lines_since(dir, &key, to_i64(reach));
            let part = Part::new(&key, &lines, f64::NEG_INFINITY);
            (key, part)
        })
        .collect();
    assemble(parts.iter().map(|(key, part)| (key.as_str(), part)))
}

/// The samples of one key of the usage store.
#[derive(Debug)]
pub(crate) enum Part {
    Usage(Arc<[UsageSample]>),
    Machine(Arc<[MachineSample]>, Arc<BTreeMap<usize, Value>>),
    Spawns(Arc<[SpawnSample]>),
    Limits(Arc<[LimitSample]>),
}

impl Part {
    /// The samples in `bytes`; of the machine's lines, only the newest at or before `echo_after` and every later one is
    /// kept whole.
    pub(crate) fn new(key: &str, bytes: &[u8], echo_after: f64) -> Self {
        match key {
            MACHINE_KEY => read_machine(bytes, echo_after),
            SPAWNS_KEY => Self::Spawns(read_spawns(bytes)),
            LIMITS_KEY => Self::Limits(
                store::parse(bytes)
                    .iter()
                    .filter_map(limit_sample)
                    .collect(),
            ),
            _ => Self::Usage(
                store::parse(bytes)
                    .iter()
                    .filter_map(usage_sample)
                    .collect(),
            ),
        }
    }
}

/// The series of the parts, keys in the order given.
pub(crate) fn assemble<'a>(parts: impl IntoIterator<Item = (&'a str, &'a Part)>) -> Series {
    let mut series = Series::default();
    for (key, part) in parts {
        match part {
            Part::Machine(samples, raw) => {
                series.machine = Arc::clone(samples);
                series.machine_raw = Arc::clone(raw);
            }
            Part::Spawns(samples) => series.spawns = Arc::clone(samples),
            Part::Limits(samples) => series.limits = Arc::clone(samples),
            Part::Usage(samples) if !samples.is_empty() => {
                series
                    .workspaces
                    .push((key.to_owned(), Arc::clone(samples)));
            }
            Part::Usage(_) => {}
        }
    }
    series
}

const fn limit_sample(row: &Record) -> Option<LimitSample> {
    if let Record::LimitSample(sample) = row {
        Some(*sample)
    } else {
        None
    }
}

const fn usage_sample(row: &Record) -> Option<UsageSample> {
    if let Record::UsageSample(sample) = row {
        Some(*sample)
    } else {
        None
    }
}

fn machine_line(line: &str) -> Option<(MachineSample, Value)> {
    let value = serde_json::from_str::<Value>(line.trim_end()).ok()?;
    if value.get("kind").and_then(Value::as_str) != Some("machine-sample") {
        return None;
    }
    let sample = MachineSample::deserialize(&value).ok()?;
    Some((sample, value))
}

fn read_machine(bytes: &[u8], echo_after: f64) -> Part {
    let text = String::from_utf8_lossy(bytes);
    let mut samples: Vec<MachineSample> = Vec::new();
    let mut raw = BTreeMap::new();
    let mut newest: Option<(f64, usize, Value)> = None;
    for (sample, value) in text.lines().filter_map(machine_line) {
        let index = samples.len();
        samples.push(sample);
        if sample.at > echo_after {
            raw.insert(index, value);
            continue;
        }
        if newest
            .as_ref()
            .is_none_or(|(at, _, _)| sample.at.total_cmp(at).is_ge())
        {
            newest = Some((sample.at, index, value));
        }
    }
    raw.extend(newest.map(|(_, index, value)| (index, value)));
    Part::Machine(samples.into(), Arc::new(raw))
}

/// The spawn records, equal keys shared between them.
fn read_spawns(bytes: &[u8]) -> Arc<[SpawnSample]> {
    let mut held: BTreeSet<Arc<SpawnKey>> = BTreeSet::new();
    let mut shared = |key: SpawnKey| {
        if let Some(found) = held.get(&key) {
            return Arc::clone(found);
        }
        let key = Arc::new(key);
        held.insert(Arc::clone(&key));
        key
    };
    store::parse(bytes)
        .into_iter()
        .filter_map(|record| {
            let Record::Spawns(record) = record else {
                return None;
            };
            let rows = record
                .rows
                .into_iter()
                .map(|row| {
                    let key = SpawnKey {
                        program: row.program,
                        word: row.word,
                        caller: row.caller,
                        bucket: row.bucket,
                    };
                    (shared(key), row.count)
                })
                .collect();
            Some(SpawnSample {
                at: record.at,
                sites: record.source == "sites",
                lost: record.lost.unwrap_or(0.0),
                rows,
            })
        })
        .collect()
}

trait Timed {
    fn at(&self) -> f64;
}

impl Timed for UsageSample {
    fn at(&self) -> f64 {
        self.at
    }
}
impl Timed for MachineSample {
    fn at(&self) -> f64 {
        self.at
    }
}
impl Timed for SpawnSample {
    fn at(&self) -> f64 {
        self.at
    }
}
impl Timed for LimitSample {
    fn at(&self) -> f64 {
        self.at
    }
}

/// Rounds halves up, as JavaScript `Math.round` does.
fn js_round(elem: f64) -> f64 {
    (elem + 0.5).floor()
}

/// `count` rounded to `places` decimals.
fn round_to(count: f64, places: i32) -> f64 {
    let scale = 10_f64.powi(places);
    js_round(count * scale) / scale
}

/// A measure and the time it held, ms.
#[derive(Clone, Copy)]
struct Weighted {
    value: f64,
    weight: f64,
}

/// Average, 95th percentile and maximum of one measure.
struct Stat {
    avg: f64,
    p95: f64,
    max: f64,
}

impl Stat {
    fn to_json(&self) -> Value {
        let mut meta = Map::new();
        meta.insert("avg".to_owned(), num(self.avg));
        meta.insert("p95".to_owned(), num(self.p95));
        meta.insert("max".to_owned(), num(self.max));
        Value::Object(meta)
    }
}

/// A sample's weight is the time until the next one (or the window's end), capped so a gap is not filled in.
fn weigh<Item: Timed>(
    rows: &[&Item],
    value: impl Fn(&Item) -> Option<f64>,
    to: f64,
    max_gap_ms: f64,
) -> Vec<Weighted> {
    let mut out = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let Some(val) = value(row) else {
            continue;
        };
        let next = rows
            .get(index.saturating_add(1))
            .map_or(to, |count| count.at());
        out.push(Weighted {
            value: val,
            weight: (next - row.at()).min(max_gap_ms).max(0.0),
        });
    }
    out
}

fn sum_w(points: &[Weighted]) -> f64 {
    points.iter().fold(0.0, |item, prev| item + prev.weight)
}

/// Time-weighted stat of the points; none with no point. A single instant (every weight 0) weighs its points alike.
fn stat_of(points: &[Weighted]) -> Option<Stat> {
    if points.is_empty() {
        return None;
    }
    let total = sum_w(points);
    let (mut pts, sum): (Vec<Weighted>, f64) = if total > 0.0 {
        (
            points
                .iter()
                .copied()
                .filter(|prev| prev.weight > 0.0)
                .collect(),
            total,
        )
    } else {
        let pts: Vec<Weighted> = points
            .iter()
            .map(|prev| Weighted {
                value: prev.value,
                weight: 1.0,
            })
            .collect();
        let count = f64::from(u32::try_from(pts.len()).unwrap_or(u32::MAX));
        (pts, count)
    };
    pts.sort_by(|lhs, second| lhs.value.total_cmp(&second.value));
    let mut seen = 0.0;
    let mut p95 = pts.last().map_or(0.0, |prev| prev.value);
    for prev in &pts {
        seen += prev.weight;
        let target = sum * 0.95;
        if seen >= target - 1e-9 {
            p95 = prev.value;
            break;
        }
    }
    Some(Stat {
        avg: pts
            .iter()
            .fold(0.0, |item, prev| item + product(prev.value, prev.weight))
            / sum,
        p95,
        max: points
            .iter()
            .fold(f64::NEG_INFINITY, |meta, prev| meta.max(prev.value)),
    })
}

/// The rows in [from, to] by time (stable), as indices into `rows`; only those `keep` accepts.
fn in_window<Item: Timed>(
    rows: &[Item],
    keep: impl Fn(&Item) -> bool,
    from: f64,
    to: f64,
) -> Vec<usize> {
    let mut idx: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.at() >= from && row.at() <= to && keep(row))
        .map(|(index, _)| index)
        .collect();
    idx.sort_by(|&lhs, &second| {
        let at = |index: usize| rows.get(index).map_or(0.0, Timed::at);
        at(lhs).total_cmp(&at(second))
    });
    idx
}

fn pick<'a, Item>(rows: &'a [Item], idx: &[usize]) -> Vec<&'a Item> {
    idx.iter().filter_map(|&index| rows.get(index)).collect()
}

/// The window cut into `buckets` equal parts, each the mean of the samples in it (none where no sample lies).
fn bucket_series<Item: Timed>(
    rows: &[Item],
    value: impl Fn(&Item) -> Option<f64>,
    from: f64,
    to: f64,
    buckets: usize,
) -> Vec<Value> {
    let size = (to - from) / to_f64(buckets);
    if size.is_nan() || size <= 0.0 {
        return vec![Value::Null; buckets];
    }
    let mut sums = vec![(0.0_f64, 0.0_f64); buckets];
    for row in rows {
        let Some(val) = value(row) else {
            continue;
        };
        if row.at() < from || row.at() > to {
            continue;
        }
        let slot = to_usize(((row.at() - from) / size).floor()).min(buckets.saturating_sub(1));
        if let Some(string) = sums.get_mut(slot) {
            string.0 += val;
            string.1 += 1.0;
        }
    }
    sums.iter()
        .map(|&(item, count)| {
            if count > 0.0 {
                num(item / count)
            } else {
                Value::Null
            }
        })
        .collect()
}

fn obj(pairs: Vec<(&str, Value)>) -> Value {
    let mut meta = Map::new();
    for (kind, val) in pairs {
        meta.insert(kind.to_owned(), val);
    }
    Value::Object(meta)
}

/// Orders workspace names as `localeCompare` does: punctuation, then digits, then letters ignoring case; on a tie lower case first.
fn locale_cmp(lhs: &str, second: &str) -> Ordering {
    const PUNCT: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    let primary = |ch: char| -> (u8, u32) {
        match PUNCT.find(ch) {
            Some(index) => (0, u32::try_from(index).unwrap_or(0)),
            None if ch.is_ascii_digit() => (1, u32::from(ch)),
            None => (2, u32::from(ch.to_ascii_lowercase())),
        }
    };
    lhs.chars()
        .map(primary)
        .cmp(second.chars().map(primary))
        .then_with(|| {
            lhs.chars()
                .zip(second.chars())
                .find(|(elem, other)| elem != other)
                .map_or(Ordering::Equal, |(elem, other)| {
                    other.is_ascii_lowercase().cmp(&elem.is_ascii_lowercase())
                })
        })
}

/// A JSON row per workspace with samples in [from, to], the most memory first.
#[must_use]
pub fn usage_rows(series: &Series, from: f64, to: f64, gap_ms: f64) -> Value {
    let mut rows: Vec<(f64, &str, Value)> = Vec::new();
    for (ws, records) in &series.workspaces {
        let idx = in_window(records, |_| true, from, to);
        let rows_in = pick(records, &idx);
        let Some(last) = rows_in.last() else {
            continue;
        };
        let mem = weigh(&rows_in, |row| Some(row.rss_kb), to, gap_ms);
        let cpu = weigh(&rows_in, |row| Some(row.cpu), to, gap_ms);
        let (Some(mem_stat), Some(cpu_stat)) = (stat_of(&mem), stat_of(&cpu)) else {
            continue;
        };
        let procs_max = rows_in
            .iter()
            .fold(f64::NEG_INFINITY, |meta, row| meta.max(row.procs));
        let samples = to_f64(rows_in.len());
        let mut row = obj(vec![
            ("ws", Value::String(ws.clone())),
            ("samples", num(samples)),
            ("coveredMs", num(sum_w(&mem))),
            ("memKb", mem_stat.to_json()),
            ("cpu", cpu_stat.to_json()),
            ("procsMax", num(procs_max)),
            ("lastAt", num(last.at)),
            ("lastMemKb", num(last.rss_kb)),
            ("lastCpu", num(last.cpu)),
            ("lastProcs", num(last.procs)),
        ]);
        if let (Value::Object(fields), Some(gpu)) = (
            &mut row,
            stat_of(&weigh(&rows_in, |row| row.gpu, to, gap_ms)),
        ) {
            fields.insert("gpu".to_owned(), gpu.to_json());
            fields.extend(last.gpu.map(|gpu| ("lastGpu".to_owned(), num(gpu))));
        }
        rows.push((last.rss_kb, ws, row));
    }
    rows.sort_by(|lhs, second| {
        second
            .0
            .total_cmp(&lhs.0)
            .then_with(|| locale_cmp(lhs.1, second.1))
    });
    Value::Array(rows.into_iter().map(|row| row.2).collect())
}

/// Whether one machine sample is under pressure: a stall measure over its limit, or without PSI, memory nearly full.
fn pressured(row: &MachineSample) -> bool {
    let Some(memory) = row.psi_memory else {
        return row.mem_used_percent >= PRESSURE_MEM_PERCENT;
    };
    memory >= PRESSURE_PSI_MEMORY
        || row.psi_cpu.unwrap_or(0.0) >= PRESSURE_PSI_CPU
        || row.psi_io.unwrap_or(0.0) >= PRESSURE_PSI_IO
}

/// None before the first sample.
#[must_use]
pub fn machine_view(series: &Series, from: f64, to: f64, gap_ms: f64) -> Option<Value> {
    let idx = in_window(&series.machine, |_| true, from, to);
    let rows = pick(&series.machine, &idx);
    let last_idx = *idx.last()?;

    let mem = weigh(&rows, |row| Some(row.mem_used_percent), to, gap_ms);
    let pressure = weigh(
        &rows,
        |row| Some(if pressured(row) { 1.0 } else { 0.0 }),
        to,
        gap_ms,
    );
    let cpu = stat_of(&weigh(&rows, |row| row.cpu, to, gap_ms));
    let load1 = stat_of(&weigh(&rows, |row| row.load1, to, gap_ms));
    let swap = stat_of(&weigh(&rows, |row| Some(row.swap_used_percent), to, gap_ms))?;
    let mem_stat = stat_of(&mem)?;
    let samples = to_f64(rows.len());

    let mut stats = Map::new();
    stats.insert("samples".to_owned(), num(samples));
    stats.insert("coveredMs".to_owned(), num(sum_w(&mem)));
    stats.insert(
        "pressureMs".to_owned(),
        num(pressure
            .iter()
            .fold(0.0, |item, prev| item + product(prev.value, prev.weight))),
    );
    if let Some(string) = cpu {
        stats.insert("cpu".to_owned(), string.to_json());
    }
    if let Some(string) = load1 {
        stats.insert("load1".to_owned(), string.to_json());
    }
    let gpu = stat_of(&weigh(&rows, |row| row.gpu, to, gap_ms));
    if let Some(string) = &gpu {
        stats.insert("gpu".to_owned(), string.to_json());
    }
    stats.insert("memUsedPercent".to_owned(), mem_stat.to_json());
    stats.insert("swapUsedPercent".to_owned(), swap.to_json());
    stats.insert(
        "memAvailMinKb".to_owned(),
        num(rows
            .iter()
            .fold(f64::INFINITY, |meta, row| meta.min(row.mem_avail_kb))),
    );
    stats.insert(
        "last".to_owned(),
        series
            .machine_raw
            .get(&last_idx)
            .cloned()
            .unwrap_or(Value::Null),
    );

    let start = if from > 0.0 {
        from
    } else {
        series.machine.first().map_or(to, |row| row.at)
    };
    let cells = |value: fn(&MachineSample) -> Option<f64>| {
        Value::Array(bucket_series(
            &series.machine,
            value,
            start,
            to,
            SERIES_BUCKETS,
        ))
    };
    // a machine with no readable GPU gets no `gpu` key at all
    let gpu_cells = gpu.map(|_| ("gpu", cells(|row| row.gpu)));
    Some(obj([
        ("stats", Value::Object(stats)),
        ("from", num(start)),
        ("to", num(to)),
        ("cpu", cells(|row| row.cpu)),
        ("mem", cells(|row| Some(row.mem_used_percent))),
        ("load", cells(|row| row.load1)),
        ("stall", cells(|row| row.psi_memory)),
    ]
    .into_iter()
    .chain(gpu_cells)
    .collect()))
}

/// Spawns per minute over the window, and by program, command, caller and bucket. A bucket no record falls in is empty,
/// and the averages leave it out. None without a record in the window.
#[must_use]
pub fn spawns_view(series: &Series, from: f64, to: f64) -> Option<Value> {
    let idx = in_window(&series.spawns, |_| true, from, to);
    let rows = pick(&series.spawns, &idx);
    let first = rows.first()?;
    // a record holds a minute of spawns, so no bucket is shorter
    let start = if from > 0.0 {
        from
    } else {
        let shortest = to_f64(SERIES_BUCKETS) * 60_000.0;

        (first.at - 60_000.0).min(to - shortest)
    };
    let size = (to - start) / to_f64(SERIES_BUCKETS);
    if size.is_nan() || size <= 0.0 {
        return None;
    }
    let bucket_minutes = size / 60_000.0;
    let mut sums: Vec<Option<f64>> = vec![None; SERIES_BUCKETS];
    let mut keys: BTreeMap<&SpawnKey, f64> = BTreeMap::new();
    for row in &rows {
        let slot = to_usize(((row.at - start) / size).floor()).min(SERIES_BUCKETS - 1);
        if let Some(sum) = sums.get_mut(slot) {
            *sum = Some(sum.unwrap_or(0.0) + row.rows.iter().map(|(_, count)| count).sum::<f64>());
        }
        for (key, count) in &row.rows {
            *keys.entry(key.as_ref()).or_default() += count;
        }
    }
    let covered_minutes = bucket_minutes * to_f64(sums.iter().flatten().count());
    let rate = |count: f64, over: f64| num(round_to(count / over, 2));
    let total: f64 = sums.iter().flatten().sum();
    let latest = sums.iter().rev().flatten().next().copied().unwrap_or(0.0);
    let peak = sums.iter().flatten().copied().fold(0.0, f64::max);
    let mut top: Vec<(&SpawnKey, f64)> = keys.into_iter().collect();
    // stable, so equal counts keep their key order
    top.sort_by(|lhs, second| second.1.total_cmp(&lhs.1));
    let listed = top.into_iter().take(SPAWN_ROWS).map(|(key, count)| {
        let mut row = vec![("program", Value::String(key.program.clone()))];
        row.extend(key.word.clone().map(|word| ("word", Value::String(word))));
        row.extend([
            ("caller", Value::String(key.caller.clone())),
            ("bucket", Value::String(key.bucket.clone())),
            ("perMin", rate(count, covered_minutes)),
        ]);
        obj(row)
    });
    let cells = sums
        .iter()
        .map(|sum| sum.map_or(Value::Null, |count| rate(count, bucket_minutes)));

    Some(obj(vec![
        ("from", num(start)),
        ("to", num(to)),
        ("perMin", Value::Array(cells.collect())),
        ("now", rate(latest, bucket_minutes)),
        ("avg", rate(total, covered_minutes)),
        ("peak", rate(peak, bucket_minutes)),
        ("rows", Value::Array(listed.collect())),
        ("sitesOnly", Value::Bool(rows.iter().any(|row| row.sites))),
        ("lost", num(rows.iter().map(|row| row.lost).sum())),
    ]))
}

#[derive(Deserialize)]
struct Span {
    #[serde(rename = "startMin")]
    start_min: f64,
    #[serde(rename = "endMin")]
    end_min: f64,
}

/// Working hours as the deps file passes them.
#[derive(Deserialize)]
struct Hours {
    days: Vec<String>,
    #[serde(rename = "startMin")]
    start_min: f64,
    #[serde(rename = "endMin")]
    end_min: f64,
    breaks: Vec<Span>,
}

const WEEKDAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

fn cut(span: &Span, gap: &Span) -> Vec<Span> {
    [
        Span {
            start_min: span.start_min,
            end_min: span.end_min.min(gap.start_min),
        },
        Span {
            start_min: span.start_min.max(gap.end_min),
            end_min: span.end_min,
        },
    ]
    .into_iter()
    .filter(|string| string.end_min > string.start_min)
    .collect()
}

fn day_spans(hours: &Hours) -> Vec<Span> {
    hours.breaks.iter().fold(
        vec![Span {
            start_min: hours.start_min,
            end_min: hours.end_min,
        }],
        |spans, gap| spans.iter().flat_map(|string| cut(string, gap)).collect(),
    )
}

/// Seconds of working time between two instants, days taken in the local zone `offset_min` minutes from UTC.
fn working_seconds(hours: &Hours, from_ms: f64, to_ms: f64, offset_min: f64) -> f64 {
    if to_ms <= from_ms {
        return 0.0;
    }
    let offset = to_i64(offset_min);
    let spans = day_spans(hours);
    let total_ms: f64 =
        ob_time::local::days(offset, to_i64(from_ms.floor()), to_i64(to_ms.floor()))
            .filter(|day| {
                WEEKDAYS
                    .get(day.weekday)
                    .is_some_and(|name| hours.days.iter().any(|data| data == name))
            })
            .flat_map(|day| {
                let midnight = to_f64(day.midnight_ms);
                spans.iter().map(move |span| {
                    let start = span.start_min.mul_add(60_000.0, midnight);
                    let end = span.end_min.mul_add(60_000.0, midnight);
                    (end.min(to_ms) - start.max(from_ms)).max(0.0)
                })
            })
            .fold(0.0, |total, ms| total + ms);
    total_ms / 1000.0
}

/// (elapsed, left) seconds of a limit window, in working time when `hours` is given.
fn window_progress(
    resets_at: f64,
    window_secs: f64,
    now_secs: f64,
    hours: Option<&Hours>,
    offset_min: f64,
) -> (f64, f64) {
    let start = resets_at - window_secs;
    let at = resets_at.min(start.max(now_secs));
    hours.map_or((at - start, resets_at - at), |head| {
        (
            working_seconds(head, start * 1000.0, at * 1000.0, offset_min),
            working_seconds(head, at * 1000.0, resets_at * 1000.0, offset_min),
        )
    })
}

/// (elapsed, left) seconds of a limit window at `now_secs`.
///
/// They are in working time when `working_hours` (the deps file's object, days taken in the zone
/// `offset_min` minutes
/// from UTC) is given, else wall time.
#[must_use]
pub fn window_secs(
    resets_at: f64,
    window_secs: f64,
    now_secs: f64,
    working_hours: Option<&Value>,
    offset_min: f64,
) -> (f64, f64) {
    let hours: Option<Hours> = working_hours.and_then(|val| Hours::deserialize(val).ok());
    window_progress(resets_at, window_secs, now_secs, hours.as_ref(), offset_min)
}

/// Seconds of a limit window left at `now_secs`.
#[must_use]
pub fn left_secs(
    resets_at: f64,
    window_secs: f64,
    now_secs: f64,
    working_hours: Option<&Value>,
    offset_min: f64,
) -> f64 {
    self::window_secs(resets_at, window_secs, now_secs, working_hours, offset_min).1
}

#[derive(Clone, Copy)]
enum Which {
    FiveHour,
    Weekly,
}

impl Which {
    const fn point(self, row: &LimitSample) -> Option<LimitPoint> {
        match self {
            Self::FiveHour => row.five_hour,
            Self::Weekly => row.weekly,
        }
    }
    const fn secs(self) -> f64 {
        match self {
            Self::FiveHour => FIVE_HOUR_SECS,
            Self::Weekly => WEEK_SECS,
        }
    }
}

/// The working hours of a limits window and the local zone they are taken in.
#[derive(Clone, Copy)]
struct Zone<'a> {
    hours: Option<&'a Hours>,
    offset_min: f64,
}

/// One window of the limits samples in [from, to]; none when none carries it.
fn fold_limit(
    records: &[LimitSample],
    which: Which,
    range: (f64, f64),
    max_gap_ms: f64,
    zone: Zone<'_>,
) -> Option<Value> {
    let (from, to) = range;
    let Zone { hours, offset_min } = zone;
    let idx = in_window(records, |row| which.point(row).is_some(), from, to);
    let rows = pick(records, &idx);
    let last_row = *rows.last()?;
    let prev = which.point(last_row)?;
    let pts = weigh(
        &rows,
        |row| which.point(row).map(|elem| elem.pct),
        to,
        max_gap_ms,
    );
    let hours = match which {
        Which::Weekly => hours,
        Which::FiveHour => None,
    };
    let (elapsed, left) = window_progress(
        prev.resets_at,
        which.secs(),
        last_row.at / 1000.0,
        hours,
        offset_min,
    );
    let total = elapsed + left;

    let mut windows: Vec<u64> = rows
        .iter()
        .filter_map(|row| which.point(row))
        .map(|elem| (js_round(elem.resets_at / 60.0) + 0.0).to_bits())
        .collect();
    windows.sort_unstable();
    windows.dedup();
    let (samples, window_count) = (to_f64(rows.len()), to_f64(windows.len()));

    let mut stats = Map::new();
    stats.insert("samples".to_owned(), num(samples));
    stats.insert("coveredMs".to_owned(), num(sum_w(&pts)));
    stats.insert("pct".to_owned(), stat_of(&pts)?.to_json());
    stats.insert(
        "last".to_owned(),
        obj(vec![
            ("at", num(last_row.at)),
            ("pct", num(prev.pct)),
            ("resetsAt", num(prev.resets_at)),
        ]),
    );
    stats.insert("windows".to_owned(), num(window_count));
    stats.insert("hitsLimit".to_owned(), Value::Bool(prev.pct >= 100.0));

    // a window that closed before the end of the range says nothing about burn or time to the limit
    let open = prev.resets_at * 1000.0 > to;
    if prev.pct >= 100.0 && open {
        stats.insert("hoursToLimit".to_owned(), num(0.0));
    }
    if open && left > 0.0 && elapsed > 0.0 && elapsed * 10.0 >= total {
        let burn = prev.pct / (elapsed / 3600.0);
        stats.insert("burnPerHour".to_owned(), num(round_to(burn, 2)));
        stats.insert(
            "projectedPct".to_owned(),
            num(round_to(prev.pct + (burn * left) / 3600.0, 1)),
        );
        if burn > 0.0 && prev.pct < 100.0 {
            let hours_to = round_to((100.0 - prev.pct) / burn, 2);
            stats.insert("hoursToLimit".to_owned(), num(hours_to));
            stats.insert(
                "hitsLimit".to_owned(),
                Value::Bool(hours_to * 3600.0 < left),
            );
        }
    }
    Some(Value::Object(stats))
}

/// The five-hour window, or the weekly one, for the export.
pub(crate) fn export_limit(
    series: &Series,
    weekly: bool,
    from: f64,
    to: f64,
    gap_ms: f64,
) -> Option<Value> {
    let which = if weekly {
        Which::Weekly
    } else {
        Which::FiveHour
    };
    let zone = Zone {
        hours: None,
        offset_min: 0.0,
    };
    fold_limit(&series.limits, which, (from, to), gap_ms, zone)
}

/// The limits view, always present; `working_hours` is the deps file's object, taken in UTC.
#[must_use]
pub fn limits_view(
    series: &Series,
    from: f64,
    to: f64,
    gap_ms: f64,
    working_hours: Option<&Value>,
) -> Value {
    limits_view_at(series, (from, to), gap_ms, working_hours, 0.0)
}

/// `limits_view` with working days taken in the local zone `utc_offset_minutes` from UTC.
#[must_use]
pub fn limits_view_at(
    series: &Series,
    range: (f64, f64),
    gap_ms: f64,
    working_hours: Option<&Value>,
    utc_offset_minutes: f64,
) -> Value {
    let (from, to) = range;
    let hours: Option<Hours> = working_hours.and_then(|val| Hours::deserialize(val).ok());
    let origin = if from > 0.0 {
        from
    } else {
        series.limits.first().map_or(to, |row| row.at)
    };
    let fold = |window| {
        fold_limit(
            &series.limits,
            window,
            (from, to),
            gap_ms,
            Zone {
                hours: hours.as_ref(),
                offset_min: utc_offset_minutes,
            },
        )
    };
    let cells = |window: Which| {
        Value::Array(bucket_series(
            &series.limits,
            |row| window.point(row).map(|elem| elem.pct),
            origin,
            to,
            SERIES_BUCKETS,
        ))
    };
    let mut view = Map::new();
    view.insert("from".to_owned(), num(origin));
    view.insert("to".to_owned(), num(to));
    if let Some(string) = fold(Which::FiveHour) {
        view.insert("fiveHour".to_owned(), string);
    }
    if let Some(string) = fold(Which::Weekly) {
        view.insert("weekly".to_owned(), string);
    }
    view.insert("fiveHourSeries".to_owned(), cells(Which::FiveHour));
    view.insert("weeklySeries".to_owned(), cells(Which::Weekly));
    if let Some(window) = working_hours {
        view.insert("workingHours".to_owned(), window.clone());
    }
    Value::Object(view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    const DAY_MS: f64 = 86_400_000.0;

    fn pt(val: f64, window: f64) -> Weighted {
        Weighted {
            value: val,
            weight: window,
        }
    }

    fn limit(at: f64, pct: f64, resets_at: f64) -> LimitSample {
        LimitSample {
            at,
            five_hour: Some(LimitPoint { pct, resets_at }),
            weekly: None,
        }
    }

    fn stat(rows: &[LimitSample]) -> Option<Value> {
        let to = rows.last().map_or(0.0, |row| row.at);
        fold_limit(
            rows,
            Which::FiveHour,
            (0.0, to),
            1e9,
            Zone {
                hours: None,
                offset_min: 0.0,
            },
        )
    }

    #[test]
    fn stat_of_weights_by_time_and_takes_the_p95_by_weight() {
        let string = stat_of(&[pt(10.0, 90.0), pt(50.0, 5.0), pt(100.0, 5.0)]).unwrap();
        assert_eq!((string.avg, string.p95, string.max), (16.5, 50.0, 100.0));
    }

    #[test]
    fn stat_of_instants_weigh_alike_and_empty_is_none() {
        let string = stat_of(&[pt(10.0, 0.0), pt(30.0, 0.0)]).unwrap();
        assert_eq!((string.avg, string.p95, string.max), (20.0, 30.0, 30.0));
        assert!(stat_of(&[]).is_none());
    }

    #[rstest::rstest]
    #[case::no_record(&[], None)]
    #[case::outside_the_window(&[r#"{"kind":"spawns","at":1,"source":"kernel","rows":[]}"#], None)]
    // a one hour window has one minute buckets, and the empty ones are not averaged over
    #[case::a_rate_per_minute(
        &[
            r#"{"kind":"spawns","at":3600000,"source":"kernel","rows":[{"program":"git","word":"status","caller":"obd","bucket":"overbridge","count":6}]}"#,
            r#"{"kind":"spawns","at":7170000,"source":"sites","lost":3,"rows":[{"program":"git","word":"status","caller":"obd","bucket":"overbridge","count":2},{"program":"rg","caller":"agent","bucket":"agent","count":8}]}"#,
            r#"{"kind":"spawns","at":7190000,"source":"sites","rows":[{"program":"gh","caller":"obd","bucket":"overbridge","count":2}]}"#,
        ],
        Some(json!({
            "now": 12, "avg": 9, "peak": 12, "sitesOnly": true, "lost": 3,
            "filled": [[0, 6], [59, 12]],
            "rows": [
                {"program": "git", "word": "status", "caller": "obd", "bucket": "overbridge", "perMin": 4},
                {"program": "rg", "caller": "agent", "bucket": "agent", "perMin": 4},
                {"program": "gh", "caller": "obd", "bucket": "overbridge", "perMin": 1},
            ],
        })),
    )]
    fn spawns_are_rates_per_minute(#[case] lines: &[&str], #[case] expected: Option<Value>) {
        let part = Part::new(SPAWNS_KEY, lines.join("\n").as_bytes(), 0.0);
        let series = assemble([(SPAWNS_KEY, &part)]);

        let got = spawns_view(&series, 3_600_000.0, 7_200_000.0).map(|view| {
            let filled: Vec<Value> = view["perMin"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .filter(|(_, cell)| !cell.is_null())
                .map(|(at, cell)| json!([at, cell]))
                .collect();
            let mut shown = json!({"filled": filled});
            for key in ["now", "avg", "peak", "sitesOnly", "lost", "rows"] {
                shown[key] = view[key].clone();
            }
            shown
        });

        assert_eq!(got, expected);
        assert!(series.workspaces.is_empty());
    }

    #[test]
    fn all_of_a_short_history_is_not_read_as_a_faster_rate() {
        let line = r#"{"kind":"spawns","at":3600000,"source":"kernel","rows":[{"program":"git","caller":"obd","bucket":"overbridge","count":120}]}"#;
        let part = Part::new(SPAWNS_KEY, line.as_bytes(), 0.0);
        let series = assemble([(SPAWNS_KEY, &part)]);

        let peak = spawns_view(&series, 0.0, 3_601_000.0).map(|view| view["peak"].clone());

        assert_eq!(peak, Some(json!(120)));
    }

    #[test]
    fn bucket_series_means_per_bucket_and_clamps_the_end() {
        let rows = [
            limit(0.0, 10.0, 1.0),
            limit(5.0, 20.0, 1.0),
            limit(10.0, 40.0, 1.0),
        ];
        let got = bucket_series(
            &rows,
            |row| row.five_hour.map(|prev| prev.pct),
            0.0,
            10.0,
            2,
        );
        assert_eq!(got, vec![json!(10), json!(30)]);
        let empty = bucket_series(&rows, |row| row.five_hour.map(|prev| prev.pct), 5.0, 5.0, 2);
        assert_eq!(empty, vec![Value::Null, Value::Null]);
    }

    #[test]
    fn pressure_without_psi_is_memory_and_with_psi_any_stall() {
        let mut meta: MachineSample = serde_json::from_value(
            json!({"at":1,"memUsedPercent":90,"memAvailKb":1,"memTotalKb":2,"swapUsedPercent":0}),
        )
        .unwrap();
        assert!(pressured(&meta));
        meta.mem_used_percent = 89.0;
        assert!(!pressured(&meta));
        meta.psi_memory = Some(1.0);
        meta.psi_io = Some(50.0);
        assert!(pressured(&meta));
    }

    #[test]
    fn the_machine_view_names_a_gpu_only_when_a_sample_read_one() {
        let view = |gpu: Value| {
            let row = json!({"at":1,"memUsedPercent":1,"memAvailKb":1,"memTotalKb":2,"swapUsedPercent":0,"gpu":gpu});
            let series = Series {
                machine: vec![serde_json::from_value(row).unwrap()].into(),
                ..Series::default()
            };
            machine_view(&series, 0.0, 10.0, 10.0).unwrap()
        };

        assert_eq!(view(json!(7))["stats"]["gpu"]["max"], json!(7));
        assert_eq!(view(json!(7))["gpu"][0], json!(7));
        assert_eq!(view(Value::Null).get("gpu"), None);
        assert_eq!(view(Value::Null)["stats"].get("gpu"), None);
    }

    #[test]
    fn a_window_in_its_first_tenth_has_no_burn() {
        // 18000 s window resetting at 18000: 1000 s elapsed is under a tenth
        let got = stat(&[limit(1_000_000.0, 5.0, 18_000.0)]).unwrap();
        assert_eq!(got["hitsLimit"], json!(false));
        assert!(got.get("burnPerHour").is_none());
    }

    #[test]
    fn a_full_open_window_hits_the_limit_with_zero_hours_left() {
        let got = stat(&[limit(9_000_000.0, 100.0, 18_000.0 + 8_000.0)]).unwrap();
        assert_eq!(got["hoursToLimit"], json!(0));
        assert_eq!(got["hitsLimit"], json!(true));
    }

    #[test]
    fn burn_projects_the_percent_and_the_hours_to_the_limit() {
        // 9000 s of 18000 elapsed at 40%: 8.0 per hour, 100% at 7.5 h, 4.5 h of window left
        let got = stat(&[limit(9_000_000.0, 40.0, 18_000.0)]).unwrap();
        assert_eq!(got["burnPerHour"], json!(16));
        assert_eq!(got["projectedPct"], json!(80));
        assert_eq!(got["hoursToLimit"], json!(3.75));
        assert_eq!(got["hitsLimit"], json!(false));
        let more = stat(&[limit(9_000_000.0, 60.0, 18_000.0)]).unwrap();
        assert_eq!(more["hitsLimit"], json!(true));
    }

    #[test]
    fn a_closed_window_has_no_burn() {
        let got = stat(&[limit(9_000_000.0, 40.0, 8_000.0)]).unwrap();
        assert!(got.get("burnPerHour").is_none());
        assert_eq!(got["windows"], json!(1));
    }

    #[test]
    fn working_seconds_skip_weekends_and_breaks() {
        let hours = Hours {
            days: vec!["mon".to_owned(), "tue".to_owned()],
            start_min: 540.0,
            end_min: 1020.0,
            breaks: vec![Span {
                start_min: 720.0,
                end_min: 780.0,
            }],
        };
        // 1970-01-05 was a Monday: 09:00-12:00 and 13:00-17:00 is 7 h, so Monday and Tuesday are 14 h
        let mon = 4.0 * DAY_MS;
        let secs =
            |from: f64, to: f64, off: f64| working_seconds(&hours, from, to, off).to_string();
        let two_days = 2.0 * DAY_MS;
        assert_eq!(secs(mon, mon + two_days, 0.0), "50400");
        let three_days = 3.0 * DAY_MS;
        assert_eq!(secs(mon - three_days, mon, 0.0), "0");
        // one hour east of UTC, the 09:00 local start is 08:00 UTC: 09:00 UTC is one hour in
        let nine_hours = 9.0 * 3_600_000.0;
        assert_eq!(secs(mon, mon + nine_hours, 60.0), "3600");
    }

    #[test]
    fn names_sort_by_locale_not_by_byte() {
        let mut names = ["beta", "Alpha", "alpha", "a-1", "a1", "Zed"];
        names.sort_by(|lhs, second| locale_cmp(lhs, second));
        assert_eq!(names, ["a-1", "a1", "alpha", "Alpha", "beta", "Zed"]);
    }
}
