//! `ob stats export`, around `ob_history::export::build`.
//!
//! Writes by rename (or to stdout with `--out -`); a full export by hand also records `<meta>/export/status.json` so the live export's reader sees it.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

use ob_history::export::{self, Input, Workspace};
use ob_history::record::Record;
use ob_history::{series, store};

use crate::{
    GAP_INTERVALS, Gh, Lookup, Served, USAGE_PASS_MS, claims, links_of, max_parallel, now_ms,
    remote_slug, settings,
};

pub(crate) const USAGE: &str = "usage: overbridge stats export [--ws name] [--hours n] [--out path|-] [--offline] [--full-commands]";

const GH_LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, Default)]
struct Args {
    ws: Option<String>,
    hours: Option<f64>,
    out: Option<String>,
    offline: bool,
    full_commands: bool,
}

/// None for arguments the command rejects.
fn parse(words: &[String]) -> Option<Args> {
    let mut args = Args::default();
    let mut it = words
        .iter()
        .flat_map(|ws_name| match ws_name.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => vec![flag, value],
            _ => vec![ws_name.as_str()],
        });

    while let Some(word) = it.next() {
        match word {
            "--ws" => args.ws = Some(it.next()?.to_owned()),
            "--out" => args.out = Some(it.next()?.to_owned()),
            "--hours" => {
                let hours: f64 = it.next()?.trim().parse().ok()?;

                if !(hours > 0.0 && hours.is_finite()) {
                    return None;
                }
                args.hours = Some(hours);
            }
            "--offline" => args.offline = true,
            "--full-commands" => args.full_commands = true,
            _ => return None,
        }
    }
    Some(args)
}

/// None when it failed or ran past [`GH_LIMIT`].
fn run_gh(args: &[&str]) -> Option<String> {
    let mut child = Command::new("gh")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (sent, received) = std::sync::mpsc::channel();

    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = stdout.read_to_end(&mut bytes).map(|_| bytes);

        // the receiver is gone once the limit passed
        sent.send(read).unwrap_or_default();
    });
    let Ok(Ok(bytes)) = received.recv_timeout(GH_LIMIT) else {
        child.kill().unwrap_or_default();
        child.wait().unwrap_or_default();

        return None;
    };

    // `gh api graphql` exits non-zero when any alias failed, with the others' data still printed
    let succeeded = child.wait().ok()?.success();

    (succeeded || args.get(1) == Some(&"graphql"))
        .then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// By rename so a reader never sees half a file; 0600 in a 0700 folder.
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|dep| !dep.as_os_str().is_empty()) {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    ob_fs::write_atomic_mode(path, text.as_bytes(), 0o600).map_err(Into::into)
}

struct Exported<'a> {
    path: &'a Path,
    offline: bool,
    started: f64,
    ended: f64,
    lines: usize,
}

/// A manual full export replaces the live file, so its status must say so.
fn record_status(meta: &Path, done: &Exported<'_>) {
    let Exported {
        path,
        offline,
        started,
        ended,
        lines,
    } = *done;
    let file = meta.join("export").join("status.json");
    let before: Option<Value> = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .filter(|value: &Value| {
            value.get("v").and_then(Value::as_f64) == Some(1.0)
                && value.get("path").is_some_and(Value::is_string)
                && matches!(
                    value.get("mode").and_then(Value::as_str),
                    Some("online" | "offline")
                )
        });
    let online_at = if offline {
        before
            .as_ref()
            .and_then(|value| value.get("onlineAt")?.as_f64())
            .map_or_else(|| Value::from(0), ob_history::num::num)
    } else {
        ob_history::num::num(started)
    };
    let status = json!({
        "v": 1,
        "path": path.to_string_lossy(),
        "mode": if offline { "offline" } else { "online" },
        "exportedAt": ob_history::num::num(started),
        "lines": lines,
        "durationMs": ob_history::num::num((ended - started).max(0.0)),
        "onlineAt": online_at,
    });

    // the status is a hint for readers: a full disk must not fail the export that already wrote its file
    write_atomic(&file, &status.to_string()).unwrap_or_default();
}

