//! The check queue pressure as text, over the JSON of `pressure::compute`.

use serde_json::Value;

use crate::num::{js_str, to_fixed};
use crate::report::{duration, field, pad_start};

const QUEUE_LABEL: &str = "queue order";

/// The wait causes with the label each is printed under.
const CAUSES: [(&str, &str); 9] = [
    ("queue", QUEUE_LABEL),
    ("headOfLine", "behind a waiting heavy check"),
    ("parallel", "max-parallel"),
    ("heavy", "heavy slot (heavy-max-parallel)"),
    ("load", "load"),
    ("cpu", "CPU"),
    ("memory", "memory floor"),
    ("overhead", "queue bookkeeping"),
    ("detached", "detached run's inherited wait"),
];

/// The recorded wait by cause, largest first, then the unattributed rest; empty when nothing waited.
fn cause_text(path: &Value) -> String {
    let waits = path.get("waitsMs");
    let mut causes: Vec<(&str, f64)> = CAUSES
        .iter()
        .filter_map(|(key, label)| {
            let ms = waits.map_or(0.0, |weight| field(weight, key));
            (ms > 0.0).then_some((*label, ms))
        })
        .collect();
    causes.sort_by(|first, second| second.1.total_cmp(&first.1));
    let rest = [
        ("unattributed", field(path, "unattributedMs")),
        ("recorded before causes", field(path, "untrackedMs")),
    ];
    causes.extend(rest.into_iter().filter(|(_, ms)| *ms > 0.0));
    causes
        .iter()
        .map(|(label, ms)| match *label {
            QUEUE_LABEL => format!("{label} {}{}", duration(*ms), head_text(path)),
            _ => format!("{label} {}", duration(*ms)),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// What held the head ticket during the queue-order wait, largest first; empty when none was recorded.
fn head_text(path: &Value) -> String {
    let heads = path.get("headMs");
    let mut causes: Vec<(&str, f64)> = CAUSES
        .iter()
        .filter_map(|(key, label)| {
            let ms = heads.map_or(0.0, |weight| field(weight, key));
            (ms > 0.0).then_some((*label, ms))
        })
        .collect();
    causes.sort_by(|first, second| second.1.total_cmp(&first.1));

    if causes.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = causes
        .iter()
        .map(|(label, ms)| format!("{label} {}", duration(*ms)))
        .collect();

    format!(" (head held by {})", parts.join(", "))
}

/// Plain-text check queue pressure by hour; empty when there were no runs.
#[must_use]
pub(crate) fn lines(path: &Value) -> Vec<String> {
    if field(path, "runs") <= 0.0 {
        return Vec::new();
    }
    let cap = path.get("maxParallel").and_then(Value::as_f64);
    let split = cap.map_or_else(
        || "; set check-queue.max-parallel for the cap/gate split".to_owned(),
        |ch| {
            format!(
                "; cap (max-parallel {}) {}, gate (load/CPU/order) {}",
                js_str(ch),
                duration(field(path, "capMs")),
                duration(field(path, "gateMs"))
            )
        },
    );
    let mut out = vec![format!(
        "queue: {} runs, {} waited {}, deepest queue {}{split}",
        js_str(field(path, "runs")),
        js_str(field(path, "waited")),
        duration(field(path, "queuedMs")),
        js_str(field(path, "maxDepth")),
    )];
    let causes = cause_text(path);
    if !causes.is_empty() {
        out.push(format!("wait by cause: {causes}"));
    }
    let hours = path.get("hours").and_then(Value::as_array);
    for head in hours.into_iter().flatten() {
        let waits = head.get("waitsMs");
        let heavy = waits.map_or(0.0, |weight| {
            field(weight, "heavy") + field(weight, "headOfLine")
        });
        let waited = field(head, "waited");
        let depth = if waited > 0.0 {
            to_fixed(field(head, "depthSum") / waited, 1)
        } else {
            "0".to_owned()
        };
        let gate = if cap.is_some() {
            format!(
                " cap {} gate {}",
                duration(field(head, "capMs")),
                duration(field(head, "gateMs"))
            )
        } else {
            String::new()
        };
        let held = if heavy == 0.0 {
            String::new()
        } else {
            format!(" heavy-held {}", duration(heavy))
        };
        out.push(format!(
            "  {}h {} runs {} waited {} depth {depth} (max {}){gate}{held}",
            pad_start(&js_str(field(head, "hour")), 2).replace(' ', "0"),
            pad_start(&js_str(field(head, "runs")), 4),
            pad_start(&js_str(waited), 4),
            pad_start(&duration(field(head, "queuedMs")), 8),
            js_str(field(head, "maxDepth")),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::lines;

    #[test]
    fn queue_order_says_what_held_the_head() {
        let path = json!({
            "runs": 2, "waited": 1, "queuedMs": 3000, "maxDepth": 2, "waitsMs": {"queue": 3000},
            "headMs": {"load": 500, "parallel": 2000}
        });
        assert_eq!(
            lines(&path).get(1).map(String::as_str),
            Some("wait by cause: queue order 3.0s (head held by max-parallel 2.0s, load 500ms)")
        );
    }

    #[test]
    fn a_capped_queue_prints_the_split_causes_by_size_and_heavy_held_time() {
        let path = json!({
            "runs": 4, "waited": 2, "queuedMs": 3000, "maxDepth": 2, "capMs": 1000, "gateMs": 2000,
            "waitsMs": {"heavy": 500, "load": 1500, "parallel": 1000},
            "unattributedMs": 0, "untrackedMs": 250, "maxParallel": 2,
            "hours": [{
                "hour": 7, "runs": 4, "waited": 2, "queuedMs": 3000, "depthSum": 3, "maxDepth": 2,
                "capMs": 1000, "gateMs": 2000, "waitsMs": {"heavy": 500, "headOfLine": 250}
            }]
        });
        assert_eq!(
            lines(&path),
            [
                "queue: 4 runs, 2 waited 3.0s, deepest queue 2; cap (max-parallel 2) 1.0s, gate (load/CPU/order) 2.0s",
                "wait by cause: load 1.5s, max-parallel 1.0s, heavy slot (heavy-max-parallel) 500ms, recorded before causes 250ms",
                "  07h    4 runs    2 waited     3.0s depth 1.5 (max 2) cap 1.0s gate 2.0s heavy-held 750ms",
            ]
        );
    }
}
