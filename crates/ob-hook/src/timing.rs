//! How long a hook run took, as a record with `impl: "rust"`.

use std::path::Path;
use std::time::Instant;

use serde_json::{Map, Value};

use crate::history::{append_trim, store_file};

/// A hook timing file is cut to its newest half past this size.
const MAX_BYTES: u64 = 1024 * 1024;

/// Times the stages of one hook run.
#[derive(Debug)]
pub struct Timer {
    start: Instant,
    stages: Vec<(String, f64)>,
    event: String,
    tool: Option<String>,
}

fn round(ms: f64) -> Value {
    let rounded = (ms * 10.0).round() / 10.0;

    // `Display` prints a whole f64 without a fraction, so it parses back as an integer
    serde_json::from_str(&rounded.to_string()).unwrap_or_else(|_| Value::from(0))
}

impl Timer {
    /// Start timing now.
    #[must_use]
    pub fn start() -> Self {
        Self {
            start: Instant::now(),
            stages: Vec::new(),
            event: String::new(),
            tool: None,
        }
    }

    /// Name the event and tool of the payload, once it is read.
    pub fn payload(&mut self, event: Option<&str>, tool: Option<&str>) {
        event.unwrap_or("").clone_into(&mut self.event);
        self.tool = tool.map(str::to_owned);
    }

    /// Time `func` as the stage `name`; a stage that runs twice adds up.
    pub fn run<Output>(&mut self, name: &str, func: impl FnOnce() -> Output) -> Output {
        let from = Instant::now();
        let out = func();
        let ms = from.elapsed().as_secs_f64() * 1000.0;

        match self.stages.iter_mut().find(|(stage, _)| stage == name) {
            Some((_, total)) => *total += ms,
            None => self.stages.push((name.to_owned(), ms)),
        }

        out
    }

    /// Move `ms` of the stage `from` into the stage `to`, at most what `from` holds, so stages never nest.
    pub fn carve(&mut self, from: &str, to: &str, ms: f64) {
        let Some((_, total)) = self.stages.iter_mut().find(|(stage, _)| stage == from) else {
            return;
        };
        let part = ms.min(*total);

        if part > 0.0 {
            *total -= part;
            self.stages.push((to.to_owned(), part));
        }
    }

    /// The record of a `hook` run that ends now, at `at` ms since the epoch.
    #[must_use]
    pub fn finish(&self, at: u64) -> Value {
        self.finish_as(at, "hook", "ok")
    }

    /// The record of the hook command `hook` that ends now with `outcome`.
    #[must_use]
    pub fn finish_as(&self, at: u64, hook: &str, outcome: &str) -> Value {
        let mut record = Map::new();

        record.insert("kind".into(), "hook".into());
        record.insert("at".into(), at.into());
        record.insert("hook".into(), hook.into());
        record.insert("event".into(), self.event.as_str().into());

        if let Some(tool) = self.tool.as_deref().filter(|tool| !tool.is_empty()) {
            record.insert(
                "tool".into(),
                tool.chars().take(80).collect::<String>().into(),
            );
        }

        record.insert(
            "ms".into(),
            round(self.start.elapsed().as_secs_f64() * 1000.0),
        );
        record.insert("boot".into(), round(0.0));
        record.insert(
            "stages".into(),
            Value::Object(
                self.stages
                    .iter()
                    .map(|(name, ms)| (name.clone(), round(*ms)))
                    .collect(),
            ),
        );
        record.insert("outcome".into(), outcome.into());
        record.insert("impl".into(), "rust".into());

        Value::Object(record)
    }
}

/// Append `record` to `<meta>/hook-timing/<ws>.jsonl`; a failure is dropped, since measuring must not cost the agent a call.
pub(crate) fn append(meta: &Path, ws: &str, record: &Value) {
    drop(append_trim(
        &store_file(meta, "hook-timing", ws),
        record,
        MAX_BYTES,
    ));
}

#[cfg(test)]
mod tests {
    use ob_history::store::Files;
    use ob_proto::history::{HookImpl, HookRecord};
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_record_has_the_typescript_shape_and_says_rust() {
        let mut timer = Timer::start();

        timer.payload(Some("PostToolUse"), Some("Bash"));
        timer.run("history", || ());
        timer.run("history", || ());

        let record = timer.finish(5);
        let keys: Vec<&str> = record
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();

        assert_eq!(
            keys,
            [
                "kind", "at", "hook", "event", "tool", "ms", "boot", "stages", "outcome", "impl"
            ]
        );
        assert_eq!(
            (
                record["impl"].as_str(),
                record["event"].as_str(),
                record["at"].as_u64()
            ),
            (Some("rust"), Some("PostToolUse"), Some(5))
        );
        assert_eq!(
            record["stages"].as_object().unwrap().len(),
            1,
            "a stage that runs twice is one entry"
        );
    }

    #[test]
    fn carving_moves_time_between_stages_without_adding_any() {
        let mut timer = Timer::start();

        timer.stages.push(("gate".to_owned(), 30.0));
        timer.carve("gate", "wait", 20.0);
        timer.carve("gate", "wait", 0.0);
        timer.carve("absent", "wait", 5.0);

        assert_eq!(
            timer.stages,
            [("gate".to_owned(), 10.0), ("wait".to_owned(), 20.0)]
        );
    }

    #[test]
    fn times_round_to_a_tenth_and_whole_ones_print_as_integers() {
        assert_eq!(
            (
                round(1.26).to_string(),
                round(2.0).to_string(),
                round(0.04).to_string()
            ),
            ("1.3".to_owned(), "2".to_owned(), "0".to_owned())
        );
    }

    #[test]
    fn a_run_is_read_back_by_the_hooks_view() {
        let meta = tempfile::tempdir().unwrap();
        let mut timer = Timer::start();
        timer.payload(Some("PreToolUse"), Some("Bash"));
        timer.stages.push(("gate".to_owned(), 30.0));

        let mut record = timer.finish_as(5, "guard", "block");
        record["ms"] = json!(40); // not the wall clock, so the stage stays the longest part
        append(meta.path(), "w", &record);
        let row: HookRecord = serde_json::from_value(record).unwrap();
        let report = ob_history::hooks::report(&Files(meta.path()), Some("w"), 0.0, true).unwrap();
        let report: Value = serde_json::from_str(&report).unwrap();

        // only the line's tag is left over: every other key matched a field of the struct
        assert_eq!(row.extra.keys().collect::<Vec<_>>(), ["kind"]);
        assert_eq!(row.impl_, Some(HookImpl::Rust));
        assert_eq!(
            ["hook", "event", "runs", "blocked", "errors", "worstStage"]
                .map(|key| report["rows"][0][key].clone()),
            [
                json!("guard"),
                json!("PreToolUse"),
                json!(1),
                json!(1),
                json!(0),
                json!("gate")
            ]
        );
        assert_eq!(
            ["ws", "at", "tool", "stage"].map(|key| report["offenders"][0][key].clone()),
            [json!("w"), json!(5), json!("Bash"), json!("gate")]
        );
    }
}
