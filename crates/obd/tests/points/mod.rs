//! One simulated day of PR list refreshes against a scripted GitHub, priced in GraphQL points: the Rust path of the points bench
//! (`examples/prlist_points.rs` prints it, `tests/prlist_points.rs` pins it). The TypeScript twin is `tools/bench-prlist-points.ts`;
//! both replay `crates/ob-gh/tests/fixtures/prlist-day.json` over the four PRs recorded in `prlist-read.json`, with the same cost model.
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use ob_gh::{
    Clock, GhError, GraphQl, NotifSource, PROBE_QUERY, PrListKind, PrListService, RateGate,
    RestReply, detail_graphql,
};
use obd::files::meta_dir;
use obd::prlist_run::LiveDeps;
use regex::Regex;
use serde_json::{Value, json};

/// What a helper here can fail with: a malformed fixture, with its message.
pub(crate) type Failure = Box<dyn std::error::Error>;

/// `crates/ob-gh/tests/fixtures/<name>`, as text.
pub(crate) fn fixture(name: &str) -> Result<String, Failure> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ob-gh/tests/fixtures")
        .join(name);
    std::fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()).into())
}

/// The day's script.
pub(crate) fn script() -> Result<Value, Failure> {
    Ok(serde_json::from_str(&fixture("prlist-day.json")?)?)
}

static NULL: Value = Value::Null;

/// The value at a JSON pointer, or null.
fn at<'a>(value: &'a Value, pointer: &str) -> &'a Value {
    value.pointer(pointer).unwrap_or(&NULL)
}

/// Set one key of a fixture object.
fn set(value: &mut Value, key: &str, new: Value) -> Result<(), Failure> {
    value
        .as_object_mut()
        .ok_or("not an object")?
        .insert(key.to_owned(), new);
    Ok(())
}

/// A fixture number.
fn num(value: &Value) -> Result<u64, Failure> {
    value
        .as_u64()
        .ok_or_else(|| format!("not a number: {value}").into())
}

/// A fixture array.
fn list(value: &Value) -> Result<&Vec<Value>, Failure> {
    value
        .as_array()
        .ok_or_else(|| format!("not an array: {value}").into())
}

/// A fixture string.
fn text_of(value: &Value) -> Result<&str, Failure> {
    value
        .as_str()
        .ok_or_else(|| format!("not a string: {value}").into())
}

/// The end of the brace opened just before `from`.
fn close_of(text: &str, from: usize) -> usize {
    let mut depth = 1_usize;
    for (index, right) in text.bytes().enumerate().skip(from) {
        match right {
            b'{' => depth = depth.saturating_add(1),
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return index;
                }
            }
            _ => {}
        }
    }
    text.len()
}

/// GitHub's documented node limit: a query costs the requests its connections need (each parent node asks one per connection),
/// over 100, at least 1. `ids` is how many ids a `nodes(ids:)` read passes. The twin of `queryCost` in `tools/bench-prlist-points.ts`.
pub(crate) fn query_cost(query: &str, ids: u64) -> Result<u64, Failure> {
    Ok(requests_of(query, ids)?
        .saturating_add(51)
        .div_euclid(100)
        .max(1))
}

/// The patterns the query walk reads with.
struct Patterns {
    fragment: Regex,
    head: Regex,
    count: Regex,
    by_ids: Regex,
    on: Regex,
    spread: Regex,
}

impl Patterns {
    fn new() -> Result<Self, Failure> {
        Ok(Self {
            fragment: Regex::new(r"fragment\s+(\w+)\s+on\s+\w+\s*\{")?,
            head: Regex::new(
                r"^(\.\.\.\s*on\s+\w+|\.\.\.\s*\w+|(?:\w+\s*:\s*)?\w+)\s*(\([^)]*\))?\s*(\{)?",
            )?,
            count: Regex::new(r"\b(?:first|last):\s*(\d+)")?,
            by_ids: Regex::new(r"\bids:\s*\$")?,
            on: Regex::new(r"^\.\.\.\s*on\s")?,
            spread: Regex::new(r"^\.\.\.\s*(\w+)$")?,
        })
    }
}

