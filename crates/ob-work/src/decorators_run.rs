//! `overbridge decorators run <id> [--list <list>] [--token <t>]`: the detached run a sidebar or list pane starts (`src/decorators-run.ts` wrote
//! the claim, which stays TypeScript until the sidebar moves).
//!
//! The contract is the README's: one run per decorator and list at a time (the lock is the `<name>.lock` folder, taken by `mkdir`,
//! owned by a token, and taken over when its run's pid is gone or it outlived the run's limit), the command runs under `sh -c` in a
//! process group of its own with the rows on stdin, its output is read until it exits and then for `DRAIN` more, and the rows go to
//! `<meta>/decorators/<name>.json`, the last good rows kept after a failure. The lock is released whatever happens, but only for its own
//! token. Differences from TypeScript: a command that cannot be started reads `could not run: <the OS error>`, and a command killed by a
//! signal of its own exits `128 + signal`.

use std::fs;
use std::io::{Read, Write as _};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ob_apps::{Procs as _, System};
use ob_cli::Env;
use serde_json::{Map, Value, json};

use crate::decor_text::{MAX_ERROR_COLS, clean_text, js_json, js_trim, rows_of};
use crate::{Exit, Io};

/// A lock this much older than its decorator's time limit was left by a run that died: it is taken over.
const STALE_LOCK_MARGIN_MS: f64 = 30_000.0;
/// The detached run's own limit: the decorator's, plus time to start and to write its record.
const RUN_MARGIN_MS: f64 = 15_000.0;
/// After the command exits, how long its output is still read: a process it left in the background may hold the pipes open.
const DRAIN: Duration = Duration::from_millis(200);
/// Time between the TERM and the KILL sent to a command that outlived its limit.
pub(crate) const KILL_GRACE: Duration = Duration::from_secs(5);
/// Most of a decorator's stdout and of its stderr that is read.
const MAX_OUTPUT_BYTES: usize = 256 * 1024;
const MAX_STDERR_BYTES: usize = 16 * 1024;
/// The exit code of a command killed on its limit, as `timeout(1)` reports it.
const TIMED_OUT_CODE: i32 = 124;
const OWNER_FILE: &str = "owner.json";

/// The lists a decorator may name, and the pane whose poll runs it for each.
pub(crate) const PANES: [(&str, &str); 3] = [
    ("workspaces", "sidebar"),
    ("tickets", "Tickets"),
    ("prs", "Pull Requests"),
];

/// One configured decorator: what `ls`, `refresh` and `run` read of it.
pub(crate) struct Spec {
    pub(crate) id: String,
    pub(crate) lists: Vec<String>,
    pub(crate) run: String,
    pub(crate) timeout_secs: u64,
    pub(crate) refresh_secs: u64,
}

/// `<id>` for the sidebar's list, `<id>@<list>` for another.
pub(crate) fn run_name(id: &str, list: &str) -> String {
    if list == "workspaces" {
        id.to_owned()
    } else {
        format!("{id}@{list}")
    }
}

/// What a run touches on the machine, apart from the clock: whether a pid lives, a new token, and the command a decorator calls itself by.
pub(crate) struct Host {
    pub(crate) alive: fn(u32) -> bool,
    pub(crate) token: fn() -> String,
    pub(crate) self_cmd: String,
}

impl Host {
    pub(crate) fn system() -> Self {
        Self {
            alive: |pid| System.alive(pid),
            token: random_token,
            self_cmd: std::env::var("OVERBRIDGE_SELF")
                .ok()
                .filter(|cmd| !cmd.is_empty())
                .or_else(|| {
                    std::env::current_exe()
                        .ok()
                        .map(|exe| exe.display().to_string())
                })
                .unwrap_or_else(|| "overbridge".to_owned()),
        }
    }
}

