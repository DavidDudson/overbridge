//! The webhook receiver's decisions, pure over injected time and effects.
//!
//! Verify the HMAC, refuse a replayed delivery, turn an
//! event into a hint (which PRs of which repo moved). Port of `src/webhook.ts`; `proto/fixtures/webhook/cases.json`, recorded
//! from that file, is what `tests/webhook_golden.rs` replays.

use std::collections::HashSet;

use hmac::{Hmac, KeyInit as _, Mac as _};
use num_traits::ToPrimitive as _;
use serde::Serialize;
use serde_json::{Number, Value};
use sha2::Sha256;

/// How long a delivery id is remembered, and how many are kept.
pub(crate) const RING_TTL_MS: i64 = 60 * 60_000;
pub(crate) const RING_MAX: usize = 1000;

/// A delivery that moved `repo`; no `numbers` means the event cannot say which PR (a push, a check suite on a fork).
/// Serialized in the order `src/watch-hints.ts` writes it, since TS reads the same file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hint {
    pub repo: String,
    pub numbers: Vec<Number>,
    pub event: String,
    pub delivery: String,
    pub at: i64,
}

impl Hint {
    /// The line `appendHint` writes, without its newline.
    #[must_use]
    pub fn line(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// Delivery ids seen, so a captured request or GitHub's retry does nothing twice. Redelivery reuses the id, so one already
/// handled is dropped. Insertion order is eviction order, as a JS `Map`'s is.
#[derive(Debug, Default, Clone)]
pub struct DeliveryRing {
    seen: Vec<(String, i64)>,
}

impl DeliveryRing {
    /// A ring holding `initial` (what the file kept), oldest first.
    #[must_use]
    pub fn new(initial: impl IntoIterator<Item = (String, i64)>) -> Self {
        Self {
            seen: initial.into_iter().collect(),
        }
    }

    /// Read `{ id: at }`; a value that is not a finite number is dropped, anything else gives an empty ring.
    #[must_use]
    pub fn from_json(raw: &Value) -> Self {
        let Some(map) = raw.as_object() else {
            return Self::default();
        };
        Self::new(
            map.iter()
                .filter_map(|(key, value)| value.as_f64().map(|at| (key.clone(), whole(at)))),
        )
    }

    fn prune(&mut self, now: i64) {
        let cutoff = now.saturating_sub(RING_TTL_MS);
        let mut size = self.seen.len();
        self.seen.retain(|(_, at)| {
            let drop = *at <= cutoff || size > RING_MAX;
            if drop {
                size = size.saturating_sub(1);
            }
            !drop
        });
    }

    pub fn has(&mut self, id: &str, now: i64) -> bool {
        self.prune(now);
        self.seen.iter().any(|(key, _)| key == id)
    }

    pub fn add(&mut self, id: &str, now: i64) {
        match self.seen.iter_mut().find(|(key, _)| key == id) {
            Some(entry) => entry.1 = now,
            None => self.seen.push((id.to_owned(), now)),
        }
        self.prune(now);
    }

    /// `{ id: at }` in order, for the file.
    pub fn to_json(&mut self, now: i64) -> Value {
        self.prune(now);
        Value::Object(
            self.seen
                .iter()
                .map(|(key, at)| (key.clone(), Value::from(*at)))
                .collect(),
        )
    }
}

/// A time or a PR number: a whole number far inside `i64`; anything else saturates, as a cast would.
fn whole(file: f64) -> i64 {
    file.to_i64().unwrap_or(if file > 0.0 {
        i64::MAX
    } else if file < 0.0 {
        i64::MIN
    } else {
        0
    })
}

fn hex_value(right: u8) -> Option<u8> {
    char::from(right)
        .to_digit(16)
        .and_then(|item| u8::try_from(item).ok())
}

/// The 32 bytes of `sha256=<64 hex>` (prefix and digits in either case, as the TS pattern's `i` flag has it).
fn signature_bytes(header: &str) -> Option<[u8; 32]> {
    let (prefix, hex) = header.split_at_checked(7)?;
    if !prefix.eq_ignore_ascii_case("sha256=") || hex.len() != 64 {
        return None;
    }
    let mut out = [0_u8; 32];
    let (pairs, _) = hex.as_bytes().as_chunks::<2>();
    for (byte, [hi, lo]) in out.iter_mut().zip(pairs) {
        *byte = hex_value(*hi)? << 4 | hex_value(*lo)?;
    }
    Some(out)
}

/// Whether `header` (`sha256=<hex>`) is the HMAC-SHA256 of `body` under `secret`. Constant time.
#[must_use]
pub fn verify_signature(secret: &str, body: &[u8], header: Option<&str>) -> bool {
    let Some(want) = header.and_then(signature_bytes) else {
        return false;
    };
    if secret.is_empty() {
        return false;
    }
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(body);
    mac.verify_slice(&want).is_ok()
}

fn own<'a>(item: &'a Value, key: &str) -> Option<&'a Value> {
    item.get(key).filter(|value| value.is_object())
}

