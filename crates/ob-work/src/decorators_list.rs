//! The decorators of a list pane, one turn (`decorateList` of `src/decorators-run.ts`): which runs are due, the claim and the detached
//! start of each, and every record as it is now. A run started now shows on a later turn, once its record is written.

use std::fs;
use std::os::unix::process::CommandExt as _;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_cli::Env;
use ob_decor::{MAX_ERROR_COLS, Started, clean_text, run_due};
use serde_json::{Map, Value, json};

use crate::decorators::{refresh_at, specs};
use crate::decorators_run::{
    Host, KILL_GRACE, Spec, claim, decorators_dir, last_rows, lock_dir, read_owner, release,
    run_name, wait_bounded, write_json,
};

/// The run's own limit beyond its decorator's: time to start and to write its record.
const RUN_MARGIN_SECS: u64 = 15;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|span| u64::try_from(span.as_millis()).ok())
        .unwrap_or_default()
}

fn read_json(env: &Env, file: &str) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(decorators_dir(env).join(file)).ok()?).ok()
}

/// When the run was last claimed and on which input; else what its record stands for.
fn started_of(env: &Env, name: &str, record: Option<&Value>) -> Option<Started> {
    let from = |raw: &Value| {
        Some(Started {
            key: raw.get("key")?.as_str()?.to_owned(),
            at: raw.get("at")?.as_f64()?,
        })
    };

    read_json(env, &format!("{name}.started.json"))
        .as_ref()
        .and_then(from)
        .or_else(|| record.and_then(from))
}

