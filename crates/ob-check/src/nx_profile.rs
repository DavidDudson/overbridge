//! What an Nx run did, read from the profile it writes to `NX_PROFILE`: one trace event per task, stamped in epoch microseconds.
//! Output is no source for this: a single-project `nx run` prints its task header only after the task ends.

use std::path::Path;

use ob_proto::history::NxStats;
use serde_json::{Map, Number, Value};

/// The variable naming the file Nx writes its profile to.
pub(crate) const PROFILE_ENV: &str = "NX_PROFILE";

/// `file` as a value that lands on it both when Nx resolves it against its cwd and when a released Nx joins it
/// on: enough `..` to reach the root from any folder, then the path below it.
pub(crate) fn env_value(file: &Path) -> String {
    let below_root = file.strip_prefix("/").unwrap_or(file);

    format!("{}{}", "../".repeat(64), below_root.display())
}

/// The stats of the profile `text` for a run that began at `started_ms`; `None` when it holds no task.
pub(crate) fn stats(text: &str, started_ms: i64, daemon: Option<bool>) -> Option<NxStats> {
    let events: Vec<Value> = serde_json::from_str(text).ok()?;
    let (mut hit, mut miss, mut replay) = (0_u64, 0_u64, 0_u64);
    let mut first_us: Option<u64> = None;

    for event in events {
        let count = match event.pointer("/args/status").and_then(Value::as_str) {
            Some("local-cache" | "remote-cache") => &mut hit,
            Some("local-cache-kept-existing") => &mut replay,
            Some("success" | "failure") => &mut miss,
            _ => continue,
        };
        *count = count.saturating_add(1);
        if let Some(ts) = event.get("ts").and_then(Value::as_u64) {
            first_us = Some(first_us.map_or(ts, |first| first.min(ts)));
        }
    }
    if hit == 0 && miss == 0 && replay == 0 {
        return None;
    }
    let startup_ms = first_us
        .zip(u64::try_from(started_ms).ok())
        .and_then(|(first, started)| (first / 1_000).checked_sub(started))
        .map(Number::from);

    Some(NxStats {
        hit,
        miss,
        replay,
        startup_ms,
        daemon,
        extra: Map::new(),
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{env_value, stats};

    const RUN: &str = r#"[
        {"ph":"M","name":"thread_name","args":{"name":"Group #1"}},
        {"ph":"X","ts":1503000,"dur":9000000,"args":{"status":"success"}},
        {"ph":"X","ts":1502000,"args":{"status":"local-cache"}},
        {"ph":"X","ts":1504000,"args":{"status":"remote-cache"}},
        {"ph":"X","ts":1505000,"args":{"status":"local-cache-kept-existing"}},
        {"ph":"X","ts":1506000,"args":{"status":"failure"}},
        {"ph":"X","ts":1000,"args":{"status":"skipped"}}
    ]"#;

    #[test]
    fn the_env_value_climbs_to_the_root_before_the_path() {
        let value = env_value(std::path::Path::new("/m/nx-profile/a.json"));

        assert_eq!(value, format!("{}m/nx-profile/a.json", "../".repeat(64)));
    }

    #[test]
    fn counts_tasks_by_status_and_times_the_first_start() {
        let got = stats(RUN, 1_000, Some(false)).expect("stats");

        assert_eq!((got.hit, got.miss, got.replay), (2, 2, 1));
        assert_eq!(got.startup_ms, Some(502.into()));
        assert_eq!(got.daemon, Some(false));
    }

    #[rstest]
    #[case::not_json("Performance Profile")]
    #[case::cut_short("[{")]
    #[case::no_task(r#"[{"ph":"M","args":{"name":"Group #1"}}]"#)]
    fn a_profile_with_no_task_says_nothing(#[case] text: &str) {
        assert!(stats(text, 0, None).is_none());
    }
}
