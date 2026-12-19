//! `overbridge up [--fresh]` starts (or attaches to) the tmux session; `overbridge up <name>` adds one workspace's tab from
//! inside it (`up` in `src/commands.ts` and `runUp` in `src/main.ts`, both removed with this port).
//!
//! A bare `up` opens the GUI instead when `[gui] default` says so and it can run. Otherwise it scaffolds every workspace that
//! gets a tab, writes the layout script and the server config, stops the processes of gone workspaces, and runs the tmux
//! command that attaches to the session (creating it from the script, or rebuilding it with `--fresh`).

use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use ob_mux::conf::conf;
use ob_proc::model::{PROC_ENV_NAMES, ProcInfo};
use ob_proc::{ProcCache, Procs};

use crate::Ctx;
use crate::add::scaffold;
use crate::args::parse;
use crate::failure::Failure;
use crate::host::session_name;
use crate::keys::PRESS_KEYS;
use crate::layout::{own_command, plan, repos_table, tabbed};
use crate::opening::log;
use crate::tab;

const USAGE: &str = "usage: overbridge up [--fresh] | overbridge up <name>";

/// Whether a bare `up` opens the GUI when `[gui] default` is not set. Stays false until `just gui-parity` passes (docs/gui/cutover.md),
/// which `test/gui-parity.test.ts` checks against this line.
const BUILTIN_GUI_DEFAULT: bool = false;

const GUI_DISABLED: &str =
    "the GUI is off: set [gui] enabled = true in repos.toml (tmux stays the default)";
const GUI_MISSING: &str = "ob-gui is not installed: put it on PATH or set OVERBRIDGE_GUI_BIN";

