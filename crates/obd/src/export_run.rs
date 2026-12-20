//! The shell of the live export.
//!
//! The real file reads, the bounded `overbridge stats export` child and the single-flight
//! tick that the daemon fires every `export::TICK`. Each export is an `ob stats export` child, the native command; this
//! only schedules it, as `src/server.ts` does.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::runtime::Handle;

use crate::export::{Exporter, Intervals, Mode, Run, Store, Watch};
use crate::export_status::{Status, export_path, read_status, status_file, write_status};
use crate::pass::{self, owns};
use crate::ticker::BusyGuard;

/// How long one export may run before it is killed; the TS server's worker limit.
pub(crate) const CHILD_LIMIT: Duration = Duration::from_secs(120);

/// The environment variable naming the `ob` binary that runs the export.
const OB_VAR: &str = "OVERBRIDGE_OB";

/// The `ob` binary: `OVERBRIDGE_OB`, else the one next to this daemon, else `ob` on `PATH`.
pub(crate) fn ob_program() -> OsString {
    std::env::var_os(OB_VAR)
        .filter(|value| !value.is_empty())
        .or_else(|| {
            let beside = std::env::current_exe().ok()?.parent()?.join("ob");

            beside.is_file().then(|| beside.into_os_string())
        })
        .unwrap_or_else(|| OsString::from("ob"))
}

/// Whether `perf.live-export` of the root config leaves the export on (it does unless it is `false`).
#[must_use]
pub(crate) fn enabled(root: &Path) -> bool {
    ob_config::load_root_layers(&root.join("config.yml"))
        .ok()
        .and_then(|line| line.to_json().get("perf")?.get("liveExport")?.as_bool())
        .unwrap_or(true)
}

/// The lines `stats export` reports on stderr (`wrote <n> lines to <path>`).
#[must_use]
pub(crate) fn lines_written(stderr: &str) -> Option<u64> {
    stderr.lines().find_map(|line| {
        let (count, rest) = line.strip_prefix("wrote ")?.split_once(' ')?;
        rest.starts_with("lines to ").then(|| count.parse().ok())?
    })
}

/// Run `program args` for at most `limit`: the lines it wrote, or why it did not.
///
/// # Errors
///
/// Returns `Err` when the child cannot start or finish, runs past `limit`, exits non-zero (its last stderr line) or does not report how many lines it wrote.
pub(crate) async fn run_command(
    program: &OsString,
    args: &[&str],
    limit: Duration,
) -> Result<u64, pass::Failure> {
    let child = tokio::process::Command::new(program)
        .args(args)
        .env("OVERBRIDGE_CALLER", "daemon")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| format!("could not start {}: {err}", program.to_string_lossy()))?;
    let out = tokio::time::timeout(limit, child.wait_with_output())
        .await
        .map_err(|_elapsed| format!("stats export timed out after {} s", limit.as_secs()))?
        .map_err(|err| format!("stats export could not finish: {err}"))?;
    let stderr = String::from_utf8_lossy(&out.stderr);

    if !out.status.success() {
        let why = stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .map_or_else(|| format!("exited with {}", out.status), str::to_owned);
        return Err(why.into());
    }
    lines_written(&stderr).ok_or_else(|| "stats export did not say how many lines it wrote".into())
}

/// The newest mtime (epoch ms, rounded up) of the entries of `dir`; 0 when it is missing or empty.
#[must_use]
pub(crate) fn newest_mtime(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|err| err.metadata().ok()?.modified().ok())
        .filter_map(|time| time.duration_since(UNIX_EPOCH).ok())
        .filter_map(|item| {
            let whole = u64::try_from(item.as_millis()).ok()?;
            Some(whole.saturating_add(u64::from(item.subsec_nanos() % 1_000_000 != 0)))
        })
        .max()
        .unwrap_or(0)
}

fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |item| {
            u64::try_from(item.as_millis()).unwrap_or(u64::MAX)
        })
}

struct SystemDeps {
    meta: PathBuf,
    program: OsString,
    rt: Handle,
}

impl Watch for SystemDeps {
    fn history_at(&mut self) -> u64 {
        newest_mtime(&self.meta.join("history"))
    }

    fn links_at(&mut self) -> u64 {
        newest_mtime(&self.meta.join("links"))
    }

