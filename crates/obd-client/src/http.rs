//! A call to the server over [`ob_daemon_http`], and the path encoding its routes take.

use std::path::Path;
use std::time::Duration;

use ob_daemon_http::{Limits, Request, exchange};
use ob_daemon_proto::wire::Reply;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

/// How much of a reply is read before giving up on it.
const MAX_REPLY: u64 = 4 * 1024 * 1024;
/// How far past its timeout a call may run: a socket timeout is idle time, this bounds the total.
const DEADLINE_SLACK: Duration = Duration::from_millis(200);

/// What `encodeURIComponent` leaves alone besides letters and digits: `-_.!~*'()`.
const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

/// Like `encodeURIComponent`.
#[must_use]
pub fn encode_component(text: &str) -> String {
    utf8_percent_encode(text, COMPONENT).to_string()
}

/// What one call says: the line, the headers and the body.
pub(crate) struct Call<'a> {
    pub(crate) method: &'a str,
    pub(crate) path: &'a str,
    pub(crate) headers: &'a [(&'a str, String)],
    pub(crate) body: Option<&'a str>,
}

/// One call to the server, answered whole; `None` when anything fails.
pub(crate) fn request(sock: &Path, call: &Call<'_>, timeout: Duration) -> Option<Reply> {
    let Call {
        method,
        path,
        headers,
        body,
    } = *call;
    let fields: Vec<(&str, &str)> = headers
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .chain(body.map(|_| ("content-type", "application/json")))
        .collect();
    let answer = exchange(
        sock,
        &Request {
            method,
            path,
            headers: &fields,
            body: body.map(str::as_bytes),
        },
        Limits {
            idle: timeout,
            total: Some(timeout.saturating_add(DEADLINE_SLACK)),
            max: Some(MAX_REPLY),
        },
    )
    .ok()?;

    Some(Reply {
        status: answer.head.status,
        body: String::from_utf8_lossy(&answer.body).into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case("ws1", "ws1")]
    #[case("a b", "a%20b")]
    #[case("feat/x?y", "feat%2Fx%3Fy")]
    #[case("it's (ok)!~*.-_", "it's%20(ok)!~*.-_")]
    #[case("é", "%C3%A9")]
    fn encodes_like_encode_uri_component(#[case] input: &str, #[case] want: &str) {
        assert_eq!(encode_component(input), want);
    }
}
