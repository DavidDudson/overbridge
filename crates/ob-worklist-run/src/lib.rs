//! `overbridge worklist`: the Tickets pane of `ob-worklist-cmd` on this machine: the cache file, the check-queue classes, the refresh,
//! start and silence children and the browser. The pane's keys and rows are `ob-worklist-cmd`'s; this crate is only its [`ob_worklist_cmd::Host`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ob_bindings::{BindingTarget, KeyBinding, Outcome};
use ob_cli::Env;
use ob_cli::git::Cli;
use ob_cli::worklist::Row;
use ob_mux::Mux;
use ob_proto::gui::WorkRow;
use ob_worklist::{Class, FrozenRow, Ranked, frozen_rows, key_of};
use ob_worklist_cmd::{
    Actions, Bound, Cache, Decorate, Decorated, Failure, Refresher, Source, Worklist,
};

/// The commands this crate answers: the bare `worklist` pane. A word after it is another command's, which the caller leaves to them.
pub const ROUTES: &[&[&str]] = &[&["worklist"]];

/// How often the pane reads the world.
const TICK_MS: i64 = 1000;

/// A refresh that runs longer than this is killed, as the pane's other children are.
const REFRESH_LIMIT: Duration = Duration::from_secs(120);

/// A start that runs longer than this is killed.
const START_LIMIT: Duration = Duration::from_secs(120);

mod bound;
mod decor;

/// What a class is looked up by: rows sharing a key still differ in labels.
type ClassKey = (String, Vec<String>);

/// The pane's host on this machine.
pub struct Machine<'mux> {
    env: Env,
    own: Vec<String>,
    mux: &'mux dyn Mux,
    runs: bound::Runs,
    refresh: Option<(Child, Instant)>,
    classes: HashMap<ClassKey, Class>,
}

impl std::fmt::Debug for Machine<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Machine")
            .field("own", &self.own)
            .finish_non_exhaustive()
    }
}

impl<'mux> Machine<'mux> {
    #[must_use]
    pub fn new(env: Env, own: Vec<String>, mux: &'mux dyn Mux) -> Self {
        Self {
            env,
            own,
            mux,
            runs: bound::Runs::default(),
            refresh: None,
            classes: HashMap::new(),
        }
    }

    fn cache_path(&self) -> PathBuf {
        self.env.meta().join("worklist.json")
    }

    fn command(&self, words: &[&str]) -> Option<Command> {
        let (program, lead) = self.own.split_first()?;
        let mut command = Command::new(program);

        command.args(lead).args(words);

        Some(command)
    }
}

fn row_of(row: &WorkRow) -> Row {
    Row {
        repo: row.repo.clone(),
        repos: row.repos.clone(),
        id: row.id.clone(),
        title: row.title.clone(),
        status: serde_json::to_value(&row.status)
            .ok()
            .and_then(|status| status.as_str().map(str::to_owned))
            .unwrap_or_default(),
        labels: row.labels.clone(),
        blocked_by: row.blocked_by.clone(),
        parent: row.parent.clone(),
        priority: row.priority.map(f64::from),
        kind: row.kind.clone(),
        updated_at: row.updated_at.clone(),
    }
}

/// The cached list: its rows that read as work rows, its notes and its time; empty when the file is missing or is not a cache.
fn read_cache(text: &str) -> (i64, Vec<WorkRow>, Vec<String>) {
    let Ok(serde_json::Value::Object(cache)) = serde_json::from_str(text) else {
        return (0, Vec::new(), Vec::new());
    };
    let (Some(serde_json::Value::Array(rows)), Some(serde_json::Value::Array(notes))) =
        (cache.get("rows"), cache.get("notes"))
    else {
        return (0, Vec::new(), Vec::new());
    };

    (
        cache
            .get("at")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or_default(),
        rows.iter()
            .filter_map(|row| serde_json::from_value(row.clone()).ok())
            .collect(),
        notes
            .iter()
            .filter_map(|note| note.as_str().map(str::to_owned))
            .collect(),
    )
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or_default()
}