/// Hand `input` to a detached run of `overbridge decorators run <id>` for `list`, and keep the pid with the lock.
fn start(
    env: &Env,
    own: &[String],
    (spec, list): (&Spec, &str),
    (name, key, input, token): (&str, &str, &Value, &str),
) -> std::io::Result<()> {
    let (program, lead) = own
        .split_first()
        .ok_or_else(|| std::io::Error::other("no command"))?;

    write_json(
        &decorators_dir(env).join(format!("{name}.input.json")),
        &json!({"key": key, "input": input}),
    )?;
    let mut command = Command::new(program);

    command.args(lead).args(["decorators", "run", &spec.id]);

    if list != "workspaces" {
        command.args(["--list", list]);
    }
    let child = command
        .args(["--token", token])
        .current_dir(&env.root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    let lock = lock_dir(env, name);

    if let Some(owner) = read_owner(&lock).filter(|owner| owner.token == token) {
        write_json(
            &lock.join("owner.json"),
            &json!({"token": owner.token, "at": owner.at, "pid": child.id()}),
        )?;
    }
    // the run bounds its command; this bounds the run, and reaps it
    let limit = Duration::from_secs(spec.timeout_secs.saturating_add(RUN_MARGIN_SECS));

    thread::spawn(move || wait_bounded(child, limit, KILL_GRACE));

    Ok(())
}

/// A decorator that could not start: its last rows stay, with why, and the start is stamped so it is not retried every poll.
fn failed(env: &Env, name: &str, key: &str, why: &str, now: u64) -> Value {
    let last = read_json(env, &format!("{name}.json"));
    let mut record = Map::new();

    record.insert(
        "key".to_owned(),
        last.as_ref()
            .and_then(|raw| raw.get("key"))
            .cloned()
            .unwrap_or_else(|| Value::String(key.to_owned())),
    );
    record.insert(
        "at".to_owned(),
        last.as_ref()
            .and_then(|raw| raw.get("at"))
            .cloned()
            .unwrap_or_else(|| json!(now)),
    );
    record.insert("rows".to_owned(), Value::Object(last_rows(env, name)));
    record.insert(
        "error".to_owned(),
        Value::String(clean_text(
            &format!("could not start: {why}"),
            MAX_ERROR_COLS,
        )),
    );
    let record = Value::Object(record);

    // the disk refusing even this leaves the footer to show the error from this turn's own copy
    drop(write_json(
        &decorators_dir(env).join(format!("{name}.started.json")),
        &json!({"key": key, "at": now}),
    ));
    drop(write_json(
        &decorators_dir(env).join(format!("{name}.json")),
        &record,
    ));

    record
}

/// One turn of `list`'s decorators over the rows `rows` gathers: their input and its key.
///
/// Starts each decorator that is due (and whose lock this pane won) and returns every one's id and record as it is now, in config
/// order. None when no decorator names `list`, so nothing is read or run. `own` is the command that starts this program.
#[must_use]
pub fn decorate_list(
    env: &Env,
    own: &[String],
    list: &str,
    rows: &dyn Fn() -> (Value, String),
) -> Option<Vec<(String, Option<Value>)>> {
    // a broken root config is reported by every other reader of it; the rows just go undecorated
    let named: Vec<Spec> = specs(env)
        .ok()?
        .into_iter()
        .filter(|spec| spec.lists.iter().any(|have| have == list))
        .collect();

    if named.is_empty() {
        return None;
    }
    let (input, key) = rows();
    let (input, key) = (&input, key.as_str());
    let host = Host::system();
    let now = now_ms();
    let mut records = Vec::new();

    for spec in &named {
        let name = run_name(&spec.id, list);
        let mut record = read_json(env, &format!("{name}.json"));
        let stamped = started_of(env, &name, record.as_ref());
        let refresh = spec.refresh_secs.saturating_mul(1000);
        let due = run_due(
            stamped.as_ref(),
            key,
            ob_fs::f64_from_u64(now),
            ob_fs::f64_from_u64(refresh),
            refresh_at(env, &spec.id),
        );

        if due && let Some(refused) = begin(env, &host, own, (spec, list), (&name, key, input, now))
        {
            record = Some(refused);
        }

        records.push((spec.id.clone(), record));
    }

    Some(records)
}

/// Claim `name`'s run and start it; the record that says why it could not start, or None when it started or another run holds the lock.
fn begin(
    env: &Env,
    host: &Host,
    own: &[String],
    (spec, list): (&Spec, &str),
    (name, key, input, now): (&str, &str, &Value, u64),
) -> Option<Value> {
    match claim(env, host, spec, (name, key), now) {
        Ok(Some(token)) => start(env, own, (spec, list), (name, key, input, &token))
            .err()
            .map(|error| {
                release(env, name, &token);

                failed(env, name, key, &error.to_string(), now)
            }),
        Ok(None) => None,
        Err(error) => Some(failed(env, name, key, &error.to_string(), now)),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn env_in(root: &Path, config: &str) -> Env {
        fs::create_dir_all(root.join(".overbridge/decorators")).expect("meta");
        fs::write(root.join("config.yml"), config).expect("config");

        Env {
            root: root.to_path_buf(),
            cwd: root.to_path_buf(),
            name: None,
        }
    }

    fn own() -> Vec<String> {
        ["sh", "-c", "true"].map(str::to_owned).to_vec()
    }

    const CONFIG: &str = "decorators:\n  - id: lint\n    run: 'true'\n    lists: [tickets]\n";

    #[test]
    fn a_list_no_decorator_names_gathers_and_runs_nothing() {
        let dir = tempfile::tempdir().expect("tmp");
        let env = env_in(dir.path(), CONFIG);

        assert_eq!(
            decorate_list(&env, &own(), "prs", &|| (json!({}), "k".to_owned())),
            None
        );
        assert_eq!(
            decorate_list(
                &env_in(dir.path(), "reap: true\n"),
                &own(),
                "tickets",
                &|| (json!({}), "k".to_owned())
            ),
            None
        );
        assert!(!lock_dir(&env, "lint@tickets").exists());
    }

    #[test]
    fn a_due_decorator_is_claimed_and_stamped_and_its_input_written() {
        let dir = tempfile::tempdir().expect("tmp");
        let env = env_in(dir.path(), CONFIG);
        let input = json!({"tickets": [{"key": "app#1"}]});
        let got = decorate_list(&env, &own(), "tickets", &|| {
            (input.clone(), "k1".to_owned())
        });
        let folder = decorators_dir(&env);
        let read = |file: &str| -> Value {
            serde_json::from_str(&fs::read_to_string(folder.join(file)).expect("file"))
                .expect("json")
        };

        assert_eq!(got, Some(vec![("lint".to_owned(), None)]));
        assert_eq!(
            read("lint@tickets.input.json"),
            json!({"key": "k1", "input": input})
        );
        assert_eq!(read("lint@tickets.started.json")["key"], json!("k1"));
        assert!(lock_dir(&env, "lint@tickets").is_dir());
    }

    #[test]
    fn a_decorator_just_run_on_the_same_input_is_read_not_started() {
        let dir = tempfile::tempdir().expect("tmp");
        let env = env_in(dir.path(), CONFIG);
        let at = now_ms();
        let record = json!({"key": "k1", "at": at, "rows": {"app#1": {"fields": {"ci": "pass"}}}});
        let folder = decorators_dir(&env);

        fs::write(folder.join("lint@tickets.json"), record.to_string()).expect("record");

        let got = decorate_list(&env, &own(), "tickets", &|| (json!({}), "k1".to_owned()));

        assert_eq!(got, Some(vec![("lint".to_owned(), Some(record))]));
        assert!(!lock_dir(&env, "lint@tickets").exists());
    }
}