/// A token nobody else holds: sixteen random bytes as a UUID-shaped string.
fn random_token() -> String {
    let mut bytes = [0_u8; 16];
    let read = fs::File::open("/dev/urandom").and_then(|mut file| file.read_exact(&mut bytes));

    if read.is_err() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |span| span.as_nanos());

        bytes = (nanos ^ u128::from(std::process::id())).to_le_bytes();
    }
    let hex = format!("{:032x}", u128::from_be_bytes(bytes));
    let part = |from: usize, to: usize| hex.get(from..to).unwrap_or_default();

    format!(
        "{}-{}-{}-{}-{}",
        part(0, 8),
        part(8, 12),
        part(12, 16),
        part(16, 20),
        part(20, 32)
    )
}

/// `run`'s options after the id: `--list <list>` and `--token <t>`, each at most once.
pub(crate) struct Options {
    pub(crate) list: String,
    pub(crate) token: Option<String>,
}

/// The options, or None when anything else is there (`runOptions`).
pub(crate) fn run_options(rest: &[&str]) -> Option<Options> {
    let mut list: Option<String> = None;
    let mut token: Option<String> = None;

    for pair in rest.chunks(2) {
        let [flag, value] = pair else {
            return None;
        };

        if value.is_empty() {
            return None;
        }

        match *flag {
            "--list" if list.is_none() && PANES.iter().any(|(name, _)| name == value) => {
                list = Some((*value).to_owned());
            }
            "--token" if token.is_none() => token = Some((*value).to_owned()),
            _ => return None,
        }
    }

    Some(Options {
        list: list.unwrap_or_else(|| "workspaces".to_owned()),
        token,
    })
}

pub(crate) fn decorators_dir(env: &Env) -> PathBuf {
    env.meta().join("decorators")
}

/// A folder made only if it is not there: the one step of a lock that two claimants cannot both win.
fn mkdir(path: &Path) -> std::io::Result<()> {
    fs::DirBuilder::new().create(path)
}

pub(crate) fn lock_dir(env: &Env, name: &str) -> PathBuf {
    decorators_dir(env).join(format!("{name}.lock"))
}

/// `value` as JSON and a newline, by rename, readable by its owner only (`writeJsonAtomic`).
pub(crate) fn write_json(path: &Path, value: &Value) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }

    ob_fs::write_atomic_mode(path, format!("{}\n", js_json(value)).as_bytes(), 0o600)
        .map_err(std::io::Error::other)
}

/// Who holds a run lock: the claim's token and time, and the run's pid once it has started.
pub(crate) struct Owner {
    pub(crate) token: String,
    pub(crate) at: f64,
    pub(crate) pid: Option<u32>,
}

pub(crate) fn read_owner(lock: &Path) -> Option<Owner> {
    let text = fs::read_to_string(lock.join(OWNER_FILE)).ok()?;
    let raw: Value = serde_json::from_str(&text).ok()?;
    let raw = raw.as_object()?;

    Some(Owner {
        token: raw.get("token")?.as_str()?.to_owned(),
        at: raw.get("at")?.as_f64()?,
        pid: raw
            .get("pid")
            .and_then(Value::as_f64)
            .map(ob_fs::u32_from_f64),
    })
}

/// Remove a lock folder: only its owner file (and a temporary copy a crashed write left), then the folder itself, never recursively.
fn drop_lock(lock: &Path) {
    let Ok(names) = fs::read_dir(lock) else {
        return;
    };

    for entry in names.flatten() {
        if entry.file_name().to_string_lossy().starts_with(OWNER_FILE) {
            fs::remove_file(entry.path()).unwrap_or_default();
        }
    }

    // gone, or holding something no claim writes: it goes stale and is left for a person to look at
    fs::remove_dir(lock).unwrap_or_default();
}

