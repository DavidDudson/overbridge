//! `POST /refresh/silence` answered in obd.
//!
//! The mention scan of `overbridge silence refresh` (pure parts in `ob_gh::mention`). The body
//! names the URLs to scan, `{"urls": [...], "force": bool}`. The reply is `{"mentions": {url:
//! time}}`, or a 502 `{"error", "scanned": false}` the caller records as a failed scan (a 502
//! without `scanned` is the proxy's: the upstream is down). The caller decides which URLs are
//! watched and writes `mentions.json`. The scan shares the client and rate gate of the PR list
//! refresh, and the route exists only once [`crate::prlist_run::install`] has built them: otherwise
//! the TS server answers 404 and the caller scans itself.

use ob_automation::{Log, Note};
use std::pin::Pin;
use std::sync::Arc;

use ob_gh::{GraphQl, NotifSource, PrListService};
use serde_json::{Value, json};

use crate::handler::Reply;
use crate::prlist_run::LiveDeps;

/// The path of the route.
pub const ROUTE: &str = "/refresh/silence";

/// The largest request body: a few hundred URLs.
pub const BODY_MAX: usize = 1 << 20;

type Scanning = Pin<Box<dyn Future<Output = Reply> + Send>>;

/// The scan with its transport erased, so `Core` holds one type.
#[derive(Clone)]
pub struct SilenceHandle(Arc<dyn Fn(Vec<String>, bool) -> Scanning + Send + Sync>);

impl std::fmt::Debug for SilenceHandle {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("SilenceHandle").finish_non_exhaustive()
    }
}

impl SilenceHandle {
    /// The scan over the dependencies a PR list service already holds.
    #[must_use]
    pub fn new<Item: GraphQl + NotifSource>(
        service: PrListService<LiveDeps<Item>>,
        log: Log,
    ) -> Self {
        let log = Arc::new(log);
        Self(Arc::new(move |urls, force| {
            Box::pin(scan(service.clone(), Arc::clone(&log), urls, force))
        }))
    }
}

async fn scan<Item: GraphQl + NotifSource>(
    service: PrListService<LiveDeps<Item>>,
    log: Arc<Log>,
    urls: Vec<String>,
    force: bool,
) -> Reply {
    let found = service.deps().mentions(&urls, force).await;
    let why = found.as_ref().map_or_else(
        |error| format!("failed: {error}"),
        |_found| "read the PRs for mentions".to_owned(),
    );
    let noted = tokio::task::spawn_blocking(move || {
        log.note(&Note::idle(("silence", "mention-scan"), &why));
    });
    if let Err(err) = noted.await {
        tracing::warn!(error = %err, "silence: could not record the mention scan");
    }

    match found {
        Ok(found) => Reply::json(200, &json!({ "mentions": found })),
        Err(error) => Reply::json(502, &json!({ "error": error, "scanned": false })),
    }
}

/// The URLs and `force` of a request body; none when it is not `{"urls": [string, ...]}`.
#[must_use]
pub fn parse_body(bytes: &[u8]) -> Option<(Vec<String>, bool)> {
    let body: Value = serde_json::from_slice(bytes).ok()?;
    let urls = body
        .get("urls")?
        .as_array()?
        .iter()
        .map(|unit| unit.as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    let force = body.get("force").and_then(Value::as_bool).unwrap_or(false);
    Some((urls, force))
}

/// Answer one scan. A body that is not a URL list is a 400.
pub async fn answer(handle: &SilenceHandle, bytes: &[u8]) -> Reply {
    match parse_body(bytes) {
        Some((urls, force)) => (handle.0)(urls, force).await,
        None => Reply::json(400, &json!({ "error": "expected {\"urls\": [string]}" })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case(r#"{"urls":["a","b"]}"#, Some((vec!["a", "b"], false)))]
    #[case(r#"{"urls":[],"force":true}"#, Some((vec![], true)))]
    #[case(r#"{"urls":["a",1]}"#, None)]
    #[case(r#"{"url":"a"}"#, None)]
    #[case("nope", None)]
    fn the_body_is_a_list_of_urls(#[case] body: &str, #[case] want: Option<(Vec<&str>, bool)>) {
        let want = want.map(|(unit, file)| {
            (
                unit.into_iter().map(str::to_owned).collect::<Vec<_>>(),
                file,
            )
        });
        assert_eq!(parse_body(body.as_bytes()), want);
    }
}
