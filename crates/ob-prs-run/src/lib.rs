//! `overbridge prs` and `overbridge reviews`: the Pull Requests pane of `ob-prs-cmd` on this machine: the list caches, the refresh,
//! action, review and watch children, the held feedback files and the browser. The pane's keys and rows are `ob-prs-cmd`'s; this
//! crate is only its [`Host`](ob_prs_cmd::Host).

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_bindings::{BindingTarget, KeyBinding, Outcome};
use ob_cli::Env;
use ob_mux::Mux;
use ob_prs_cmd::{
    Actions, Bound, Cache, Decorate, Decorated, Facts, Failure, Feedback, Held, Job, PrAction,
    PrPane, PrRow, Refresher, ReviewEvent, Reviews, Source, Table,
};
use serde_json::Value;

mod bound;
mod decor;
mod facts;
mod held;
mod overlay;
mod task;

use task::Task;

/// The commands this crate answers: the bare `prs` and `reviews` panes. A word after them is another command's.
pub const ROUTES: &[&[&str]] = &[&["prs"], &["reviews"]];

/// How often the pane reads the world.
const TICK_MS: i64 = 1000;

/// A child that runs longer than this is killed, as the pane's other children are.
const REFRESH_LIMIT: Duration = Duration::from_secs(120);

/// A post, dismissal or action child that runs longer than this is killed.
const ACT_LIMIT: Duration = Duration::from_secs(120);

/// A mention scan is started at most this often, in ms.
const MENTION_REFRESH_MS: i64 = 5 * 60_000;

type Refresh = Task<Result<String, Failure>>;

/// The pane's host on this machine.
pub struct Machine<'mux> {
    env: Env,
    own: Vec<String>,
    mux: &'mux dyn Mux,
    runs: bound::Runs,
    refreshing: HashMap<&'static str, Refresh>,
    acting: Option<Task<Outcome>>,
    seen: HashMap<String, Value>,
    login: Option<String>,
    prs: Vec<PrRow>,
    reviews: Vec<PrRow>,
}

impl std::fmt::Debug for Machine<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Machine")
            .field("own", &self.own)
            .finish_non_exhaustive()
    }
}

const fn kind_of(table: Table) -> &'static str {
    match table {
        Table::Prs => "prs",
        Table::Reviews => "reviews",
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
            refreshing: HashMap::new(),
            acting: None,
            seen: HashMap::new(),
            login: None,
            prs: Vec::new(),
            reviews: Vec::new(),
        }
    }

    fn cache_path(&self, table: Table) -> PathBuf {
        self.env
            .meta()
            .join(format!("prlist-{}.json", kind_of(table)))
    }

    fn command_of(own: &[String], words: &[&str]) -> Option<Command> {
        let (program, lead) = own.split_first()?;
        let mut command = Command::new(program);

        command
            .args(lead)
            .args(words)
            .stdin(Stdio::null())
            .env("OVERBRIDGE_SELF", own.join(" "));

        Some(command)
    }

    /// Run `words` as a child of this program: its first stdout line on success, else its last stderr line.
    fn say(&self, what: &str, words: &[&str]) -> String {
        run_child(&self.own, what, words).unwrap_or_else(|error| format!("error: {error}"))
    }

    fn start_mention_scan(&self) {
        let claim = self.env.meta().join("mentions.claim");
        let scanned = std::fs::read_to_string(self.env.meta().join("mentions.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|found| found.get("at")?.as_i64())
            .unwrap_or(0);
        let claimed = std::fs::read_to_string(&claim)
            .ok()
            .and_then(|text| text.trim().parse::<i64>().ok())
            .unwrap_or(0);
        let at = now();

        if at.saturating_sub(scanned.max(claimed)) < MENTION_REFRESH_MS {
            return;
        }

        // claim the window first, so panes that refresh together start one scan, not one each
        if std::fs::create_dir_all(self.env.meta()).is_err()
            || std::fs::write(&claim, at.to_string()).is_err()
        {
            return;
        }

        let own = self.own.clone();

        // the scan outlives this call and nobody reads its answer
        drop(std::thread::spawn(move || {
            drop(run_child(&own, "silence refresh", &["silence", "refresh"]));
        }));
    }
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

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_owned()
}

/// Run `words` as a child of this program and wait for it within the limit: its first stdout line, or why it failed.
fn run_child(own: &[String], what: &str, words: &[&str]) -> Result<String, Failure> {
    let mut command = Machine::command_of(own, words)
        .ok_or_else(|| Failure(format!("could not run overbridge {what}: no command")))?;
    let done = ob_spawn::capture(&mut command, ACT_LIMIT)
        .map_err(|error| Failure(format!("could not run overbridge {what}: {error}")))?;

    if done.success {
        Ok(first_line(&done.stdout))
    } else {
        Err(Failure(child_error(
            &format!("overbridge {what}"),
            &done.stderr,
            None,
        )))
    }
}

/// The cached list: its time, rows that read as PRs, the reviews each carried, who `gh` was signed in as and why the last read failed.
fn read_cache(text: &str) -> (Cache, HashMap<String, Value>, Option<String>) {
    let Ok(Value::Object(file)) = serde_json::from_str::<Value>(text) else {
        return (Cache::default(), HashMap::new(), None);
    };
    let raw = file
        .get("rows")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut seen = HashMap::new();
    let mut rows = Vec::new();

    for item in raw {
        let Ok(row) = serde_json::from_value::<PrRow>(item.clone()) else {
            continue;
        };

        if let Some(reviews) = item.get("reviews") {
            seen.insert(row.url.clone(), reviews.clone());
        }

        rows.push(row);
    }

    (
        Cache {
            at: file.get("at").and_then(Value::as_i64).unwrap_or_default(),
            rows,
            error: file.get("error").and_then(Value::as_str).map(str::to_owned),
        },
        seen,
        file.get("login").and_then(Value::as_str).map(str::to_owned),
    )
}

impl Source for Machine<'_> {
    fn read(&mut self, table: Table) -> Cache {
        let text = std::fs::read_to_string(self.cache_path(table)).unwrap_or_default();
        let (mut cache, seen, login) = read_cache(&text);

        if table == Table::Reviews {
            cache.rows = facts::with_reviews(&self.env, std::mem::take(&mut cache.rows));
            self.login = login;
            self.reviews.clone_from(&cache.rows);
        } else {
            self.prs.clone_from(&cache.rows);
        }

        self.seen.extend(seen);

        cache
    }

    fn now_ms(&self) -> i64 {
        now()
    }

    fn facts(&mut self, rows: &[PrRow]) -> Facts {
        facts::facts(&self.env, rows, u64::try_from(now()).unwrap_or_default())
    }
}