/// What a bare `up` does about the GUI.
#[derive(Debug, PartialEq, Eq)]
enum Choice {
    /// Start tmux.
    Tmux,
    /// Open the window this program runs.
    Gui(String),
    /// Start tmux and say why the window did not open.
    Fallback(&'static str),
}

/// Whether the window can run.
#[derive(Debug, PartialEq, Eq)]
enum Launch {
    /// `[gui] enabled` is off.
    Disabled,
    /// `ob-gui` is not installed.
    Missing,
    /// Run this program.
    Run(String),
}

/// What `overbridge gui` would do: nothing while `[gui] enabled` is off, else run `OVERBRIDGE_GUI_BIN` or `ob-gui` from `PATH`.
fn launch(enabled: bool, bin: Option<String>) -> Launch {
    if !enabled {
        return Launch::Disabled;
    }

    bin.map_or(Launch::Missing, Launch::Run)
}

/// The GUI only when it is the default and can run; else tmux, with a reason when the GUI was wanted.
fn choose(default_on: bool, launch: Launch) -> Choice {
    if !default_on {
        return Choice::Tmux;
    }

    match launch {
        Launch::Disabled => Choice::Fallback(GUI_DISABLED),
        Launch::Missing => Choice::Fallback(GUI_MISSING),
        Launch::Run(program) => Choice::Gui(program),
    }
}

/// `[gui] <key>` in repos.toml as a boolean; `unset` when it is not there.
fn gui_flag(table: &toml::Table, key: &str, unset: bool) -> Result<bool, Failure> {
    match table
        .get("gui")
        .and_then(toml::Value::as_table)
        .and_then(|gui| gui.get(key))
    {
        None => Ok(unset),
        Some(toml::Value::Boolean(flag)) => Ok(*flag),
        Some(_other) => Err(Failure::say(format!(
            "repos.toml: gui.{key} must be true or false"
        ))),
    }
}

/// `[gui] theme`: a JSON file of token colours; none when unset.
fn gui_theme(table: &toml::Table) -> Result<Option<String>, Failure> {
    match table
        .get("gui")
        .and_then(toml::Value::as_table)
        .and_then(|gui| gui.get("theme"))
    {
        None => Ok(None),
        Some(toml::Value::String(path)) if !path.is_empty() => Ok(Some(path.clone())),
        Some(_other) => Err(Failure::say(
            "repos.toml: gui.theme must be the path of a JSON file",
        )),
    }
}

/// The first executable called `name` on `path`.
fn which(path: &str, name: &str) -> Option<String> {
    path.split(':')
        .filter(|folder| !folder.is_empty())
        .map(|folder| Path::new(folder).join(name))
        .find(|candidate| {
            candidate
                .metadata()
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
        .map(|found| found.to_string_lossy().into_owned())
}

/// Open the GUI window when `[gui] default` asks for it: its exit code, or none to start tmux.
fn gui(ctx: &mut Ctx<'_>) -> Result<Option<i32>, Failure> {
    let table = repos_table(ctx)?;
    let enabled = gui_flag(&table, "enabled", false)?;
    let bin = (ctx.var)("OVERBRIDGE_GUI_BIN")
        .filter(|path| !path.is_empty())
        .or_else(|| (ctx.var)("PATH").and_then(|path| which(&path, "ob-gui")));

    match choose(
        gui_flag(&table, "default", BUILTIN_GUI_DEFAULT)?,
        launch(enabled, bin),
    ) {
        Choice::Tmux => Ok(None),
        Choice::Fallback(why) => {
            drop(writeln!(ctx.err, "{why}; starting tmux instead"));
            Ok(None)
        }
        Choice::Gui(program) => {
            let mut window = Command::new(program);

            if let Some(theme) = gui_theme(&table)? {
                window.env("OB_GUI_THEME", theme);
            }
            // a window stays open as long as the user keeps it, so it has no time limit
            match window.status() {
                Ok(status) => Ok(Some(status.code().unwrap_or(1))),
                Err(fault) => Err(Failure::say(format!(
                    "could not run {}: {fault}",
                    window.get_program().to_string_lossy()
                ))),
            }
        }
    }
}

/// A root-relative folder or file as `tmux-conf` is written: absolute, `~/` or relative to the root, with `.` and `..` folded.
fn expand_root_dir(configured: &str, root: &Path, home: Option<&str>) -> String {
    let folded = |path: PathBuf| {
        let mut out = PathBuf::new();

        for part in path.components() {
            match part {
                Component::CurDir => {}
                Component::ParentDir => {
                    out.pop();
                }
                Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                    out.push(part);
                }
            }
        }

        out.to_string_lossy().into_owned()
    };

    if configured == "~" || configured.starts_with("~/") {
        return home.map_or_else(
            || configured.to_owned(),
            |base| {
                folded(
                    Path::new(base)
                        .join(configured.trim_start_matches('~').trim_start_matches('/')),
                )
            },
        );
    }

    folded(root.join(configured))
}

/// The processes of gone workspaces, stopped before the session starts or is attached, so they do not keep running unseen.
fn reap(ctx: &mut Ctx<'_>) {
    // a root config that does not load was reported before this; reap then stays quiet
    if !obd::reap_run::enabled(&ctx.env.root).unwrap_or(false) {
        return;
    }
    // a handle's block_on drives no timer on a current-thread runtime, so the stop's grace wait needs a worker thread
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
    else {
        return;
    };
    let mut cache = ProcCache::new(&PROC_ENV_NAMES, true);
    let listed: Option<Vec<ProcInfo>> =
        runtime.block_on(Procs::system().list_default_cached(&mut cache));
    let Some(procs) = listed else {
        return;
    };
    let meta = ctx.env.meta();
    let report = obd::reap_run::run_reported(&ctx.env.root, &meta, runtime.handle(), &procs, false);

    if !(report.orphans.is_empty() && report.husks.is_empty() && report.failed.is_empty()) {
        let reaped = obd::reap_run::reaped_dir(&meta);

        drop(writeln!(
            ctx.out,
            "{}",
            obd::reap_run::format_report(&report, false, &reaped.to_string_lossy())
        ));
    }
}

/// One line per launch in `launch.log`, so a session that vanished and came back shows when it was relaunched and by what.
/// A failed write never stops the launch.
fn record_launch(ctx: &Ctx<'_>, session: &str, action: &str) {
    let line = format!(
        "{} tmux {session} {action} pid={} ppid={}\n",
        // the clock at the write, not at start: a reap before it can take seconds
        ob_gh::iso_text(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
                .unwrap_or(ctx.now_ms)
        ),
        std::process::id(),
        std::os::unix::process::parent_id()
    );

    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(ctx.env.meta().join("launch.log"))
    {
        match file.write_all(line.as_bytes()) {
            Ok(()) | Err(_) => {}
        }
    }
}

fn write_file(path: &Path, text: &str) -> Result<(), Failure> {
    std::fs::write(path, text)
        .map_err(|fault| Failure::say(format!("could not write {}: {fault}", path.display())))
}

/// Start the session, or attach to the one that runs: the exit code of the tmux that took the terminal.
fn start(ctx: &mut Ctx<'_>, fresh: bool) -> Result<i32, Failure> {
    if ctx.mux.in_session() {
        return Err(Failure::say(
            "already inside tmux; detach first, or open one workspace's tab with `overbridge up <name>`",
        ));
    }
    let tabs = tabbed(ctx)?;

    for (name, _agent, _start) in &tabs {
        scaffold(ctx, name)?;
    }
    // a root config that does not load stops here with its own error
    let layers = ob_cli::load_root_layers(&ctx.env.root.join("config.yml"))
        .map_err(|fault| Failure::say(fault.to_string()))?;
    let home = (ctx.var)("HOME");
    let include = layers
        .to_json()
        .get("tmuxConf")
        .and_then(serde_json::Value::as_str)
        .map(|configured| expand_root_dir(configured, &ctx.env.root, home.as_deref()));
    let planned = plan(ctx, &tabs)?;
    let server_conf = conf(
        &own_command(ctx),
        planned.leader.as_ref(),
        PRESS_KEYS,
        include.as_deref(),
    );
    let meta = ctx.env.meta();
    let layout_file = meta.join("layout.tmux");

    write_file(&layout_file, &planned.script)?;
    write_file(&meta.join("tmux.conf"), &server_conf)?;
    reap(ctx);

    let session = session_name(ctx.var);
    let mut exists = ctx.mux.session_exists(&session);

    if exists && fresh {
        ctx.mux.kill_session(&session);
        exists = false;
    }
    if exists {
        log(
            ctx,
            &format!("attaching to {session} (use `overbridge up --fresh` to rebuild the layout)"),
        );
    }
    let action = match (exists, fresh) {
        (true, _) => "attach",
        (false, true) => "fresh",
        (false, false) => "create",
    };

    record_launch(ctx, &session, action);

    let command = if exists {
        ctx.mux.attach_command(&session)
    } else {
        ctx.mux
            .create_command(&session, &layout_file.to_string_lossy())
    };

    Ok(ctx.tabs.attach(&command))
}

/// `overbridge up`: the exit code. TypeScript has no `up` to fall back to, so what this port cannot read is a message.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<i32, Failure> {
    up(ctx, words).map_err(|failure| match failure {
        Failure::Fallback => Failure::say(
            "up: an argument, repos.toml or a state.json record of a shape this command does not read",
        ),
        said @ (Failure::Message(_) | Failure::Reported) => said,
    })
}

fn up(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<i32, Failure> {
    let parsed = parse(words, &[], &["fresh"])?;
    let fresh = parsed.flag("fresh");

    match parsed.positionals.as_slice() {
        [] => {
            // a window is not tmux, so it needs no session; inside one `up` cannot attach and says so
            if !fresh
                && !ctx.mux.in_session()
                && let Some(code) = gui(ctx)?
            {
                return Ok(code);
            }

            start(ctx, fresh)
        }
        [name] if !fresh => {
            // inside the session `up` cannot attach, so a name opens (or shows) that workspace's tab
            if !ctx.mux.in_session() {
                return Err(Failure::say(
                    "overbridge up <name> adds a tab to the running session, so run it inside tmux; `overbridge up` starts one",
                ));
            }
            tab::run(ctx, &[name.as_str()])?;

            Ok(0)
        }
        _ => Err(Failure::say(USAGE)),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{Choice, GUI_DISABLED, GUI_MISSING, choose, expand_root_dir, launch, which};

    #[rstest]
    #[case::tmux_by_default(false, true, Some("/bin/ob-gui"), Choice::Tmux)]
    #[case::tmux_when_off_and_unwanted(false, false, None, Choice::Tmux)]
    #[case::window(true, true, Some("/bin/ob-gui"), Choice::Gui("/bin/ob-gui".to_owned()))]
    #[case::disabled(true, false, Some("/bin/ob-gui"), Choice::Fallback(GUI_DISABLED))]
    #[case::missing(true, true, None, Choice::Fallback(GUI_MISSING))]
    fn the_window_opens_only_when_it_is_wanted_and_can_run(
        #[case] default_on: bool,
        #[case] enabled: bool,
        #[case] bin: Option<&str>,
        #[case] want: Choice,
    ) {
        assert_eq!(
            choose(default_on, launch(enabled, bin.map(str::to_owned))),
            want
        );
    }

    #[rstest]
    #[case::absolute("/etc/extra.conf", "/etc/extra.conf")]
    #[case::relative("extra.conf", "/ws/extra.conf")]
    #[case::dotted("./a/../b.conf", "/ws/b.conf")]
    #[case::home("~/tmux.extra", "/home/me/tmux.extra")]
    #[case::bare_home("~", "/home/me")]
    fn the_include_is_resolved_like_mods_dir(#[case] configured: &str, #[case] want: &str) {
        assert_eq!(
            expand_root_dir(configured, Path::new("/ws"), Some("/home/me")),
            want
        );
    }

    #[test]
    fn a_program_is_found_on_the_path_only_when_it_can_run() {
        let dir = tempfile::tempdir().expect("tempdir");
        let plain = dir.path().join("plain");
        let tool = dir.path().join("ob-gui");

        std::fs::write(&plain, "x").expect("write");
        std::fs::write(&tool, "x").expect("write");
        std::fs::set_permissions(&tool, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .expect("chmod");
        let path = format!("/nonexistent:{}", dir.path().display());

        assert_eq!(
            which(&path, "ob-gui"),
            Some(tool.to_string_lossy().into_owned())
        );
        assert_eq!(which(&path, "plain"), None);
    }
}