/// Whether a held lock was left by a run that died: its run's pid is gone, or the lock is older than the run could last.
fn is_stale(
    owner: Option<&Owner>,
    dir_mtime: f64,
    now: f64,
    spec: &Spec,
    alive: fn(u32) -> bool,
) -> bool {
    if owner
        .and_then(|held| held.pid)
        .is_some_and(|pid| !alive(pid))
    {
        return true;
    }
    let limit = ob_fs::f64_from_u64(spec.timeout_secs)
        .mul_add(1000.0, RUN_MARGIN_MS + STALE_LOCK_MARGIN_MS);
    let at = owner.map_or(dir_mtime, |held| held.at);

    now - at > limit || at - now > limit
}

fn mtime_ms(path: &Path) -> Option<f64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    let span = modified.duration_since(UNIX_EPOCH).ok()?;

    Some(ob_fs::f64_from_u64(u64::try_from(span.as_millis()).ok()?))
}

/// Claim `name`'s run: take its lock (or a stale one over), record the claim's token as the owner and stamp the start on `key`.
/// None when another run holds it.
pub(crate) fn claim(
    env: &Env,
    host: &Host,
    spec: &Spec,
    (name, key): (&str, &str),
    now_ms: u64,
) -> std::io::Result<Option<String>> {
    let lock = lock_dir(env, name);

    fs::create_dir_all(decorators_dir(env))?;

    if mkdir(&lock).is_err() {
        let Some(mtime) = mtime_ms(&lock) else {
            return Ok(None);
        };
        let owner = read_owner(&lock);

        if !is_stale(
            owner.as_ref(),
            mtime,
            ob_fs::f64_from_u64(now_ms),
            spec,
            host.alive,
        ) {
            return Ok(None);
        }
        drop_lock(&lock);

        // another claimant may take it between the two: it then holds it
        if mkdir(&lock).is_err() {
            return Ok(None);
        }
    }
    let token = (host.token)();

    write_json(
        &lock.join(OWNER_FILE),
        &json!({"token": token, "at": now_ms}),
    )?;
    write_json(
        &decorators_dir(env).join(format!("{name}.started.json")),
        &json!({"key": key, "at": now_ms}),
    )?;

    Ok(Some(token))
}

/// Release `name`'s lock if `token` still owns it; a lock another claim took over is left to its owner.
pub(crate) fn release(env: &Env, name: &str, token: &str) {
    let lock = lock_dir(env, name);

    if read_owner(&lock).is_some_and(|owner| owner.token != token) {
        return;
    }
    drop_lock(&lock);
}

/// The sidebar's cards read back field by field (`parseInputFile`): what a decorator is handed is what this keeps.
fn workspaces_of(input: &Map<String, Value>) -> Option<Value> {
    let rows: Vec<Value> = input
        .get("workspaces")?
        .as_array()?
        .iter()
        .filter_map(|raw| {
            let raw = raw.as_object()?;
            let mut row = Map::new();

            row.insert(
                "name".to_owned(),
                Value::String(raw.get("name")?.as_str()?.to_owned()),
            );
            row.insert(
                "title".to_owned(),
                Value::String(raw.get("title")?.as_str()?.to_owned()),
            );
            row.insert("repos".to_owned(), Value::Array(repos_of(raw.get("repos"))));

            for field in ["item", "agent", "lane"] {
                if let Some(text) = raw.get(field).and_then(Value::as_str) {
                    row.insert(field.to_owned(), Value::String(text.to_owned()));
                }
            }

            Some(Value::Object(row))
        })
        .collect();

    Some(json!({ "workspaces": rows }))
}

fn repos_of(raw: Option<&Value>) -> Vec<Value> {
    let Some(Value::Array(items)) = raw else {
        return Vec::new();
    };

    items
        .iter()
        .filter_map(|item| {
            let item = item.as_object()?;
            let mut repo = Map::new();

            repo.insert(
                "repo".to_owned(),
                Value::String(item.get("repo")?.as_str()?.to_owned()),
            );

            if let Some(branch) = item.get("branch").and_then(Value::as_str) {
                repo.insert("branch".to_owned(), Value::String(branch.to_owned()));
            }

            if let Some(pr) = item.get("pr").filter(|pr| pr.is_number()) {
                repo.insert("pr".to_owned(), pr.clone());
            }

            Some(Value::Object(repo))
        })
        .collect()
}

