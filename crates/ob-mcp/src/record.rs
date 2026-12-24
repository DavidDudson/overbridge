//! Writes one `call` row for each tool call the server runs, whether a child or this process answers it.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use crate::server::{Exec, Ran};

/// An `Exec` that times the one it wraps and records the call: the CLI words (never their values), the exit code and how long it took.
#[derive(Debug)]
pub(crate) struct Recorded {
    inner: Box<dyn Exec>,
    meta: Option<PathBuf>,
    ws: Option<String>,
}

impl Recorded {
    #[must_use]
    pub(crate) fn new(inner: Box<dyn Exec>, meta: Option<PathBuf>, ws: Option<String>) -> Self {
        Self { inner, meta, ws }
    }

    fn note(&self, argv: &[String], run: impl FnOnce() -> Ran) -> Ran {
        let started = Instant::now();
        let ran = run();

        if let Some(meta) = &self.meta {
            ob_job::calls::note_mcp(meta, self.ws.clone(), argv, started, ran.code);
        }

        ran
    }
}

impl Exec for Recorded {
    fn run(&self, argv: &[String]) -> Ran {
        self.note(argv, || self.inner.run(argv))
    }

    fn run_until(&self, argv: &[String], stop: &AtomicBool) -> Ran {
        self.note(argv, || self.inner.run_until(argv, stop))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[derive(Debug)]
    struct Fixed(i32);

    impl Exec for Fixed {
        fn run(&self, _argv: &[String]) -> Ran {
            Ran {
                code: self.0,
                stdout: String::from("out"),
                stderr: String::new(),
            }
        }
    }

    #[test]
    fn a_tool_call_is_one_row_with_its_words_flags_and_exit() {
        let meta = tempfile::tempdir().expect("a temp dir");
        let exec = Recorded::new(
            Box::new(Fixed(3)),
            Some(meta.path().to_path_buf()),
            Some("w1".to_owned()),
        );
        let argv: Vec<String> = ["pr", "context", "app", "--pr", "7", "--fresh"]
            .map(str::to_owned)
            .to_vec();

        let ran = exec.run(&argv);

        let text = std::fs::read_to_string(ob_job::calls::path(meta.path())).expect("a calls file");
        let row: serde_json::Value = serde_json::from_str(text.trim_end()).expect("one json line");
        assert_eq!(ran.code, 3);
        assert_eq!(row["kind"], "call");
        assert_eq!(row["surface"], "mcp");
        assert_eq!(row["caller"], "agent");
        assert_eq!(row["ws"], "w1");
        assert_eq!(row["cmd"], serde_json::json!(["pr", "context"]));
        assert_eq!(row["flags"], serde_json::json!(["--pr", "--fresh"]));
        assert_eq!(row["exit"], 3);
        assert_eq!(row["outcome"], "error");
    }
}
