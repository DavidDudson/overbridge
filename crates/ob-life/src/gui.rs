//! `overbridge gui [args]`: opens the native window (`gui-cmd.ts` and `runGui`, both removed with this port). The launch rules
//! (`[gui] enabled`, `OVERBRIDGE_GUI_BIN`, `ob-gui` on `PATH`) are shared with a bare `up`, which opens the same window.

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;

use toml::Table;

use crate::Ctx;
use crate::failure::Failure;
use crate::layout::repos_table;

pub(crate) const GUI_DISABLED: &str =
    "the GUI is off. Set [gui] enabled = true in repos.toml (tmux stays the default)";
pub(crate) const GUI_MISSING: &str = "ob-gui is not installed. Build it with `nix build .#gui` or `cargo build --release -p ob-gui`. Then put it on PATH or set OVERBRIDGE_GUI_BIN";

/// Whether the window can run.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Launch {
    /// `[gui] enabled` is off.
    Disabled,
    /// `ob-gui` is not installed.
    Missing,
    /// Run this program.
    Run(String),
}

/// What `overbridge gui` would do: nothing while `[gui] enabled` is off, else run `OVERBRIDGE_GUI_BIN` or `ob-gui` from `PATH`.
pub(crate) fn launch(enabled: bool, bin: Option<String>) -> Launch {
    if !enabled {
        return Launch::Disabled;
    }

    bin.map_or(Launch::Missing, Launch::Run)
}

/// `[gui] <key>` in repos.toml as a boolean; `unset` when it is not there.
pub(crate) fn gui_flag(table: &Table, key: &str, unset: bool) -> Result<bool, Failure> {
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

/// `[gui] theme`: a built-in theme name or a JSON file of token colours; none when unset.
pub(crate) fn gui_theme(table: &Table) -> Result<Option<String>, Failure> {
    match table
        .get("gui")
        .and_then(toml::Value::as_table)
        .and_then(|gui| gui.get("theme"))
    {
        None => Ok(None),
        Some(toml::Value::String(path)) if !path.is_empty() => Ok(Some(path.clone())),
        Some(_other) => Err(Failure::say(
            "repos.toml: gui.theme must be a built-in theme name or the path of a JSON file",
        )),
    }
}

/// `[keys] leader` as the window reads it from `OB_GUI_LEADER`: `ctrl-space` by default, `alt-x`, or `off`.
pub(crate) fn leader_text(table: &Table) -> String {
    crate::layout::leader_of(table).map_or_else(
        || "off".to_owned(),
        |leader| {
            let modifier = if leader.ctrl { "ctrl" } else { "alt" };

            format!("{modifier}-{}", leader.key)
        },
    )
}

/// The first executable called `name` on `path`.
pub(crate) fn which(path: &str, name: &str) -> Option<String> {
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

/// The program that opens the window: `OVERBRIDGE_GUI_BIN`, else `ob-gui` on `PATH`, as `[gui] enabled` allows.
pub(crate) fn resolve(ctx: &Ctx<'_>, table: &Table) -> Result<Launch, Failure> {
    let enabled = gui_flag(table, "enabled", false)?;
    let bin = (ctx.var)("OVERBRIDGE_GUI_BIN")
        .filter(|path| !path.is_empty())
        .or_else(|| beside_self((ctx.var)("OVERBRIDGE_SELF").as_deref(), "ob-gui"))
        .or_else(|| (ctx.var)("PATH").and_then(|path| which(&path, "ob-gui")));

    Ok(launch(enabled, bin))
}

/// `name` in the folder of the running `ob`, when `OVERBRIDGE_SELF` names that binary by an absolute path.
pub(crate) fn beside_self(own: Option<&str>, name: &str) -> Option<String> {
    let program = Path::new(own?.split(' ').next()?);

    if !program.is_absolute() {
        return None;
    }
    let candidate = program.parent()?.join(name);

    candidate
        .exists()
        .then(|| candidate.to_string_lossy().into_owned())
}

/// Run the window and wait for it: the top pane reads the server's views through the socket and root it is given, and
/// `[gui] theme` names its colours. A window stays open as long as the user keeps it, so it has no time limit.
pub(crate) fn open_window(
    ctx: &Ctx<'_>,
    table: &Table,
    program: &str,
    args: &[&str],
) -> Result<i32, Failure> {
    let runtime = (ctx.var)("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map_or_else(std::env::temp_dir, std::path::PathBuf::from);
    let socket = obd::files::socket_path(
        &ctx.env.root,
        "server",
        rustix::process::getuid().as_raw(),
        &runtime,
    );
    let mut window = Command::new(program);

    window
        .args(args)
        .env("OB_GUI_SOCKET", socket)
        .env("OB_GUI_ROOT", &ctx.env.root);

    window.env("OB_GUI_LEADER", leader_text(table));

    if let Some(theme) = gui_theme(table)? {
        window.env("OB_GUI_THEME", theme);
    }

    window
        .status()
        .map(|status| status.code().unwrap_or(1))
        .map_err(|fault| Failure::say(format!("could not run {program}: {fault}")))
}

/// `overbridge gui [args]`: the window's exit code. A window that cannot open says why on stderr as TypeScript did, with no prefix.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<i32, Failure> {
    let table = repos_table(ctx)?;

    match resolve(ctx, &table)? {
        Launch::Disabled => Ok(say(ctx, GUI_DISABLED)),
        Launch::Missing => Ok(say(ctx, GUI_MISSING)),
        Launch::Run(program) => open_window(ctx, &table, &program, words),
    }
}

fn say(ctx: &mut Ctx<'_>, text: &str) -> i32 {
    drop(writeln!(ctx.err, "{text}"));

    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ob_gui_beside_an_absolute_ob_is_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        let tool = dir.path().join("ob-gui");
        let own = format!("{} serve", dir.path().join("ob").display());

        assert_eq!(beside_self(Some(&own), "ob-gui"), None);
        std::fs::write(&tool, "").expect("write");
        assert_eq!(
            beside_self(Some(&own), "ob-gui"),
            Some(tool.to_string_lossy().into_owned())
        );
        assert_eq!(beside_self(Some("ob"), "ob-gui"), None);
        assert_eq!(beside_self(None, "ob-gui"), None);
    }

    #[test]
    fn the_window_is_told_the_leader_chord() {
        let cases = [
            ("", "ctrl-space"),
            ("[keys]\nleader = \"alt-x\"", "alt-x"),
            ("[keys]\nleader = \"off\"", "off"),
            ("[keys]\nleader = \"ctrl-c\"", "ctrl-space"),
        ];
        for (text, want) in cases {
            let table: Table = text.parse().expect("toml");

            assert_eq!(leader_text(&table), want, "{text}");
        }
    }

    #[test]
    fn a_disabled_gui_never_runs() {
        assert_eq!(
            launch(false, Some("/bin/ob-gui".to_owned())),
            Launch::Disabled
        );
        assert_eq!(launch(true, None), Launch::Missing);
        assert_eq!(
            launch(true, Some("/bin/ob-gui".to_owned())),
            Launch::Run("/bin/ob-gui".to_owned())
        );
    }
}
