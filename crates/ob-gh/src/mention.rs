//! The mention scan (port of `src/mention-scan.ts`): the newest comment that mentions the user on each watched issue or PR.
//! One GraphQL call per [`URLS_PER_QUERY`] items, through `resource(url:)`, reading issue comments, review bodies and review comments.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::bulk::GraphQl;
use crate::error::ReadError;
use crate::time::parse_utc;

/// Items asked about per call.
pub const URLS_PER_QUERY: usize = 20;

/// An issue or PR page on github.com, the only kind the scan can read.
#[must_use]
pub fn is_github_item(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://github.com/") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    let name_ok = |text: &str| {
        !text.is_empty()
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
    };
    matches!(parts.as_slice(), [owner, repo, kind, number]
        if name_ok(owner)
            && name_ok(repo)
            && matches!(*kind, "issues" | "pull")
            && !number.is_empty()
            && number.bytes().all(|byte| byte.is_ascii_digit()))
}

// `publishedAt` is when a review or comment became visible; a pending review was created earlier and has none yet
const TEXT: &str = "author{login} body createdAt publishedAt";

/// The query for `count` URLs, passed as `$u0`..`$u<count-1>` so no URL is spliced into the query text.
#[must_use]
pub fn mention_query(count: usize) -> String {
    let vars = (0..count)
        .map(|index| format!("$u{index}:URI!"))
        .collect::<Vec<_>>()
        .join(",");
    let block = |inner: &str| format!("{{nodes{{{inner}}}}}");
    let comments50 = format!("comments(last:50){}", block(TEXT));
    let reviews = block(&format!("{TEXT} comments(last:30){}", block(TEXT)));
    let item = format!(
        "...on Issue{{{comments50}}} ...on PullRequest{{{comments50} reviews(last:30){reviews}}}"
    );
    let items = (0..count)
        .map(|index| format!("m{index}:resource(url:$u{index}){{{item}}}"))
        .collect::<Vec<_>>()
        .join(" ");
    format!("query({vars}){{{items}}}")
}

/// The variables for one page of URLs.
#[must_use]
pub fn mention_variables(urls: &[String]) -> Value {
    Value::Object(
        urls.iter()
            .enumerate()
            .map(|(index, url)| (format!("u{index}"), Value::String(url.clone())))
            .collect::<Map<String, Value>>(),
    )
}

const fn is_word(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// A regex `/i` (no `u` flag) canonical form: the upper-case letter when it is one char, and not an ASCII letter from a non-ASCII one.
fn canon(ch: char) -> char {
    let mut up = ch.to_uppercase();
    match (up.next(), up.next()) {
        (Some(upper), None) if !(u32::from(ch) >= 128 && u32::from(upper) < 128) => upper,
        _ => ch,
    }
}

/// Whether `body` mentions `@login`: not inside an email, a path or a longer handle (`(^|[^\w/.@-])@login(?![\w-])`, any case).
#[must_use]
pub fn mentions_user(body: &str, login: &str) -> bool {
    let chars: Vec<char> = body.chars().collect();
    let name: Vec<char> = login.chars().collect();
    chars.iter().enumerate().any(|(index, check)| {
        if *check != '@' {
            return false;
        }
        let before_ok = index
            .checked_sub(1)
            .and_then(|part| chars.get(part))
            .is_none_or(|byte| !(is_word(*byte) || matches!(byte, '/' | '.' | '@' | '-')));
        let end = index.saturating_add(1).saturating_add(name.len());
        let same = chars
            .get(index.saturating_add(1)..end)
            .is_some_and(|window| {
                window
                    .iter()
                    .zip(&name)
                    .all(|(first, second)| canon(*first) == canon(*second))
            });
        before_ok
            && same
            && chars
                .get(end)
                .is_none_or(|number| !(is_word(*number) || *number == '-'))
    })
}

struct Text {
    author: String,
    body: String,
    created_at: String,
}

fn nodes(connection: Option<&Value>) -> Vec<&Value> {
    connection
        .and_then(|node| node.get("nodes"))
        .and_then(Value::as_array)
        .map_or_default(|line| line.iter().filter(|node| node.is_object()).collect())
}

fn text_of(number: &Value) -> Text {
    let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
    Text {
        author: text(number.pointer("/author/login")).unwrap_or_default(),
        body: text(number.get("body")).unwrap_or_default(),
        created_at: text(number.get("publishedAt"))
            .or_else(|| text(number.get("createdAt")))
            .unwrap_or_default(),
    }
}

/// Every comment-like text on one resource node: issue comments, review bodies, and review comments.
fn texts_of(item: &Value) -> Vec<Text> {
    let reviews = nodes(item.get("reviews"));
    let mut all = nodes(item.get("comments"));
    all.extend(reviews.iter().copied());
    all.extend(reviews.iter().flat_map(|node| nodes(node.get("comments"))));
    all.into_iter().map(text_of).collect()
}

fn newest_mention(texts: &[Text], me: &str) -> Option<String> {
    let lowered = me.to_lowercase();
    let mut best: Option<(u64, &str)> = None;
    for text in texts {
        if text.author.to_lowercase() == lowered
            || text.created_at.is_empty()
            || !mentions_user(&text.body, me)
        {
            continue;
        }
        let at = parse_utc(&text.created_at).unwrap_or(0);
        if best.is_none_or(|(byte, _)| at > byte) {
            best = Some((at, &text.created_at));
        }
    }
    best.map(|(_, text)| text.to_owned())
}

/// The mentions in one reply, by URL. An item GitHub returned null for (deleted, or out of reach) has none; a reply with no
/// `data` fails the page.
///
/// # Errors
/// GitHub's first error message, else that the reply had no data.
pub fn parse_mention_reply(
    reply: &Value,
    urls: &[String],
    me: &str,
) -> Result<BTreeMap<String, String>, ReadError> {
    let Some(data) = reply.get("data").filter(|data| data.is_object()) else {
        return Err(reply
            .pointer("/errors/0/message")
            .and_then(Value::as_str)
            .filter(|matched| !matched.is_empty())
            .map_or(
                ReadError::Missing("GitHub reply to the mention scan had no data"),
                |text| ReadError::Reported(text.to_owned()),
            ));
    };
    let mut found = BTreeMap::new();
    for (index, url) in urls.iter().enumerate() {
        let at = data
            .get(format!("m{index}"))
            .filter(|node| node.is_object())
            .and_then(|item| newest_mention(&texts_of(item), me));
        if let Some(at) = at {
            found.insert(url.clone(), at);
        }
    }
    Ok(found)
}

/// Scan `urls` for mentions of `me`, one page per call.
///
/// # Errors
/// The text of a page that failed with no data.
pub async fn scan_mentions<Gql: GraphQl>(
    gql: &Gql,
    urls: &[String],
    me: &str,
) -> Result<BTreeMap<String, String>, ReadError> {
    let mut found = BTreeMap::new();
    for page in urls.chunks(URLS_PER_QUERY) {
        let reply = gql
            .query(&mention_query(page.len()), &mention_variables(page), false)
            .await?;
        found.extend(parse_mention_reply(&reply, page, me)?);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_variables_hold_each_url_by_position() {
        let value = mention_variables(&["https://github.com/o/r/pull/1".into(), "b".into()]);
        assert_eq!(
            value,
            json!({"u0": "https://github.com/o/r/pull/1", "u1": "b"})
        );
    }
}
