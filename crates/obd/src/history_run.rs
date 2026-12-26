use std::sync::atomic::{AtomicBool, Ordering};

use ob_history::store::{Files, Logs, safe_name};
use ob_history_native::{Asked, serve_logs};
use serde_json::{Value, json};

use crate::analytics_run::AnalyticsHandle;
use crate::handler::Reply;
use crate::top_store::TopStore;

pub const ROUTE: &str = "/history";
pub(crate) const BODY_MAX: usize = 64 * 1024;

#[derive(Debug)]
struct Snapshot<'a> {
    analytics: &'a AnalyticsHandle,
    failed: AtomicBool,
}

impl Logs for Snapshot<'_> {
    fn workspaces(&self, dir: &str) -> Vec<String> {
        Files(self.analytics.meta()).workspaces(dir)
    }

    fn lines(&self, dir: &str, ws: &str) -> Vec<u8> {
        self.analytics
            .try_lines(dir, &safe_name(ws))
            .unwrap_or_else(|| {
                self.failed.store(true, Ordering::Relaxed);
                Vec::new()
            })
    }
}

fn unavailable(why: &str) -> Reply {
    Reply::json(502, &json!({ "error": why }))
}

pub(crate) fn answer(analytics: &AnalyticsHandle, body: &[u8], tops: &TopStore) -> Reply {
    let Ok(asked) = serde_json::from_slice::<Asked>(body) else {
        return Reply::json(400, &json!({ "error": "body must be a history request" }));
    };
    if !analytics.caught_up() {
        return unavailable("analytics is behind");
    }
    let snapshot = Snapshot {
        analytics,
        failed: AtomicBool::new(false),
    };
    let served = serve_logs(
        &asked.argv,
        analytics.meta(),
        &snapshot,
        asked.tz.as_deref(),
        &|ws| tops.get(ws).map(|held| Value::clone(&held)),
    );
    if snapshot.failed.load(Ordering::Relaxed) {
        return unavailable("analytics cannot be read");
    }

    Reply::json(200, &json!(served))
}

#[cfg(test)]
mod tests {
    use ob_history_native::Served;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::files::meta_dir;

    const BODY: &[u8] = br#"{"argv":["history","--by","jobs","--json"],"tz":null}"#;

    fn root_with_a_job() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let folder = meta_dir(root.path()).join("job-history");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("server.jsonl"),
            "{\"kind\":\"job\",\"at\":1000,\"job\":\"sweep\",\"ms\":5,\"outcome\":\"ok\"}\n",
        )
        .unwrap();
        root
    }

    #[test]
    fn answers_from_the_database_what_the_files_answer() {
        let root = root_with_a_job();
        let meta = meta_dir(root.path());
        let asked: Asked = serde_json::from_slice(BODY).unwrap();
        let from_files = ob_history_native::serve_cli(&asked.argv, &meta, &|_| None);
        let handle = AnalyticsHandle::new(root.path());
        assert_eq!(answer(&handle, BODY, &TopStore::default()).status, 200);
        std::fs::write(meta.join("job-history/server.jsonl"), "").unwrap();

        let reply = answer(&handle, BODY, &TopStore::default());

        assert_eq!(
            serde_json::from_str::<Served>(&reply.body).unwrap(),
            from_files
        );
        assert!(from_files.out.contains("sweep"), "{from_files:?}");
    }

    #[test]
    fn a_database_that_cannot_open_is_not_answered() {
        let root = root_with_a_job();
        std::fs::create_dir_all(ob_analytics::path(&meta_dir(root.path()))).unwrap();

        let reply = answer(
            &AnalyticsHandle::new(root.path()),
            BODY,
            &TopStore::default(),
        );

        assert_eq!(reply.status, 502);
    }
}
