//! Check queue pressure (`src/check-pressure.ts`, the cause arithmetic of `src/wait-cause.ts`).

use serde_json::{Map, Value};

use crate::num::num;
use crate::ordered::Ordered;
use crate::record::{Record, WsRecords};

/// `WAIT_CAUSES`, in the order `addWaits` writes them.
const CAUSES: [&str; 8] = [
    "queue",
    "headOfLine",
    "parallel",
    "heavy",
    "load",
    "cpu",
    "overhead",
    "detached",
];

/// Ms waited per cause, in `CAUSES` order.
type Waits = [f64; 8];

/// One run's intervals, in epoch ms.
pub(crate) struct Span<'a> {
    pub start: f64,
    pub run_start: f64,
    pub end: f64,
    pub waits: Option<&'a Ordered<f64>>,
}

/// `totalWaitMs`: every known cause, summed in order.
fn total_wait(w: &Ordered<f64>) -> f64 {
    CAUSES
        .iter()
        .fold(0.0, |sum, c| sum + w.get(c).copied().unwrap_or(0.0))
}

/// `addWaits(acc, w)`: a cause whose sum is not above zero is dropped.
fn add_waits(acc: &mut Waits, w: Option<&Ordered<f64>>) {
    for (slot, cause) in acc.iter_mut().zip(CAUSES) {
        let ms = *slot + w.and_then(|w| w.get(cause).copied()).unwrap_or(0.0);
        *slot = if ms > 0.0 { ms } else { 0.0 };
    }
}

fn waits_json(w: &Waits) -> Value {
    let mut m = Map::new();
    for (ms, cause) in w.iter().zip(CAUSES) {
        if *ms > 0.0 {
            m.insert(cause.to_owned(), num(*ms));
        }
    }
    Value::Object(m)
}

#[expect(
    clippy::suspicious_operation_groupings,
    reason = "interval overlap compares the other run to this one by design"
)]
/// `waitFacts`: queue depth and, with a cap, the cap/gate split of one run that waited.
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
        .filter(|(i, o)| *i != me && o.end > run.start && o.start < run.run_start)
        .map(|(_, o)| o)
        .collect();
    let depth = near
        .iter()
        .filter(|o| o.start <= run.start && run.start < o.end)
        .fold(0.0, |n, _| n + 1.0);
    let Some(cap) = max_parallel else {
        return (depth, waited, None);
    };
    let mut points = vec![run.start, run.run_start];
    for o in &near {
        for t in [o.run_start, o.end] {
            if t > run.start && t < run.run_start {
                points.push(t);
            }
        }
    }
    points.sort_by(f64::total_cmp);
    points.dedup();
    let mut cap_ms = 0.0;
    for w in points.windows(2) {
        if let [a, b] = w {
            let running = near
                .iter()
                .filter(|o| o.run_start <= *a && *a < o.end)
                .fold(0.0, |n, _| n + 1.0);
            if running >= cap {
                cap_ms += b - a;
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
    unattributed_ms: f64,
    untracked_ms: f64,
}

/// The local hour of day of `ms` in the zone `offset_minutes` east of UTC.
fn hour_of(ms: f64, offset_minutes: f64) -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "epoch ms is far below 2^63"
    )]
    let local = offset_minutes.mul_add(60_000.0, ms).floor() as i64;
    local.div_euclid(3_600_000).rem_euclid(24)
}