/// A run's input: its key and the rows, the sidebar's cards read back field by field, a list's rows as the pane wrote them.
fn read_input(env: &Env, name: &str, list: &str) -> Option<(String, Value)> {
    let text = fs::read_to_string(decorators_dir(env).join(format!("{name}.input.json"))).ok()?;
    let raw: Value = serde_json::from_str(&text).ok()?;
    let raw = raw.as_object()?;
    let key = raw.get("key")?.as_str()?.to_owned();
    let input = raw.get("input")?.as_object()?;

    if list == "workspaces" {
        Some((key, workspaces_of(input)?))
    } else {
        Some((key, Value::Object(input.clone())))
    }
}

/// The rows of the last record, kept when a run fails.
pub(crate) fn last_rows(env: &Env, name: &str) -> Map<String, Value> {
    let read = || {
        let text = fs::read_to_string(decorators_dir(env).join(format!("{name}.json"))).ok()?;
        let raw: Value = serde_json::from_str(&text).ok()?;
        let raw = raw.as_object()?;

        raw.get("key")?.as_str()?;
        raw.get("at")?.as_f64()?;

        Some(rows_of(raw.get("rows")?.as_object()?))
    };

    read().unwrap_or_default()
}

/// A finished decorator command.
struct Ran {
    code: i32,
    stdout: String,
    stderr: String,
}

/// A stream read in the background, at most `max` bytes kept.
struct Collected {
    data: Arc<Mutex<Vec<u8>>>,
    done: Receiver<()>,
}

/// Read `stream` to its end into `kept`; past `max` the pipe is still drained, so the command never blocks on it.
fn drain(stream: &mut impl Read, kept: &Mutex<Vec<u8>>, max: usize) {
    let mut chunk = [0_u8; 8192];

    while let Ok(read) = stream.read(&mut chunk) {
        if read == 0 {
            break;
        }
        let mut held = kept.lock().unwrap_or_else(PoisonError::into_inner);
        let room = max.saturating_sub(held.len());

        held.extend(chunk.iter().take(read.min(room)));
    }
}

fn collect<Stream: Read + Send + 'static>(stream: Option<Stream>, max: usize) -> Collected {
    let data = Arc::new(Mutex::new(Vec::new()));
    let (sender, done) = mpsc::channel();
    let kept = Arc::clone(&data);

    thread::spawn(move || {
        if let Some(mut stream) = stream {
            drain(&mut stream, &kept, max);
        }
        sender.send(()).unwrap_or_default();
    });

    Collected { data, done }
}

impl Collected {
    /// What was read, waiting for the stream to end only until `until`.
    fn finish(self, until: Instant) -> String {
        self.done
            .recv_timeout(until.saturating_duration_since(Instant::now()))
            .unwrap_or_default();
        let held = self.data.lock().unwrap_or_else(PoisonError::into_inner);

        String::from_utf8_lossy(&held).into_owned()
    }
}

fn exit_code(status: ExitStatus) -> i32 {
    status
        .code()
        .or_else(|| status.signal().map(|signal| signal.saturating_add(128)))
        .unwrap_or(1)
}

/// The exit code of `child`: TERM to its process group once `limit` passes, KILL `grace` later, and `TIMED_OUT_CODE` for a command killed that way.
pub(crate) fn wait_bounded(mut child: Child, limit: Duration, grace: Duration) -> i32 {
    let group = child.id();
    let (sender, exited) = mpsc::channel();

    thread::spawn(move || sender.send(child.wait()).unwrap_or_default());

    let code = |status: std::io::Result<ExitStatus>| status.map_or(1, exit_code);

    if let Ok(status) = exited.recv_timeout(limit) {
        return code(status);
    }
    System.signal_group(group, false);

    if exited.recv_timeout(grace).is_err() {
        System.signal_group(group, true);
        drop(exited.recv());
    }

    TIMED_OUT_CODE
}

