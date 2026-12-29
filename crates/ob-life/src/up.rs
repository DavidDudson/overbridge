//! `overbridge up` opens the window, or starts or attaches to the tmux session; `overbridge up <name>` adds one
//! workspace's tab from inside it.
//!
//! From the next major release a bare `up` starts the agents on the server and opens the GUI, and never tmux. Before it,
//! a bare `up` opens the GUI when `[gui] default` says so and it can run. Else it scaffolds every workspace that
//! gets a tab, writes the layout script and server config, stops processes of gone workspaces and attaches
//! (creating the session from the script, or rebuilding it with `--fresh`).

use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

use ob_fs::{Pace as _, SystemPace};

use ob_mux::conf::conf;
use ob_proc::model::{PROC_ENV_NAMES, ProcInfo};
use ob_proc::{ProcCache, Procs};
use ob_ws::LaunchRole;

use crate::add::scaffold;
use crate::args::parse;
use crate::failure::Failure;
use crate::gui::{GUI_DISABLED, GUI_MISSING, Launch, gui_flag, open_window, resolve, which};
use crate::host::session_name;
use crate::keys::PRESS_KEYS;
use crate::layout::{own_command, plan, repos_table, tabbed};
use crate::opening::log;
use crate::{Ctx, SocketApi, session_agent, tab};

const USAGE: &str = "usage: overbridge up [--fresh] | overbridge up <name>";

/// Whether a bare `up` opens the GUI when `[gui] default` is not set. Stays false until the GUI matches tmux.
pub(crate) const BUILTIN_GUI_DEFAULT: bool = false;

