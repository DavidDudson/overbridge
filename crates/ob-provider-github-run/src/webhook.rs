//! GitHub's webhook deliveries: the signature check, and which PRs of which repo an event says moved. Pure: the
//! receiver in `obd` decides the answers.

use hmac::{Hmac, KeyInit as _, Mac as _};
use num_traits::ToPrimitive as _;
use serde::Serialize;
use serde_json::{Number, Value};
use sha2::Sha256;

/// A delivery that moved `repo`; no `numbers` means the event cannot say which PR (a push, a check suite on a fork).
/// Serialized in a fixed key order, since TS reads the same file.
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
            file.to_i64().map_or_else(|| count.clone(), Number::from)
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
