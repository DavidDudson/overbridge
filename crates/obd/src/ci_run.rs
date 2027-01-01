//! `POST /ci/logs` answered in obd.
//!
//! The body is `{slug, job}` or `{slug, run}` (one id, digits). The reply is `{ok: true, sections,
//! cached, live, conclusion?}` or `{ok: false, reason, paused?}`, always 200; a body that is not a
//! request is a 400. Logs come from the CI port behind the shared rate gate: a pause
//! answers without calling GitHub (a cached job log is still served), and a failure that reads as a
//! rate limit pauses the gate. `gh` runs on a blocking thread.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use ob_forge::LogTarget;
use ob_forge::{Fetched, LogError};
use ob_ghcli::{RateBudget, RateGate};
use ob_ids::RepoSlug;
use serde_json::{Map, Value, json};

use crate::batch_run::BatchHandle;
use crate::handler::Reply;
use crate::providers::CI;

pub(crate) const ROUTE: &str = "/ci/logs";

const PR_DEADLINE: Duration = Duration::from_secs(60);
const PR_LIMIT: Duration = Duration::from_secs(100);
const PR_BYTES: usize = 64 * 1024;
const PR_LINE: usize = 256;

#[derive(Debug, PartialEq, Eq)]
enum Wanted {
    One(LogTarget),
    Pr(u64),
}

/// What the route needs: the meta dir of the log cache and the shared gate.
#[derive(Clone)]
pub(crate) struct CiHandle {
    meta: PathBuf,
    gate: Arc<RateGate>,
}

impl std::fmt::Debug for CiHandle {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("CiHandle").finish_non_exhaustive()
    }
}

impl CiHandle {
    /// `meta` holds the log cache.
    #[must_use]
    pub(crate) const fn new(meta: PathBuf, gate: Arc<RateGate>) -> Self {
        Self { meta, gate }
    }
}

fn text_of<'a>(body: &'a Value, key: &str) -> Option<&'a str> {
    body.get(key)?.as_str()
}

/// The slug and target of a body, or why it is not a request.
fn parse(body: &[u8]) -> Result<(String, Wanted), &'static str> {
    let value: Value = serde_json::from_slice(body).or(Err("body must be a JSON request"))?;
    if !value.is_object() {
        return Err("body must be a JSON object");
    }
    let slug = text_of(&value, "slug")
        .filter(|text| text.parse::<RepoSlug>().is_ok())
        .ok_or("slug must be owner/name")?;
    let mut named = ["job", "run", "pr"]
        .into_iter()
        .filter(|key| value.get(key).is_some());
    let (Some(key), None) = (named.next(), named.next()) else {
        return Err("give exactly one of job, run and pr");
    };
    let id = text_of(&value, key)
        .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or("job, run and pr are numeric ids")?;
    let wanted = match key {
        "job" => Wanted::One(LogTarget::Job(id.to_owned())),
        "run" => Wanted::One(LogTarget::Run(id.to_owned())),
        _ => Wanted::Pr(id.parse().or(Err("job, run and pr are numeric ids"))?),
    };

    Ok((slug.to_owned(), wanted))
}

fn failure(err: &LogError) -> Value {
    let mut out = Map::new();
    out.insert("ok".to_owned(), Value::Bool(false));
    out.insert("reason".to_owned(), Value::from(err.reason.clone()));
    if err.paused {
        out.insert("paused".to_owned(), Value::Bool(true));
    }

    Value::Object(out)
}

fn gated(
    meta: &Path,
    gate: &RateGate,
    slug: &str,
    target: &LogTarget,
) -> Result<Fetched, LogError> {
    let paused = || gate.message();
    let found = (CI.runs.log)(meta, slug, target, &paused);
    // a failure that reads as a rate limit pauses the gate for everyone
    if let Err(err) = &found
        && err.paused
    {
        let _seen = gate.observe(&err.reason, RateBudget::Core);
    }

    found
}

fn refused(reason: &str) -> Reply {
    Reply::json(200, &json!({ "ok": false, "reason": reason }))
}

fn capped(text: String) -> String {
    if text.len() <= PR_BYTES {
        return text;
    }
    let mut kept = String::new();
    for line in text.lines() {
        kept.push_str(line.split_at(line.floor_char_boundary(PR_LINE)).0);
        kept.push('\n');
    }
    kept.truncate(kept.floor_char_boundary(PR_BYTES));
    kept.push_str("\n[cut at 64 KiB]\n");

    kept
}

