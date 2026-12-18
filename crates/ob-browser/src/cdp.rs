//! CDP over `--remote-debugging-pipe`: NUL-terminated JSON messages, no websocket and no HTTP.
//!
//! [`encode`] writes one request; [`Decoder`] takes whatever bytes a read returned (half a message, three messages)
//! and hands back the complete ones.

use serde_json::{Value, json};

/// The largest message accepted: a screencast frame is a base64 JPEG of a few megabytes.
pub const MAX_MESSAGE_BYTES: usize = 32 * 1024 * 1024;

/// What the browser sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    /// The answer to the request with this id.
    Response {
        id: u64,
        outcome: Result<Value, String>,
    },
    /// A domain event such as `Page.screencastFrame`.
    Event { method: String, params: Value },
}

/// A message that cannot be used.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DecodeError {
    #[error("message is not JSON: {0}")]
    Json(String),
    #[error("message is neither a response nor an event")]
    Shape,
    #[error("message over {MAX_MESSAGE_BYTES} bytes")]
    TooLong,
}

/// One request, ready to write to the browser's input pipe.
#[must_use]
pub fn encode(id: u64, method: &str, params: &Value) -> Vec<u8> {
    encode_in(id, method, params, None)
}

/// One request for a page session, or for the browser itself when there is none.
///
/// `session` is a flat session id from `Target.attachedToTarget`; Page, Input and Runtime commands only work inside one.
#[must_use]
pub fn encode_in(id: u64, method: &str, params: &Value, session: Option<&str>) -> Vec<u8> {
    let mut bytes = session
        .map_or_else(
            || json!({"id": id, "method": method, "params": params}),
            |session| json!({"id": id, "method": method, "params": params, "sessionId": session}),
        )
        .to_string()
        .into_bytes();
    bytes.push(0);
    bytes
}

/// Reassembles messages from pipe reads.
#[derive(Debug, Default)]
pub struct Decoder {
    pending: Vec<u8>,
    /// The rest of an over-long message is being skipped, up to its terminator.
    discarding: bool,
}

impl Decoder {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes a read and returns every message it completed. A bad message is an `Err` in its place and the rest
    /// still decode; a message over the cap is dropped to its terminator.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Result<Message, DecodeError>> {
        let mut out = Vec::new();
        let mut parts = bytes.split(|byte| *byte == 0).peekable();
        while let Some(part) = parts.next() {
            let ended = parts.peek().is_some();
            if ended || !part.is_empty() {
                self.take(part, ended, &mut out);
            }
        }
        out
    }

    fn take(&mut self, body: &[u8], ended: bool, out: &mut Vec<Result<Message, DecodeError>>) {
        if self.discarding {
            self.discarding = !ended;
            return;
        }
        if self.pending.len().saturating_add(body.len()) > MAX_MESSAGE_BYTES {
            self.pending.clear();
            self.discarding = !ended;
            out.push(Err(DecodeError::TooLong));
            return;
        }
        self.pending.extend_from_slice(body);
        if ended {
            let message = std::mem::take(&mut self.pending);
            if !message.is_empty() {
                out.push(parse(&message));
            }
        }
    }
}

fn parse(bytes: &[u8]) -> Result<Message, DecodeError> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|error| DecodeError::Json(error.to_string()))?;
    if let Some(id) = value.get("id").and_then(Value::as_u64) {
        let outcome = value.get("error").map_or_else(
            || Ok(value.get("result").cloned().unwrap_or(Value::Null)),
            |error| {
                Err(error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown error")
                    .to_owned())
            },
        );
        return Ok(Message::Response { id, outcome });
    }
    value
        .get("method")
        .and_then(Value::as_str)
        .map_or(Err(DecodeError::Shape), |method| {
            Ok(Message::Event {
                method: method.to_owned(),
                params: value.get("params").cloned().unwrap_or(Value::Null),
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(message: Result<Message, DecodeError>) -> Message {
        message.unwrap()
    }

    #[test]
    fn a_request_is_json_then_one_nul() {
        let bytes = encode(7, "Page.enable", &json!({}));
        assert_eq!(
            bytes,
            b"{\"id\":7,\"method\":\"Page.enable\",\"params\":{}}\0"
        );
    }

    #[test]
    fn messages_split_across_reads_decode_once_whole() {
        let wire = b"{\"id\":1,\"result\":{\"ok\":true}}\0{\"method\":\"Page.screencastFrame\",\"params\":{\"sessionId\":3}}\0";
        for cut in [1, 10, 31, wire.len() - 1] {
            let mut decoder = Decoder::new();
            let mut got = decoder.push(&wire[..cut]);
            got.extend(decoder.push(&wire[cut..]));
            let got: Vec<Message> = got.into_iter().map(ok).collect();
            assert_eq!(
                got,
                vec![
                    Message::Response {
                        id: 1,
                        outcome: Ok(json!({"ok": true}))
                    },
                    Message::Event {
                        method: "Page.screencastFrame".to_owned(),
                        params: json!({"sessionId": 3})
                    },
                ],
                "cut at {cut}"
            );
        }
    }

    #[test]
    fn an_error_answer_carries_its_message_and_a_bad_message_spares_the_next() {
        let mut decoder = Decoder::new();
        let got = decoder.push(b"{\"id\":2,\"error\":{\"code\":-32601,\"message\":\"no such method\"}}\0not json\0{\"x\":1}\0{\"id\":3,\"result\":{}}\0");
        assert_eq!(
            got[0],
            Ok(Message::Response {
                id: 2,
                outcome: Err("no such method".to_owned())
            })
        );
        assert!(matches!(got[1], Err(DecodeError::Json(_))));
        assert_eq!(got[2], Err(DecodeError::Shape));
        assert_eq!(
            got[3],
            Ok(Message::Response {
                id: 3,
                outcome: Ok(json!({}))
            })
        );
    }

    #[test]
    fn a_message_over_the_cap_is_dropped_and_the_stream_recovers() {
        let mut decoder = Decoder::new();
        let big = vec![b'a'; MAX_MESSAGE_BYTES + 1];
        let mut got = decoder.push(&big);
        got.extend(decoder.push(b"more\0{\"id\":4,\"result\":1}\0"));
        assert_eq!(got[0], Err(DecodeError::TooLong));
        assert_eq!(
            got[1],
            Ok(Message::Response {
                id: 4,
                outcome: Ok(json!(1))
            })
        );
        assert_eq!(got.len(), 2);
    }
}
