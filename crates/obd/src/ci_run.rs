//! `POST /ci/logs` answered in obd (port of `ciLogsRoute` in `src/server.ts` and `parseLogsRequest` and `fetchLogs` in `src/ci-logs.ts`).
//!
//! The body is `{slug, job}` or `{slug, run}` (one id, digits). The reply is `{ok: true, sections, cached, live, conclusion?}` or
//! `{ok: false, reason, paused?}`, always 200; a body that is not a request is a 400. Logs come from `ob_gh::fetch_gated` behind the
//! shared rate gate: a pause answers without calling GitHub (a cached job log is still served), and a failure that reads as a rate
//! limit pauses the gate. `gh` runs on a blocking thread.

use std::path::PathBuf;
use std::sync::Arc;

use ob_gh::LogTarget;
use ob_gh::{LogError, LogStore, RateBudget, RateGate, fetch_gated};
use serde_json::{Map, Value, json};

use crate::context_run::is_slug;
use crate::handler::Reply;

/// The path of the route.
pub(crate) const ROUTE: &str = "/ci/logs";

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
    /// The route over the log cache under `meta`.
    #[must_use]
    pub(crate) const fn new(meta: PathBuf, gate: Arc<RateGate>) -> Self {
        Self { meta, gate }
    }
}

fn text_of<'a>(body: &'a Value, key: &str) -> Option<&'a str> {
    body.get(key)?.as_str()
}

/// The slug and target of a body, or why it is not a request.
fn parse(body: &[u8]) -> Result<(String, LogTarget), &'static str> {
    let value: Value = serde_json::from_slice(body).or(Err("body must be a JSON request"))?;
    if !value.is_object() {
        return Err("body must be a JSON object");
    }
    let slug = text_of(&value, "slug")
        .filter(|text| is_slug(text))
        .ok_or("slug must be owner/name")?;
    if value.get("job").is_none() == value.get("run").is_none() {
        return Err("give exactly one of job and run");
    }
    let is_job = value.get("job").is_some();
    let id = text_of(&value, if is_job { "job" } else { "run" })
        .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or("job and run are numeric ids")?;

    Ok((
        slug.to_owned(),
        if is_job {
            LogTarget::Job(id.to_owned())
        } else {
            LogTarget::Run(id.to_owned())
        },
    ))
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

/// Answer one `POST /ci/logs`.
pub(crate) async fn answer(handle: &CiHandle, body: &[u8]) -> Reply {
    let (slug, target) = match parse(body) {
        Ok(found) => found,
        Err(problem) => return Reply::json(400, &json!({ "error": problem })),
    };
    let meta = handle.meta.clone();
    let gate = Arc::clone(&handle.gate);
    let read = tokio::task::spawn_blocking(move || {
        let paused = || gate.message();
        let found = fetch_gated(&LogStore::new(&meta), &slug, &target, &paused);
        // a failure that reads as a rate limit pauses the gate for everyone
        if let Err(err) = &found
            && err.paused
        {
            let _seen = gate.observe(&err.reason, RateBudget::Core);
        }

        found
    })
    .await;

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
    use ob_gh::system_clock;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("{", "body must be a JSON request")]
    #[case("[]", "body must be a JSON object")]
    #[case(r#"{"slug":"nope","job":"1"}"#, "slug must be owner/name")]
    #[case(r#"{"slug":"o/r"}"#, "give exactly one of job and run")]
    #[case(
        r#"{"slug":"o/r","job":"1","run":"2"}"#,
        "give exactly one of job and run"
    )]
    #[case(r#"{"slug":"o/r","job":"x"}"#, "job and run are numeric ids")]
    #[case(r#"{"slug":"o/r","run":7}"#, "job and run are numeric ids")]
    fn a_body_that_is_no_request_is_a_400(#[case] body: &str, #[case] problem: &str) {
        assert_eq!(parse(body.as_bytes()).err(), Some(problem));
    }

    #[test]
    fn a_request_names_one_target() {
        assert_eq!(
            parse(br#"{"slug":"o/r","run":"42"}"#).ok(),
            Some(("o/r".to_owned(), LogTarget::Run("42".to_owned())))
        );
    }

    fn handle(meta: &std::path::Path) -> CiHandle {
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

        let got = answer(&handle(&dir), br#"{"slug":"o/r","job":"5"}"#).await;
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
            let got = answer(&handle, body.as_bytes()).await;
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
}
