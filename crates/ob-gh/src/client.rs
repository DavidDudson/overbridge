//! One pooled HTTP client for GitHub's GraphQL and REST APIs, behind the [`RateGate`].

pub use ob_prlist::RestReply;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use ob_meter::gh::{Resource, Spend, ledger};
use serde_json::{Value, json};
use tokio::process::Command;

use crate::rate::{Observed, RateBudget, RateGate};
use ob_time::parse_utc;

const RATE_LIMIT_QUERY: &str = "query{rateLimit{remaining resetAt}}";

/// Where the API token comes from.
#[derive(Debug, Clone)]
pub enum Token {
    /// Read once from `gh auth token` when the client is built. The only `gh` spawn the client ever makes.
    GhCli,
    /// A token the caller already holds.
    Fixed(String),
}

/// How to reach GitHub.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// API root without a trailing slash (`https://api.github.com`; a stub's address in tests).
    pub api_base: String,
    /// Where the token comes from.
    pub token: Token,
    /// Limit for opening a connection.
    pub connect_timeout: Duration,
    /// Limit for one request, reply included.
    pub request_timeout: Duration,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            api_base: "https://api.github.com".into(),
            token: Token::GhCli,
            connect_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(30),
        }
    }
}

/// Why a call failed.
#[derive(Debug, Clone, thiserror::Error)]
pub enum GhError {
    /// The rate gate is paused, so no request was sent.
    #[error("{0}")]
    Paused(String),
    /// GitHub answered with a rate limit; the gate is now paused.
    #[error("{0}")]
    RateLimited(String),
    /// A non-success HTTP status.
    #[error("GitHub returned HTTP {status}: {body}")]
    Http {
        /// The status code.
        status: u16,
        /// The start of the reply body.
        body: String,
    },
    /// A GraphQL reply carrying errors and no data.
    #[error("GraphQL error: {0}")]
    GraphQl(String),
    /// The request did not complete (connect, timeout, TLS).
    #[error("GitHub request failed: {0}")]
    Transport(String),
    /// The reply was not the JSON expected.
    #[error("GitHub reply unreadable: {0}")]
    Parse(String),
    /// `gh auth token` gave no token.
    #[error("no GitHub token: {0}")]
    Token(String),
}

/// What the client has spent, for the job meter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientStats {
    /// Requests sent.
    pub requests: u64,
    /// `gh` processes spawned (the token read; zero for reads).
    pub gh_spawns: u64,
}

#[derive(Debug)]
struct Inner {
    http: reqwest::Client,
    base: String,
    token: String,
    gate: Arc<RateGate>,
    requests: AtomicU64,
    gh_spawns: AtomicU64,
}

/// The GitHub client. Cheap to clone; clones share one connection pool and one gate.
#[derive(Debug, Clone)]
pub struct GhClient {
    inner: Arc<Inner>,
    /// Who the ledger charges; the process's name when unset.
    caller: Option<&'static str>,
}

