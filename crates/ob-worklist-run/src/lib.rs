//! `overbridge worklist` on this machine: the [`ob_worklist_cmd::Host`] of the Tickets pane.

use std::collections::HashMap;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ob_bindings::{BindingTarget, KeyBinding, Outcome};
use ob_cli::Env;
use ob_cli::git::Cli;
use ob_prlist::Lists;
use ob_proto::gui::WorkRow;
use ob_worklist::{Class, ClassKey, FrozenRow, Ranked, class_key, frozen_rows};
use ob_worklist_cmd::{
    Actions, Bound, Cache, Decorate, Decorated, Failure, Refresher, Source, Worklist,
};

/// Bare `worklist` only; a word after it is another command's.
pub const ROUTES: &[&[&str]] = &[&["worklist"]];

const TICK_MS: i64 = 1000;

/// A refresh running longer is killed, as the pane's other children are.
const REFRESH_LIMIT: Duration = Duration::from_secs(120);

/// A start running longer is killed.
const START_LIMIT: Duration = Duration::from_secs(120);

mod bound;

pub struct Machine {
    env: Env,
    own: Vec<String>,
    runs: bound::Runs,
    refresh: Option<(Child, Instant)>,
    classes: HashMap<ClassKey, Class>,
    fetch: Fetch,
    lists: ListsFetch,
    held: Option<serde_json::Value>,
}

pub type Fetch = fn() -> Option<serde_json::Value>;

pub type ListsFetch = fn() -> Lists;

impl std::fmt::Debug for Machine {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Machine")
            .field("own", &self.own)
            .finish_non_exhaustive()
    }
}

impl Machine {
    #[must_use]
    pub fn new(env: Env, own: Vec<String>, fetch: Fetch, lists: ListsFetch) -> Self {
        Self {
            env,
            own,
            runs: bound::Runs::default(),
            refresh: None,
            classes: HashMap::new(),
            fetch,
            lists,
            held: None,
        }
    }

    fn command(&self, words: &[&str]) -> Option<Command> {
        let (program, lead) = self.own.split_first()?;
        let mut command = Command::new(program);

        command.args(lead).args(words);

        Some(command)
    }
}

/// Empty when the held list is missing or not a cache.
fn read_cache(held: Option<&serde_json::Value>) -> (i64, Vec<WorkRow>, Vec<String>) {
    let Some(serde_json::Value::Object(cache)) = held else {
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

impl Source for Machine {
    fn read(&mut self) -> Cache {
        let answer = (self.fetch)();
        let unknown = answer.is_none();

        if let Some(held) = answer {
            self.held = Some(held);
        }

        let (at, rows, mut notes) = read_cache(self.held.as_ref());

        if unknown {
            notes.push("work list unavailable".to_owned());
        }
        let facts = ob_work::worklist_facts(&self.env, &Cli, &rows);

        self.classes = rows
            .iter()
            .zip(facts.classes)
            .filter_map(|(row, class)| {
                let found = class?;

                Some((
                    class_key(row),
                    Class {
                        name: found.name,
                        rank: found.rank,
                    },
                ))
            })
            .collect();

        Cache {
            at,
            silenced: facts.silenced,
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
        self.classes.get(&class_key(row)).cloned()
    }

    fn now_ms(&mut self) -> i64 {
        now()
    }
}

impl Refresher for Machine {
    fn begin_refresh(&mut self, force: bool) {
        let words: &[&str] = if force {
            &["worklist", "refresh", "--force"]
        } else {
            &["worklist", "refresh"]
        };
        self.refresh = self
            .command(words)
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

impl Decorate for Machine {
    fn decorate(&mut self, list: &[Ranked]) -> Option<Decorated> {
        let (decor, error) = ob_work::decorate_tickets(&self.env, &self.own, list)?;

        Some(Decorated { decor, error })
    }
}

impl Bound for Machine {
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

impl Actions for Machine {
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

        let held = (self.fetch)();

        match ob_work::toggle_url(&self.env.meta(), &(self.lists)(), held.as_ref(), url, at) {
            Ok(state) => format!("{state} {key}"),
            Err(error) => format!("error: could not save the silence for {key}: {error}"),
        }
    }
}

pub fn run(
    env: Env,
    own: Vec<String>,
    fetch: Fetch,
    lists: ListsFetch,
    err: &mut dyn std::io::Write,
) -> i32 {
    let mut pane = Worklist::new(Machine::new(env, own, fetch, lists));

    if ob_pane::run(&mut pane, TICK_MS).is_err() {
        // a closed stderr cannot be reported anywhere
        writeln!(err, "overbridge worklist needs a terminal").unwrap_or_default();

        return 1;
    }

    0
}

#[cfg(test)]
mod tests {
    use super::{Env, Machine, Source as _, child_error, read_cache};
    use pretty_assertions::assert_eq;

    #[test]
    fn a_cache_keeps_its_valid_rows_and_notes() {
        let text = r#"{"at": 5, "notes": ["jira down", 3], "rows": [
            {"repo":"app","id":"1","title":"t","url":"u","status":"todo","labels":[],"blockedBy":[],"updatedAt":"x"},
            {"repo":"app","id":"2","status":"nonsense"}]}"#;
        let (at, rows, notes) = read_cache(serde_json::from_str(text).ok().as_ref());

        assert_eq!(
            (at, rows.len(), notes),
            (5, 1, vec!["jira down".to_owned()])
        );
    }

    #[test]
    fn an_unanswered_read_keeps_the_rows_in_memory_and_says_so() {
        let dir = tempfile::tempdir().expect("tmp");
        let env = Env {
            cwd: dir.path().to_path_buf(),
            root: dir.path().to_path_buf(),
            name: None,
        };
        let mut machine = Machine::new(env, Vec::new(), || None, ob_prlist::Lists::default);
        machine.held = Some(serde_json::json!({"at": 5, "notes": [], "rows": []}));

        let cache = machine.read();

        assert_eq!(
            (cache.at, cache.notes),
            (5, vec!["work list unavailable".to_owned()])
        );
    }

    #[test]
    fn a_missing_or_misshapen_cache_is_empty() {
        for text in ["", "[]", r#"{"rows": []}"#, "not json"] {
            let held = serde_json::from_str(text).ok();

            assert_eq!(
                read_cache(held.as_ref()),
                (0, Vec::new(), Vec::new()),
                "{text}"
            );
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
