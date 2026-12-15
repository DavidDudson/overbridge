//! The check queue pressure as text (`pressureLines` of `src/history-report.ts`), over the JSON of `pressure::compute`.

use serde_json::Value;

use crate::num::{js_str, to_fixed};
use crate::report::{duration, field, pad_start};

/// `WAIT_CAUSES` with the label each is printed under.
const CAUSES: [(&str, &str); 8] = [
    ("queue", "queue order"),
    ("headOfLine", "behind a waiting heavy check"),
    ("parallel", "max-parallel"),
    ("heavy", "heavy slot (heavy-max-parallel)"),
    ("load", "load"),
    ("cpu", "CPU"),
    ("overhead", "queue bookkeeping"),
    ("detached", "detached run's inherited wait"),
];

/// The recorded wait by cause, largest first, then the unattributed rest; empty when nothing waited.
fn cause_text(p: &Value) -> String {
    let waits = p.get("waitsMs");
    let mut causes: Vec<(&str, f64)> = CAUSES
        .iter()
        .filter_map(|(key, label)| {
            let ms = waits.map_or(0.0, |w| field(w, key));
            (ms > 0.0).then_some((*label, ms))
        })
        .collect();
    causes.sort_by(|a, b| b.1.total_cmp(&a.1));
    let rest = [
        ("unattributed", field(p, "unattributedMs")),
        ("recorded before causes", field(p, "untrackedMs")),
    ];
    causes.extend(rest.into_iter().filter(|(_, ms)| *ms > 0.0));
    causes
        .iter()
        .map(|(label, ms)| format!("{label} {}", duration(*ms)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Plain-text check queue pressure by hour; empty when there were no runs.
#[must_use]
pub fn lines(p: &Value) -> Vec<String> {
    if field(p, "runs") <= 0.0 {
        return Vec::new();
    }
    let cap = p.get("maxParallel").and_then(Value::as_f64);
    let split = cap.map_or_else(
        || "; set check-queue.max-parallel for the cap/gate split".to_owned(),
        |c| {
            format!(
                "; cap (max-parallel {}) {}, gate (load/CPU/order) {}",
                js_str(c),
                duration(field(p, "capMs")),
                duration(field(p, "gateMs"))
            )
        },
    );
    let mut out = vec![format!(
        "queue: {} runs, {} waited {}, deepest queue {}{split}",
        js_str(field(p, "runs")),
        js_str(field(p, "waited")),
        duration(field(p, "queuedMs")),
        js_str(field(p, "maxDepth")),
    )];
    let causes = cause_text(p);
    if !causes.is_empty() {
        out.push(format!("wait by cause: {causes}"));
    }
    let hours = p.get("hours").and_then(Value::as_array);
    for h in hours.into_iter().flatten() {
        let waits = h.get("waitsMs");
        let heavy = waits.map_or(0.0, |w| field(w, "heavy") + field(w, "headOfLine"));
        let waited = field(h, "waited");
        let depth = if waited > 0.0 {
            to_fixed(field(h, "depthSum") / waited, 1)
        } else {
            "0".to_owned()
        };
        let gate = if cap.is_some() {
            format!(
                " cap {} gate {}",
                duration(field(h, "capMs")),
                duration(field(h, "gateMs"))
            )
        } else {
            String::new()
        };
        #[allow(
            clippy::float_cmp,
            reason = "JavaScript truthiness: any nonzero wait prints"
        )]
        let held = if heavy == 0.0 {
            String::new()
        } else {
            format!(" heavy-held {}", duration(heavy))
        };
        out.push(format!(
            "  {}h {} runs {} waited {} depth {depth} (max {}){gate}{held}",
            pad_start(&js_str(field(h, "hour")), 2).replace(' ', "0"),
            pad_start(&js_str(field(h, "runs")), 4),
            pad_start(&js_str(waited), 4),
            pad_start(&duration(field(h, "queuedMs")), 8),
            js_str(field(h, "maxDepth")),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::lines;

    #[test]
    fn a_capped_queue_prints_the_split_causes_by_size_and_heavy_held_time() {
        let p = json!({
            "runs": 4, "waited": 2, "queuedMs": 3000, "maxDepth": 2, "capMs": 1000, "gateMs": 2000,
            "waitsMs": {"heavy": 500, "load": 1500, "parallel": 1000},
            "unattributedMs": 0, "untrackedMs": 250, "maxParallel": 2,
            "hours": [{
                "hour": 7, "runs": 4, "waited": 2, "queuedMs": 3000, "depthSum": 3, "maxDepth": 2,
                "capMs": 1000, "gateMs": 2000, "waitsMs": {"heavy": 500, "headOfLine": 250}
            }]
        });
        assert_eq!(
            lines(&p),
            [
                "queue: 4 runs, 2 waited 3.0s, deepest queue 2; cap (max-parallel 2) 1.0s, gate (load/CPU/order) 2.0s",
                "wait by cause: load 1.5s, max-parallel 1.0s, heavy slot (heavy-max-parallel) 500ms, recorded before causes 250ms",
                "  07h    4 runs    2 waited     3.0s depth 1.5 (max 2) cap 1.0s gate 2.0s heavy-held 750ms",
            ]
        );
    }
}