/// The requests of `query`'s connections, before GitHub's divide by 100.
pub(crate) fn requests_of(query: &str, ids: u64) -> Result<u64, Failure> {
    let patterns = Patterns::new()?;
    let mut fragments = BTreeMap::new();
    let mut operation = String::new();
    let mut last = 0;
    for item in patterns.fragment.captures_iter(query) {
        let whole = item.get(0).ok_or("a fragment match has no text")?;
        let name = item.get(1).ok_or("a fragment has no name")?.as_str();
        let end = close_of(query, whole.end());
        let body = query
            .get(whole.end()..end)
            .ok_or("a fragment body is off a character boundary")?;
        fragments.insert(name.to_owned(), body.to_owned());
        operation.push_str(
            query
                .get(last..whole.start())
                .ok_or("a fragment starts off a character boundary")?,
        );
        last = end.saturating_add(1);
    }
    operation.push_str(query.get(last..).unwrap_or_default());
    let close = operation.find(')').unwrap_or(0);
    let start = close.saturating_add(
        operation
            .get(close..)
            .and_then(|rest| rest.find('{'))
            .unwrap_or(0),
    );
    let walker = Walker {
        patterns: &patterns,
        ids,
        fragments: &fragments,
    };
    walker.walk(
        operation
            .get(start..)
            .ok_or("the operation starts off a character boundary")?,
        1,
    )
}

/// One query's walk: what its connections cost.
struct Walker<'a> {
    patterns: &'a Patterns,
    ids: u64,
    fragments: &'a BTreeMap<String, String>,
}

impl Walker<'_> {
    /// What the fragment a `...name` spread names costs; nothing when it names none.
    fn spread(&self, name: &str, mult: u64) -> Result<u64, Failure> {
        let file = self
            .patterns
            .spread
            .captures(name)
            .and_then(|stream| stream.get(1))
            .and_then(|key| self.fragments.get(key.as_str()));
        file.map_or(Ok(0), |file| self.walk(file, mult))
    }

    fn walk(&self, text: &str, mult: u64) -> Result<u64, Failure> {
        let patterns = self.patterns;
        let trimmed = text.trim();
        let body = trimmed
            .strip_prefix('{')
            .map_or(trimmed, |time| time.strip_suffix('}').unwrap_or(time));
        let mut total = 0_u64;
        let mut index = 0;
        while index < body.len() {
            let rest = body
                .get(index..)
                .ok_or("the walk stopped off a character boundary")?;
            let Some(item) = rest.bytes().next() else {
                break;
            };
            if item.is_ascii_whitespace() || item == b'}' {
                index = index.saturating_add(1);
                continue;
            }
            let Some(entry) = patterns.head.captures(rest) else {
                index = index.saturating_add(1);
                continue;
            };
            index = index.saturating_add(entry.get(0).ok_or("a head match has no text")?.end());
            let name = entry.get(1).ok_or("a head has no name")?.as_str();
            let args = entry.get(2).map_or("", |left| left.as_str());
            let mut inner = "";
            if entry.get(3).is_some() {
                let end = close_of(body, index);
                inner = body
                    .get(index..end)
                    .ok_or("a block is off a character boundary")?;
                index = end.saturating_add(1).min(body.len());
            }
            if name.starts_with("...") && !patterns.on.is_match(name) {
                total = total.saturating_add(self.spread(name, mult)?);
                continue;
            }
            let count = match patterns.count.captures(args) {
                Some(found) => Some(
                    found
                        .get(1)
                        .ok_or("a count has no digits")?
                        .as_str()
                        .parse::<u64>()?,
                ),
                None => None,
            };
            if count.is_some() || patterns.by_ids.is_match(args) {
                let inner_mult = mult.saturating_mul(count.unwrap_or(self.ids));
                total = total.saturating_add(mult.saturating_add(self.walk(inner, inner_mult)?));
            } else if !inner.is_empty() {
                total = total.saturating_add(self.walk(inner, mult)?);
            }
        }
        Ok(total)
    }
}

