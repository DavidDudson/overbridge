//! One simulated day of PR list refreshes against a scripted GitHub, priced in GraphQL points: the Rust path of the points bench
//! (`examples/prlist_points.rs` prints it, `tests/prlist_points.rs` pins it). The TypeScript twin is `tools/bench-prlist-points.ts`;
//! both replay `crates/ob-gh/tests/fixtures/prlist-day.json` over the four PRs recorded in `prlist-read.json`, with the same cost model.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::missing_panics_doc,
    clippy::unused_async_trait_impl,
    clippy::missing_const_for_fn,
    clippy::string_slice,
    dead_code,
    reason = "bench and test support: a panic is the failure"
)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use ob_gh::{
    Clock, GhError, GraphQl, NotifSource, PROBE_QUERY, PrListKind, PrListService, RateGate,
    RestReply, detail_graphql,
};
use obd::files::meta_dir;
use obd::prlist_run::LiveDeps;
use regex::Regex;
use serde_json::{Value, json};

/// `crates/ob-gh/tests/fixtures/<name>`, as text.
pub(crate) fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ob-gh/tests/fixtures")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// The day's script.
pub(crate) fn script() -> Value {
    serde_json::from_str(&fixture("prlist-day.json")).unwrap()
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
pub(crate) fn query_cost(query: &str, ids: u64) -> u64 {
    (requests_of(query, ids).saturating_add(51) / 100).max(1)
}

/// The requests of `query`'s connections, before GitHub's divide by 100.
pub(crate) fn requests_of(query: &str, ids: u64) -> u64 {
    static FRAGMENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"fragment\s+(\w+)\s+on\s+\w+\s*\{").unwrap());
    let mut fragments = BTreeMap::new();
    let mut operation = String::new();
    let mut last = 0_usize;
    for item in FRAGMENT.captures_iter(query) {
        let whole = item.get(0).unwrap();
        let end = close_of(query, whole.end());
        fragments.insert(item[1].to_owned(), query[whole.end()..end].to_owned());
        operation.push_str(&query[last..whole.start()]);
        last = end.saturating_add(1);
    }
    operation.push_str(query.get(last..).unwrap_or_default());
    let close = operation.find(')').unwrap_or(0);
    let start = close.saturating_add(operation[close..].find('{').unwrap_or(0));
    walk(&operation[start..], 1, ids, &fragments)
}

fn walk(text: &str, mult: u64, ids: u64, fragments: &BTreeMap<String, String>) -> u64 {
    static HEAD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(\.\.\.\s*on\s+\w+|\.\.\.\s*\w+|(?:\w+\s*:\s*)?\w+)\s*(\([^)]*\))?\s*(\{)?")
            .unwrap()
    });
    static COUNT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(?:first|last):\s*(\d+)").unwrap());
    static BY_IDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bids:\s*\$").unwrap());
    static ON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\.\.\.\s*on\s").unwrap());
    static SPREAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\.\.\.\s*(\w+)$").unwrap());
    let trimmed = text.trim();
    let body = trimmed
        .strip_prefix('{')
        .map_or(trimmed, |time| time.strip_suffix('}').unwrap_or(time));
    let mut total = 0_u64;
    let mut index = 0_usize;
    while index < body.len() {
        let item = body.as_bytes()[index];
        if item.is_ascii_whitespace() || item == b'}' {
            index = index.saturating_add(1);
            continue;
        }
        let Some(entry) = HEAD.captures(&body[index..]) else {
            index = index.saturating_add(1);
            continue;
        };
        index = index.saturating_add(entry.get(0).unwrap().end());
        let (name, args) = (&entry[1], entry.get(2).map_or("", |left| left.as_str()));
        let mut inner = "";
        if entry.get(3).is_some() {
            let end = close_of(body, index);
            inner = &body[index..end];
            index = end.saturating_add(1).min(body.len());
        }
        if name.starts_with("...") && !ON.is_match(name) {
            if let Some(file) = SPREAD
                .captures(name)
                .and_then(|stream| fragments.get(&stream[1]))
            {
                total = total.saturating_add(walk(file, mult, ids, fragments));
            }
            continue;
        }
        let count = COUNT
            .captures(args)
            .map(|item| item[1].parse::<u64>().unwrap());
        if count.is_some() || BY_IDS.is_match(args) {
            let nested = walk(
                inner,
                mult.saturating_mul(count.unwrap_or(ids)),
                ids,
                fragments,
            );
            total = total.saturating_add(mult.saturating_add(nested));
        } else if !inner.is_empty() {
            total = total.saturating_add(walk(inner, mult, ids, fragments));
        }
    }
    total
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

