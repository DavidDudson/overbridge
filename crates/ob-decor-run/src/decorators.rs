//! `overbridge decorators ls | refresh [id]`: the root config's decorators' last output, and a request to run
//! them on the next poll.
//!
//! `run` is `decorators_run` (the detached run obd and the list panes start). This crate words every
//! failure.

use ob_env::Env;
use std::path::PathBuf;

use ob_config::{ConfigError, load_root_layers};
use serde_json::Value;

use crate::decor_text::{MAX_ERROR_COLS, clean_text, js_number, rows_of};
use crate::decorators_run::{self, Host, PANES, Spec, run_name, run_options};
use crate::{Exit, Io};

/// What the command prints for a word it does not know.
const USAGE: &str = "usage: overbridge decorators ls | refresh [id] | run <id> [--list workspaces|tickets|prs] [--token <t>]";
/// What a record file holds, as `ls` shows it.
struct Ran {
    at: f64,
    rows: usize,
    error: Option<String>,
}

/// Why the decorators cannot be read: the config's own words, or a shape this crate does not read.
#[derive(Debug)]
pub enum SpecError {
    Load(ConfigError),
    Shape(PathBuf),
}

impl std::fmt::Display for SpecError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load(err) => write!(out, "{err}"),
            Self::Shape(file) => write!(
                out,
                "{}: decorators of a shape this port does not read",
                file.display()
            ),
        }
    }
}

