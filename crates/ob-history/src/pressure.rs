//! Check queue pressure.

use serde_json::{Map, Value};

use crate::num::{last_index, num, to_f64, to_i64};
use crate::ordered::Ordered;
use crate::record::{Record, WsRecords};

/// Wait causes, in the order they are written.
const CAUSES: [&str; 9] = [
    "queue",
    "headOfLine",
    "parallel",
    "heavy",
    "load",
    "cpu",
    "memory",
    "overhead",
    "detached",
];

/// Ms waited per cause, in `CAUSES` order.
type Waits = [f64; 9];

/// One run's intervals, in epoch ms.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Span<'a> {
    pub start: f64,
    pub run_start: f64,
    pub end: f64,
    pub waits: Option<&'a Ordered<f64>>,
    /// The queue-order wait by what held the head ticket.
    pub head: Option<&'a Ordered<f64>>,
}

/// Every known cause, summed in order.
fn total_wait(weight: &Ordered<f64>) -> f64 {
    CAUSES
        .iter()
        .fold(0.0, |sum, ch| sum + weight.get(ch).copied().unwrap_or(0.0))
}

/// Adds `weight` into `acc`; a cause whose sum is not above zero is dropped.
fn add_waits(acc: &mut Waits, weight: Option<&Ordered<f64>>) {
    for (slot, cause) in acc.iter_mut().zip(CAUSES) {
        let ms = *slot
            + weight
                .and_then(|weight| weight.get(cause).copied())
                .unwrap_or(0.0);
        *slot = if ms > 0.0 { ms } else { 0.0 };
    }
}

fn waits_json(weight: &Waits) -> Value {
    let mut meta = Map::new();
    for (ms, cause) in weight.iter().zip(CAUSES) {
        if *ms > 0.0 {
            meta.insert(cause.to_owned(), num(*ms));
        }
    }
    Value::Object(meta)
}

/// Whether `other` ran at some point during the wait of `run` (from its queueing to its start).
fn overlaps_wait(other: &Span<'_>, run: &Span<'_>) -> bool {
    run.start < other.end && other.start < run.run_start
}

