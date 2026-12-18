//! The notification probe over the shared client: one conditional read of `GET /notifications`. The judge and the state live in
//! `ob-prlist`, which the native CLI shares.

use std::collections::BTreeSet;

pub use ob_prlist::{
    DEFAULT_POLL_SECONDS, MAX_POLL_SECONDS, NOTIFS_PER_PAGE, NotifAnswer, NotifState, NotifVerdict,
    is_quiet, judge_notifs, notif_request, notif_state_path, read_notif_state, watched_keys,
    write_notif_state,
};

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
