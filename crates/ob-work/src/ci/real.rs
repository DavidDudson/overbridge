//! The real server, `gh` and clock behind `ci`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_forge::{CheckRow, CiRuns, Forge, LogTarget};
use serde_json::{Value, json};

use super::rows::read_rows;
use super::{Host, Reply, Unreadable};
use crate::Server;
use crate::pr_target::Target;
use ob_forge::{Fetched, LogError, Section};
use ob_ghcli::gh_run;

/// The server to ask first and the meta folder the log cache lives in.
pub(super) struct Real<'run> {
    server: &'run dyn Server,
    meta: PathBuf,
    runs: CiRuns,
    forge: Forge,
}

impl<'run> Real<'run> {
    pub(super) fn new(
        server: &'run dyn Server,
        meta: PathBuf,
        (runs, forge): (CiRuns, Forge),
    ) -> Self {
        Self {
            server,
            meta,
            runs,
            forge,
        }
    }
}

/// The server's reply to a log read, when it is one.
pub(super) fn served(body: &str) -> Option<Reply> {
    let value: Value = serde_json::from_str(body).ok()?;
    let object = value.as_object()?;

    if object.get("ok").and_then(Value::as_bool)? {
        let sections: Vec<Section> =
            serde_json::from_value(object.get("sections")?.clone()).ok()?;
        let flag = |key: &str| object.get(key).and_then(Value::as_bool).unwrap_or(false);

        return Some(Ok(Fetched {
            sections,
            cached: flag("cached"),
            live: flag("live"),
            conclusion: object
                .get("conclusion")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_owned),
        }));
    }

    Some(Err(LogError {
        reason: object.get("reason")?.as_str()?.to_owned(),
        paused: object
            .get("paused")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }))
}

impl Host for Real<'_> {
    fn rows(&self, target: &Target) -> Result<Vec<CheckRow>, Unreadable> {
        let served = target.head.as_deref().and_then(|head| {
            self.server.get(&format!(
                "/pr-checks?repo={}&pr={}&head={head}",
                target.slug.replace('/', "%2F"),
                target.pr
            ))
        });

        read_rows(self.forge, target, served.as_ref(), &|args| {
            gh_run(Some(&target.dir), args)
        })
    }

    fn gh_ok(&self, dir: &Path, args: &[&str]) -> bool {
        gh_run(Some(dir), args).ok
    }

    fn log(&self, slug: &str, target: &LogTarget) -> Reply {
        let request = match target {
            LogTarget::Job(job) => json!({"slug": slug, "job": job}),
            LogTarget::Run(run) => json!({"slug": slug, "run": run}),
        };

        if let Some((200, body)) = self.server.post("/ci/logs", &request.to_string())
            && let Some(reply) = served(&body)
        {
            return reply;
        }

        (self.runs.log)(&self.meta, slug, target, &|| None)
    }

    fn runs(&self) -> CiRuns {
        self.runs
    }

    fn pause(&self, millis: u64) {
        // nothing sends on the channel, so this waits out the time without a sleep
        let (keep, wake) = std::sync::mpsc::channel::<()>();

        wake.recv_timeout(Duration::from_millis(millis))
            .unwrap_or_default();
        drop(keep);
    }
}