    // the rate gate lives in the TS server and in the pr-list service, not here: an online export under a limit fails and waits its hour
    fn gh_paused(&mut self) -> bool {
        false
    }
}

impl Run for SystemDeps {
    fn run(&mut self, mode: Mode) -> Result<u64, pass::Failure> {
        let mut args = vec!["stats", "export"];
        args.extend_from_slice(mode.args());
        self.rt
            .block_on(run_command(&self.program, &args, CHILD_LIMIT))
    }

    fn now(&mut self) -> u64 {
        epoch_ms()
    }

    fn log(&mut self, line: &str) {
        tracing::warn!("{line}");
    }
}

impl Store for SystemDeps {
    fn read_status(&mut self) -> Option<Status> {
        read_status(&status_file(&self.meta))
    }

    fn write_status(&mut self, status: &Status) -> std::io::Result<()> {
        write_status(&status_file(&self.meta), status)
    }

    fn path(&self) -> String {
        export_path(&self.meta).to_string_lossy().into_owned()
    }
}

/// The live export of one daemon: single-flight, so a tick while one runs is skipped, never stacked.
#[derive(Debug)]
pub(crate) struct Live {
    meta: PathBuf,
    pid: u32,
    program: OsString,
    exporter: Mutex<Exporter>,
    busy: Arc<AtomicBool>,
}

impl Live {
    #[must_use]
    pub(crate) fn new(meta: PathBuf, pid: u32) -> Arc<Self> {
        Self::with_program(meta, pid, ob_program())
    }