impl Outcome {
    pub(crate) fn points_per_hour(&self) -> f64 {
        ob_fs::f64_from_u64(self.points) / ob_fs::f64_from_usize(self.per_hour.len())
    }

    pub(crate) fn json(&self) -> Value {
        json!({ "path": "rust", "points": self.points, "pointsPerHour": self.points_per_hour(), "calls": self.calls, "cost": self.cost })
    }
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
    let rollup = &count["commits"]["nodes"][0]["commit"]["statusCheckRollup"];
    let rollup = if rollup.is_object() {
        json!({ "state": rollup["state"] })
    } else {
        Value::Null
    };
    json!({ "url": count["url"], "updatedAt": count["updatedAt"], "commits": { "nodes": [{ "commit": { "statusCheckRollup": rollup } }] } })
}

impl World {
    fn start(&self) -> u64 {
        self.script["startMs"].as_u64().unwrap()
    }

    fn advance(&self, now: u64) {
        self.now.store(now, Ordering::SeqCst);
        let mut text = self.state.lock().unwrap();
        let events = self.script["events"].as_array().unwrap();
        while text.next < events.len()
            && self
                .start()
                .saturating_add(events[text.next]["at"].as_u64().unwrap())
                <= now
        {
            let err = &events[text.next];
            text.next = text.next.saturating_add(1);
            self.apply(&mut text, err);
        }
        drop(text);
    }

    fn apply(&self, text: &mut State, err: &Value) {
        let at = self.start().saturating_add(err["at"].as_u64().unwrap());
        let pr = err["pr"]
            .as_u64()
            .map(|item| usize::try_from(item).unwrap());
        if let Some(item) = pr {
            self.apply_pr(text, err, item, at);
        }
        let burst = err["burst"].as_u64().unwrap_or(0);
        for index in 0..burst {
            text.feed.push((
                err["burstAt"].as_str().unwrap().to_owned(),
                "x/y".into(),
                100_u64.saturating_add(index),
            ));
        }
        if err["notify"].as_bool() == Some(true) || burst > 0 {
            text.version = text.version.saturating_add(1);
        }
    }