impl Refresher for Machine<'_> {
    fn begin_refresh(&mut self, table: Table, force: bool) {
        let kind = kind_of(table);
        let own = self.own.clone();

        if table == Table::Prs {
            self.start_mention_scan();
        }

        self.refreshing.insert(
            kind,
            Task::start(move || {
                let words: Vec<&str> = if force {
                    vec![kind, "refresh", "--force"]
                } else {
                    vec![kind, "refresh"]
                };
                let mut command = Machine::command_of(&own, &words)
                    .ok_or_else(|| Failure(format!("could not run overbridge {kind} refresh")))?;
                let done = ob_spawn::capture(&mut command, REFRESH_LIMIT).map_err(|error| {
                    Failure(format!("could not run overbridge {kind} refresh: {error}"))
                })?;

                if done.success {
                    Ok(String::new())
                } else {
                    Err(Failure(child_error(
                        &format!("{kind} refresh"),
                        &done.stderr,
                        None,
                    )))
                }
            }),
        );
    }

    fn poll_refresh(&mut self, table: Table) -> Option<Result<String, Failure>> {
        let kind = kind_of(table);
        let task = self.refreshing.get(kind)?;
        let done = task.poll(|| Err(Failure(format!("{kind} refresh stopped"))))?;

        self.refreshing.remove(kind);

        Some(done.map(|said| {
            let scan = std::fs::read_to_string(self.env.meta().join("mentions.json"))
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .and_then(|found| found.get("error")?.as_str().map(str::to_owned));

            match (table, scan) {
                (Table::Prs, Some(why)) => format!("error: mention scan failed: {why}"),
                _ => said,
            }
        }))
    }
}

impl Actions for Machine<'_> {
    fn begin(&mut self, job: &Job) {
        let own = self.own.clone();
        let job = job.clone();

        self.acting = Some(Task::start(move || {
            let (label, words): (String, Vec<String>) = match &job {
                Job::Act(action, row) => (action_word(*action).to_owned(), act_words(*action, row)),
                Job::Watch(words) => ("watch".to_owned(), words.clone()),
            };
            let borrowed: Vec<&str> = words.iter().map(String::as_str).collect();

            match run_child(&own, &label, &borrowed) {
                Ok(said) => Outcome {
                    ok: true,
                    message: if said.is_empty() {
                        format!("{label}: done")
                    } else {
                        said
                    },
                },
                Err(error) => Outcome {
                    ok: false,
                    message: error.0,
                },
            }
        }));
    }

    fn poll(&mut self) -> Option<Outcome> {
        let done = self.acting.as_ref()?.poll(|| Outcome {
            ok: false,
            message: "the run stopped".to_owned(),
        })?;

        self.acting = None;

        Some(done)
    }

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

    fn silence(&mut self, rows: &[PrRow]) -> String {
        let at = u64::try_from(now()).unwrap_or_default();
        let mut said = String::new();

        for row in rows {
            let key = format!("{}#{}", row.repo, row.number);

            // a failure stays on screen over the rows after it
            if said.starts_with("error: ") {
                break;
            }

            said = match ob_work::toggle_url(&self.env.meta(), &row.url, at) {
                Ok(state) => format!("{state} {key}"),
                Err(error) => format!("error: could not save the silence for {key}: {error}"),
            };
        }

        said
    }
}

