//! The notification probe: one conditional `GET /notifications` over the shared client. Judge and state live in `ob-prlist`, shared with the CLI.

use std::collections::BTreeSet;

pub use ob_prlist::{
    NotifAnswer, NotifState, NotifVerdict, is_quiet, judge_notifs, notif_request, read_notif_state,
    write_notif_state,
};

#[must_use]
pub fn watched_keys<'a>(urls: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
    ob_ids::watched_keys(urls)
        .iter()
        .map(ToString::to_string)
        .collect()
}

use crate::client::{GhClient, GhError, RestReply};

/// Where `GET /notifications` is read from, injected.
pub trait NotifSource: Send + Sync {
    /// One REST read of `path` with extra headers.
    fn get(
        &self,
        path: &str,
        headers: &[(&str, &str)],
    ) -> impl Future<Output = Result<RestReply, GhError>> + Send;
}

impl NotifSource for GhClient {
    async fn get(&self, path: &str, headers: &[(&str, &str)]) -> Result<RestReply, GhError> {
        self.rest_get(path, headers, false).await
    }
}

/// One conditional read: skipped while `X-Poll-Interval` has not elapsed. Never fails: a failed call is `Unusable`.
pub async fn probe_notifs<State: NotifSource>(
    source: &State,
    state: &NotifState,
    watched: &BTreeSet<String>,
    now: u64,
) -> NotifVerdict {
    if now < state.next_at {
        return NotifVerdict::Answer(NotifAnswer::Unchanged(state.clone()));
    }
    let (path, headers) = notif_request(state);
    let headers: Vec<(&str, &str)> = headers
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    match source.get(&path, &headers).await {
        Ok(reply) => judge_notifs(&reply, state, watched, now),
        Err(err) => NotifVerdict::Unusable(err.to_string()),
    }
}