/// The last non-empty stderr line without its `overbridge: ` prefix, else `what` failed with the exit.
fn child_error(what: &str, stderr: &str, exit: Option<i32>) -> String {
    stderr
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .map_or_else(
            || {
                format!(
                    "{what} failed with exit code {}",
                    exit.map_or_else(|| "?".to_owned(), |code| code.to_string())
                )
            },
            |line| line.strip_prefix("overbridge: ").unwrap_or(line).to_owned(),
        )
}

impl Source for Machine<'_> {
    fn read(&mut self) -> Cache {
        let text = std::fs::read_to_string(self.cache_path()).unwrap_or_default();
        let (at, rows, notes) = read_cache(&text);
        let urls: Vec<String> = rows.iter().map(|row| row.url.clone()).collect();
        let loaded: Vec<Row> = rows.iter().map(row_of).collect();
        let classes = ob_cli::worklist::classes(&self.env, &Cli, &loaded);

        self.classes = rows
            .iter()
            .zip(classes)
            .filter_map(|(row, class)| {
                let found = class?;

                Some((
                    (key_of(row), row.labels.clone()),
                    Class {
                        name: found.name,
                        rank: found.rank,
                    },
                ))
            })
            .collect();

        Cache {
            at,
            silenced: ob_work::silenced_among(&self.env.meta(), &urls),
            rows,
            notes,
        }
    }

    fn frozen(&mut self) -> Result<Vec<FrozenRow>, Failure> {
        let path = self.env.meta().join("state.json");
        let text = std::fs::read_to_string(&path)
            .map_err(|error| Failure(format!("{}: {error}", path.display())))?;
        let state =
            serde_json::from_str(&text).map_err(|error| Failure(format!("state.json: {error}")))?;

        Ok(frozen_rows(&state))
    }

    fn class_of(&self, row: &WorkRow) -> Option<Class> {
        self.classes
            .get(&(key_of(row), row.labels.clone()))
            .cloned()
    }

    fn now_ms(&mut self) -> i64 {
        now()
    }
}

impl Refresher for Machine<'_> {
    fn begin_refresh(&mut self, _force: bool) {
        self.refresh = self
            .command(&["worklist", "refresh"])
            .and_then(|mut command| {
                command
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .spawn()
                    .ok()
            })
            .map(|child| (child, Instant::now()));
    }

    fn poll_refresh(&mut self) -> Option<Result<(), Failure>> {
        let Some((child, began)) = self.refresh.as_mut() else {
            // nothing started: the refresh could not run, so say so once
            return Some(Err(Failure(
                "could not run overbridge worklist refresh".to_owned(),
            )));
        };

        if matches!(child.try_wait(), Ok(None)) {
            if began.elapsed() < REFRESH_LIMIT {
                return None;
            }

            drop(child.kill());
        }

        let (child, _) = self.refresh.take()?;
        let output = child.wait_with_output().ok();
        let stderr = output
            .as_ref()
            .map_or_default(|done| String::from_utf8_lossy(&done.stderr).into_owned());
        let code = output.as_ref().and_then(|done| done.status.code());

        Some(if code == Some(0) {
            Ok(())
        } else {
            Err(Failure(child_error("worklist refresh", &stderr, code)))
        })
    }
}

impl Decorate for Machine<'_> {
    fn decorate(&mut self, list: &[Ranked]) -> Option<Decorated> {
        let records = ob_work::decorate_list(&self.env, &self.own, "tickets", &|| {
            (decor::tickets_input(list), decor::tickets_key(list))
        })?;

        Some(decor::decorated(&records))
    }
}