/// Queue depth and, with a cap, the cap/gate split of one run that waited.
pub(crate) fn wait_facts(
    spans: &[Span<'_>],
    me: usize,
    run: &Span<'_>,
    max_parallel: Option<f64>,
) -> (f64, f64, Option<f64>) {
    let waited = run.run_start - run.start;
    // Only runs that overlap the wait can matter to the depth or the running count.
    let near: Vec<&Span<'_>> = spans
        .iter()
        .enumerate()
        .filter(|(idx, opts)| *idx != me && overlaps_wait(opts, run))
        .map(|(_, opts)| opts)
        .collect();
    let depth = near
        .iter()
        .filter(|opts| (opts.start..opts.end).contains(&run.start))
        .fold(0.0, |count, _| count + 1.0);
    let Some(cap) = max_parallel else {
        return (depth, waited, None);
    };
    let mut points = vec![run.start, run.run_start];
    for opts in &near {
        for item in [opts.run_start, opts.end] {
            if item > run.start && item < run.run_start {
                points.push(item);
            }
        }
    }
    points.sort_by(f64::total_cmp);
    points.dedup();
    let mut cap_ms = 0.0;
    for weight in points.windows(2) {
        if let [first, second] = weight {
            let running = near
                .iter()
                .filter(|opts| opts.run_start <= *first && *first < opts.end)
                .fold(0.0, |count, _| count + 1.0);
            if running >= cap {
                cap_ms += second - first;
            }
        }
    }
    (depth, waited, Some(cap_ms))
}

/// One hour of the day's check traffic, or the total.
#[derive(Default)]
struct Tally {
    runs: f64,
    waited: f64,
    queued_ms: f64,
    max_queued_ms: f64,
    depth_sum: f64,
    max_depth: f64,
    cap_ms: f64,
    gate_ms: f64,
    waits: Waits,
    head_waits: Waits,
    unattributed_ms: f64,
    untracked_ms: f64,
}

/// The local hour of day of `ms` in the zone `offset_minutes` east of UTC.
fn hour_of(ms: f64, offset_minutes: f64) -> i64 {
    let local = to_i64(offset_minutes.mul_add(60_000.0, ms).floor());
    local.div_euclid(3_600_000).rem_euclid(24)
}

/// Pressure over every workspace's run spans; `hour_offset_minutes` shifts UTC to the local hour.
#[must_use]
pub(crate) fn compute(
    within: &[WsRecords<'_>],
    max_parallel: Option<f64>,
    hour_offset_minutes: f64,
) -> Value {
    let spans: Vec<Span<'_>> = within
        .iter()
        .flat_map(|weight| weight.records.iter())
        .filter_map(|row| {
            let Record::Check(ch) = row else {
                return None;
            };
            let run_start = ch.at - ch.run_ms;
            Some(Span {
                start: run_start - ch.queued_ms,
                run_start,
                end: ch.at,
                waits: ch.waits_ms.as_ref(),
                head: ch.head_ms.as_deref(),
            })
        })
        .collect();
    of_spans(&spans, max_parallel, hour_offset_minutes)
}

/// [`compute`] over runs already read, in workspace order.
#[must_use]
pub(crate) fn of_spans(
    spans: &[Span<'_>],
    max_parallel: Option<f64>,
    hour_offset_minutes: f64,
) -> Value {
    let mut hours: Vec<(i64, Tally)> = Vec::new();
    let mut total = Tally::default();
    for (idx, run) in spans.iter().enumerate() {
        let hour = hour_of(run.start, hour_offset_minutes);
        let slot = hours
            .iter()
            .position(|(head, _)| *head == hour)
            .unwrap_or_else(|| {
                hours.push((hour, Tally::default()));
                last_index(&hours)
            });
        let Some((_, head)) = hours.get_mut(slot) else {
            continue;
        };
        head.runs += 1.0;
        total.runs += 1.0;
        if run.run_start > run.start {
            let (depth, waited, cap) = wait_facts(spans, idx, run, max_parallel);
            let cap_ms = cap.unwrap_or(0.0);
            let gate_ms = cap.map_or(0.0, |ch| (waited - ch).max(0.0));
            let rest = (waited - run.waits.map_or(0.0, total_wait)).max(0.0);
            let (unattributed, untracked) = if run.waits.is_some() {
                (rest, 0.0)
            } else {
                (0.0, rest)
            };
            for item in [&mut *head, &mut total] {
                item.waited += 1.0;
                item.queued_ms += waited;
                item.max_depth = item.max_depth.max(depth);
                item.cap_ms += cap_ms;
                item.gate_ms += gate_ms;
                add_waits(&mut item.waits, run.waits);
                add_waits(&mut item.head_waits, run.head);
                item.unattributed_ms += unattributed;
                item.untracked_ms += untracked;
            }
            head.max_queued_ms = head.max_queued_ms.max(waited);
            head.depth_sum += depth;
        }
    }
    hours.sort_by_key(|(head, _)| *head);

    let mut out = Map::new();
    let mut put = |key: &str, value: Value| {
        out.insert(key.to_owned(), value);
    };
    put("runs", num(total.runs));
    put("waited", num(total.waited));
    put("queuedMs", num(total.queued_ms));
    put("maxDepth", num(total.max_depth));
    put("capMs", num(total.cap_ms));
    put("gateMs", num(total.gate_ms));
    put("waitsMs", waits_json(&total.waits));
    if total.head_waits.iter().any(|ms| *ms > 0.0) {
        put("headMs", waits_json(&total.head_waits));
    }
    put("unattributedMs", num(total.unattributed_ms));
    put("untrackedMs", num(total.untracked_ms));
    put(
        "hours",
        Value::Array(
            hours
                .iter()
                .map(|(hour, head)| {
                    let mut meta = Map::new();
                    meta.insert("hour".to_owned(), num(to_f64(*hour)));
                    meta.insert("runs".to_owned(), num(head.runs));
                    meta.insert("waited".to_owned(), num(head.waited));
                    meta.insert("queuedMs".to_owned(), num(head.queued_ms));
                    meta.insert("maxQueuedMs".to_owned(), num(head.max_queued_ms));
                    meta.insert("depthSum".to_owned(), num(head.depth_sum));
                    meta.insert("maxDepth".to_owned(), num(head.max_depth));
                    meta.insert("capMs".to_owned(), num(head.cap_ms));
                    meta.insert("gateMs".to_owned(), num(head.gate_ms));
                    meta.insert("waitsMs".to_owned(), waits_json(&head.waits));
                    meta.insert("unattributedMs".to_owned(), num(head.unattributed_ms));
                    meta.insert("untrackedMs".to_owned(), num(head.untracked_ms));
                    Value::Object(meta)
                })
                .collect(),
        ),
    );
    if let Some(cap) = max_parallel {
        put("maxParallel", num(cap));
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn recs(value: &[Value]) -> Vec<Record> {
        value
            .iter()
            .map(|elem| serde_json::from_value(elem.clone()).unwrap())
            .collect()
    }

    fn run(at: f64, queued: f64, run_ms: f64, waits: Option<Value>) -> Value {
        let mut value = json!({"kind":"check","at":at,"repo":"r","command":"c","cls":"test","queuedMs":queued,"runMs":run_ms,"exit":0});
        if let Some(weight) = waits {
            value["waitsMs"] = weight;
        }
        value
    }

    fn pressure(value: &[Value], cap: Option<f64>, offset: f64) -> Value {
        let owned = recs(value);
        let refs: Vec<&Record> = owned.iter().collect();
        compute(
            &[WsRecords {
                ws: "w",
                records: refs,
            }],
            cap,
            offset,
        )
    }

    #[test]
    fn cap_wait_is_the_time_every_slot_was_taken_and_recorded_causes_are_summed() {
        // B runs 0..100; C joins at 10, starts at 60 (waited 50) with cap 1 -> all cap, 40 recorded as load.
        let got = pressure(
            &[
                run(100.0, 0.0, 100.0, None),
                run(160.0, 50.0, 100.0, Some(json!({"load": 40.0, "cpu": 0.0}))),
            ],
            Some(1.0),
            0.0,
        );
        assert_eq!(got["capMs"], json!(50));
        assert_eq!(got["gateMs"], json!(0));
        assert_eq!(got["maxDepth"], json!(1));
        assert_eq!(got["waitsMs"], json!({"load": 40}));
        assert_eq!(got["unattributedMs"], json!(10));
        assert_eq!(got["untrackedMs"], json!(0));
        assert_eq!(got["maxParallel"], json!(1));
    }

    #[test]
    fn head_causes_are_summed_apart_from_the_waits() {
        let mut held = run(160.0, 50.0, 100.0, Some(json!({"queue": 50.0})));
        held["headMs"] = json!({"load": 30.0});
        let got = pressure(&[held.clone(), held], None, 0.0);
        assert_eq!(got["waitsMs"], json!({"queue": 100}));
        assert_eq!(got["headMs"], json!({"load": 60}));
    }

    #[test]
    fn no_cap_means_no_split_and_the_hour_follows_the_offset() {
        let got = pressure(&[run(7_200_000.0, 1000.0, 1000.0, None)], None, -150.0);
        assert!(got.get("maxParallel").is_none());
        assert_eq!(got["capMs"], json!(0));
        assert_eq!(got["hours"][0]["hour"], json!(23));
        assert_eq!(got["hours"][0]["untrackedMs"], json!(1000));
    }
}