/// `spec.run` under `sh -c` in the root, as a decorator of no workspace: `OVERBRIDGE_NAME` is dropped, and the list tells a command that serves several which rows it was handed.
fn command(env: &Env, host: &Host, spec: &Spec, list: &str) -> Command {
    let mut cmd = Command::new("sh");

    cmd.arg("-c")
        .arg(&spec.run)
        .current_dir(&env.root)
        .env_remove("OVERBRIDGE_NAME")
        .env("OVERBRIDGE_ROOT", &env.root)
        .env("OVERBRIDGE_SELF", &host.self_cmd)
        .env("OVERBRIDGE_DECORATOR", &spec.id)
        .env("OVERBRIDGE_DECORATOR_LIST", list)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);

    cmd
}

/// Run `cmd` with `stdin` on its standard input. Its output is read until it exits, then for at most `DRAIN`: a process it left running in the background is not waited for.
fn exec(cmd: &mut Command, stdin: &str, limit: Duration) -> std::io::Result<Ran> {
    let mut child = cmd.spawn()?;

    if let Some(mut pipe) = child.stdin.take() {
        let bytes = stdin.as_bytes().to_vec();

        // a command that never reads its input closes the pipe on us: that is its right
        thread::spawn(move || pipe.write_all(&bytes).unwrap_or_default());
    }
    let out = collect(child.stdout.take(), MAX_OUTPUT_BYTES);
    let err = collect(child.stderr.take(), MAX_STDERR_BYTES);
    let code = wait_bounded(child, limit, KILL_GRACE);
    let until = Instant::now()
        .checked_add(DRAIN)
        .unwrap_or_else(Instant::now);

    Ok(Ran {
        code,
        stdout: out.finish(until),
        stderr: err.finish(until),
    })
}

fn first_line(text: &str) -> &str {
    js_trim(js_trim(text).split('\n').next().unwrap_or_default())
}

/// Why a run failed, in one line, or None when it worked.
fn failure_of(spec: &Spec, ran: &Ran) -> Option<String> {
    if ran.code == TIMED_OUT_CODE {
        return Some(format!("timed out after {}s", spec.timeout_secs));
    }

    if ran.code != 0 {
        let line = first_line(&ran.stderr);

        return Some(if line.is_empty() {
            format!("exited {}", ran.code)
        } else {
            format!("exited {}: {line}", ran.code)
        });
    }

    None
}

/// Why a decorator's stdout is not rows.
#[derive(Debug, PartialEq, Eq)]
enum BadOutput {
    NotJson,
    NotRows,
}

impl BadOutput {
    const fn why(&self) -> &'static str {
        match self {
            Self::NotJson => "printed something that is not JSON",
            Self::NotRows => "expected a JSON object of row key to { badges, sort, group, fields }",
        }
    }
}

/// A decorator's stdout as rows, or why it is not (`parseDecoratorOutput`).
fn parse_output(out: &str) -> Result<Map<String, Value>, BadOutput> {
    let text = js_trim(out);

    match serde_json::from_str::<Value>(if text.is_empty() { "{}" } else { text }) {
        Err(_) => Err(BadOutput::NotJson),
        Ok(Value::Object(map)) => Ok(rows_of(&map)),
        Ok(_) => Err(BadOutput::NotRows),
    }
}

fn say(io: &mut Io<'_>, line: &str) {
    drop(writeln!(io.err, "overbridge decorators: {line}"));
}

/// What a run is for: the decorator, its list and the input the pane wrote.
struct Target<'a> {
    spec: &'a Spec,
    name: String,
    list: &'a str,
    key: String,
    input: Value,
}