/// The root config's decorators in config order; none when there is no `config.yml`.
///
/// # Errors
///
/// A config that does not load, or a `decorators` shape this crate does not read.
pub fn specs(env: &Env) -> Result<Vec<Spec>, SpecError> {
    let file = env.root.join("config.yml");

    if !file.is_file() && !ob_config::app_settings_file(&file).is_file() {
        return Ok(Vec::new());
    }
    let layers = load_root_layers(&file, env.vocabulary).map_err(SpecError::Load)?;
    let Some(list) = layers.to_json().get("decorators") else {
        return Ok(Vec::new());
    };
    let unreadable = || SpecError::Shape(file.clone());

    list.as_array()
        .ok_or_else(unreadable)?
        .iter()
        .map(|span| {
            let lists = match span.get("lists") {
                None | Some(Value::Null) => vec!["workspaces".to_owned()],
                Some(list) => list
                    .as_array()?
                    .iter()
                    .map(|count| {
                        count
                            .as_str()
                            .filter(|count| PANES.iter().any(|(part, _)| part == count))
                            .map(str::to_owned)
                    })
                    .collect::<Option<Vec<_>>>()?,
            };

            Some(Spec {
                id: span.get("id")?.as_str()?.to_owned(),
                lists,
                run: span.get("run")?.as_str()?.to_owned(),
                timeout_secs: span.get("timeoutSeconds")?.as_u64()?,
                refresh_secs: span.get("refreshSeconds")?.as_u64()?,
            })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(unreadable)
}

/// A decorator id, as `DECORATOR_ID_RE` reads it.
#[must_use]
pub fn id_ok(id: &str) -> bool {
    let mut chars = id.chars();

    chars.next().is_some_and(|ch| ch.is_ascii_alphanumeric())
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ".-_".contains(ch))
}

/// The record at `<meta>/decorators/<name>.json`: None when it is missing or of no shape (`parseRecord`).
fn read_record(env: &Env, name: &str) -> Option<Ran> {
    let text =
        std::fs::read_to_string(env.meta().join("decorators").join(format!("{name}.json"))).ok()?;
    let Value::Object(raw) = serde_json::from_str::<Value>(&text).ok()? else {
        return None;
    };

    raw.get("key")?.as_str()?;
    let at = raw.get("at")?.as_f64()?;
    let rows = rows_of(raw.get("rows")?.as_object()?).len();
    let error = raw
        .get("error")
        .and_then(Value::as_str)
        .map(|err| clean_text(err, MAX_ERROR_COLS))
        .filter(|err| !err.is_empty());

    Some(Ran { at, rows, error })
}

#[must_use]
pub fn refresh_at(env: &Env, id: &str) -> Option<f64> {
    let text = std::fs::read_to_string(
        env.meta()
            .join("decorators")
            .join(format!("{id}.refresh.json")),
    )
    .ok()?;

    serde_json::from_str::<Value>(&text)
        .ok()?
        .get("at")?
        .as_f64()
}

/// When a decorator last ran, or "refresh asked".
fn when_text(asked: Option<f64>, at: f64, now_ms: u64) -> String {
    if asked.is_some_and(|first| first >= at) {
        return "refresh asked".to_owned();
    }
    // Math.round: halves go up
    let age = ((ob_fs::f64_from_u64(now_ms) - at) / 1000.0 + 0.5)
        .floor()
        .max(0.0);

    format!("ran {}s ago", js_number(age))
}

fn ls(env: &Env, specs: &[Spec], now_ms: u64, io: &mut Io<'_>) -> Exit {
    if specs.is_empty() {
        return say(
            io,
            &[format!("no decorators in {}", config_path(env).display())],
        );
    }
    let mut lines = Vec::new();

    for item in specs {
        for list in &item.lists {
            let name = run_name(&item.id, list);
            let asked = refresh_at(env, &item.id);
            let Some(rec) = read_record(env, &name) else {
                lines.push(format!(
                    "{name}  {}",
                    if asked.is_some() {
                        "refresh asked"
                    } else {
                        "never ran"
                    }
                ));

                continue;
            };
            let when = when_text(asked, rec.at, now_ms);
            let rows = format!("{} row{}", rec.rows, if rec.rows == 1 { "" } else { "s" });
            let error = rec.error.map_or_default(|err| format!("  error: {err}"));

            lines.push(format!("{name}  {when}  {rows}{error}"));
        }
    }

    say(io, &lines)
}

fn refresh(env: &Env, specs: &[Spec], id: Option<&str>, now_ms: u64, io: &mut Io<'_>) -> Exit {
    let picked: Vec<&Spec> = specs
        .iter()
        .filter(|item| id.is_none_or(|other| item.id == other))
        .collect();

    if picked.is_empty() {
        return fail(
            io,
            &id.map_or_else(
                || format!("no decorators in {}", config_path(env).display()),
                |other| format!("no decorator '{other}' in {}", config_path(env).display()),
            ),
        );
    }
    let dir = env.meta().join("decorators");

    if let Err(err) = std::fs::create_dir_all(&dir) {
        return fail(io, &format!("could not write {}: {err}", dir.display()));
    }
    let mark = format!("{{\"at\":{now_ms}}}\n");

    for item in &picked {
        let file = dir.join(format!("{}.refresh.json", item.id));

        if let Err(err) = ob_fs::write_atomic_mode(&file, mark.as_bytes(), 0o600) {
            return fail(io, &format!("could not write {}: {err}", file.display()));
        }
    }
    let lines: Vec<String> = picked
        .iter()
        .map(|item| {
            let panes: Vec<&str> = item
                .lists
                .iter()
                .filter_map(|list| {
                    PANES
                        .iter()
                        .find(|(count, _)| count == list)
                        .map(|(_, part)| *part)
                })
                .collect();

            format!("{}: runs on the next {} poll", item.id, panes.join(", "))
        })
        .collect();

    say(io, &lines)
}

fn say(io: &mut Io<'_>, lines: &[String]) -> Exit {
    let mut text = String::new();

    for line in lines {
        text.push_str(line);
        text.push('\n');
    }

    Exit::Code(i32::from(io.out.write_all(text.as_bytes()).is_err()))
}

/// The root config, which every word of this command names when it has nothing to say.
fn config_path(env: &Env) -> PathBuf {
    env.root.join("config.yml")
}

/// A failure: `overbridge: <message>` on stderr, exit 1.
fn fail(io: &mut Io<'_>, message: &str) -> Exit {
    drop(writeln!(io.err, "overbridge: {message}"));

    Exit::Code(1)
}

/// A word this command does not know: its usage, exit 2.
fn usage(io: &mut Io<'_>) -> Exit {
    drop(writeln!(io.err, "{USAGE}"));

    Exit::Code(2)
}

/// Run `decorators` with `args` (the words after the command name).
#[must_use]
pub fn run(env: &Env, host: &Host, args: &[&str], io: &mut Io<'_>) -> Exit {
    let (action, id, rest) = (
        args.first().copied(),
        args.get(1).copied(),
        args.get(2..).unwrap_or_default(),
    );

    // an id is checked before it can reach a path
    if let Some(other) = id.filter(|other| !id_ok(other)) {
        drop(writeln!(
            io.err,
            "overbridge decorators: not a decorator id: {other}"
        ));

        return Exit::Code(2);
    }
    let options = if action == Some("run") && id.is_some() {
        run_options(rest)
    } else {
        None
    };
    let known = matches!(
        (action, id, rest),
        (Some("run"), Some(_), _) | (Some("refresh"), _, []) | (None | Some("ls"), None, [])
    );

    if !known || (action == Some("run") && options.is_none()) {
        return usage(io);
    }
    let specs = match specs(env) {
        Ok(specs) => specs,
        Err(err) => return fail(io, &err.to_string()),
    };

    match (action, id, options) {
        (Some("run"), Some(id), Some(options)) => decorators_run::run(
            &decorators_run::Scope {
                env,
                host,
                specs: &specs,
            },
            id,
            &options,
            io,
        ),
        (Some("refresh"), id, _) => refresh(env, &specs, id, io.now_ms, io),
        _ => ls(env, &specs, io.now_ms, io),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn root(config: &str) -> (tempfile::TempDir, Env) {
        let dir = tempfile::tempdir().expect("tempdir");

        std::fs::write(dir.path().join("config.yml"), config).expect("config");
        std::fs::create_dir_all(dir.path().join(".overbridge/decorators")).expect("meta");
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };

        (dir, env)
    }

    fn put(env: &Env, file: &str, text: &str) {
        std::fs::write(env.meta().join("decorators").join(file), text).expect("file");
    }

    fn go(env: &Env, args: &[&str]) -> (Exit, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            env,
            &Host::system(),
            args,
            &mut Io {
                now_ms: 100_000,
                out: &mut out,
                err: &mut err,
            },
        );

        (
            exit,
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&err).into_owned(),
        )
    }

    const CONFIG: &str = "version: 1\ndecorators:\n  - id: a\n    run: x\n  - id: b\n    run: y\n    lists: [tickets, prs]\n";

    #[test]
    fn ls_says_when_each_list_last_ran_and_what_it_found() {
        let (_d, env) = root(CONFIG);

        put(
            &env,
            "a.json",
            r#"{"key":"k","at":91500,"rows":{"w":{"sort":1},"x":{"sort":2},"y":{}},"error":"  boom   here "}"#,
        );
        put(&env, "b.refresh.json", r#"{"at":5}"#);
        let (exit, out, _) = go(&env, &[]);

        assert_eq!(exit, Exit::Code(0));
        assert_eq!(
            out,
            "a  ran 9s ago  2 rows  error: boom here\nb@tickets  refresh asked\nb@prs  refresh asked\n"
        );
        // a refresh asked at or after the run wins over its age, and a one-row record is singular
        put(
            &env,
            "a.json",
            r#"{"key":"k","at":91500,"rows":{"w":{"sort":1}}}"#,
        );
        put(&env, "a.refresh.json", r#"{"at":91500}"#);
        assert_eq!(
            go(&env, &["ls"]).1.lines().next(),
            Some("a  refresh asked  1 row")
        );
    }

    #[test]
    fn ls_cleans_a_record_the_way_the_sidebar_reads_it() {
        let (_d, env) = root(CONFIG);

        put(
            &env,
            "a.json",
            "{\"key\":\"k\",\"at\":100000,\"rows\":{\"w\":{\"group\":\"caf\u{e9}\"},\"x\":{\"group\":\" \"}},\"error\":\"caf\u{e9}\\u001b[1m\"}",
        );

        assert_eq!(
            go(&env, &["ls"]).1.lines().next(),
            Some("a  ran 0s ago  1 row  error: caf\u{e9}[1m")
        );
    }

    #[test]
    fn refresh_marks_the_decorator_and_names_the_panes_that_run_it() {
        let (_d, env) = root(CONFIG);

        assert_eq!(
            go(&env, &["refresh", "b"]),
            (
                Exit::Code(0),
                "b: runs on the next Work, PRs poll\n".to_owned(),
                String::new()
            )
        );
        assert_eq!(
            std::fs::read_to_string(env.meta().join("decorators/b.refresh.json"))
                .unwrap_or_default(),
            "{\"at\":100000}\n"
        );
        assert!(!env.meta().join("decorators/a.refresh.json").exists());
    }

    const USAGE_LINE: &str = "usage: overbridge decorators ls | refresh [id] | run <id> [--list workspaces|tickets|prs] [--token <t>]\n";

    #[rstest]
    #[case::bad_id(&["refresh", "-x"], 2, "overbridge decorators: not a decorator id: -x\n")]
    #[case::bad_id_of_run(&["run", "-x"], 2, "overbridge decorators: not a decorator id: -x\n")]
    #[case::unknown_decorator(&["refresh", "nope"], 1, "overbridge: no decorator 'nope' in <ROOT>/config.yml\n")]
    #[case::extra_word_of_ls(&["ls", "a"], 2, USAGE_LINE)]
    #[case::extra_word_of_refresh(&["refresh", "a", "--now"], 2, USAGE_LINE)]
    #[case::unknown_action(&["sweep"], 2, USAGE_LINE)]
    #[case::run_without_an_id(&["run"], 2, USAGE_LINE)]
    #[case::run_with_a_stray_word(&["run", "a", "now"], 2, USAGE_LINE)]
    #[case::run_with_a_repeated_flag(&["run", "a", "--token", "x", "--token", "y"], 2, USAGE_LINE)]
    #[case::run_with_a_flag_and_no_value(&["run", "a", "--token"], 2, USAGE_LINE)]
    #[case::run_with_an_unknown_list(&["run", "a", "--list", "nope"], 2, USAGE_LINE)]
    fn what_it_does_not_know_is_worded_here_and_writes_nothing(
        #[case] args: &[&str],
        #[case] code: i32,
        #[case] said: &str,
    ) {
        let (_d, env) = root(CONFIG);
        let (exit, out, err) = go(&env, args);

        assert_eq!(
            (
                exit,
                out,
                err.replace(env.root.to_str().unwrap_or_default(), "<ROOT>")
            ),
            (Exit::Code(code), String::new(), said.to_owned())
        );
        assert_eq!(
            std::fs::read_dir(env.meta().join("decorators")).map_or(0, Iterator::count),
            0
        );
    }

    #[test]
    fn a_root_with_no_decorators_says_so_and_refresh_has_nothing_to_mark() {
        let (_d, env) = root("version: 1\n");
        let none = Env {
            root: env.root.join("none"),
            ..env.clone()
        };
        let said = format!(
            "no decorators in {}\n",
            env.root.join("config.yml").display()
        );

        assert_eq!(go(&env, &["ls"]).1, said);
        assert_eq!(
            go(&env, &["refresh"]),
            (Exit::Code(1), String::new(), format!("overbridge: {said}"))
        );
        // no config at all is no decorators too
        assert_eq!(
            go(&none, &["ls"]).1,
            format!(
                "no decorators in {}\n",
                none.root.join("config.yml").display()
            )
        );
    }

    #[test]
    fn a_config_that_does_not_load_is_reported_not_guessed_at() {
        let (_d, env) = root("version: 1\ndecorators: [");
        let (exit, out, err) = go(&env, &["ls"]);

        assert_eq!((exit, out), (Exit::Code(1), String::new()));
        assert!(err.starts_with("overbridge: "), "{err}");
    }
}