/// What the day cost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outcome {
    pub(crate) points: u64,
    pub(crate) per_hour: Vec<u64>,
    pub(crate) calls: BTreeMap<String, u64>,
    /// Points by call label.
    pub(crate) cost: BTreeMap<String, u64>,
}

struct State {
    nodes: Vec<Value>,
    version: u64,
    feed: Vec<(String, String, u64)>,
    next: usize,
    outcome: Outcome,
}

/// The scripted GitHub: PR state moves with the timeline; every call is priced and counted.
#[derive(Clone)]
struct World {
    script: Arc<Value>,
    now: Arc<AtomicU64>,
    meta: std::path::PathBuf,
    state: Arc<Mutex<State>>,
}

/// One probe node: the PR's url, `updatedAt` and bare rollup state.
fn probe_node(count: &Value) -> Value {
    let rollup = at(count, "/commits/nodes/0/commit/statusCheckRollup");
    let rollup = if rollup.is_object() {
        json!({ "state": at(rollup, "/state") })
    } else {
        Value::Null
    };
    json!({ "url": at(count, "/url"), "updatedAt": at(count, "/updatedAt"), "commits": { "nodes": [{ "commit": { "statusCheckRollup": rollup } }] } })
}

impl World {
    fn start(&self) -> Result<u64, Failure> {
        num(at(&self.script, "/startMs"))
    }

