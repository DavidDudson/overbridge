//! `overbridge decorators ls | refresh [id]`: what the root config's decorators last produced, and a request to run them on the next poll.
//!
//! `run` (the detached run the sidebar starts: lock, command, drain) stays with TypeScript, as does everything this port cannot judge byte
//! for byte: a record whose text `cleanText` would change, a config it cannot load, an id that is not a decorator id, an unknown decorator.

use ob_cli::Env;
use ob_config::load_root_layers;
use serde_json::Value;

use crate::{Exit, Io};

/// The longest error kept in a record (`MAX_ERROR_COLS`).
const MAX_ERROR_COLS: usize = 200;
/// The lists a decorator may name, and the pane whose poll runs it for each.
const PANES: [(&str, &str); 3] = [
    ("workspaces", "sidebar"),
    ("tickets", "Tickets"),
    ("prs", "Pull Requests"),
];

struct Spec {
    id: String,
    lists: Vec<String>,
}

/// What a record file holds, as `ls` shows it.
struct Ran {
    at: f64,
    rows: usize,
    error: Option<String>,
}

/// The root config's decorators in config order, or None when TypeScript must judge.
fn specs(env: &Env) -> Option<Vec<Spec>> {
    let file = env.root.join("config.yml");

    // a root with no config at all is not judged here
    if !file.is_file() {
        return None;
    }
    let layers = load_root_layers(&file).ok()?;
    let Some(list) = layers.to_json().get("decorators") else {
        return Some(Vec::new());
    };

    list.as_array()?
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
            })
        })
        .collect()
}

/// A decorator id, as `DECORATOR_ID_RE` reads it.
fn id_ok(id: &str) -> bool {
    let mut chars = id.chars();

    chars.next().is_some_and(|ch| ch.is_ascii_alphanumeric())
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ".-_".contains(ch))
}

/// `s` when it is printable ASCII, which `cleanText` leaves alone but for runs of spaces and the ends.
fn plain(item: &str) -> Option<&str> {
    item.bytes()
        .all(|byte| (0x20..=0x7e).contains(&byte))
        .then_some(item)
}

/// Whether `cleanText` leaves something of the text: None when it is not plain and so cannot be judged here.
fn has_text(item: &str) -> Option<bool> {
    plain(item).map(|item| item.bytes().any(|byte| byte != b' '))
}

/// Whether `rowOf` keeps the row, None when that depends on text this port does not clean.
fn row_valid(row: &Value) -> Option<bool> {
    let Some(row) = row.as_object() else {
        return Some(false);
    };
    let mut unjudged = false;
    let mut valid = row.get("sort").is_some_and(Value::is_number);
    let mut note = |text: Option<bool>| match text {
        Some(text) => valid |= text,
        None => unjudged = true,
    };

    if let Some(group) = row.get("group").and_then(Value::as_str) {
        note(has_text(group));
    }

    for byte in row
        .get("badges")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(text) = byte
            .as_object()
            .and_then(|byte| byte.get("text"))
            .and_then(Value::as_str)
        {
            note(has_text(text));
        }
    }

    for (name, val) in row
        .get("fields")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let text = match val {
            Value::String(item) => has_text(item),
            Value::Number(_) => Some(true),
            Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => continue,
        };

        note(has_text(name).zip(text).map(|(count, text)| count && text));
    }

    if valid {
        Some(true)
    } else if unjudged {
        None
    } else {
        Some(false)
    }
}

/// The record at `<meta>/decorators/<name>.json`: Ok(None) when it is missing or of no shape, Err when its text needs `cleanText`.
fn read_record(env: &Env, name: &str) -> Result<Option<Ran>, ()> {
    let Ok(text) =
        std::fs::read_to_string(env.meta().join("decorators").join(format!("{name}.json")))
    else {
        return Ok(None);
    };
    let Ok(Value::Object(raw)) = serde_json::from_str::<Value>(&text) else {
        return Ok(None);
    };
    let (Some(_), Some(at), Some(rows)) = (
        raw.get("key").and_then(Value::as_str),
        raw.get("at").and_then(Value::as_f64),
        raw.get("rows").and_then(Value::as_object),
    ) else {
        return Ok(None);
    };
    let mut count = 0_usize;

    for row in rows.values() {
        count = count.saturating_add(usize::from(row_valid(row).ok_or(())?));
    }
    let error = match raw.get("error").and_then(Value::as_str) {
        None => None,
        Some(err) => {
            let one = plain(err)
                .ok_or(())?
                .split(' ')
                .filter(|world| !world.is_empty())
                .collect::<Vec<_>>()
                .join(" ");

            if one.len() > MAX_ERROR_COLS {
                return Err(());
            }

            (!one.is_empty()).then_some(one)
        }
    };

    Ok(Some(Ran {
        at,
        rows: count,
        error,
    }))
}