/// Run the decorator and record its rows, or why it failed with the last good rows kept. The exit code.
fn execute(env: &Env, host: &Host, target: &Target<'_>, started: u64, io: &mut Io<'_>) -> i32 {
    let Target {
        spec,
        name,
        list,
        key,
        input,
    } = target;
    let mut rows = last_rows(env, name);
    let limit = Duration::from_secs(spec.timeout_secs);
    let error = match exec(&mut command(env, host, spec, list), &js_json(input), limit) {
        Err(err) => Some(format!("could not run: {err}")),
        Ok(ran) => failure_of(spec, &ran).or_else(|| match parse_output(&ran.stdout) {
            Ok(parsed) => {
                rows = parsed;

                None
            }
            Err(bad) => Some(bad.why().to_owned()),
        }),
    };
    let mut record = Map::new();

    record.insert("key".to_owned(), Value::String(key.clone()));
    record.insert("at".to_owned(), json!(started));
    record.insert("rows".to_owned(), Value::Object(rows));

    if let Some(why) = &error {
        record.insert(
            "error".to_owned(),
            Value::String(clean_text(why, MAX_ERROR_COLS)),
        );
    }
    let path = decorators_dir(env).join(format!("{name}.json"));

    if let Err(err) = write_json(&path, &Value::Object(record)) {
        say(io, &format!("could not write {}: {err}", path.display()));

        return 1;
    }

    i32::from(error.is_some())
}

/// What a command runs against: the root and cwd, the machine and the configured decorators.
#[derive(Clone, Copy)]
pub(crate) struct Scope<'a> {
    pub(crate) env: &'a Env,
    pub(crate) host: &'a Host,
    pub(crate) specs: &'a [Spec],
}

/// `decorators run <id>`: find the decorator and its input, claim the lock unless the pane did (`--token`), run, and release the lock whatever happened.
pub(crate) fn run(scope: &Scope<'_>, id: &str, options: &Options, io: &mut Io<'_>) -> Exit {
    let name = run_name(id, &options.list);
    let mut held = options.token.clone();
    let code = go(scope, (id, &name), options, &mut held, io);

    if let Some(token) = held {
        release(scope.env, &name, &token);
    }

    Exit::Code(code)
}