    /// As `new`, running `program` as `ob`.
    #[must_use]
    pub(crate) fn with_program(meta: PathBuf, pid: u32, program: OsString) -> Arc<Self> {
        Arc::new(Self {
            meta,
            pid,
            program,
            exporter: Mutex::new(Exporter::new(Intervals::default())),
            busy: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Ask whether an export is due and run it on a blocking thread, unless the last one is still running or the pass marker
    /// no longer hands the export to this daemon: the TS server runs its own once the marker is stale, and two exporters
    /// would write the same files.
    pub(crate) fn tick(self: &Arc<Self>) -> Option<tokio::task::JoinHandle<()>> {
        if !owns(&self.meta, self.pid, epoch_ms(), pass::Name::Export) {
            tracing::debug!("export tick skipped: the pass marker does not hold the export");
            return None;
        }
        if self.busy.swap(true, Ordering::AcqRel) {
            tracing::debug!("export tick skipped: the last one is still running");
            return None;
        }
        let guard = BusyGuard(Arc::clone(&self.busy));
        let this = Arc::clone(self);
        let rt = Handle::current();
        Some(tokio::task::spawn_blocking(move || {
            let _busy = guard;
            let mut deps = SystemDeps {
                meta: this.meta.clone(),
                program: this.program.clone(),
                rt,
            };
            let mut exporter = this.exporter.lock().unwrap_or_else(PoisonError::into_inner);
            let ticked = exporter.tick(&mut deps);
            let item = exporter.counters();
            let (runs, ms, error) = (item.runs, item.last_ms, item.last_error.clone());
            drop(exporter);
            if ticked {
                tracing::debug!(runs, ms, error = ?error, "stats export");
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pass::{MARKER_MAX_AGE_MS, Marker, write_marker};
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case::the_cli_line("wrote 412 lines to /m/export/overbridge-stats.jsonl\n", Some(412))]
    #[case::after_other_output("warning: x\nwrote 3 lines to /p\n", Some(3))]
    #[case::empty_export("wrote 0 lines to /p", Some(0))]
    #[case::no_line("done\n", None)]
    #[case::not_a_count("wrote many lines to /p", None)]
    #[case::another_sentence("wrote 5 files to /p", None)]
    fn reads_the_line_count_off_stderr(#[case] stderr: &str, #[case] want: Option<u64>) {
        assert_eq!(lines_written(stderr), want);
    }

    /// Paused time makes the limit elapse the moment the runtime idles, which is what the timeout case wants and the others must not have.
    fn sh(script: &str, limit: Duration, paused: bool) -> Result<u64, pass::Failure> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(paused)
            .build()
            .map_err(|err| err.to_string())?;
        rt.block_on(run_command(&OsString::from("sh"), &["-c", script], limit))
    }

    #[rstest]
    #[case::a_clean_export("echo 'wrote 9 lines to /x' >&2", Ok(9))]
    #[case::the_last_stderr_line_is_the_reason("echo 'first' >&2; echo 'boom: no gh' >&2; exit 3", Err("boom: no gh".into()))]
    #[case::silent_failure("exit 4", Err("exited with exit status: 4".into()))]
    #[case::success_without_a_count("echo hello >&2", Err("stats export did not say how many lines it wrote".into()))]
    fn a_child_is_judged_by_its_exit_and_stderr(
        #[case] script: &str,
        #[case] want: Result<u64, pass::Failure>,
    ) {
        assert_eq!(sh(script, CHILD_LIMIT, false), want);
    }

    #[test]
    fn a_child_over_the_limit_is_killed_and_reported() {
        assert_eq!(
            sh("sleep 600", CHILD_LIMIT, true),
            Err("stats export timed out after 120 s".into())
        );
    }

    #[test]
    fn a_missing_program_says_so() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let err = rt
            .block_on(run_command(
                &OsString::from("/nonexistent/overbridge"),
                &["stats", "export"],
                CHILD_LIMIT,
            ))
            .unwrap_err();

        assert!(
            err.to_string()
                .starts_with("could not start /nonexistent/overbridge: "),
            "{err}"
        );
    }

    #[test]
    fn the_newest_mtime_rounds_up_to_a_whole_ms() {
        let dir = tempfile::tempdir().unwrap();
        let at = |secs, nanos| UNIX_EPOCH + Duration::new(secs, nanos);
        let set = |name: &str, time: SystemTime| {
            fs::File::create(dir.path().join(name))
                .unwrap()
                .set_modified(time)
                .unwrap();
        };

        assert_eq!(newest_mtime(&dir.path().join("missing")), 0);
        assert_eq!(newest_mtime(dir.path()), 0);

        set("old", at(50, 0));
        set("new", at(100, 500_000));
        assert_eq!(newest_mtime(dir.path()), 100_001);

        set("whole", at(200, 3_000_000));
        assert_eq!(newest_mtime(dir.path()), 200_003);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_tick_runs_the_cli_once_and_writes_the_status() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join(".overbridge");
        let cli = dir.path().join("fake-overbridge");
        let argv_log = dir.path().join("argv");
        fs::write(
            &cli,
            format!(
                "#!/bin/sh\necho \"$@\" >> {}\necho 'wrote 4 lines to /x' >&2\n",
                argv_log.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).unwrap();
        fs::create_dir_all(&meta).unwrap();
        let live = Live::with_program(meta.clone(), 7, cli.into_os_string());
        assert!(live.tick().is_none(), "no marker, no export");
        let marker = |at: u64| Marker {
            pid: 7,
            passes: vec![pass::Name::Export],
            at,
        };
        let now = epoch_ms();

        write_marker(&meta, &marker(now - MARKER_MAX_AGE_MS - 1)).unwrap();
        assert!(
            live.tick().is_none(),
            "a stale marker is the TS server's again"
        );

        write_marker(&meta, &marker(now)).unwrap();
        live.tick().unwrap().await.unwrap();
        let first = read_status(&status_file(&meta)).unwrap();

        assert_eq!((first.lines, first.mode), (4, Mode::Online));
        assert_eq!(first.path, export_path(&meta).to_string_lossy());
        assert_eq!(first.online_at, first.exported_at);
        assert_eq!(fs::read_to_string(&argv_log).unwrap(), "stats export\n");

        live.tick().unwrap().await.unwrap();
        assert_eq!(
            read_status(&status_file(&meta)).unwrap(),
            first,
            "a second tick inside the minute runs nothing"
        );
        assert_eq!(fs::read_to_string(&argv_log).unwrap(), "stats export\n");
    }

    #[test]
    fn the_export_is_on_unless_the_root_config_turns_it_off() {
        let root = tempfile::tempdir().unwrap();
        assert!(enabled(root.path()), "no config");

        fs::write(
            root.path().join("config.yml"),
            "perf:\n  live-export: false\n",
        )
        .unwrap();
        assert!(!enabled(root.path()));

        fs::write(root.path().join("config.yml"), "perf:\n  idle-days: 3\n").unwrap();
        assert!(enabled(root.path()));
    }
}