const fn action_word(action: PrAction) -> &'static str {
    action.name()
}

fn act_words(action: PrAction, row: &PrRow) -> Vec<String> {
    let mut words = vec![
        "prs".to_owned(),
        "act".to_owned(),
        action.name().to_owned(),
        format!("{}#{}", row.repo, row.number),
    ];

    if let Some(head) = row.head.as_ref().filter(|head| !head.is_empty()) {
        words.extend(["--head".to_owned(), head.clone()]);
    }

    words
}

impl Reviews for Machine<'_> {
    fn review_ws(&mut self, row: &PrRow) -> Result<Option<String>, Failure> {
        let state = facts::read_state(&self.env)
            .ok_or_else(|| Failure("state.json could not be read".to_owned()))?;

        Ok(facts::review_ws(&state, row))
    }

    fn diff(&mut self, ws: &str) -> String {
        overlay::open(&self.env, &self.own, self.mux, ws)
    }

    fn dismiss(&mut self, ws: &str) -> String {
        let said = self.say("review dismiss", &["review", "dismiss", "--ws", ws]);

        if said.is_empty() {
            "dismissed".to_owned()
        } else {
            said
        }
    }
}

impl Feedback for Machine<'_> {
    fn read_held(&mut self, ws: &str) -> Option<Held> {
        held::read(&self.env.meta(), ws)
    }

    fn write_held(&mut self, ws: &str, held: &Held) {
        // an unwritable file shows as the old checklist on the next read
        held::write(&self.env.meta(), ws, held);
    }

    fn post(
        &mut self,
        ws: &str,
        event: ReviewEvent,
        with_comments: bool,
        confirmed: &Held,
    ) -> String {
        let now = held::read(&self.env.meta(), ws);

        if now.is_none_or(|now| now.head != confirmed.head || now.at != confirmed.at) {
            return "error: the feedback was refreshed while this was open; open it again"
                .to_owned();
        }

        let mut words = vec![
            "review",
            if event == ReviewEvent::Approve {
                "approve"
            } else {
                "post"
            },
            "--ws",
            ws,
        ];

        if event == ReviewEvent::RequestChanges {
            words.push("--request-changes");
        }

        if with_comments {
            words.push("--with-comments");
        }

        self.say("review post", &words)
    }
}

impl Bound for Machine<'_> {
    fn bindings(&mut self, reload: bool) -> (Vec<KeyBinding>, Option<String>) {
        self.runs.bindings(&self.env, reload)
    }

    fn target(&mut self, _table: Table, row: &PrRow) -> BindingTarget {
        let ws = facts::workspaces_of(
            &self.env,
            &facts::read_state(&self.env).unwrap_or_default(),
            std::slice::from_ref(row),
            u64::try_from(now()).unwrap_or_default(),
        )
        .remove(&row.url)
        .map(|cell| cell.ws);

        ob_bindings::pr_target(row.number, &row.url, &row.repo, ws.as_deref())
    }

    fn begin_binding(&mut self, binding: &KeyBinding, target: &BindingTarget, input: Option<&str>) {
        let world = bound::World {
            env: &self.env,
            own: &self.own,
            mux: self.mux,
        };

        self.runs.begin(&world, binding, target, input);
    }

    fn poll_binding(&mut self) -> Option<Outcome> {
        self.runs.poll()
    }
}

impl Decorate for Machine<'_> {
    fn decorate(&mut self, prs: &[PrRow], reviews: &[PrRow]) -> Option<Decorated> {
        let tables = decor::Tables {
            prs,
            reviews,
            seen: &self.seen,
        };
        let login = self.login.clone();
        let records = ob_work::decorate_list(&self.env, &self.own, "prs", &|| {
            let input = decor::prs_input(&tables, login.as_deref());
            let key = decor::prs_key(&input);

            (input, key)
        })?;

        Some(decor::decorated(&records))
    }

    fn forget(&mut self) {
        self.seen.clear();
    }
}

/// Run the Pull Requests pane in this terminal, with the cursor in the reviews table when `reviews`: the exit code.
pub fn run(
    env: Env,
    own: Vec<String>,
    mux: &dyn Mux,
    reviews: bool,
    err: &mut dyn std::io::Write,
) -> i32 {
    let first = if reviews { Table::Reviews } else { Table::Prs };
    let mut pane = PrPane::new(Machine::new(env, own, mux), first);

    if ob_pane::run(&mut pane, TICK_MS).is_err() {
        // a closed stderr cannot be reported anywhere
        writeln!(err, "overbridge {} needs a terminal", kind_of(first)).unwrap_or_default();

        return 1;
    }

    0
}