/// What a bare `up` does about the GUI.
#[derive(Debug, PartialEq, Eq)]
enum Choice {
    /// Start tmux.
    Tmux,
    /// Open the window this program runs.
    Gui(String),
    /// Start tmux and say why the window did not open.
    Fallback(&'static str),
    /// There is no tmux to fall back to: say why the window did not open.
    Refuse(&'static str),
}

/// What a bare `up` can be shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interface {
    /// From the next major release.
    GuiOnly,
    /// Before it: tmux, or the GUI when `[gui] default` asks for it.
    Tmux { gui_default: bool },
}

/// The GUI when it is the only interface or the default, and it can run; else tmux while there is one, with a reason
/// when the GUI was wanted.
fn choose(interface: Interface, launch: Launch) -> Choice {
    let cannot: fn(&'static str) -> Choice = match interface {
        Interface::Tmux { gui_default: false } => return Choice::Tmux,
        Interface::Tmux { gui_default: true } => Choice::Fallback,
        Interface::GuiOnly => Choice::Refuse,
    };

    match launch {
        Launch::Disabled => cannot(GUI_DISABLED),
        Launch::Missing => cannot(GUI_MISSING),
        Launch::Run(program) => Choice::Gui(program),
    }
}

/// Open the GUI window when it is the only interface or the default: its exit code, or none to start tmux.
fn gui(ctx: &mut Ctx<'_>) -> Result<Option<i32>, Failure> {
    let table = repos_table(ctx)?;
    let launched = resolve(ctx, &table)?;

    let next_major = ob_proc::next_major();
    let gui_default = gui_flag(&table, "default", BUILTIN_GUI_DEFAULT)?;
    let interface = if next_major {
        Interface::GuiOnly
    } else {
        Interface::Tmux { gui_default }
    };

    match choose(interface, launched) {
        Choice::Tmux => Ok(None),
        Choice::Refuse(why) => Err(Failure::say(why)),
        Choice::Fallback(why) => {
            drop(writeln!(ctx.err, "{why}. Starting tmux instead"));
            Ok(None)
        }
        Choice::Gui(program) => {
            // a usable server comes first, so the agents start on the one that stays
            let ready = (ctx.before_window)();

            if next_major && let Some(api) = headless(ctx) {
                ready.map_err(Failure::say)?;
                // an agent that did not start is logged, and the window still opens to show it
                start_sessions(ctx, api)?;
            } else if let Err(why) = ready {
                drop(writeln!(ctx.err, "{why}"));
            }

            open_window(ctx, &table, &program, &[]).map(Some)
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

/// Log each launch to `launch.log`, to show when and by what a session was relaunched. A failed write never stops it.
fn record_launch(ctx: &Ctx<'_>, session: &str, action: &str) {
    let line = format!(
        "{} tmux {session} {action} pid={} ppid={}\n",
        // the clock at the write, not at start: a reap before it can take seconds
        ob_time::iso_text(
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

/// The server, when it holds the agents: from the next major release, or with no tmux installed.
pub(crate) fn headless<'ctx>(ctx: &Ctx<'ctx>) -> Option<&'ctx SocketApi> {
    let path = (ctx.var)("PATH").unwrap_or_default();

    ctx.obd
        .filter(|_| ob_proc::next_major() || which(&path, "tmux").is_none())
}

/// The agents of the orchestration tabs that run on the server. `@explore` runs a terminal pane, so not from the next
/// major release.
const fn orchestration_agents(next_major: bool) -> &'static [&'static str] {
    if next_major {
        &["@root"]
    } else {
        &["@root", "@explore"]
    }
}

/// `up` without tmux: each workspace that would get a tab gets its agent on the server, resuming its conversation.
fn start_sessions(ctx: &mut Ctx<'_>, api: &SocketApi) -> Result<i32, Failure> {
    let tabs = tabbed(ctx)?;
    let pause = |delay| SystemPace.pause(delay);
    let mut code = 0;

    for (name, _start) in &tabs {
        scaffold(ctx, name)?;
    }
    // the orchestration tabs that run an agent; obd keeps them up once started
    let next_major = ob_proc::next_major();
    let agents = orchestration_agents(next_major)
        .iter()
        .copied()
        .chain(tabs.iter().map(|(name, _start)| name.as_str()));

    for name in agents {
        let plain = (None, true, LaunchRole::Implementer);
        if let Err(why) = session_agent::ensure(api, &pause, name, plain) {
            log(ctx, &format!("could not start the agent of {name}: {why}"));
            code = 1;
        }
    }
    if !next_major {
        drop(writeln!(
            ctx.out,
            "tmux is not installed, so the agents run on the server. Watch them with `overbridge gui`"
        ));
    }

    Ok(code)
}

/// Start the session, or attach to the one that runs: the exit code of the tmux that took the terminal.
fn start(ctx: &mut Ctx<'_>, fresh: bool) -> Result<i32, Failure> {
    if ctx.mux.in_session() {
        return Err(Failure::say(
            "already inside tmux. Detach first, or open one workspace's tab with `overbridge up <name>`",
        ));
    }
    let tabs = tabbed(ctx)?;

    for (name, _start) in &tabs {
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

/// `overbridge up`: the exit code. There is no fallback, so input this command cannot read is a message.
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

    if fresh && ob_proc::next_major() {
        return Err(Failure::say(
            "`up --fresh` rebuilds a tmux session, which the window replaces. Run `overbridge up`",
        ));
    }

    match parsed.positionals.as_slice() {
        [] => {
            // a window is not tmux, so it needs no session; inside one `up` cannot attach and says so
            if !fresh
                && !ctx.mux.in_session()
                && let Some(code) = gui(ctx)?
            {
                return Ok(code);
            }

            match headless(ctx) {
                Some(api) => start_sessions(ctx, api),
                None => start(ctx, fresh),
            }
        }
        [name] if !fresh => {
            // inside the session `up` cannot attach, so a name opens (or shows) that workspace's tab
            if !ctx.mux.in_session() && headless(ctx).is_none() {
                return Err(Failure::say(
                    "overbridge up <name> adds a tab to the running session, so run it inside tmux. `overbridge up` starts one",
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

    use super::{
        Choice, GUI_DISABLED, GUI_MISSING, Interface, choose, expand_root_dir, orchestration_agents,
    };
    use crate::gui::launch;
    use crate::gui::which;

    const TMUX: Interface = Interface::Tmux { gui_default: false };
    const GUI_DEFAULT: Interface = Interface::Tmux { gui_default: true };

    #[rstest]
    #[case::tmux_by_default(TMUX, true, Some("/bin/ob-gui"), Choice::Tmux)]
    #[case::tmux_when_off_and_unwanted(TMUX, false, None, Choice::Tmux)]
    #[case::window(GUI_DEFAULT, true, Some("/bin/ob-gui"), Choice::Gui("/bin/ob-gui".to_owned()))]
    #[case::disabled(
        GUI_DEFAULT,
        false,
        Some("/bin/ob-gui"),
        Choice::Fallback(GUI_DISABLED)
    )]
    #[case::missing(GUI_DEFAULT, true, None, Choice::Fallback(GUI_MISSING))]
    #[case::next_major_opens_the_window(Interface::GuiOnly, true, Some("/bin/ob-gui"), Choice::Gui("/bin/ob-gui".to_owned()))]
    #[case::next_major_has_no_fallback(Interface::GuiOnly, true, None, Choice::Refuse(GUI_MISSING))]
    fn the_window_opens_only_when_it_is_wanted_and_can_run(
        #[case] interface: Interface,
        #[case] enabled: bool,
        #[case] bin: Option<&str>,
        #[case] want: Choice,
    ) {
        assert_eq!(
            choose(interface, launch(enabled, bin.map(str::to_owned))),
            want
        );
    }

    #[test]
    fn the_explore_pane_runs_no_agent_from_the_next_major() {
        assert_eq!(
            [orchestration_agents(false), orchestration_agents(true)],
            [&["@root", "@explore"][..], &["@root"][..]]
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