/// `checkPressure(runSpans of every workspace, { maxParallel, hourOf })`; `hour_offset_minutes` shifts UTC to the local hour.
#[must_use]
pub fn compute(
    within: &[WsRecords<'_>],
    max_parallel: Option<f64>,
    hour_offset_minutes: f64,
) -> Value {
    let spans: Vec<Span<'_>> = within
        .iter()
        .flat_map(|w| w.records.iter())
        .filter_map(|r| match r {
            Record::Check(c) => {
                let run_start = c.at - c.run_ms;
                Some(Span {
                    start: run_start - c.queued_ms,
                    run_start,
                    end: c.at,
                    waits: c.waits_ms.as_ref(),
                })
            }
            _ => None,
        })
        .collect();

    let mut hours: Vec<(i64, Tally)> = Vec::new();
    let mut total = Tally::default();
    for (i, run) in spans.iter().enumerate() {
        let hour = hour_of(run.start, hour_offset_minutes);
        let slot = if let Some(p) = hours.iter().position(|(h, _)| *h == hour) {
            p
        } else {
            hours.push((hour, Tally::default()));
            hours.len() - 1
        };
        let Some((_, h)) = hours.get_mut(slot) else {
            continue;
        };
        h.runs += 1.0;
        total.runs += 1.0;
        if run.run_start > run.start {
            let (depth, waited, cap) = wait_facts(&spans, i, run, max_parallel);
            let cap_ms = cap.unwrap_or(0.0);
            let gate_ms = cap.map_or(0.0, |c| (waited - c).max(0.0));
            let rest = (waited - run.waits.map_or(0.0, total_wait)).max(0.0);
            let (unattributed, untracked) = if run.waits.is_some() {
                (rest, 0.0)
            } else {
                (0.0, rest)
            };
            for t in [&mut *h, &mut total] {
                t.waited += 1.0;
                t.queued_ms += waited;
                t.max_depth = t.max_depth.max(depth);
                t.cap_ms += cap_ms;
                t.gate_ms += gate_ms;
                add_waits(&mut t.waits, run.waits);
                t.unattributed_ms += unattributed;
                t.untracked_ms += untracked;
            }
            h.max_queued_ms = h.max_queued_ms.max(waited);
            h.depth_sum += depth;
        }
    }
    hours.sort_by_key(|(h, _)| *h);

    let mut out = Map::new();
    let mut put = |k: &str, v: Value| {
        out.insert(k.to_owned(), v);
    };
    put("runs", num(total.runs));
    put("waited", num(total.waited));
    put("queuedMs", num(total.queued_ms));
    put("maxDepth", num(total.max_depth));
    put("capMs", num(total.cap_ms));
    put("gateMs", num(total.gate_ms));
    put("waitsMs", waits_json(&total.waits));
    put("unattributedMs", num(total.unattributed_ms));
    put("untrackedMs", num(total.untracked_ms));
    put(
        "hours",
        Value::Array(
            hours
                .iter()
                .map(|(hour, h)| {
                    let mut m = Map::new();
                    #[expect(clippy::cast_precision_loss, reason = "an hour of the day is 0-23")]
                    m.insert("hour".to_owned(), num(*hour as f64));
                    m.insert("runs".to_owned(), num(h.runs));
                    m.insert("waited".to_owned(), num(h.waited));
                    m.insert("queuedMs".to_owned(), num(h.queued_ms));
                    m.insert("maxQueuedMs".to_owned(), num(h.max_queued_ms));
                    m.insert("depthSum".to_owned(), num(h.depth_sum));
                    m.insert("maxDepth".to_owned(), num(h.max_depth));
                    m.insert("capMs".to_owned(), num(h.cap_ms));
                    m.insert("gateMs".to_owned(), num(h.gate_ms));
                    m.insert("waitsMs".to_owned(), waits_json(&h.waits));
                    m.insert("unattributedMs".to_owned(), num(h.unattributed_ms));
                    m.insert("untrackedMs".to_owned(), num(h.untracked_ms));
                    Value::Object(m)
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

    fn recs(v: &[Value]) -> Vec<Record> {
        v.iter()
            .map(|x| serde_json::from_value(x.clone()).unwrap())
            .collect()
    }

    fn run(at: f64, queued: f64, run_ms: f64, waits: Option<Value>) -> Value {
        let mut v = json!({"kind":"check","at":at,"repo":"r","command":"c","cls":"test","queuedMs":queued,"runMs":run_ms,"exit":0});
        if let Some(w) = waits {
            v["waitsMs"] = w;
        }
        v
    }

    fn pressure(v: &[Value], cap: Option<f64>, offset: f64) -> Value {
        let owned = recs(v);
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
    fn no_cap_means_no_split_and_the_hour_follows_the_offset() {
        let got = pressure(&[run(7_200_000.0, 1000.0, 1000.0, None)], None, -150.0);
        assert!(got.get("maxParallel").is_none());
        assert_eq!(got["capMs"], json!(0));
        assert_eq!(got["hours"][0]["hour"], json!(23));
        assert_eq!(got["hours"][0]["untrackedMs"], json!(1000));
    }
}