fn refresh_at(env: &Env, id: &str) -> Option<f64> {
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

/// `<id>` for the sidebar's list, `<id>@<list>` for another.
fn run_name(id: &str, list: &str) -> String {
    if list == "workspaces" {
        id.to_owned()
    } else {
        format!("{id}@{list}")
    }
}

/// A clock in milliseconds as a float, with no lossy cast: it fits a float's 53 bits for the next 280 thousand years.
fn ms_f64(ms: u64) -> f64 {
    ms.to_string().parse().unwrap_or(f64::MAX)
}

/// When a decorator last ran, or "refresh asked"; None when the age is past what TypeScript prints alike.
fn when_text(asked: Option<f64>, at: f64, now_ms: u64) -> Option<String> {
    if asked.is_some_and(|first| first >= at) {
        return Some("refresh asked".to_owned());
    }
    // Math.round: halves go up
    let age = ((ms_f64(now_ms) - at) / 1000.0 + 0.5).floor().max(0.0);

    if age > 1e15 {
        None
    } else {
        Some(format!("ran {age}s ago"))
    }
}

fn ls(env: &Env, specs: &[Spec], now_ms: u64, io: &mut Io<'_>) -> Exit {
    if specs.is_empty() {
        return say(
            io,
            &[format!(
                "no decorators in {}",
                env.root.join("config.yml").display()
            )],
        );
    }
    let mut lines = Vec::new();

    for item in specs {
        for list in &item.lists {
            let name = run_name(&item.id, list);
            let Ok(record) = read_record(env, &name) else {
                return Exit::Fallback;
            };
            let asked = refresh_at(env, &item.id);
            let Some(rec) = record else {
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
            let Some(when) = when_text(asked, rec.at, now_ms) else {
                return Exit::Fallback;
            };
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
        // TypeScript throws, and words it with the config's path
        return Exit::Fallback;
    }
    let dir = env.meta().join("decorators");

    if std::fs::create_dir_all(&dir).is_err() {
        return Exit::Fallback;
    }
    let mark = format!("{{\"at\":{now_ms}}}\n");

    for item in &picked {
        if ob_fs::write_atomic_mode(
            &dir.join(format!("{}.refresh.json", item.id)),
            mark.as_bytes(),
            0o600,
        )
        .is_err()
        {
            return Exit::Fallback;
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

/// Run `decorators` with `args` (the words after the command name).
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let (action, id, rest) = (args.first().copied(), args.get(1).copied(), args.get(2));

    if rest.is_some() || id.is_some_and(|other| !id_ok(other)) {
        return Exit::Fallback;
    }
    let Some(specs) = specs(env) else {
        return Exit::Fallback;
    };

    match (action, id) {
        (None | Some("ls"), None) => ls(env, &specs, io.now_ms, io),
        (Some("refresh"), id) => refresh(env, &specs, id, io.now_ms, io),
        _ => Exit::Fallback,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn root(config: &str) -> (tempfile::TempDir, Env) {
        let dir = tempfile::tempdir().expect("tempdir");

        std::fs::write(dir.path().join("config.yml"), config).expect("config");
        std::fs::create_dir_all(dir.path().join(".overbridge/decorators")).expect("meta");
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: None,
        };

        (dir, env)
    }

    fn put(env: &Env, file: &str, text: &str) {
        std::fs::write(env.meta().join("decorators").join(file), text).expect("file");
    }

    fn go(env: &Env, args: &[&str]) -> (Exit, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            env,
            args,
            &mut Io {
                now_ms: 100_000,
                out: &mut out,
                err: &mut err,
            },
        );

        (exit, String::from_utf8_lossy(&out).into_owned())
    }

    const CONFIG: &str = "version: 1\ndecorators:\n  - id: a\n    run: x\n  - id: b\n    run: y\n    lists: [tickets, prs]\n";

    #[rstest]
    #[case::sort_alone(json!({"sort": 1}), Some(true))]
    #[case::group(json!({"group": "main"}), Some(true))]
    #[case::blank_group(json!({"group": "   "}), Some(false))]
    #[case::badge(json!({"badges": [{"text": "hi"}]}), Some(true))]
    #[case::blank_badge_then_good(json!({"badges": [{"text": " "}, {"text": "ok"}]}), Some(true))]
    #[case::field_number(json!({"fields": {"n": 3}}), Some(true))]
    #[case::field_bool(json!({"fields": {"n": true}}), Some(false))]
    #[case::nothing(json!({"nope": 1}), Some(false))]
    #[case::not_an_object(json!(3), Some(false))]
    #[case::cleaned_text_is_not_judged(json!({"group": "caf\u{e9}"}), None)]
    #[case::a_valid_part_settles_it(json!({"sort": 1, "group": "caf\u{e9}"}), Some(true))]
    fn a_row_is_kept_as_rowof_keeps_it(#[case] row: Value, #[case] kept: Option<bool>) {
        assert_eq!(row_valid(&row), kept);
    }

    #[test]
    fn ls_says_when_each_list_last_ran_and_what_it_found() {
        let (_d, env) = root(CONFIG);

        put(
            &env,
            "a.json",
            r#"{"key":"k","at":91500,"rows":{"w":{"sort":1},"x":{"sort":2},"y":{}},"error":"  boom   here "}"#,
        );
        put(&env, "b.refresh.json", r#"{"at":5}"#);
        let (exit, out) = go(&env, &[]);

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
    fn refresh_marks_the_decorator_and_names_the_panes_that_run_it() {
        let (_d, env) = root(CONFIG);

        assert_eq!(
            go(&env, &["refresh", "b"]),
            (
                Exit::Code(0),
                "b: runs on the next Tickets, Pull Requests poll\n".to_owned()
            )
        );
        assert_eq!(
            std::fs::read_to_string(env.meta().join("decorators/b.refresh.json"))
                .unwrap_or_default(),
            "{\"at\":100000}\n"
        );
        assert!(!env.meta().join("decorators/a.refresh.json").exists());
    }

    #[rstest]
    #[case::run(&["run", "a"])]
    #[case::bad_id(&["refresh", "-x"])]
    #[case::unknown_decorator(&["refresh", "nope"])]
    #[case::extra_word(&["ls", "a"])]
    #[case::too_many(&["refresh", "a", "--now"])]
    #[case::unknown_action(&["sweep"])]
    #[case::error_text_is_cleaned_by_typescript(&["ls"])]
    fn what_typescript_words_or_judges_is_left_to_it_and_writes_nothing(#[case] args: &[&str]) {
        let (_d, env) = root(CONFIG);

        put(
            &env,
            "a.json",
            "{\"key\":\"k\",\"at\":1,\"rows\":{},\"error\":\"caf\u{e9}\"}",
        );

        assert_eq!(go(&env, args), (Exit::Fallback, String::new()));
        assert_eq!(
            std::fs::read_dir(env.meta().join("decorators")).map_or(0, Iterator::count),
            1
        );
    }

    #[test]
    fn a_root_with_no_decorators_says_so_and_refresh_leaves_the_error_to_typescript() {
        let (_d, env) = root("version: 1\n");

        assert_eq!(
            go(&env, &["ls"]).1,
            format!(
                "no decorators in {}\n",
                env.root.join("config.yml").display()
            )
        );
        assert_eq!(go(&env, &["refresh"]).0, Exit::Fallback);
        assert_eq!(
            go(
                &Env {
                    root: env.root.join("none"),
                    ..env.clone()
                },
                &["ls"]
            )
            .0,
            Exit::Fallback
        );
    }
}