    fn lock(&self) -> Result<MutexGuard<'_, State>, Failure> {
        self.state
            .lock()
            .map_err(|err| format!("the world is poisoned: {err}").into())
    }

    fn advance(&self, now: u64) -> Result<(), Failure> {
        self.now.store(now, Ordering::SeqCst);
        let mut text = self.lock()?;
        let events = list(at(&self.script, "/events"))?;
        while let Some(event) = events.get(text.next) {
            if self.start()?.saturating_add(num(at(event, "/at"))?) > now {
                break;
            }
            text.next = text.next.saturating_add(1);
            self.apply(&mut text, event)?;
        }
        drop(text);
        Ok(())
    }

    fn apply(&self, text: &mut State, event: &Value) -> Result<(), Failure> {
        let when = self.start()?.saturating_add(num(at(event, "/at"))?);
        if let Some(raw) = at(event, "/pr").as_u64() {
            let item = usize::try_from(raw)?;
            self.apply_pr(text, event, item, when)?;
        }
        let burst = at(event, "/burst").as_u64().unwrap_or(0);
        for index in 0..burst {
            text.feed.push((
                text_of(at(event, "/burstAt"))?.to_owned(),
                "x/y".into(),
                100_u64.saturating_add(index),
            ));
        }
        if at(event, "/notify").as_bool() == Some(true) || burst > 0 {
            text.version = text.version.saturating_add(1);
        }
        Ok(())
    }

    fn apply_pr(
        &self,
        text: &mut State,
        event: &Value,
        item: usize,
        when: u64,
    ) -> Result<(), Failure> {
        let node = text.nodes.get_mut(item).ok_or("an event names no PR")?;
        if let Some(unit) = at(event, "/updatedAt").as_str() {
            set(node, "updatedAt", json!(unit))?;
        }
        if let Some(reply) = at(event, "/rollup").as_str() {
            let commit = node
                .pointer_mut("/commits/nodes/0/commit")
                .ok_or("a PR has no commit")?;
            match commit.get_mut("statusCheckRollup") {
                Some(rollup) if rollup.is_object() => set(rollup, "state", json!(reply))?,
                _ => set(commit, "statusCheckRollup", json!({ "state": reply }))?,
            }
        }
        let number = num(at(node, "/number"))?;
        if at(event, "/notify").as_bool() == Some(true) {
            text.feed.push((
                text_of(at(event, "/updatedAt"))?.to_owned(),
                "o/r".into(),
                number,
            ));
        }
        if at(event, "/hint").as_bool() == Some(true) {
            use std::io::Write as _;
            let line = json!({ "repo": "o/r", "at": when, "numbers": [number], "event": "pull_request", "delivery": format!("d{}", text.next) });
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.meta.join("watch-hints.jsonl"))?;
            writeln!(file, "{line}")?;
        }
        Ok(())
    }

    fn charge(&self, text: &mut State, label: &str, points: u64) -> Result<(), Failure> {
        let hours = u64::try_from(text.outcome.per_hour.len())?;
        let elapsed = self
            .now
            .load(Ordering::SeqCst)
            .saturating_sub(self.start()?);
        let hour = usize::try_from((elapsed / 3_600_000).min(hours.saturating_sub(1)))?;
        text.outcome.points = text.outcome.points.saturating_add(points);
        let slot = text
            .outcome
            .per_hour
            .get_mut(hour)
            .ok_or("an hour is out of the day")?;
        *slot = slot.saturating_add(points);
        let calls = text.outcome.calls.entry(label.to_owned()).or_default();
        *calls = calls.saturating_add(1);
        let cost = text.outcome.cost.entry(label.to_owned()).or_default();
        *cost = cost.saturating_add(points);
        Ok(())
    }

    fn graphql(&self, query: &str, vars: &Value) -> Result<Value, Failure> {
        let mut text = self.lock()?;
        let reviews = at(vars, "/q")
            .as_str()
            .is_some_and(|elem| elem.contains("review-requested"));
        if query == PROBE_QUERY {
            self.charge(&mut text, "probe", query_cost(query, 0)?)?;
            let nodes: Vec<Value> = if reviews {
                Vec::new()
            } else {
                text.nodes.iter().map(probe_node).collect()
            };
            return Ok(json!({ "data": { "search": { "nodes": nodes } } }));
        }
        if query.contains("recent:search") {
            self.charge(&mut text, "search", query_cost(query, 0)?)?;
            let nodes: Vec<Value> = text
                .nodes
                .iter()
                .map(|count| json!({ "id": at(count, "/id") }))
                .collect();
            return Ok(
                json!({ "data": { "search": { "nodes": nodes }, "recent": { "nodes": [] } } }),
            );
        }
        if query == detail_graphql() {
            let ids = list(at(vars, "/ids"))?;
            self.charge(
                &mut text,
                "details",
                query_cost(query, u64::try_from(ids.len())?)?,
            )?;
            let nodes: Vec<Value> = ids
                .iter()
                .map(|id| {
                    text.nodes
                        .iter()
                        .find(|count| at(count, "/id") == id)
                        .cloned()
                        .unwrap_or(Value::Null)
                })
                .collect();
            return Ok(json!({ "data": { "nodes": nodes } }));
        }
        self.charge(&mut text, "reviews", query_cost(query, 0)?)?;
        drop(text);
        Ok(json!({ "data": { "search": { "nodes": [] } } }))
    }

    fn rest(&self, path: &str, headers: &[(&str, &str)]) -> Result<RestReply, Failure> {
        let mut text = self.lock()?;
        if path == "/user" {
            self.charge(&mut text, "user", 0)?;
            return Ok(RestReply {
                status: 200,
                headers: Vec::new(),
                body: r#"{"login":"me"}"#.into(),
            });
        }
        let etag = format!("\"v{}\"", text.version);
        let poll = num(at(&self.script, "/pollSeconds"))?.to_string();
        let head = vec![
            ("x-poll-interval".to_owned(), poll),
            ("etag".to_owned(), etag.clone()),
        ];
        if headers
            .iter()
            .any(|(key, value)| key.eq_ignore_ascii_case("if-none-match") && *value == etag)
        {
            self.charge(&mut text, "notifs-304", 0)?;
            return Ok(RestReply {
                status: 304,
                headers: head,
                body: String::new(),
            });
        }
        self.charge(&mut text, "notifs-200", 0)?;
        let feed = std::mem::take(&mut text.feed);
        drop(text);
        let body: Vec<Value> = feed.into_iter().map(|(at, repo, count)| {
            json!({ "updated_at": at, "subject": { "url": format!("https://api.github.com/repos/{repo}/pulls/{count}") }, "repository": { "full_name": repo } })
        }).collect();
        Ok(RestReply {
            status: 200,
            headers: head,
            body: Value::Array(body).to_string(),
        })
    }
}