/// A finite JSON number, as `numberField` takes one.
fn number_of(item: Option<&Value>, key: &str) -> Option<Number> {
    item?.get(key)?.as_number().cloned()
}

/// `1.0` is `1` in JavaScript's text, so a whole float is written as an integer.
fn normal(count: &Number) -> Number {
    match count.as_f64() {
        Some(file)
            if count.is_f64() && file.fract() == 0.0 && file.abs() < 9_007_199_254_740_992.0 =>
        {
            Number::from(whole(file))
        }
        _ => count.clone(),
    }
}

fn as_numbers(value: Option<&Value>) -> Vec<Number> {
    value.and_then(Value::as_array).map_or_default(|list| {
        list.iter()
            .filter_map(|item| number_of(Some(item).filter(|item| item.is_object()), "number"))
            .collect()
    })
}

/// The repo and PR numbers an event names, or none for an event that is not about a PR's state.
#[must_use]
pub fn hint_from(event: &str, payload: &Value, delivery: &str, at: i64) -> Option<Hint> {
    if !payload.is_object() {
        return None;
    }
    let repo = own(payload, "repository")
        .and_then(|reply| reply.get("full_name"))
        .and_then(Value::as_str)
        .filter(|reply| !reply.is_empty())?;
    let make = |numbers: Vec<Number>| {
        let mut unique: Vec<Number> = Vec::new();
        for count in numbers {
            if !unique.iter().any(|unit| unit.as_f64() == count.as_f64()) {
                unique.push(normal(&count));
            }
        }
        Some(Hint {
            repo: repo.to_owned(),
            numbers: unique,
            event: event.to_owned(),
            delivery: delivery.to_owned(),
            at,
        })
    };
    let pr = number_of(own(payload, "pull_request"), "number");

    match event {
        "pull_request" => make(
            number_of(Some(payload), "number")
                .or(pr)
                .into_iter()
                .collect(),
        ),
        "pull_request_review" | "pull_request_review_comment" => make(vec![pr?]),
        "issue_comment" => {
            let issue = own(payload, "issue")?;
            // a comment on a plain issue says nothing about a PR
            let count = number_of(Some(issue), "number")?;
            issue.get("pull_request")?;
            make(vec![count])
        }
        "check_suite" => make(as_numbers(
            own(payload, "check_suite").and_then(|item| item.get("pull_requests")),
        )),
        "check_run" => make(as_numbers(
            own(payload, "check_run").and_then(|item| item.get("pull_requests")),
        )),
        "push" => make(Vec::new()),
        _ => None,
    }
}

/// One delivery's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub body: &'static str,
}

const fn reply(status: u16, body: &'static str) -> Reply {
    Reply { status, body }
}

/// What can be refused before the secret is read, so an unauthenticated request cannot spawn the secret command.
#[must_use]
pub fn precheck(method: &str, path: &str, body_len: usize, max_bytes: usize) -> Option<Reply> {
    if path != "/webhook" {
        return Some(reply(404, "not found"));
    }
    if method != "POST" {
        return Some(reply(405, "POST only"));
    }
    (body_len > max_bytes).then(|| reply(413, "body too large"))
}

fn delivery_id_ok(id: &str) -> bool {
    (8..=64).contains(&id.len())
        && id
            .bytes()
            .all(|right| right.is_ascii_alphanumeric() || right == b'-')
}