struct Raw {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

/// Text to test for a rate limit: a failed reply's body, a success's `errors` only, so data such as a PR body
/// never pauses the gate.
fn limit_text(raw: &Raw) -> Option<String> {
    if !(200..300).contains(&raw.status) {
        return (raw.status != 304).then(|| raw.body.clone());
    }
    let value: Value = serde_json::from_str(&raw.body).ok()?;
    let errors = value.get("errors")?.as_array()?;
    (!errors.is_empty()).then(|| Value::Array(errors.clone()).to_string())
}

fn cut(text: &str) -> String {
    text.chars().take(300).collect()
}

async fn gh_auth_token(timeout: Duration) -> Result<String, GhError> {
    let run = Command::new("gh")
        .args(["auth", "token"])
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(timeout, run)
        .await
        .ok()
        .ok_or_else(|| GhError::Token("gh auth token timed out".into()))?
        .map_err(|entry| GhError::Token(entry.to_string()))?;
    let token = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if out.status.success() && !token.is_empty() {
        Ok(token)
    } else {
        Err(GhError::Token(cut(
            String::from_utf8_lossy(&out.stderr).trim()
        )))
    }
}

impl GhClient {
    /// Build the client and read the token; reads then spawn nothing.
    ///
    /// # Errors
    /// `GhError::Token` when `gh auth token` fails, `GhError::Transport` when the HTTP client cannot be built.
    pub async fn connect(config: ClientConfig, gate: Arc<RateGate>) -> Result<Self, GhError> {
        let gh_spawns = AtomicU64::new(0);
        let token = match config.token {
            Token::Fixed(ticket) => ticket,
            Token::GhCli => {
                let token = gh_auth_token(config.request_timeout).await;
                gh_spawns.fetch_add(1, Ordering::Relaxed);
                token?
            }
        };
        let http = reqwest::Client::builder()
            .user_agent(concat!("overbridge/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(config.connect_timeout)
            .timeout(config.request_timeout)
            .pool_idle_timeout(Duration::from_secs(90))
            .tcp_keepalive(Duration::from_secs(30))
            .http2_keep_alive_interval(Duration::from_secs(30))
            .http2_keep_alive_timeout(Duration::from_secs(10))
            .http2_keep_alive_while_idle(true)
            .build()
            .map_err(|entry| GhError::Transport(entry.to_string()))?;
        Ok(Self {
            caller: None,
            inner: Arc::new(Inner {
                http,
                base: config.api_base.trim_end_matches('/').to_owned(),
                token,
                gate,
                requests: AtomicU64::new(0),
                gh_spawns,
            }),
        })
    }

    /// The rate gate every reply is fed to.
    #[must_use]
    pub fn gate(&self) -> &Arc<RateGate> {
        &self.inner.gate
    }

    /// The same client, its requests charged to `caller`.
    #[must_use]
    pub fn for_caller(&self, caller: &'static str) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            caller: Some(caller),
        }
    }

    fn charge(&self, resource: Resource, raw: &Raw) {
        let searched = raw
            .headers
            .iter()
            .any(|(key, val)| key == "x-ratelimit-resource" && val == "search");
        let points = match resource {
            Resource::GraphQl => serde_json::from_str::<Value>(&raw.body)
                .ok()
                .and_then(|reply| reply.pointer("/data/rateLimit/cost")?.as_u64())
                .unwrap_or(1),
            Resource::Core | Resource::Search => u64::from(raw.status != 304),
        };
        ledger().add(
            self.caller.unwrap_or_else(ob_meter::gh::caller),
            if searched { Resource::Search } else { resource },
            Spend {
                requests: 1,
                points,
            },
        );
    }

    /// What the client has spent so far.
    #[must_use]
    pub fn stats(&self) -> ClientStats {
        ClientStats {
            requests: self.inner.requests.load(Ordering::Relaxed),
            gh_spawns: self.inner.gh_spawns.load(Ordering::Relaxed),
        }
    }

    /// `spends` is the budget the request is charged to; `None` for one GitHub does not count.
    async fn send(
        &self,
        req: reqwest::RequestBuilder,
        spends: Option<Resource>,
    ) -> Result<Raw, GhError> {
        self.inner.requests.fetch_add(1, Ordering::Relaxed);
        let res = req
            .bearer_auth(&self.inner.token)
            .send()
            .await
            .map_err(|entry| GhError::Transport(entry.to_string()))?;
        let status = res.status().as_u16();
        let headers = res
            .headers()
            .iter()
            .filter_map(|(key, val)| Some((key.as_str().to_owned(), val.to_str().ok()?.to_owned())))
            .collect();
        let body = res
            .text()
            .await
            .map_err(|entry| GhError::Transport(entry.to_string()))?;
        let raw = Raw {
            status,
            headers,
            body,
        };
        if let Some(resource) = spends {
            self.charge(resource, &raw);
        }
        Ok(raw)
    }

    /// Refuse while the gate holds this budget back, unless this is the one forced refresh a pause lets through.
    fn check_open(&self, budget: RateBudget, forced: bool) -> Result<(), GhError> {
        let gate = &self.inner.gate;
        let message = match budget {
            RateBudget::Core => gate.rest_message(),
            RateBudget::GraphQl | RateBudget::Unknown => gate.message(),
        };
        match message {
            Some(msg) if !(forced && gate.allow_forced()) => Err(GhError::Paused(msg)),
            _ => Ok(()),
        }
    }

    /// Feed a reply to the gate. A rate limit pauses it, reads the real reset and returns the error to give back.
    async fn observe(&self, raw: &Raw, budget: RateBudget) -> Option<GhError> {
        let text = limit_text(raw)?;
        match self.inner.gate.observe(&text, budget) {
            Observed::Clear => None,
            Observed::Limited { first } => {
                if let Some(began) = first
                    && let Some(reset) = self.lookup_reset().await
                {
                    self.inner.gate.apply_reset(began, reset);
                }
                let message = self.inner.gate.message().unwrap_or_else(|| cut(&raw.body));
                Some(GhError::RateLimited(message))
            }
        }
    }

    /// Only GraphQL replies carry the GraphQL points reading; a REST reply's headers describe the core budget.
    fn note_headers(&self, raw: &Raw) {
        let find = |name: &str| {
            raw.headers
                .iter()
                .find(|(key, _)| key == name)
                .and_then(|(_, val)| val.parse::<u64>().ok())
        };
        if let (Some(left), Some(reset)) =
            (find("x-ratelimit-remaining"), find("x-ratelimit-reset"))
        {
            self.inner
                .gate
                .note_points(left, reset.saturating_mul(1000));
        }
    }

    /// Run a GraphQL query; returns the whole reply (`data` and any `errors`).
    /// `forced` is the user's refresh: the first one per pause is let through.
    ///
    /// # Errors
    /// `Paused` (nothing sent) while the gate is paused; `RateLimited` when this reply paused it; `Http`,
    /// `GraphQl` (errors and no data), `Transport` and `Parse` otherwise.
    pub async fn graphql(
        &self,
        query: &str,
        variables: &Value,
        forced: bool,
    ) -> Result<Value, GhError> {
        self.check_open(RateBudget::GraphQl, forced)?;
        let req = self
            .inner
            .http
            .post(format!("{}/graphql", self.inner.base))
            .json(&json!({ "query": query, "variables": variables }));
        let raw = self.send(req, Some(Resource::GraphQl)).await?;
        self.note_headers(&raw);
        if let Some(limited) = self.observe(&raw, RateBudget::GraphQl).await {
            return Err(limited);
        }
        if !(200..300).contains(&raw.status) {
            return Err(GhError::Http {
                status: raw.status,
                body: cut(&raw.body),
            });
        }
        let value: Value =
            serde_json::from_str(&raw.body).map_err(|entry| GhError::Parse(entry.to_string()))?;
        if let Some(rate) = value.pointer("/data/rateLimit")
            && let (Some(left), Some(reset)) = (
                rate.get("remaining").and_then(Value::as_u64),
                rate.get("resetAt")
                    .and_then(Value::as_str)
                    .and_then(parse_utc),
            )
        {
            self.inner.gate.note_points(left, reset);
        }
        let has_data = value.get("data").is_some_and(|data| !data.is_null());
        match value.get("errors").and_then(Value::as_array) {
            Some(errors) if !has_data && !errors.is_empty() => {
                let first = errors
                    .first()
                    .and_then(|entry| entry.get("message"))
                    .and_then(Value::as_str);
                Err(GhError::GraphQl(
                    first.unwrap_or("unknown error").to_owned(),
                ))
            }
            _ => Ok(value),
        }
    }

    /// GET a REST path (`/notifications`) with extra headers such as `If-None-Match`; any status is returned,
    /// but a rate limit is an error.
    ///
    /// # Errors
    /// `Paused`, `RateLimited` and `Transport`.
    pub async fn rest_get(
        &self,
        path: &str,
        headers: &[(&str, &str)],
        forced: bool,
    ) -> Result<RestReply, GhError> {
        self.check_open(RateBudget::Core, forced)?;
        let mut req = self.inner.http.get(format!("{}{path}", self.inner.base));
        if !headers
            .iter()
            .any(|(key, _)| key.eq_ignore_ascii_case("accept"))
        {
            req = req.header("accept", "application/vnd.github+json");
        }
        for (key, val) in headers {
            req = req.header(*key, *val);
        }
        let raw = self.send(req, Some(Resource::Core)).await?;
        if let Some(limited) = self.observe(&raw, RateBudget::Core).await {
            return Err(limited);
        }
        Ok(RestReply {
            status: raw.status,
            headers: raw.headers,
            body: raw.body,
        })
    }

    /// The earlier reset of the used-up GraphQL and REST budgets. Skips the gate, already paused. GraphQL's comes from its
    /// `rateLimit` field: REST can show GraphQL points left while GraphQL refuses every call.
    async fn lookup_reset(&self) -> Option<u64> {
        let (gql, rest) = tokio::join!(self.graphql_reset(), self.rest_reset());
        gql.into_iter().chain(rest).min()
    }

    async fn graphql_reset(&self) -> Option<u64> {
        let req = self
            .inner
            .http
            .post(format!("{}/graphql", self.inner.base))
            .json(&json!({ "query": RATE_LIMIT_QUERY }));
        let raw = self.send(req, Some(Resource::GraphQl)).await.ok()?;
        let val: Value = serde_json::from_str(&raw.body).ok()?;
        let rate = val.pointer("/data/rateLimit")?;
        (rate.get("remaining")?.as_u64()? == 0)
            .then(|| parse_utc(rate.get("resetAt")?.as_str()?))
            .flatten()
    }

    async fn rest_reset(&self) -> Option<u64> {
        let req = self
            .inner
            .http
            .get(format!("{}/rate_limit", self.inner.base));
        let raw = self.send(req, None).await.ok()?;
        let val: Value = serde_json::from_str(&raw.body).ok()?;
        val.get("resources")?
            .as_object()?
            .iter()
            .filter(|(name, _)| name.as_str() != "graphql")
            .filter(|(_, result)| result.get("remaining").and_then(Value::as_u64) == Some(0))
            .filter_map(|(_, result)| result.get("reset")?.as_u64())
            .filter(|&state| state > 0)
            .min()
            .map(|state| state.saturating_mul(1000))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::testkit::{Reply, Request, Stub};

    const RESET_S: u64 = 1_797_330_615;

    fn gate(now: &Arc<AtomicU64>) -> Arc<RateGate> {
        let now = Arc::clone(now);
        Arc::new(RateGate::new(Arc::new(move || now.load(Ordering::SeqCst))))
    }

    fn rate_limited_reply(result: &Request) -> Reply {
        if result.path == "/rate_limit" {
            Reply::json(
                200,
                &format!(
                    r#"{{"resources":{{"core":{{"remaining":0,"reset":{RESET_S}}},"graphql":{{"remaining":9,"reset":1}}}}}}"#
                ),
            )
        } else if result.body.contains("rateLimit{remaining") {
            Reply::json(
                200,
                r#"{"data":{"rateLimit":{"remaining":0,"resetAt":"2030-01-01T00:00:00Z"}}}"#,
            )
        } else {
            Reply::json(
                403,
                r#"{"message":"API rate limit exceeded for user ID 1"}"#,
            )
        }
    }

    fn graphql_error_reply(result: &Request) -> Reply {
        if result.body.contains("partial") {
            Reply::json(
                200,
                r#"{"data":{"a":null},"errors":[{"message":"not found"}]}"#,
            )
        } else {
            Reply::json(200, r#"{"data":null,"errors":[{"message":"bad query"}]}"#)
        }
    }

    fn conditional_reply(result: &Request) -> Reply {
        if result.header("if-none-match") == Some("\"e1\"") {
            Reply::json(304, "").with("x-poll-interval", "60")
        } else {
            Reply::json(200, "[]").with("etag", "\"e1\"")
        }
    }

    async fn client(stub: &Stub, gate: Arc<RateGate>) -> GhClient {
        let config = ClientConfig {
            api_base: stub.url(),
            token: Token::Fixed("tok".into()),
            ..ClientConfig::default()
        };
        GhClient::connect(config, gate).await.unwrap()
    }

    fn ok_data() -> Reply {
        Reply::json(200, r#"{"data":{"viewer":{"login":"a"}}}"#)
    }

    #[tokio::test]
    async fn a_burst_of_reads_shares_one_connection_and_spawns_no_gh() {
        let stub = Stub::start(|_| ok_data()).await;
        let now = Arc::new(AtomicU64::new(1));
        let ch = client(&stub, gate(&now)).await;
        for _ in 0..20 {
            let val = ch
                .graphql("query{viewer{login}}", &json!({}), false)
                .await
                .unwrap();
            assert_eq!(val["data"]["viewer"]["login"], "a");
        }
        assert_eq!(stub.connections(), 1);
        assert_eq!(
            ch.stats(),
            ClientStats {
                requests: 20,
                gh_spawns: 0
            }
        );
        assert_eq!(
            stub.requests()[0].header("authorization"),
            Some("Bearer tok")
        );
    }

    #[tokio::test]
    async fn each_read_is_charged_to_its_caller_and_resource() {
        let stub = Stub::start(|_| ok_data()).await;
        let ch = client(&stub, gate(&Arc::new(AtomicU64::new(1))))
            .await
            .for_caller("charge test");

        ch.graphql("q", &json!({}), false).await.unwrap();
        ch.graphql("q", &json!({}), false).await.unwrap();
        ch.rest_get("/repos/a/b", &[], false).await.unwrap();

        let rows: Vec<_> = ledger()
            .drain()
            .into_iter()
            .filter(|row| row.caller == "charge test")
            .map(|row| (row.resource, row.spend.requests, row.spend.points))
            .collect();
        assert_eq!(rows, [(Resource::GraphQl, 2, 2), (Resource::Core, 1, 1)]);
    }

    #[tokio::test]
    async fn a_rate_limit_pauses_reads_until_the_reset_github_reports() {
        let stub = Stub::start(rate_limited_reply).await;
        let now = Arc::new(AtomicU64::new(RESET_S * 1000 - 600_000));
        let group = gate(&now);
        let ch = client(&stub, Arc::clone(&group)).await;
        let err = ch.graphql("query{x}", &json!({}), false).await.unwrap_err();
        assert!(matches!(err, GhError::RateLimited(_)), "{err:?}");
        assert_eq!(group.stats().until_ms, Some(RESET_S * 1000));
        let sent = stub.requests().len();
        let err = ch.graphql("query{x}", &json!({}), false).await.unwrap_err();
        assert!(matches!(err, GhError::Paused(_)), "{err:?}");
        assert_eq!(stub.requests().len(), sent);
    }

    #[tokio::test]
    async fn data_that_mentions_a_rate_limit_does_not_pause() {
        let stub = Stub::start(|_| {
            Reply::json(
                200,
                r#"{"data":{"pr":{"body":"fixes errors when API rate limit exceeded"}}}"#,
            )
        })
        .await;
        let group = gate(&Arc::new(AtomicU64::new(1)));
        let ch = client(&stub, Arc::clone(&group)).await;
        ch.graphql("q", &json!({}), false).await.unwrap();
        assert_eq!(group.message(), None);
    }

    #[tokio::test]
    async fn a_rest_reply_never_sets_the_graphql_points_reading() {
        let stub = Stub::start(|_| {
            Reply::json(200, "[]")
                .with("x-ratelimit-remaining", "3")
                .with("x-ratelimit-reset", "4102444800")
        })
        .await;
        let group = gate(&Arc::new(AtomicU64::new(1)));
        let ch = client(&stub, Arc::clone(&group)).await;
        ch.rest_get("/notifications", &[], false).await.unwrap();
        assert_eq!(group.hold(300), None);
    }

    #[tokio::test]
    async fn a_forced_read_gets_through_a_pause_once() {
        let stub = Stub::start(|_| Reply::json(403, "API rate limit exceeded")).await;
        let now = Arc::new(AtomicU64::new(1_000_000));
        let ch = client(&stub, gate(&now)).await;
        ch.graphql("q", &json!({}), false).await.unwrap_err();
        let first = ch.graphql("q", &json!({}), true).await.unwrap_err();
        let second = ch.graphql("q", &json!({}), true).await.unwrap_err();
        assert!(matches!(first, GhError::RateLimited(_)), "{first:?}");
        assert!(matches!(second, GhError::Paused(_)), "{second:?}");
    }

    #[tokio::test]
    async fn graphql_errors_without_data_fail_and_partial_data_passes() {
        let stub = Stub::start(graphql_error_reply).await;
        let ch = client(&stub, gate(&Arc::new(AtomicU64::new(1)))).await;
        assert_eq!(
            ch.graphql("partial", &json!({}), false).await.unwrap()["errors"][0]["message"],
            "not found"
        );
        let err = ch.graphql("broken", &json!({}), false).await.unwrap_err();
        assert_eq!(err.to_string(), "GraphQL error: bad query");
    }

    #[tokio::test]
    async fn points_in_a_reply_feed_the_soft_hold() {
        let stub = Stub::start(|_| {
            Reply::json(
                200,
                r#"{"data":{"rateLimit":{"remaining":12,"resetAt":"2030-01-01T00:00:00Z"}}}"#,
            )
        })
        .await;
        let group = gate(&Arc::new(AtomicU64::new(1)));
        let ch = client(&stub, Arc::clone(&group)).await;
        ch.graphql("q", &json!({}), false).await.unwrap();
        assert_eq!(group.hold(300).map(|handle| handle.hard), Some(false));
    }

    #[tokio::test]
    async fn conditional_rest_reads_return_304_and_headers() {
        let stub = Stub::start(conditional_reply).await;
        let ch = client(&stub, gate(&Arc::new(AtomicU64::new(1)))).await;
        let first = ch.rest_get("/notifications", &[], false).await.unwrap();
        assert_eq!((first.status, first.header("ETag")), (200, Some("\"e1\"")));
        let second = ch
            .rest_get("/notifications", &[("if-none-match", "\"e1\"")], false)
            .await
            .unwrap();
        assert_eq!(
            (second.status, second.header("x-poll-interval")),
            (304, Some("60"))
        );
    }

    #[tokio::test]
    async fn a_slow_server_times_out_as_transport() {
        let stub = Stub::start(|_| Reply::json(200, "{}").delayed(2_000)).await;
        let config = ClientConfig {
            api_base: stub.url(),
            token: Token::Fixed("t".into()),
            request_timeout: Duration::from_millis(100),
            ..ClientConfig::default()
        };
        let ch = GhClient::connect(config, gate(&Arc::new(AtomicU64::new(1))))
            .await
            .unwrap();
        let err = ch.graphql("q", &json!({}), false).await.unwrap_err();
        assert!(matches!(err, GhError::Transport(_)), "{err:?}");
    }
}