    fn apply_pr(&self, text: &mut State, err: &Value, item: usize, at: u64) {
        if let Some(unit) = err["updatedAt"].as_str() {
            text.nodes[item]["updatedAt"] = json!(unit);
        }
        if let Some(reply) = err["rollup"].as_str() {
            let commit = &mut text.nodes[item]["commits"]["nodes"][0]["commit"];
            if commit["statusCheckRollup"].is_object() {
                commit["statusCheckRollup"]["state"] = json!(reply);
            } else {
                commit["statusCheckRollup"] = json!({ "state": reply });
            }
        }
        let number = text.nodes[item]["number"].as_u64().unwrap();
        if err["notify"].as_bool() == Some(true) {
            text.feed.push((
                err["updatedAt"].as_str().unwrap().to_owned(),
                "o/r".into(),
                number,
            ));
        }
        if err["hint"].as_bool() == Some(true) {
            use std::io::Write as _;
            let line = json!({ "repo": "o/r", "at": at, "numbers": [number], "event": "pull_request", "delivery": format!("d{}", text.next) });
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.meta.join("watch-hints.jsonl"))
                .unwrap();
            writeln!(file, "{line}").unwrap();
        }
    }

    fn charge(&self, text: &mut State, label: &str, points: u64) {
        let hours = u64::try_from(text.outcome.per_hour.len()).unwrap();
        let since = self.now.load(Ordering::SeqCst).saturating_sub(self.start());
        let hour = (since / 3_600_000).min(hours.saturating_sub(1));
        text.outcome.points = text.outcome.points.saturating_add(points);
        let slot = &mut text.outcome.per_hour[usize::try_from(hour).unwrap()];
        *slot = slot.saturating_add(points);
        let calls = text.outcome.calls.entry(label.to_owned()).or_default();
        *calls = calls.saturating_add(1);
        let cost = text.outcome.cost.entry(label.to_owned()).or_default();
        *cost = cost.saturating_add(points);
    }

    fn graphql(&self, query: &str, vars: &Value) -> Value {
        let mut text = self.state.lock().unwrap();
        let reviews = vars["q"]
            .as_str()
            .is_some_and(|elem| elem.contains("review-requested"));
        if query == PROBE_QUERY {
            self.charge(&mut text, "probe", query_cost(query, 0));
            let nodes: Vec<Value> = if reviews {
                Vec::new()
            } else {
                text.nodes.iter().map(probe_node).collect()
            };
            return json!({ "data": { "search": { "nodes": nodes } } });
        }
        if query.contains("recent:search") {
            self.charge(&mut text, "search", query_cost(query, 0));
            let nodes: Vec<Value> = text
                .nodes
                .iter()
                .map(|count| json!({ "id": count["id"] }))
                .collect();
            return json!({ "data": { "search": { "nodes": nodes }, "recent": { "nodes": [] } } });
        }
        if query == detail_graphql() {
            let ids = vars["ids"].as_array().unwrap();
            self.charge(
                &mut text,
                "details",
                query_cost(query, u64::try_from(ids.len()).unwrap()),
            );
            let nodes: Vec<Value> = ids
                .iter()
                .map(|id| {
                    text.nodes
                        .iter()
                        .find(|count| count["id"] == *id)
                        .cloned()
                        .unwrap_or(Value::Null)
                })
                .collect();
            return json!({ "data": { "nodes": nodes } });
        }
        self.charge(&mut text, "reviews", query_cost(query, 0));
        drop(text);
        json!({ "data": { "search": { "nodes": [] } } })
    }

    fn rest(&self, path: &str, headers: &[(&str, &str)]) -> RestReply {
        let mut text = self.state.lock().unwrap();
        if path == "/user" {
            self.charge(&mut text, "user", 0);
            return RestReply {
                status: 200,
                headers: Vec::new(),
                body: r#"{"login":"me"}"#.into(),
            };
        }
        let etag = format!("\"v{}\"", text.version);
        let poll = self.script["pollSeconds"].as_u64().unwrap().to_string();
        let head = vec![
            ("x-poll-interval".to_owned(), poll),
            ("etag".to_owned(), etag.clone()),
        ];
        if headers
            .iter()
            .any(|(key, value)| key.eq_ignore_ascii_case("if-none-match") && *value == etag)
        {
            self.charge(&mut text, "notifs-304", 0);
            return RestReply {
                status: 304,
                headers: head,
                body: String::new(),
            };
        }
        self.charge(&mut text, "notifs-200", 0);
        let feed = std::mem::take(&mut text.feed);
        drop(text);
        let body: Vec<Value> = feed.into_iter().map(|(at, repo, count)| {
            json!({ "updated_at": at, "subject": { "url": format!("https://api.github.com/repos/{repo}/pulls/{count}") }, "repository": { "full_name": repo } })
        }).collect();
        RestReply {
            status: 200,
            headers: head,
            body: Value::Array(body).to_string(),
        }
    }
}

impl GraphQl for World {
    async fn query(&self, query: &str, vars: &Value, _forced: bool) -> Result<Value, GhError> {
        Ok(self.graphql(query, vars))
    }
}

impl NotifSource for World {
    async fn get(&self, path: &str, headers: &[(&str, &str)]) -> Result<RestReply, GhError> {
        Ok(self.rest(path, headers))
    }
}

/// Replay the day through the obd refresh path: the pane's refresh of both lists every tick, into the service obd answers with.
pub(crate) async fn replay() -> Outcome {
    let script = script();
    let recorded: Value = serde_json::from_str(&fixture("prlist-read.json")).unwrap();
    let nodes: Value = serde_json::from_str(
        recorded["prs"][0]["details"][0]["replies"][0]["stdout"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let root = tempfile::Builder::new().prefix("points").tempdir().unwrap();
    std::fs::write(
        root.path().join("config.yml"),
        "watch:\n  enabled: true\n  webhooks:\n    enabled: true\n",
    )
    .unwrap();
    let meta = meta_dir(root.path());
    std::fs::create_dir_all(&meta).unwrap();
    let hours = script["durationMs"]
        .as_u64()
        .unwrap()
        .div_ceil(3_600_000)
        .try_into()
        .unwrap();
    let now = Arc::new(AtomicU64::new(script["startMs"].as_u64().unwrap()));
    let world = World {
        script: Arc::new(script.clone()),
        now: Arc::clone(&now),
        meta,
        state: Arc::new(Mutex::new(State {
            nodes: nodes["data"]["nodes"].as_array().unwrap().clone(),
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
        script["startMs"].as_u64().unwrap(),
        script["durationMs"].as_u64().unwrap(),
        script["tickMs"].as_u64().unwrap(),
    );
    let mut time = 0_u64;
    while time < duration {
        world.advance(start.saturating_add(time));
        for kind in [PrListKind::Prs, PrListKind::Reviews] {
            let _served = service.refresh(kind, false).await;
        }
        time = time.saturating_add(tick);
    }
    let outcome = world.state.lock().unwrap().outcome.clone();
    drop(root);
    outcome
}