/// `slug` reads `owner/name` of a worktree's remote; an `--offline` export never calls `gh`.
#[derive(Clone, Copy)]
pub(crate) struct Ports<'a> {
    clock: &'a dyn Fn() -> f64,
    slug: &'a dyn Fn(&Path) -> Option<String>,
    gh: Gh<'a>,
    pub(crate) tops: &'a crate::Tops<'a>,
}

/// Each name's links, else its saved snapshot, in the order of `names`.
fn linked_of(meta: &Path, names: &[String], now: f64, lookup: Lookup<'_>) -> Vec<Option<Value>> {
    let mut read: BTreeMap<String, Value> = links_of(meta, Some(names), now, lookup, true)
        .unwrap_or_default()
        .into_iter()
        .collect();

    names
        .iter()
        .map(|name| {
            read.remove(name)
                .or_else(|| crate::links::snapshot(meta, name))
        })
        .collect()
}

/// `argv` is the whole command line, `stats export` first.
#[must_use]
pub(crate) fn serve_export(
    argv: &[String],
    meta: &Path,
    ports: Ports<'_>,
    generator: &str,
) -> Served {
    let Ports {
        clock,
        slug,
        gh,
        tops,
    } = ports;
    let now = clock();
    let (Some("stats"), Some("export")) = (
        argv.first().map(String::as_str),
        argv.get(1).map(String::as_str),
    ) else {
        return Served::failed(USAGE);
    };
    let Some(flags) = argv.get(2..).and_then(parse) else {
        return Served::failed(USAGE);
    };
    let Some(root) = meta.parent() else {
        return Served::failed("cannot find the overbridge root");
    };
    let history = meta.join("history");
    let known = store::workspaces(&history);

    if let Some(ws) = flags.ws.as_deref()
        && !known.iter().any(|word| word == ws)
    {
        return Served::failed(&format!("no history for {ws}"));
    }
    let names: Vec<String> = flags.ws.as_ref().map_or(known, |word| vec![word.clone()]);
    let settings = settings(root);
    let held = claims(meta).unwrap_or_default();
    let all: Vec<Vec<Record>> = names
        .iter()
        .map(|name| store::read_records(&history, name, 0.0))
        .collect();
    let online: Option<Gh<'_>> = if flags.offline { None } else { Some(gh) };
    let linked = linked_of(
        meta,
        &names,
        now,
        Lookup {
            slug,
            gh: online,
            tops,
        },
    );
    let workspaces: Vec<Workspace<'_>> = names
        .iter()
        .zip(&all)
        .zip(&linked)
        .map(|((name, records), line)| Workspace {
            ws: name,
            all: records,
            links: line.as_ref(),
            idle: export::idle_of(
                records,
                line.as_ref(),
                now,
                settings.idle_days,
                held.iter().any(|claim| &claim.ws == name),
            ),
        })
        .collect();
    let series = series::read(&meta.join("usage-history"));
    let errors = store::read_records(&meta.join("engine-errors"), "@engine", 0.0);
    let gap = settings.usage_interval_seconds.max(USAGE_PASS_MS / 1000.0) * 1000.0 * GAP_INTERVALS;
    let lines = export::build(&Input {
        workspaces,
        prices: settings.prices.as_ref(),
        max_parallel: max_parallel(root, meta),
        now,
        since: flags.hours.map(|hunk| hunk.mul_add(-3_600_000.0, now)),
        generator: Some(generator),
        full_commands: flags.full_commands,
        usage: Some((&series, gap)),
        errors: Some(&errors),
    });
    let text: String = lines.iter().map(|line| line.to_string() + "\n").collect();

    deliver(meta, &flags, text, now, clock)
}

