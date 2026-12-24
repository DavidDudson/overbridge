//! `GET /view/perf/<window>` and `GET /view/procs` answered in obd. The last `perf.json` and `usage.json` that parsed
//! stay in memory, so a file that stops parsing still answers with what it held, and says why.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use ob_perf::gui::{perf_of, procs_of};
use ob_perf::{UsageSnapshot, Views, WINDOWS};
use serde::Serialize;
use serde_json::json;

use crate::events::Events;
use crate::handler::Reply;
use crate::perf_run::PerfHandle;
use crate::view_extra::PERF_MAX_AGE_MS;

const PROCS: &str = "procs";
const PERF: &str = "perf";

/// A file as last parsed.
#[derive(Debug)]
struct Kept<T> {
    /// The modified time and length the file was last parsed at.
    stamp: Option<(SystemTime, u64)>,
    value: Arc<T>,
    problem: Option<String>,
}

impl<T: Default> Default for Kept<T> {
    fn default() -> Self {
        Self {
            stamp: None,
            value: Arc::default(),
            problem: None,
        }
    }
}

impl<T> Kept<T> {
    /// Parse `file` again when it changed. One that does not read or parse leaves the value; a missing one is no problem.
    fn read(&mut self, file: &Path, parse: impl FnOnce(&str) -> Result<T, String>) {
        let name = file.file_name().unwrap_or_default().display();
        let stamp = match std::fs::metadata(file) {
            Ok(found) => found.modified().ok().map(|at| (at, found.len())),
            Err(err) => {
                self.stamp = None;
                self.problem =
                    (err.kind() != ErrorKind::NotFound).then(|| format!("{name}: {err}"));
                return;
            }
        };

        if stamp.is_some() && stamp == self.stamp {
            return;
        }
        self.stamp = stamp;
        match std::fs::read_to_string(file)
            .map_err(|err| err.to_string())
            .and_then(|text| parse(&text))
        {
            Ok(value) => {
                self.value = Arc::new(value);
                self.problem = None;
            }
            Err(why) => self.problem = Some(format!("{name}: {why}")),
        }
    }
}

/// What the Perf routes keep between reads.
#[derive(Debug, Default)]
pub(crate) struct PerfViews {
    perf: Mutex<Kept<Views>>,
    procs: Mutex<Kept<Option<UsageSnapshot>>>,
}

fn load_perf(handle: &PerfHandle) -> (Arc<Views>, Option<String>) {
    let mut kept = handle
        .views()
        .perf
        .lock()
        .unwrap_or_else(PoisonError::into_inner);

    kept.read(&handle.meta().join("perf.json"), |text| {
        Views::parse(text).map_err(|err| err.to_string())
    });

    (Arc::clone(&kept.value), kept.problem.clone())
}

fn load_procs(handle: &PerfHandle) -> (Arc<Option<UsageSnapshot>>, Option<String>) {
    let mut kept = handle
        .views()
        .procs
        .lock()
        .unwrap_or_else(PoisonError::into_inner);

    kept.read(&handle.meta().join("usage.json"), |text| {
        serde_json::from_str(text)
            .map(Some)
            .map_err(|err| err.to_string())
    });

    (Arc::clone(&kept.value), kept.problem.clone())
}

fn stale(views: &Views) -> bool {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64() * 1000.0);
    let max = std::time::Duration::from_millis(PERF_MAX_AGE_MS).as_secs_f64() * 1000.0;

    views.at.is_none_or(|at| now - at > max)
}

fn model(built: &impl Serialize) -> Reply {
    match serde_json::to_value(built) {
        Ok(value) => Reply::json(200, &value),
        Err(err) => Reply::json(502, &json!({ "error": err.to_string() })),
    }
}

async fn blocking<T: Send + 'static>(
    handle: &PerfHandle,
    work: impl FnOnce(&PerfHandle) -> T + Send + 'static,
) -> Option<T> {
    let handle = handle.clone();

    tokio::task::spawn_blocking(move || work(&handle))
        .await
        .ok()
}

async fn window_reply(handle: &PerfHandle, events: &Events, window: &'static str) -> Option<Reply> {
    let (mut views, mut problem) = blocking(handle, load_perf).await?;

    if stale(&views) {
        handle.refresh(events).await;
        (views, problem) = blocking(handle, load_perf).await?;
    }
    let problem = problem.or_else(|| handle.last_error());

    blocking(handle, move |_| model(&perf_of(window, &views, problem))).await
}

/// Whether `rest` (the path past `/view/`) is one of these views.
#[must_use]
pub(crate) fn claims(rest: &str) -> bool {
    rest == PROCS || rest.split('/').next() == Some(PERF)
}

