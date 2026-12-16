//! `ob stats export`: the command around `ob_history::export::build`. It reads the history, the usage series, the engine errors
//! and each workspace's links, writes the lines by rename (or to stdout with `--out -`), and for a full export by hand records
//! `<meta>/export/status.json` so the live export's reader sees it.

use std::io::{Read as _, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

use ob_history::export::{self, Input, Workspace};
use ob_history::record::Record;
use ob_history::{series, store};

use crate::{
    GAP_INTERVALS, Gh, Served, USAGE_PASS_MS, claims, links_of, max_parallel, now_ms, remote_slug,
    settings,
};

/// What a bad call prints.
pub(crate) const USAGE: &str = "usage: overbridge stats export [--ws name] [--hours n] [--out path|-] [--offline] [--full-commands]";

/// How long one `gh` lookup may run before it is given up on.
const GH_LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, Default)]
struct Args {
    ws: Option<String>,
    hours: Option<f64>,
    out: Option<String>,
    offline: bool,
    full_commands: bool,
}

/// The words after `stats export`, or none for an argument list the command rejects.
fn parse(words: &[String]) -> Option<Args> {
    let mut args = Args::default();
    let mut it = words.iter().flat_map(|w| match w.split_once('=') {
        Some((flag, value)) if flag.starts_with("--") => vec![flag, value],
        _ => vec![w.as_str()],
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

/// `gh` run for at most [`GH_LIMIT`]: its stdout, none when it failed or ran out of time.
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

    child
        .wait()
        .ok()?
        .success()
        .then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// Write `text` to `path` by rename, so a reader never sees half a file; 0600 in a 0700 folder.
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();

    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;

    let done = out
        .write_all(text.as_bytes())
        .and_then(|()| std::fs::rename(&tmp, path));

    drop(out);
    if done.is_err() {
        std::fs::remove_file(&tmp).unwrap_or_default();
    }

    done
}

/// `statusAfterSuccess` written over what `status.json` says now: a manual full export replaces the live file, so its status must say so.
fn record_status(meta: &Path, path: &Path, offline: bool, started: f64, lines: usize, ended: f64) {
    let file = meta.join("export").join("status.json");
    let before: Option<Value> = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(|v: &Value| {
            v.get("v").and_then(Value::as_f64) == Some(1.0)
                && v.get("path").is_some_and(Value::is_string)
                && matches!(
                    v.get("mode").and_then(Value::as_str),
                    Some("online" | "offline")
                )
        });
    let online_at = if offline {
        before
            .as_ref()
            .and_then(|v| v.get("onlineAt")?.as_f64())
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

/// What `stats export ...` prints and how it exits. `argv` is the whole command line, `stats export` first; `slug` reads `owner/name` of a
/// worktree's remote and `gh` runs `gh`, which an `--offline` export never calls.
#[must_use]
pub fn serve_export(
    argv: &[String],
    meta: &Path,
    clock: &dyn Fn() -> f64,
    slug: &dyn Fn(&Path) -> Option<String>,
    gh: Gh<'_>,
    generator: &str,
) -> Served {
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
        && !known.iter().any(|w| w == ws)
    {
        return Served::failed(&format!("no history for {ws}"));
    }
    let names: Vec<String> = flags.ws.as_ref().map_or(known, |w| vec![w.clone()]);
    let settings = settings(root);
    let held = claims(meta).unwrap_or_default();
    let all: Vec<Vec<Record>> = names
        .iter()
        .map(|n| store::read_records(&history, n, 0.0))
        .collect();
    let linked: Vec<Option<Value>> = names
        .iter()
        .map(|n| {
            let online: Option<Gh<'_>> = if flags.offline { None } else { Some(gh) };

            links_of(meta, Some(n), now, slug, online, true)
                .and_then(|v| v.into_iter().next())
                .map(|(_, l)| l)
                .or_else(|| crate::links::snapshot(meta, n))
        })
        .collect();
    let workspaces: Vec<Workspace<'_>> = names
        .iter()
        .zip(&all)
        .zip(&linked)
        .map(|((n, records), l)| Workspace {
            ws: n,
            all: records,
            links: l.as_ref(),
            idle: export::idle_of(
                records,
                l.as_ref(),
                now,
                settings.idle_days,
                held.iter().any(|c| &c.ws == n),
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
        since: flags.hours.map(|h| h.mul_add(-3_600_000.0, now)),
        generator: Some(generator),
        full_commands: flags.full_commands,
        usage: Some((&series, gap)),
        errors: Some(&errors),
    });
    let mut text = String::new();

    for l in &lines {
        text.push_str(&l.to_string());
        text.push('\n');
    }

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

    if let Err(e) = write_atomic(&path, &text) {
        return Served::failed(&format!("cannot write {}: {e}", path.display()));
    }

    // a full export by hand replaces the live file, so its status must say so too
    if flags.ws.is_none() && flags.hours.is_none() && flags.out.is_none() {
        record_status(meta, &path, flags.offline, now, lines.len(), clock());
    }
    Served {
        code: 0,
        out: String::new(),
        err: format!("wrote {} lines to {}\n", lines.len(), path.display()),
    }
}

/// [`serve_export`] against this machine: the real clock, `git` and `gh`.
#[must_use]
pub fn serve_export_cli(argv: &[String], meta: &Path) -> Served {
    let version = std::env::var("OVERBRIDGE_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "dev".to_owned());

    serve_export(
        argv,
        meta,
        &now_ms,
        &remote_slug,
        &run_gh,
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

    /// A meta folder holding one workspace's history.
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

    /// A clock that ticks 7 ms per read, from \`start\`.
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
            &ticking(start),
            &|_| Some("o/r".to_owned()),
            gh,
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
            match args.first().copied() {
                Some("pr") => Some(
                    r#"{"url":"https://github.com/o/r/pull/7","createdAt":"2025-01-02T00:00:00Z","mergedAt":"2025-01-05T00:00:00Z","state":"MERGED","isDraft":false,"author":{"login":"me"},"reviews":[{"state":"APPROVED","submittedAt":"2025-01-03T00:00:00Z","author":{"login":"you"}},{"state":"COMMENTED","submittedAt":"2025-01-02T12:00:00Z","author":{"login":"me"}}],"commits":[{"committedDate":"2025-01-01T12:00:00Z"},{"committedDate":"2025-01-02T06:00:00Z"}],"statusCheckRollup":[{"conclusion":"SUCCESS","completedAt":"2025-01-02T02:00:00Z"}]}"#.to_owned(),
                ),
                Some("api") => Some("2025-01-02T01:00:00Z\n".to_owned()),
                _ => None,
            }
        };
        let pr = || -> Value {
            let text = std::fs::read_to_string(meta.join("links").join("a.json")).unwrap();
            let links: Value = serde_json::from_str(&text).unwrap();
            links["repos"][0]["prs"][0].clone()
        };

        serve(&meta, "stats export --out=-", 5000.0, &gh);
        assert_eq!(calls.get(), 2, "one pr view and one events read");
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
            2,
            "a merged PR with its lifecycle is never read again"
        );

        serve(&meta, "stats export --offline --out=-", 7000.0, &no_gh);
    }
}