fn deliver(meta: &Path, flags: &Args, text: String, now: f64, clock: &dyn Fn() -> f64) -> Served {
    let count = text.lines().count();

    if flags.out.as_deref() == Some("-") {
        return Served {
            code: 0,
            out: text,
            err: String::new(),
        };
    }
    let path = flags.out.as_ref().map_or_else(
        || meta.join("export").join("overbridge-stats.jsonl"),
        PathBuf::from,
    );

    if let Err(entry) = write_atomic(&path, &text) {
        return Served::failed(&format!("cannot write {}: {entry}", path.display()));
    }

    if flags.ws.is_none() && flags.hours.is_none() && flags.out.is_none() {
        let done = Exported {
            path: &path,
            offline: flags.offline,
            started: now,
            ended: clock(),
            lines: count,
        };

        record_status(meta, &done);
    }
    Served {
        code: 0,
        out: String::new(),
        err: format!("wrote {} lines to {}\n", count, path.display()),
    }
}

#[must_use]
pub fn serve_export_cli(argv: &[String], meta: &Path, tops: &crate::Tops<'_>) -> Served {
    let version = std::env::var("OVERBRIDGE_VERSION")
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| option_env!("OVERBRIDGE_VERSION").map(str::to_owned))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "dev".to_owned());

    serve_export(
        argv,
        meta,
        Ports {
            clock: &now_ms,
            slug: &remote_slug,
            gh: &run_gh,
            tops,
        },
        &format!("overbridge {version}"),
    )
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::os::unix::fs::PermissionsExt as _;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    fn meta() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join(".overbridge");
        std::fs::create_dir_all(meta.join("history")).unwrap();
        std::fs::write(
            meta.join("history").join("a.jsonl"),
            "{\"at\":1000,\"kind\":\"stage\",\"stage\":\"plan\",\"cell\":\"active\"}\n",
        )
        .unwrap();
        (dir, meta)
    }

    /// Ticks 7 ms per read, from `start`.
    fn ticking(start: f64) -> impl Fn() -> f64 {
        let at = Cell::new(start - 7.0);
        move || {
            at.set(at.get() + 7.0);
            at.get()
        }
    }

    fn serve(meta: &Path, line: &str, start: f64, gh: Gh<'_>) -> Served {
        serve_export(
            &words(line),
            meta,
            Ports {
                clock: &ticking(start),
                slug: &|_| Some("o/r".to_owned()),
                gh,
                tops: &|_| None,
            },
            "overbridge test",
        )
    }

    fn no_gh(_: &[&str]) -> Option<String> {
        panic!("gh was called");
    }

    #[rstest]
    #[case::unknown_flag("stats export --nope", USAGE)]
    #[case::stray_word("stats export now", USAGE)]
    #[case::zero_hours("stats export --hours 0", USAGE)]
    #[case::missing_value("stats export --out", USAGE)]
    #[case::not_export("stats import", USAGE)]
    #[case::unknown_workspace("stats export --ws nosuch", "no history for nosuch")]
    fn a_bad_call_is_the_errors_line_and_exit_1(#[case] line: &str, #[case] message: &str) {
        let (_dir, meta) = meta();

        assert_eq!(
            serve(&meta, line, 2000.0, &no_gh),
            Served {
                code: 1,
                out: String::new(),
                err: format!("overbridge: {message}\n"),
            }
        );
    }

    #[test]
    fn out_dash_prints_the_lines() {
        let (_dir, meta) = meta();
        let served = serve(&meta, "stats export --out=-", 2000.0, &no_gh);
        let first = served.out.lines().next().unwrap();

        assert_eq!(served.code, 0);
        assert_eq!(served.err, "");
        assert_eq!(
            first,
            r#"{"overbridge_export_version":1,"type":"manifest","exported_at":"1970-01-01T00:00:02.000Z","workspaces":["a"],"generator":"overbridge test"}"#
        );
        assert!(!meta.join("export").exists(), "stdout writes no file");
    }

    #[test]
    fn a_full_export_writes_the_file_and_its_status() {
        let (_dir, meta) = meta();
        let file = meta.join("export").join("overbridge-stats.jsonl");
        let served = serve(&meta, "stats export", 5000.0, &|_| None);
        let status = |name: &str| -> Value {
            serde_json::from_str(&std::fs::read_to_string(meta.join("export").join(name)).unwrap())
                .unwrap()
        };
        let lines = std::fs::read_to_string(&file).unwrap().lines().count();

        assert_eq!(
            served.err,
            format!("wrote {lines} lines to {}\n", file.display())
        );
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            status("status.json"),
            json!({"v": 1, "path": file.to_string_lossy(), "mode": "online", "exportedAt": 5000,
                   "lines": lines, "durationMs": 7, "onlineAt": 5000})
        );

        serve(&meta, "stats export --offline", 9000.0, &no_gh);
        assert_eq!(
            status("status.json"),
            json!({"v": 1, "path": file.to_string_lossy(), "mode": "offline", "exportedAt": 9000,
                   "lines": lines, "durationMs": 7, "onlineAt": 5000}),
            "an offline export keeps when gh was last read"
        );

        serve(&meta, "stats export --ws a", 9500.0, &no_gh);
        assert_eq!(
            status("status.json")["exportedAt"],
            9000,
            "a partial export is not the live one"
        );
    }

    #[test]
    fn a_claimed_prs_lifecycle_is_read_once() {
        let (_dir, meta) = meta();
        std::fs::write(
            meta.join("state.json"),
            r#"{"workspaces":{"a":{"repos":{"r":{"branch":"b","pr":7}},"created":"2025-01-01T00:00:00.000Z"}}}"#,
        )
        .unwrap();
        let calls = Cell::new(0);
        let gh = |args: &[&str]| -> Option<String> {
            calls.set(calls.get() + 1);
            assert_eq!(args.get(..2), Some(["api", "graphql"].as_slice()));
            let pr = r#"{"url":"https://github.com/o/r/pull/7","createdAt":"2025-01-02T00:00:00Z","mergedAt":"2025-01-05T00:00:00Z","state":"MERGED","isDraft":false,"author":{"login":"me"},
                "reviews":{"nodes":[{"state":"APPROVED","submittedAt":"2025-01-03T00:00:00Z","author":{"login":"you"}},{"state":"COMMENTED","submittedAt":"2025-01-02T12:00:00Z","author":{"login":"me"}}]},
                "commits":{"nodes":[{"commit":{"committedDate":"2025-01-01T12:00:00Z"}},{"commit":{"committedDate":"2025-01-02T06:00:00Z"}}]},
                "head":{"nodes":[{"commit":{"statusCheckRollup":{"contexts":{"nodes":[{"conclusion":"SUCCESS","completedAt":"2025-01-02T02:00:00Z"}]}}}}]},
                "timelineItems":{"nodes":[{"createdAt":"2025-01-02T01:00:00Z"}]}}"#;

            Some(format!(r#"{{"data":{{"p0":{{"pullRequest":{pr}}}}}}}"#))
        };
        let pr = || -> Value {
            let text = std::fs::read_to_string(meta.join("links").join("a.json")).unwrap();
            let links: Value = serde_json::from_str(&text).unwrap();
            links["repos"][0]["prs"][0].clone()
        };

        serve(&meta, "stats export --out=-", 5000.0, &gh);
        assert_eq!(calls.get(), 1, "one query for every PR");
        assert_eq!(
            pr(),
            json!({"number": 7, "url": "https://github.com/o/r/pull/7", "createdAt": "2025-01-02T00:00:00Z",
                   "mergedAt": "2025-01-05T00:00:00Z", "state": "merged", "readyAt": "2025-01-02T01:00:00Z",
                   "firstReviewAt": "2025-01-03T00:00:00Z", "approvedAt": "2025-01-03T00:00:00Z",
                   "firstCommitAt": "2025-01-01T12:00:00Z", "firstGreenAt": "2025-01-02T02:00:00Z",
                   "commits": 2, "commitsAfterOpen": 1, "lifecycleAt": 5000})
        );

        serve(&meta, "stats export --out=-", 6000.0, &gh);
        assert_eq!(
            calls.get(),
            1,
            "a merged PR with its lifecycle is never read again"
        );

        serve(&meta, "stats export --offline --out=-", 7000.0, &no_gh);
    }
}