impl GraphQl for World {
    fn query(
        &self,
        query: &str,
        vars: &Value,
        _forced: bool,
    ) -> impl Future<Output = Result<Value, GhError>> + Send {
        std::future::ready(
            self.graphql(query, vars)
                .map_err(|err| GhError::Parse(err.to_string())),
        )
    }
}

impl NotifSource for World {
    fn get(
        &self,
        path: &str,
        headers: &[(&str, &str)],
    ) -> impl Future<Output = Result<RestReply, GhError>> + Send {
        std::future::ready(
            self.rest(path, headers)
                .map_err(|err| GhError::Parse(err.to_string())),
        )
    }
}

/// Replay the day through the obd refresh path: the pane's refresh of both lists every tick, into the service obd answers with.
pub(crate) async fn replay() -> Result<Outcome, Failure> {
    let script = script()?;
    let recorded: Value = serde_json::from_str(&fixture("prlist-read.json")?)?;
    let nodes: Value =
        serde_json::from_str(text_of(at(&recorded, "/prs/0/details/0/replies/0/stdout"))?)?;
    let root = tempfile::Builder::new().prefix("points").tempdir()?;
    std::fs::write(
        root.path().join("config.yml"),
        "watch:\n  enabled: true\n  webhooks:\n    enabled: true\n",
    )?;
    let meta = meta_dir(root.path());
    std::fs::create_dir_all(&meta)?;
    let hours = usize::try_from(num(at(&script, "/durationMs"))?.div_ceil(3_600_000))?;
    let now = Arc::new(AtomicU64::new(num(at(&script, "/startMs"))?));
    let world = World {
        script: Arc::new(script.clone()),
        now: Arc::clone(&now),
        meta,
        state: Arc::new(Mutex::new(State {
            nodes: list(at(&nodes, "/data/nodes"))?.clone(),
            version: 1,
            feed: Vec::new(),
            next: 0,
            outcome: Outcome {
                points: 0,
                per_hour: vec![0; hours],
                calls: BTreeMap::new(),
                cost: BTreeMap::new(),
            },
        })),
    };
    let clock: Clock = {
        let now = Arc::clone(&now);
        Arc::new(move || now.load(Ordering::SeqCst))
    };
    let deps = LiveDeps::new(
        world.clone(),
        Arc::new(RateGate::new(Arc::clone(&clock))),
        clock,
        root.path().to_path_buf(),
        None,
    );
    let service = PrListService::new(deps);
    let (start, duration, tick) = (
        num(at(&script, "/startMs"))?,
        num(at(&script, "/durationMs"))?,
        num(at(&script, "/tickMs"))?,
    );
    let mut time = 0_u64;
    while time < duration {
        world.advance(start.saturating_add(time))?;
        for kind in [PrListKind::Prs, PrListKind::Reviews] {
            let _served = service.refresh(kind, false).await;
        }
        time = time.saturating_add(tick);
    }
    let outcome = world.lock()?.outcome.clone();
    drop(root);
    Ok(outcome)
}
