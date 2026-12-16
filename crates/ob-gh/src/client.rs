//! One pooled HTTP client for GitHub's GraphQL and REST APIs, behind the [`RateGate`].

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::process::Command;

use crate::rate::{Observed, RateBudget, RateGate};
use crate::time::parse_utc;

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
#[derive(Debug, thiserror::Error)]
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

/// A REST reply, read whatever its status (a conditional read answers 304).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestReply {
    /// HTTP status.
    pub status: u16,
    /// Header names lowercased, in the order received.
    pub headers: Vec<(String, String)>,
    /// The body text.
    pub body: String,
}

impl RestReply {
    /// The first header named `name` (any case).
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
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
}

struct Raw {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

/// The text to test for a rate limit: the whole body of a failed reply, but only the `errors` of a successful one, so
/// data that merely mentions a rate limit (a PR body, say) never pauses the gate.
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
        .map_err(|err| GhError::Token(err.to_string()))?;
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
    /// Build the client and read the token. After this, reads spawn nothing.
    ///
    /// # Errors
    /// `GhError::Token` when `gh auth token` fails, `GhError::Transport` when the HTTP client cannot be built.
    pub async fn connect(config: ClientConfig, gate: Arc<RateGate>) -> Result<Self, GhError> {
        let gh_spawns = AtomicU64::new(0);
        let token = match config.token {
            Token::Fixed(fixed) => fixed,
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
            .map_err(|err| GhError::Transport(err.to_string()))?;
        Ok(Self {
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

    /// What the client has spent so far.
    #[must_use]
    pub fn stats(&self) -> ClientStats {
        ClientStats {
            requests: self.inner.requests.load(Ordering::Relaxed),
            gh_spawns: self.inner.gh_spawns.load(Ordering::Relaxed),
        }
    }

    async fn send(&self, req: reqwest::RequestBuilder) -> Result<Raw, GhError> {
        self.inner.requests.fetch_add(1, Ordering::Relaxed);
        let res = req
            .bearer_auth(&self.inner.token)
            .send()
            .await
            .map_err(|err| GhError::Transport(err.to_string()))?;
        let status = res.status().as_u16();
        let headers = res
            .headers()
            .iter()
            .filter_map(|(key, value)| {
                Some((key.as_str().to_owned(), value.to_str().ok()?.to_owned()))
            })
            .collect();
        let body = res
            .text()
            .await
            .map_err(|err| GhError::Transport(err.to_string()))?;
        Ok(Raw {
            status,
            headers,
            body,
        })
    }

    /// Refuse while the gate holds this budget back, unless this is the one forced refresh a pause lets through.
    fn check_open(&self, budget: RateBudget, forced: bool) -> Result<(), GhError> {
        let gate = &self.inner.gate;
        let message = match budget {
            RateBudget::Core => gate.rest_message(),
            _ => gate.message(),
        };
        match message {
            Some(message) if !(forced && gate.allow_forced()) => Err(GhError::Paused(message)),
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
                .and_then(|(_, value)| value.parse::<u64>().ok())
        };
        if let (Some(left), Some(reset)) =
            (find("x-ratelimit-remaining"), find("x-ratelimit-reset"))
        {
            self.inner.gate.note_points(left, reset * 1000);
        }
    }

    /// Run a GraphQL query and return the whole reply (`data`, and `errors` when GitHub sent some alongside it).
    ///
    /// `forced` is the user's own refresh: while paused, the first one per pause is let through.
    ///
    /// # Errors
    /// `Paused` without sending anything while the gate is paused; `RateLimited` when this reply paused it; `Http`,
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
        let raw = self.send(req).await?;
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
            serde_json::from_str(&raw.body).map_err(|err| GhError::Parse(err.to_string()))?;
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
                    .and_then(|error| error.get("message"))
                    .and_then(Value::as_str);
                Err(GhError::GraphQl(
                    first.unwrap_or("unknown error").to_owned(),
                ))
            }
            _ => Ok(value),
        }
    }

    /// GET a REST path (`/notifications`) with extra request headers, such as `If-None-Match`. The reply is returned
    /// whatever its status, except that a rate limit is an error.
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
        let mut req = self
            .inner
            .http
            .get(format!("{}{path}", self.inner.base))
            .header("accept", "application/vnd.github+json");
        for (key, value) in headers {
            req = req.header(*key, *value);
        }
        let raw = self.send(req).await?;
        if let Some(limited) = self.observe(&raw, RateBudget::Core).await {
            return Err(limited);
        }
        Ok(RestReply {
            status: raw.status,
            headers: raw.headers,
            body: raw.body,
        })
    }