impl Bound for Machine<'_> {
    fn bindings(&mut self, reload: bool) -> (Vec<KeyBinding>, Option<String>) {
        self.runs.bindings(&self.env, reload)
    }

    fn target(&mut self, row: &WorkRow) -> BindingTarget {
        bound::Runs::target(&self.env, row)
    }

    fn begin(&mut self, binding: &KeyBinding, target: &BindingTarget, input: Option<&str>) {
        let mut runs = std::mem::take(&mut self.runs);

        runs.begin(self, binding, target, input);
        self.runs = runs;
    }

    fn poll_binding(&mut self) -> Option<Outcome> {
        self.runs.poll()
    }
}

impl Actions for Machine<'_> {
    fn open(&mut self, url: &str) {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };

        // no opener installed is not an error the pane can act on
        drop(
            Command::new(opener)
                .arg(url)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn(),
        );
    }

    fn start(&mut self, repo: &str, id: &str) -> Result<(), Failure> {
        let what = format!("overbridge start {repo} {id}");
        let mut command = self
            .command(&["start", repo, id])
            .ok_or_else(|| Failure("could not run overbridge start: no command".to_owned()))?;
        let done = ob_spawn::capture(&mut command, START_LIMIT)
            .map_err(|error| Failure(format!("could not run overbridge start: {error}")))?;

        if done.success {
            Ok(())
        } else {
            Err(Failure(child_error(&what, &done.stderr, None)))
        }
    }

    fn thaw(&mut self, ws: &str) -> Result<(), Failure> {
        let what = format!("overbridge thaw {ws}");
        let mut command = self
            .command(&["thaw", ws])
            .ok_or_else(|| Failure("could not run overbridge thaw: no command".to_owned()))?;
        let done = ob_spawn::capture(&mut command, START_LIMIT)
            .map_err(|error| Failure(format!("could not run overbridge thaw: {error}")))?;

        if done.success {
            Ok(())
        } else {
            Err(Failure(child_error(&what, &done.stderr, None)))
        }
    }

    fn silence(&mut self, url: &str, key: &str) -> String {
        let at = u64::try_from(now()).unwrap_or_default();

        match ob_work::toggle_url(&self.env.meta(), url, at) {
            Ok(state) => format!("{state} {key}"),
            Err(error) => format!("error: could not save the silence for {key}: {error}"),
        }
    }
}

/// Run the Tickets pane in this terminal: the exit code.
pub fn run(env: Env, own: Vec<String>, mux: &dyn Mux, err: &mut dyn std::io::Write) -> i32 {
    let mut pane = Worklist::new(Machine::new(env, own, mux));

    if ob_pane::run(&mut pane, TICK_MS).is_err() {
        // a closed stderr cannot be reported anywhere
        writeln!(err, "overbridge worklist needs a terminal").unwrap_or_default();

        return 1;
    }

    0
}

#[cfg(test)]
mod tests {
    use super::{child_error, read_cache};
    use pretty_assertions::assert_eq;

    #[test]
    fn a_cache_keeps_its_valid_rows_and_notes() {
        let text = r#"{"at": 5, "notes": ["jira down", 3], "rows": [
            {"repo":"app","id":"1","title":"t","url":"u","status":"todo","labels":[],"blockedBy":[],"updatedAt":"x"},
            {"repo":"app","id":"2","status":"nonsense"}]}"#;
        let (at, rows, notes) = read_cache(text);

        assert_eq!(
            (at, rows.len(), notes),
            (5, 1, vec!["jira down".to_owned()])
        );
    }

    #[test]
    fn a_missing_or_misshapen_cache_is_empty() {
        for text in ["", "[]", r#"{"rows": []}"#, "not json"] {
            assert_eq!(read_cache(text), (0, Vec::new(), Vec::new()), "{text}");
        }
    }

    #[test]
    fn a_child_failure_is_its_last_stderr_line() {
        assert_eq!(
            child_error("start", "noise\noverbridge: no such repo\n\n", Some(1)),
            "no such repo"
        );
        assert_eq!(
            child_error("overbridge start a b", "", Some(2)),
            "overbridge start a b failed with exit code 2"
        );
    }
}
