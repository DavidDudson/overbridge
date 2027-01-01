use ob_provider_github_actions_run::CI;
use std::cell::RefCell;

use pretty_assertions::assert_eq;
use serde_json::json;

use super::{Ask, command};
use crate::ci::{Host, Reply, Unreadable};
use crate::{Exit, Io};

#[derive(Default)]
struct Logs(RefCell<Vec<(String, String)>>);

impl Host for Logs {
    fn rows(&self, _: &crate::pr_target::Target) -> Result<Vec<ob_forge::CheckRow>, Unreadable> {
        Ok(vec![])
    }

    fn gh_ok(&self, _: &std::path::Path, _: &[&str]) -> bool {
        false
    }

    fn log(&self, slug: &str, target: &ob_forge::LogTarget) -> Reply {
        self.0
            .borrow_mut()
            .push((slug.to_owned(), format!("{target:?}")));

        Err(ob_forge::LogError {
            reason: "no log".to_owned(),
            paused: false,
        })
    }

    fn pause(&self, _: u64) {}

    fn runs(&self) -> ob_forge::CiRuns {
        CI.runs
    }
}

#[test]
fn a_red_repo_names_its_break_and_reads_only_its_failed_jobs() {
    let meta = tempfile::tempdir().expect("dir");
    let stored = json!({ "at": 600_000, "repos": [
        { "repo": "app", "slug": "o/app", "branch": "main", "state": "failing", "since": 0,
          "head": "0123456789abcdef", "headline": "feat: x", "pr": 7, "checks": [
            { "name": "test", "workflow": "ci", "result": "failed", "url": "https://github.com/o/app/actions/runs/1/job/2" },
            { "name": "lint", "result": "passed", "url": "https://github.com/o/app/actions/runs/1/job/3" },
        ] },
        { "repo": "lib", "slug": "o/lib", "branch": "main", "state": "passing", "checks": [] },
    ] });
    std::fs::write(meta.path().join("main-ci.json"), stored.to_string()).expect("write");

    let host = Logs::default();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut io = Io {
        now_ms: 900_000,
        out: &mut out,
        err: &mut err,
    };
    let ask = Ask {
        repo: None,
        logs: true,
        tail: 40,
    };

    assert_eq!(command(meta.path(), &host, &ask, &mut io), Exit::Code(1));
    assert_eq!(
        String::from_utf8(out).expect("utf8"),
        "read 5m ago\n\
         app (o/app) main failing first seen red 15m ago, head 012345678 \"feat: x\" from PR #7\n\
         \x20 failed: ci / test https://github.com/o/app/actions/runs/1/job/2\n\
         job 2: no log\n\
         lib (o/lib) main passing\n"
    );
    assert_eq!(
        host.0.into_inner(),
        [("o/app".to_owned(), "Job(\"2\")".to_owned())]
    );
}