    /// When the used-up budget resets: the earlier of GraphQL's and REST's. Skips the gate, which is already paused.
    /// GraphQL's comes from its own `rateLimit` field, because the REST report can show GraphQL points left while
    /// GraphQL refuses every call.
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
        let raw = self.send(req).await.ok()?;
        let value: Value = serde_json::from_str(&raw.body).ok()?;
        let rate = value.pointer("/data/rateLimit")?;
        (rate.get("remaining")?.as_u64()? == 0)
            .then(|| parse_utc(rate.get("resetAt")?.as_str()?))
            .flatten()
    }

    async fn rest_reset(&self) -> Option<u64> {
        let req = self
            .inner
            .http
            .get(format!("{}/rate_limit", self.inner.base));
        let raw = self.send(req).await.ok()?;
        let value: Value = serde_json::from_str(&raw.body).ok()?;
        value
            .get("resources")?
            .as_object()?
            .iter()
            .filter(|(name, _)| name.as_str() != "graphql")
            .filter(|(_, node)| node.get("remaining").and_then(Value::as_u64) == Some(0))
            .filter_map(|(_, node)| node.get("reset")?.as_u64())
            .filter(|&text| text > 0)
            .min()
            .map(|text| text * 1000)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::testkit::{Reply, Stub};

    const RESET_S: u64 = 1_797_330_615;

    fn gate(now: &Arc<AtomicU64>) -> Arc<RateGate> {
        let now = Arc::clone(now);
        Arc::new(RateGate::new(Arc::new(move || now.load(Ordering::SeqCst))))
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
        let gh_client = client(&stub, gate(&now)).await;
        for _ in 0..20 {
            let value = gh_client
                .graphql("query{viewer{login}}", &json!({}), false)
                .await
                .unwrap();
            assert_eq!(value["data"]["viewer"]["login"], "a");
        }
        assert_eq!(stub.connections(), 1);
        assert_eq!(
            gh_client.stats(),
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
    async fn a_rate_limit_pauses_reads_until_the_reset_github_reports() {
        let stub = Stub::start(|request| {
            if request.path == "/rate_limit" {
                Reply::json(200, &format!(r#"{{"resources":{{"core":{{"remaining":0,"reset":{RESET_S}}},"graphql":{{"remaining":9,"reset":1}}}}}}"#))
            } else if request.body.contains("rateLimit{remaining") {
                Reply::json(200, r#"{"data":{"rateLimit":{"remaining":0,"resetAt":"2030-01-01T00:00:00Z"}}}"#)
            } else {
                Reply::json(403, r#"{"message":"API rate limit exceeded for user ID 1"}"#)
            }
        })
        .await;
        let now = Arc::new(AtomicU64::new(RESET_S * 1000 - 600_000));
        let rate_gate = gate(&now);
        let gh_client = client(&stub, Arc::clone(&rate_gate)).await;
        let err = gh_client
            .graphql("query{x}", &json!({}), false)
            .await
            .unwrap_err();
        assert!(matches!(err, GhError::RateLimited(_)), "{err:?}");
        assert_eq!(rate_gate.stats().until_ms, Some(RESET_S * 1000));
        let sent = stub.requests().len();
        let err = gh_client
            .graphql("query{x}", &json!({}), false)
            .await
            .unwrap_err();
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
        let rate_gate = gate(&Arc::new(AtomicU64::new(1)));
        let gh_client = client(&stub, Arc::clone(&rate_gate)).await;
        gh_client.graphql("q", &json!({}), false).await.unwrap();
        assert_eq!(rate_gate.message(), None);
    }

    #[tokio::test]
    async fn a_rest_reply_never_sets_the_graphql_points_reading() {
        let stub = Stub::start(|_| {
            Reply::json(200, "[]")
                .with("x-ratelimit-remaining", "3")
                .with("x-ratelimit-reset", "4102444800")
        })
        .await;
        let rate_gate = gate(&Arc::new(AtomicU64::new(1)));
        let gh_client = client(&stub, Arc::clone(&rate_gate)).await;
        gh_client
            .rest_get("/notifications", &[], false)
            .await
            .unwrap();
        assert_eq!(rate_gate.hold(300), None);
    }

    #[tokio::test]
    async fn a_forced_read_gets_through_a_pause_once() {
        let stub = Stub::start(|_| Reply::json(403, "API rate limit exceeded")).await;
        let now = Arc::new(AtomicU64::new(1_000_000));
        let gh_client = client(&stub, gate(&now)).await;
        gh_client.graphql("q", &json!({}), false).await.unwrap_err();
        let first = gh_client.graphql("q", &json!({}), true).await.unwrap_err();
        let second = gh_client.graphql("q", &json!({}), true).await.unwrap_err();
        assert!(matches!(first, GhError::RateLimited(_)), "{first:?}");
        assert!(matches!(second, GhError::Paused(_)), "{second:?}");
    }

    #[tokio::test]
    async fn graphql_errors_without_data_fail_and_partial_data_passes() {
        let stub = Stub::start(|request| {
            if request.body.contains("partial") {
                Reply::json(
                    200,
                    r#"{"data":{"a":null},"errors":[{"message":"not found"}]}"#,
                )
            } else {
                Reply::json(200, r#"{"data":null,"errors":[{"message":"bad query"}]}"#)
            }
        })
        .await;
        let gh_client = client(&stub, gate(&Arc::new(AtomicU64::new(1)))).await;
        assert_eq!(
            gh_client
                .graphql("partial", &json!({}), false)
                .await
                .unwrap()["errors"][0]["message"],
            "not found"
        );
        let err = gh_client
            .graphql("broken", &json!({}), false)
            .await
            .unwrap_err();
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
        let rate_gate = gate(&Arc::new(AtomicU64::new(1)));
        let gh_client = client(&stub, Arc::clone(&rate_gate)).await;
        gh_client.graphql("q", &json!({}), false).await.unwrap();
        assert_eq!(rate_gate.hold(300).map(|hold| hold.hard), Some(false));
    }

    #[tokio::test]
    async fn conditional_rest_reads_return_304_and_headers() {
        let stub = Stub::start(|request| {
            if request.header("if-none-match") == Some("\"e1\"") {
                Reply::json(304, "").with("x-poll-interval", "60")
            } else {
                Reply::json(200, "[]").with("etag", "\"e1\"")
            }
        })
        .await;
        let gh_client = client(&stub, gate(&Arc::new(AtomicU64::new(1)))).await;
        let first = gh_client
            .rest_get("/notifications", &[], false)
            .await
            .unwrap();
        assert_eq!((first.status, first.header("ETag")), (200, Some("\"e1\"")));
        let second = gh_client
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
        let gh_client = GhClient::connect(config, gate(&Arc::new(AtomicU64::new(1))))
            .await
            .unwrap();
        let err = gh_client.graphql("q", &json!({}), false).await.unwrap_err();
        assert!(matches!(err, GhError::Transport(_)), "{err:?}");
    }
}
