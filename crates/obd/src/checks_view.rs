use std::collections::HashSet;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use ob_checks::{Disk, Source, live_queue, queue_model, ticket_pids};
use ob_proto::gui::check_queue::CheckQueue;
use ob_proto::gui::checks::ViewName as ChecksViewName;

use ob_fs::liveness::pid_alive;
use serde_json::Value;

pub(crate) const PREFIX: &str = "checks/";

const VIEWS: [ChecksViewName; 7] = [
    ChecksViewName::Queue,
    ChecksViewName::Runs,
    ChecksViewName::Targets,
    ChecksViewName::Commands,
    ChecksViewName::Bash,
    ChecksViewName::Repl,
    ChecksViewName::Tools,
];

const WINDOWS: [&str; 4] = ["1h", "24h", "7d", "all"];

pub(crate) fn current(meta: &Path) -> CheckQueue {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        });
    let dir = meta.join("check-queue");
    let alive: HashSet<i64> = ticket_pids(&dir)
        .into_iter()
        .filter(|pid| u32::try_from(*pid).is_ok_and(pid_alive))
        .collect();

    queue_model(&live_queue(meta, &dir, &alive, now_ms).rows, now_ms)
}

pub(crate) fn disk(meta: &Path) -> Disk {
    Disk::new(
        meta.to_path_buf(),
        Box::new(|pid| u32::try_from(pid).is_ok_and(pid_alive)),
    )
}

pub(crate) const WS_PREFIX: &str = "ws-checks/";

/// `ws-checks/<ws>`; none for a name that is not one folder.
pub(crate) fn workspace(meta: &Path, rest: &str, now_ms: i64) -> Option<Value> {
    let ws = rest.strip_prefix(WS_PREFIX)?;
    let plain = !ws.is_empty() && !ws.starts_with('.') && !ws.contains(['/', '\\']);

    plain
        .then(|| disk(meta).ws_checks(ws, now_ms))
        .and_then(|model| serde_json::to_value(model).ok())
}

fn asked(rest: &str) -> Option<(ChecksViewName, Option<&str>)> {
    let tail = rest.strip_prefix(PREFIX)?;
    let (name, window) = match tail.split_once('/') {
        Some((name, window)) => (name, Some(window)),
        None => (tail, None),
    };
    let view = VIEWS.into_iter().find(|view| view.as_str() == name)?;

    window
        .is_none_or(|window| WINDOWS.contains(&window))
        .then_some((view, window))
}

pub(crate) fn model(source: &mut dyn Source, rest: &str, now: i64) -> Option<Value> {
    let (view, window) = asked(rest)?;
    let built = ob_checks::gui::model_of(source, view, window, now)?;

    serde_json::to_value(built).ok()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("checks/queue", Some((ChecksViewName::Queue, None)))]
    #[case("checks/bash/7d", Some((ChecksViewName::Bash, Some("7d"))))]
    #[case("checks/bash/2h", None)]
    #[case("checks/nope", None)]
    #[case("checks/", None)]
    fn a_path_names_a_view_and_a_window(
        #[case] path: &str,
        #[case] want: Option<(ChecksViewName, Option<&str>)>,
    ) {
        assert_eq!(asked(path), want);
    }
}