fn unread() -> LogError {
    LogError {
        reason: "not read, the time limit is reached".to_owned(),
        paused: false,
    }
}

fn within(
    left: Duration,
    work: impl FnOnce() -> Result<Fetched, LogError> + Send + 'static,
) -> Result<Fetched, LogError> {
    if left.is_zero() {
        return Err(unread());
    }
    let (send, found) = mpsc::channel();
    std::thread::spawn(move || send.send(work()).unwrap_or_default());

    found.recv_timeout(left).unwrap_or_else(|_| Err(unread()))
}

fn failed_text(meta: &Path, gate: &Arc<RateGate>, slug: &str, view: &Value, number: u64) -> String {
    let started = Instant::now();

    ob_provider_github_run::failed_log(view, number, CI.runs, &|target| {
        let (meta, gate) = (meta.to_path_buf(), Arc::clone(gate));
        let (slug, target) = (slug.to_owned(), target.clone());

        within(PR_DEADLINE.saturating_sub(started.elapsed()), move || {
            gated(&meta, &gate, &slug, &target)
        })
    })
}

async fn pr_log(handle: &CiHandle, batch: &BatchHandle, slug: String, number: u64) -> Reply {
    let meta = handle.meta.clone();
    let gate = Arc::clone(&handle.gate);
    let checks = batch.read(slug.clone(), number);
    let read = async move {
        let found: Value = serde_json::from_str(&checks.await.body).unwrap_or_default();
        let Some(view) = found.get("view").filter(|view| view.is_object()).cloned() else {
            let why = text_of(&found, "error").unwrap_or("could not read the PR's checks");

            return refused(why);
        };

        tokio::task::spawn_blocking(move || failed_text(&meta, &gate, &slug, &view, number))
            .await
            .map_or_else(
                |_| Reply::json(502, &json!({ "error": "log read aborted" })),
                |text| Reply::json(200, &json!({ "ok": true, "text": capped(text) })),
            )
    };

    tokio::time::timeout(PR_LIMIT, read)
        .await
        .unwrap_or_else(|_| refused("the log read took too long"))
}

pub(crate) async fn answer(handle: &CiHandle, batch: Option<&BatchHandle>, body: &[u8]) -> Reply {
    let (slug, target) = match parse(body) {
        Ok((slug, Wanted::One(target))) => (slug, target),
        Ok((slug, Wanted::Pr(number))) => {
            return match batch {
                Some(batch) => pr_log(handle, batch, slug, number).await,
                None => refused("this server cannot read checks"),
            };
        }
        Err(problem) => return Reply::json(400, &json!({ "error": problem })),
    };
    let meta = handle.meta.clone();
    let gate = Arc::clone(&handle.gate);
    let read = tokio::task::spawn_blocking(move || gated(&meta, &gate, &slug, &target)).await;

    match read {
        Ok(Ok(found)) => {
            let mut out = Map::new();
            out.insert("ok".to_owned(), Value::Bool(true));
            out.insert("sections".to_owned(), json!(found.sections));
            out.insert("cached".to_owned(), Value::Bool(found.cached));
            out.insert("live".to_owned(), Value::Bool(found.live));
            if let Some(conclusion) = found.conclusion {
                out.insert("conclusion".to_owned(), Value::from(conclusion));
            }

            Reply::json(200, &Value::Object(out))
        }
        Ok(Err(err)) => Reply::json(200, &failure(&err)),
        Err(_) => Reply::json(502, &json!({ "error": "log read aborted" })),
    }
}