/// What `decide` needs from its surroundings.
pub struct Decide<'a> {
    pub ring: &'a mut DeliveryRing,
    pub now: i64,
    pub events: &'a HashSet<String>,
    /// Hand over a hint; an error is a 500 and leaves the delivery unremembered, so GitHub's redelivery is taken.
    pub on_hint: &'a mut dyn FnMut(&Hint) -> Result<(), ()>,
    /// Called after a verified, new delivery so the ring can be kept across restarts; its failure is ignored.
    pub persist: Option<&'a mut dyn FnMut(&mut DeliveryRing)>,
}

impl std::fmt::Debug for Decide<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("Decide")
            .field("now", &self.now)
            .finish_non_exhaustive()
    }
}

/// The decision after the secret is known: signature, headers, replay, event, payload. Nothing is parsed before the
/// signature checks out.
pub fn decide(
    secret: Option<&str>,
    body: &[u8],
    header: &dyn Fn(&str) -> Option<String>,
    item: &mut Decide<'_>,
) -> Reply {
    let Some(secret) = secret.filter(|stream| !stream.is_empty()) else {
        return reply(503, "no secret configured");
    };
    if !verify_signature(secret, body, header("x-hub-signature-256").as_deref()) {
        return reply(401, "bad signature");
    }
    let delivery = header("x-github-delivery").filter(|id| delivery_id_ok(id));
    let event = header("x-github-event").filter(|err| !err.is_empty());
    let (Some(delivery), Some(event)) = (delivery, event) else {
        return reply(400, "missing delivery or event header");
    };
    if item.ring.has(&delivery, item.now) {
        return reply(200, "duplicate");
    }

    // marked only once handled, so GitHub's redelivery of one that failed is not taken for a duplicate
    let handled = |result: Reply, item: &mut Decide<'_>| {
        item.ring.add(&delivery, item.now);
        if let Some(persist) = item.persist.as_mut() {
            persist(item.ring);
        }
        result
    };

    if event == "ping" {
        return handled(reply(200, "pong"), item);
    }
    if !item.events.contains(&event) {
        return handled(reply(202, "ignored"), item);
    }
    // the decoder TS uses replaces bad bytes and drops a leading byte order mark
    let text = String::from_utf8_lossy(body);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let Ok(payload) = serde_json::from_str::<Value>(text) else {
        return reply(400, "body is not JSON");
    };
    let Some(hint) = hint_from(&event, &payload, &delivery, item.now) else {
        return handled(reply(202, "ignored"), item);
    };
    if (item.on_hint)(&hint).is_err() {
        return reply(500, "handler failed");
    }
    handled(reply(202, "accepted"), item)
}

/// Collapses a burst of events into one watch wake: after `delay_ms`, and never closer than `min_gap_ms` to the last.
///
/// The timer
/// is the caller's: `poke` says how long to wait (or that a wake is already waiting), `fired` records that it went off.
#[derive(Debug, Clone, Copy)]
pub struct WakeBatcher {
    pending: bool,
    last: Option<i64>,
    delay_ms: i64,
    min_gap_ms: i64,
}

impl Default for WakeBatcher {
    fn default() -> Self {
        Self::new(2_000, 15_000)
    }
}

impl WakeBatcher {
    #[must_use]
    pub const fn new(delay_ms: i64, min_gap_ms: i64) -> Self {
        Self {
            pending: false,
            last: None,
            delay_ms,
            min_gap_ms,
        }
    }

    /// The wait before the next wake, when none is pending.
    pub fn poke(&mut self, now: i64) -> Option<i64> {
        if self.pending {
            return None;
        }
        self.pending = true;
        let gap = self.last.map_or(i64::MIN, |line| {
            line.saturating_add(self.min_gap_ms).saturating_sub(now)
        });
        Some(self.delay_ms.max(gap))
    }

    /// The scheduled wake went off.
    pub const fn fired(&mut self, now: i64) {
        self.pending = false;
        self.last = Some(now);
    }

    /// A wake still waiting was cancelled.
    pub const fn dispose(&mut self) {
        self.pending = false;
    }
}
