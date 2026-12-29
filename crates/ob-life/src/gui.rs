//! `overbridge gui [args]`: opens the native window. A bare `up` shares the launch rules (`OVERBRIDGE_GUI_BIN`, `ob-gui` on `PATH`).

use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::Command;

use toml::Table;

use crate::Ctx;
use crate::failure::Failure;
use crate::layout::repos_table;

pub(crate) const GUI_MISSING: &str = "ob-gui is not installed. Run `overbridge upgrade`, or build it with `cargo build --release -p ob-gui`. Then put it on PATH or set OVERBRIDGE_GUI_BIN";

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
    ob_spawn::find_program(name, path).map(|found| found.to_string_lossy().into_owned())
}

/// The program that opens the window: `OVERBRIDGE_GUI_BIN`, else `ob-gui` beside `ob` or on `PATH`.
pub(crate) fn resolve(ctx: &Ctx<'_>) -> Option<String> {
    (ctx.var)(ob_spawn::APP_WINDOW_VAR)
        .or_else(|| (ctx.var)("OVERBRIDGE_GUI_BIN"))
        .filter(|path| !path.is_empty())
        .or_else(|| beside_self((ctx.var)("OVERBRIDGE_SELF").as_deref(), "ob-gui"))
        .or_else(|| (ctx.var)("PATH").and_then(|path| which(&path, "ob-gui")))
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

/// Runs the window, with no time limit since the user keeps it open. The top pane reads the server's views through the given socket and root;
/// `[gui] theme` names its colours.
pub(crate) fn open_window(
    ctx: &Ctx<'_>,
    table: &Table,
    program: &str,
    args: &[&str],
) -> Result<i32, Failure> {
    let runtime = (ctx.var)("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map_or_else(std::env::temp_dir, std::path::PathBuf::from);
    let socket = ob_daemon_proto::files::socket_path(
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

    let failed = |fault| Failure::say(format!("could not run {program}: {fault}"));

    // Overbridge.app's window takes over this process, which macOS knows as the running app.
    if in_app_bundle(program) {
        return Err(failed(window.exec()));
    }

    window
        .status()
        .map(|status| status.code().unwrap_or(1))
        .map_err(failed)
}

/// Whether `program` is the window inside a macOS app bundle.
fn in_app_bundle(program: &str) -> bool {
    program.contains(".app/Contents/MacOS/")
}

/// `overbridge gui [args]`: the window's exit code. A window that cannot open says why on stderr, with no prefix.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<i32, Failure> {
    let table = repos_table(ctx)?;

    match resolve(ctx) {
        None => Ok(say(ctx, GUI_MISSING)),
        Some(program) => {
            // Finder shows no stderr, so the app opens anyway and its window says the server is down.
            if let Err(why) = (ctx.before_window)() {
                if !in_app_bundle(&program) {
                    return Err(Failure::say(why));
                }
                drop(writeln!(ctx.err, "{why}"));
            }
            open_window(ctx, &table, &program, words)
        }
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
    fn only_a_bundled_window_takes_over_the_process() {
        for (program, bundled) in [
            ("/Applications/Overbridge.app/Contents/MacOS/ob-gui", true),
            ("/opt/homebrew/bin/ob-gui", false),
            ("ob-gui", false),
        ] {
            assert_eq!(in_app_bundle(program), bundled, "{program}");
        }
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
