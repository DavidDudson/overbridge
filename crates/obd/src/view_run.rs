//! `GET /view/<path>` answered in obd: the GUI view models over the meta dir's files, built by `ob_view::read::view`.
//!
//! The paths it serves are the ones `ob view` serves. `review` and `stats` have no Rust reader yet, so they are not
//! routed here and the TS server answers them. A path it routes but cannot build is answered here: 404 for an unknown
//! view or workspace, 502 for a file that does not read (the TS route's statuses).

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use ob_view::read::{Probe, ViewError, view};
use serde_json::json;

use crate::files::pid_alive;

/// What the route's paths start with.
const PREFIX: &str = "/view/";

/// The views `ob_view::read::view` builds.
const SERVED: [&str; 7] = [
    "sidebar", "agent", "turns", "requests", "top", "worklist", "prs",
];

/// The view path of a request path when this daemon builds that view: `/view/turns/ws1` is `turns/ws1`.
pub(crate) fn served(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(PREFIX)?;
    let name = rest.split('/').next().unwrap_or_default();

    SERVED.contains(&name).then_some(rest)
}

/// A view's HTTP status and JSON body; the daemon wraps it in its reply.
pub(crate) struct Answer {
    pub(crate) status: u16,
    pub(crate) body: String,
}

impl Answer {
    fn new(status: u16, body: &impl serde::Serialize) -> Self {
        Self {
            status,
            body: serde_json::to_string(body).unwrap_or_default(),
        }
    }
}

/// The meta dir the views read.
#[derive(Debug, Clone)]
pub(crate) struct ViewHandle {
    meta: PathBuf,
}

impl ViewHandle {
    pub(crate) const fn new(meta: PathBuf) -> Self {
        Self { meta }
    }

    /// The status and JSON body for view `path` (as `served` returned it), with the clock read now.
    pub(crate) fn answer(&self, path: &str) -> Answer {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|since| u64::try_from(since.as_millis()).ok())
            .unwrap_or(0);
        let probe = Probe {
            now_ms,
            alive: &pid_alive,
        };

        match view(&self.meta, path, probe) {
            Ok(model) => Answer::new(200, &model),
            Err(err @ (ViewError::NoView(_) | ViewError::NoWorkspace(_))) => {
                Answer::new(404, &json!({ "error": err.to_string() }))
            }
            Err(err) => Answer::new(502, &json!({ "error": err.to_string() })),
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{ViewHandle, served};

    #[rstest]
    #[case::sidebar("/view/sidebar", Some("sidebar"))]
    #[case::per_workspace("/view/turns/ws1", Some("turns/ws1"))]
    #[case::list("/view/prs/reviews", Some("prs/reviews"))]
    #[case::bad_argument_is_ours_to_refuse("/view/turns/../x", Some("turns/../x"))]
    #[case::review_stays_with_ts("/view/review", None)]
    #[case::stats_stays_with_ts("/view/stats", None)]
    #[case::unknown("/view/nope", None)]
    #[case::not_a_view("/status", None)]
    #[case::prefix_alone("/view/", None)]
    fn only_the_views_rust_builds_are_routed(#[case] path: &str, #[case] want: Option<&str>) {
        assert_eq!(served(path), want);
    }

    #[rstest]
    #[case::empty_sidebar("sidebar", 200, r#"{"workspaces":[]}"#)]
    #[case::unknown_workspace("turns/nope", 404, r#"{"error":"no workspace nope"}"#)]
    #[case::unknown_view("sidebar/x", 404, r#"{"error":"no view sidebar/x"}"#)]
    fn a_view_answers_with_the_status_the_ts_route_gave(
        #[case] path: &str,
        #[case] status: u16,
        #[case] body: &str,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let reply = ViewHandle::new(dir.path().to_path_buf()).answer(path);

        assert_eq!((reply.status, reply.body.as_str()), (status, body));
    }

    #[test]
    fn a_state_file_that_does_not_parse_is_a_502() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("state.json"), "{nope").unwrap();

        assert_eq!(
            ViewHandle::new(dir.path().to_path_buf())
                .answer("sidebar")
                .status,
            502
        );
    }
}