#[cfg(test)]
mod tests {
    use ob_ghcli::system_clock;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("{", "body must be a JSON request")]
    #[case("[]", "body must be a JSON object")]
    #[case(r#"{"slug":"nope","job":"1"}"#, "slug must be owner/name")]
    #[case(r#"{"slug":"o/r"}"#, "give exactly one of job, run and pr")]
    #[case(
        r#"{"slug":"o/r","job":"1","run":"2"}"#,
        "give exactly one of job, run and pr"
    )]
    #[case(r#"{"slug":"o/r","job":"x"}"#, "job, run and pr are numeric ids")]
    #[case(r#"{"slug":"o/r","run":7}"#, "job, run and pr are numeric ids")]
    fn a_body_that_is_no_request_is_a_400(#[case] body: &str, #[case] problem: &str) {
        assert_eq!(parse(body.as_bytes()).err(), Some(problem));
    }

    #[test]
    fn a_request_names_one_target() {
        assert_eq!(
            parse(br#"{"slug":"o/r","run":"42"}"#).ok(),
            Some((
                "o/r".to_owned(),
                Wanted::One(LogTarget::Run("42".to_owned()))
            ))
        );
    }

    fn handle(meta: &Path) -> CiHandle {
        CiHandle::new(meta.to_path_buf(), Arc::new(RateGate::new(system_clock())))
    }

    #[tokio::test]
    async fn a_cached_job_log_is_served_without_gh() {
        let dir = std::env::temp_dir().join(format!("obd-ci-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("ci-logs")).unwrap_or_default();
        std::fs::write(
            dir.join("ci-logs").join("o_r_job-5.json"),
            r#"{"v":1,"sections":[{"job":"build","step":"test","lines":["boom"],"total":9}]}"#,
        )
        .unwrap_or_default();

        let got = answer(&handle(&dir), None, br#"{"slug":"o/r","job":"5"}"#).await;
        let body: Value = serde_json::from_str(&got.body).unwrap_or_default();

        assert_eq!(got.status, 200);
        assert_eq!(
            body,
            json!({
                "ok": true,
                "sections": [{ "job": "build", "step": "test", "lines": ["boom"], "total": 9 }],
                "cached": true,
                "live": false,
            })
        );
        drop(std::fs::remove_dir_all(&dir));
    }

    #[tokio::test]
    async fn a_pause_answers_without_calling_github() {
        let dir = std::env::temp_dir().join(format!("obd-ci-paused-{}", std::process::id()));
        let gate = Arc::new(RateGate::new(system_clock()));
        let _seen = gate.observe("API rate limit exceeded", RateBudget::Core);
        let paused = gate.message().unwrap_or_default();
        let handle = CiHandle::new(dir, gate);

        for body in [r#"{"slug":"o/r","job":"6"}"#, r#"{"slug":"o/r","run":"6"}"#] {
            let got = answer(&handle, None, body.as_bytes()).await;
            let said: Value = serde_json::from_str(&got.body).unwrap_or_default();

            assert_eq!(
                (got.status, said),
                (
                    200,
                    json!({ "ok": false, "reason": paused, "paused": true })
                )
            );
        }
    }

    #[tokio::test]
    async fn a_pr_log_reads_only_the_failed_jobs() {
        let dir = std::env::temp_dir().join(format!("obd-ci-pr-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("ci-logs")).unwrap_or_default();
        std::fs::write(
            dir.join("ci-logs").join("o_r_job-5.json"),
            r#"{"v":1,"sections":[{"job":"build","step":"test","lines":["boom"],"total":1}]}"#,
        )
        .unwrap_or_default();
        let batch = BatchHandle::answering(json!({ "view": { "statusCheckRollup": [
            { "__typename": "CheckRun", "name": "test", "status": "COMPLETED", "conclusion": "FAILURE",
              "detailsUrl": "https://github.com/o/r/actions/runs/4/job/5" },
            { "__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "SUCCESS",
              "detailsUrl": "https://github.com/o/r/actions/runs/4/job/6" },
        ] } }));

        let got = answer(&handle(&dir), Some(&batch), br#"{"slug":"o/r","pr":"7"}"#).await;
        let body: Value = serde_json::from_str(&got.body).unwrap_or_default();
        let text = text_of(&body, "text").unwrap_or_default();

        assert!(text.starts_with("check 'test' [cached]\n"), "{text}");
        assert!(text.contains("boom") && !text.contains("lint"), "{text}");
        drop(std::fs::remove_dir_all(&dir));
    }

    #[test]
    fn a_long_log_is_cut_at_the_cap() {
        let got = capped("x\n".repeat(PR_BYTES));

        assert_eq!(got.len(), PR_BYTES + "\n[cut at 64 KiB]\n".len());
    }

    #[test]
    fn a_huge_line_does_not_push_out_the_lines_after_it() {
        let got = capped(format!("{}\nlast error\n", "é".repeat(PR_BYTES)));

        assert_eq!(
            got,
            format!("{}\nlast error\n\n[cut at 64 KiB]\n", "é".repeat(128))
        );
    }

    #[test]
    fn a_fetch_that_hangs_is_given_up_at_the_time_left() {
        let (never, blocked) = mpsc::channel::<()>();

        let got = within(Duration::from_millis(10), move || {
            blocked.recv().unwrap_or_default();
            Err(unread())
        });

        assert_eq!(
            got.map_err(|err| err.reason),
            Err("not read, the time limit is reached".to_owned())
        );
        drop(never);
    }
}