/// Answer one `GET /view/<rest>` that [`claims`] took; 404 for a window `perf.json` does not have.
pub(crate) async fn answer(handle: &PerfHandle, events: &Events, rest: &str) -> Option<Reply> {
    if rest == PROCS {
        return blocking(handle, |found| {
            let (snapshot, problem) = load_procs(found);

            model(&procs_of(snapshot.as_ref().as_ref(), problem))
        })
        .await;
    }
    let asked = rest.strip_prefix("perf/");

    match WINDOWS.into_iter().find(|window| Some(*window) == asked) {
        Some(window) => window_reply(handle, events, window).await,
        None => Some(Reply::json(
            404,
            &json!({ "error": format!("no view {rest}") }),
        )),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::files::meta_dir;

    fn root() -> (tempfile::TempDir, PerfHandle) {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(meta_dir(dir.path())).expect("meta");
        let handle = PerfHandle::new(dir.path());

        (dir, handle)
    }

    fn write(handle: &PerfHandle, name: &str, text: &str) {
        std::fs::write(handle.meta().join(name), text).expect("write");
    }

    /// A `perf.json` computed now, holding one error in its `all` window.
    fn kept_error(handle: &PerfHandle) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_millis();
        let row = r#"{"component":"server","message":"kept","count":1,"firstAt":1,"lastAt":2,"workspaces":[]}"#;

        write(
            handle,
            "perf.json",
            &format!(r#"{{"at":{now},"windows":{{"all":{{"errors":[{row}]}}}}}}"#),
        );
    }

    async fn get(handle: &PerfHandle, rest: &str) -> (u16, Value) {
        let got = answer(handle, &Events::default(), rest)
            .await
            .expect("reply");

        (
            got.status,
            serde_json::from_str(&got.body).expect("json body"),
        )
    }

    async fn errors_and_problem(handle: &PerfHandle) -> (Value, Value) {
        let (_, body) = get(handle, "perf/all").await;

        (
            body["errors"][0]["message"].clone(),
            body["problem"].clone(),
        )
    }

    #[tokio::test]
    async fn a_read_that_rebuilds_says_so_on_the_event_stream() {
        let (_dir, handle) = root();
        let events = Events::starting_at(100);
        answer(&handle, &events, "perf/all").await.expect("reply");
        let mut stream = events.subscribe(std::time::Duration::from_secs(60), Some(100));
        let mut frames = Vec::new();

        for _ in 0..4 {
            let frame = stream.next().await.expect("frame");

            frames.push(String::from_utf8_lossy(&frame).into_owned());
        }

        assert_eq!(
            frames[2..],
            [
                "event: changed\nid: 101\ndata: {\"key\":\"perf\",\"seq\":101}\n\n",
                "event: changed\nid: 102\ndata: {\"key\":\"stats\",\"seq\":102}\n\n",
            ]
        );
    }

    #[tokio::test]
    async fn the_four_windows_are_served_and_no_other() {
        let (_dir, handle) = root();
        let mut statuses = Vec::new();

        for rest in [
            "perf/1h", "perf/24h", "perf/7d", "perf/all", "perf/2h", "perf",
        ] {
            statuses.push(get(&handle, rest).await.0);
        }

        assert_eq!(statuses, [200, 200, 200, 200, 404, 404]);
    }

    #[tokio::test]
    async fn a_forced_refresh_shows_on_the_next_read() {
        let (_dir, handle) = root();
        kept_error(&handle);
        let before = errors_and_problem(&handle).await;

        crate::perf_run::answer(&handle, &Events::default(), Some("force=1")).await;
        let after = errors_and_problem(&handle).await;

        assert_eq!(
            (before, after),
            ((json!("kept"), Value::Null), (Value::Null, Value::Null))
        );
    }

    #[tokio::test]
    async fn a_broken_perf_json_keeps_the_last_views_and_says_why() {
        let (_dir, handle) = root();
        kept_error(&handle);
        get(&handle, "perf/all").await;

        write(&handle, "perf.json", "{");

        assert_eq!(
            errors_and_problem(&handle).await,
            (
                json!("kept"),
                json!("perf.json: EOF while parsing an object at line 1 column 1")
            )
        );
    }

    #[tokio::test]
    async fn with_nothing_kept_a_broken_perf_json_is_empty_and_says_why() {
        let (_dir, handle) = root();
        // a rebuild would replace the broken file, so make it fail
        write(&handle, "state.json", "{");
        write(&handle, "perf.json", "[");

        assert_eq!(
            errors_and_problem(&handle).await,
            (
                Value::Null,
                json!("perf.json: EOF while parsing a list at line 1 column 1")
            )
        );
    }

    #[tokio::test]
    async fn a_broken_usage_json_keeps_the_last_sample_and_says_why() {
        let (_dir, handle) = root();
        let none = get(&handle, "procs").await.1;
        write(&handle, "usage.json", r#"{"at":7,"groups":[]}"#);
        get(&handle, "procs").await;
        write(&handle, "usage.json", "{");
        let broken = get(&handle, "procs").await.1;

        assert_eq!(
            (none, broken),
            (
                json!({ "groups": [] }),
                json!({
                    "at": 7,
                    "problem": "usage.json: EOF while parsing an object at line 1 column 1",
                    "groups": []
                })
            )
        );
    }
}