fn go(
    scope: &Scope<'_>,
    (id, name): (&str, &str),
    options: &Options,
    held: &mut Option<String>,
    io: &mut Io<'_>,
) -> i32 {
    let Scope { env, host, specs } = *scope;
    let list = options.list.as_str();
    let Some(spec) = specs.iter().find(|spec| spec.id == id) else {
        say(
            io,
            &format!(
                "no decorator '{id}' in {}",
                env.root.join("config.yml").display()
            ),
        );

        return 1;
    };

    if !spec.lists.iter().any(|named| named == list) {
        say(io, &format!("'{id}' does not decorate the {list} list"));

        return 1;
    }
    let Some((key, input)) = read_input(env, name, list) else {
        say(
            io,
            &format!(
                "no input for '{name}' yet. The pane that shows the {list} writes it when the decorator is due"
            ),
        );

        return 1;
    };
    let started = io.now_ms;

    if held.is_none() {
        match claim(scope.env, scope.host, spec, (name, &key), started) {
            Ok(Some(token)) => *held = Some(token),
            Ok(None) => {
                say(io, &format!("'{name}' is running already"));

                return 1;
            }
            Err(err) => {
                say(io, &format!("could not claim '{name}': {err}"));

                return 1;
            }
        }
    }

    execute(
        env,
        host,
        &Target {
            spec,
            name: name.to_owned(),
            list,
            key,
            input,
        },
        started,
        io,
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn spec(run: &str, timeout_secs: u64) -> Spec {
        Spec {
            id: "lint".to_owned(),
            lists: vec!["workspaces".to_owned()],
            run: run.to_owned(),
            timeout_secs,
            refresh_secs: 60,
        }
    }

    fn sh(script: &str) -> Child {
        Command::new("sh")
            .args(["-c", script])
            .process_group(0)
            .spawn()
            .expect("sh")
    }

    #[rstest]
    #[case::none(&[], Some(("workspaces", None)))]
    #[case::token(&["--token", "t"], Some(("workspaces", Some("t"))))]
    #[case::list_then_token(&["--list", "prs", "--token", "t"], Some(("prs", Some("t"))))]
    #[case::list(&["--list", "tickets"], Some(("tickets", None)))]
    #[case::repeated_list(&["--list", "prs", "--list", "prs"], None)]
    #[case::unknown_list(&["--list", "nope"], None)]
    #[case::unknown_flag(&["--now", "x"], None)]
    #[case::no_value(&["--token"], None)]
    #[case::empty_value(&["--token", ""], None)]
    #[case::stray_word(&["--token", "t", "x"], None)]
    fn options_are_read_as_runoptions_reads_them(
        #[case] rest: &[&str],
        #[case] want: Option<(&str, Option<&str>)>,
    ) {
        let got = run_options(rest).map(|opts| (opts.list, opts.token));

        assert_eq!(
            got,
            want.map(|(list, token)| (list.to_owned(), token.map(str::to_owned)))
        );
    }

    #[rstest]
    #[case::fresh_owner_with_no_pid(Some((1_000.0, None)), 0.0, 1_000.0, true, false)]
    #[case::dead_pid(Some((1_000.0, Some(7))), 0.0, 1_000.0, false, true)]
    #[case::live_pid(Some((1_000.0, Some(7))), 0.0, 1_000.0, true, false)]
    #[case::older_than_the_run_could_last(Some((1_000.0, None)), 0.0, 1_000.0 + 10_000.0 + 45_000.0 + 1.0, true, true)]
    #[case::exactly_that_old(Some((1_000.0, None)), 0.0, 1_000.0 + 10_000.0 + 45_000.0, true, false)]
    #[case::stamped_in_the_future(Some((200_000.0, None)), 0.0, 1_000.0, true, true)]
    #[case::no_owner_uses_the_folders_age(None, 1_000.0, 1_000.0 + 55_001.0, true, true)]
    fn a_lock_is_stale_when_its_run_is_gone_or_older_than_it_could_last(
        #[case] owner: Option<(f64, Option<u32>)>,
        #[case] mtime: f64,
        #[case] now: f64,
        #[case] alive: bool,
        #[case] stale: bool,
    ) {
        let held = owner.map(|(at, pid)| Owner {
            token: "t".to_owned(),
            at,
            pid,
        });
        let living: fn(u32) -> bool = if alive { |_| true } else { |_| false };

        assert_eq!(
            is_stale(held.as_ref(), mtime, now, &spec("x", 10), living),
            stale
        );
    }

    #[rstest]
    #[case::timed_out(TIMED_OUT_CODE, "", Some("timed out after 10s"))]
    #[case::failed_with_stderr(3, "\n  boom\nsecond\n", Some("exited 3: boom"))]
    #[case::failed_quietly(9, "  \n", Some("exited 9"))]
    #[case::worked(0, "noise", None)]
    fn a_failed_run_says_why_in_one_line(
        #[case] code: i32,
        #[case] stderr: &str,
        #[case] want: Option<&str>,
    ) {
        let ran = Ran {
            code,
            stdout: String::new(),
            stderr: stderr.to_owned(),
        };

        assert_eq!(failure_of(&spec("x", 10), &ran).as_deref(), want);
    }

    #[test]
    fn the_command_runs_in_the_root_as_no_workspace_and_says_which_decorator_it_is() {
        let env = Env {
            root: PathBuf::from("/r"),
            cwd: PathBuf::from("/c"),
            name: Some("ws".to_owned()),
        };
        let host = Host {
            alive: |_| true,
            token: || "t".to_owned(),
            self_cmd: "ob".to_owned(),
        };
        let cmd = command(&env, &host, &spec("echo hi", 10), "tickets");
        let envs: Vec<(String, Option<String>)> = cmd
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.map(|val| val.to_string_lossy().into_owned()),
                )
            })
            .collect();

        assert_eq!(cmd.get_program(), "sh");
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["-c", "echo hi"]);
        assert_eq!(cmd.get_current_dir(), Some(Path::new("/r")));
        assert_eq!(
            envs,
            [
                ("OVERBRIDGE_DECORATOR".to_owned(), Some("lint".to_owned())),
                (
                    "OVERBRIDGE_DECORATOR_LIST".to_owned(),
                    Some("tickets".to_owned())
                ),
                ("OVERBRIDGE_NAME".to_owned(), None),
                ("OVERBRIDGE_ROOT".to_owned(), Some("/r".to_owned())),
                ("OVERBRIDGE_SELF".to_owned(), Some("ob".to_owned())),
            ]
        );
    }

    #[test]
    fn a_command_past_its_limit_is_termed_and_reads_as_timed_out() {
        let child = sh("sleep 30");

        assert_eq!(
            wait_bounded(child, Duration::from_millis(50), Duration::from_secs(30)),
            TIMED_OUT_CODE
        );
    }

    #[test]
    fn a_command_that_ignores_term_is_killed_after_the_grace() {
        // an ignored signal is inherited, so the sleep ignores the TERM too
        let child = sh("trap '' TERM; sleep 30");

        assert_eq!(
            wait_bounded(child, Duration::from_millis(50), Duration::from_millis(100)),
            TIMED_OUT_CODE
        );
    }

    #[rstest]
    #[case::exit_code("exit 7", 7)]
    #[case::own_signal("kill -9 $$", 137)]
    fn a_command_that_ends_on_its_own_keeps_its_code(#[case] script: &str, #[case] code: i32) {
        let child = sh(script);

        assert_eq!(
            wait_bounded(child, Duration::from_secs(30), Duration::from_secs(30)),
            code
        );
    }

    #[test]
    fn output_is_read_until_the_command_exits_then_only_briefly() {
        let began = Instant::now();
        // the background sleep keeps the pipes open after the shell is gone
        let mut cmd = Command::new("sh");

        cmd.args(["-c", "(sleep 3 &); echo out; echo err >&2; cat"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        let ran = exec(&mut cmd, "fed", Duration::from_secs(30)).expect("ran");

        assert_eq!(
            (ran.code, ran.stdout.as_str(), ran.stderr.as_str()),
            (0, "out\nfed", "err\n")
        );
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "{:?}",
            began.elapsed()
        );
    }

    #[test]
    fn a_flood_is_cut_at_the_limit_and_does_not_stop_the_command() {
        let mut cmd = Command::new("sh");

        cmd.args(["-c", "head -c 600000 /dev/zero | tr '\\\\0' x; exit 4"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null())
            .process_group(0);
        let ran = exec(&mut cmd, "", Duration::from_secs(30)).expect("ran");

        assert_eq!((ran.code, ran.stdout.len()), (4, MAX_OUTPUT_BYTES));
    }

    #[test]
    fn a_decorator_output_is_rows_or_a_reason() {
        let one = |out: &str| {
            parse_output(out)
                .map(|rows| Value::Object(rows).to_string())
                .map_err(|bad| bad.why())
        };

        assert_eq!(one(" \n"), Ok("{}".to_owned()));
        assert_eq!(
            one(r#"{"a":{"sort":1},"b":3}"#),
            Ok(r#"{"a":{"sort":1}}"#.to_owned())
        );
        assert_eq!(one("nope"), Err("printed something that is not JSON"));
        assert_eq!(
            one("[1]"),
            Err("expected a JSON object of row key to { badges, sort, group, fields }")
        );
    }

    #[test]
    fn tokens_are_distinct_and_uuid_shaped() {
        let (one, two) = (random_token(), random_token());
        let shape: Vec<usize> = one.split('-').map(str::len).collect();

        assert_eq!(shape, [8, 4, 4, 4, 12]);
        assert_ne!(one, two);
    }
}
