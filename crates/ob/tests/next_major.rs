//! From the next major release the window is the only interface. Proven through the binary, with a `tmux` that
//! records any call.

use std::error::Error;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt as _;
use std::process::Command;

use pretty_assertions::assert_eq;

/// Exit code, stdout, stderr and whether tmux ran.
type Ran = (Option<i32>, String, String, bool);

/// What the machine and the release give a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum World {
    NextMajor,
    NextMajorWithoutTheWindow,
    Current,
}

fn run(world: World, words: &[&str]) -> Result<Ran, Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let bin = dir.path().join("bin");
    let called = dir.path().join("tmux-called");
    std::fs::create_dir_all(&bin)?;
    std::fs::create_dir_all(dir.path().join(".overbridge"))?;
    let tool = |name: &str, script: &str| -> std::io::Result<()> {
        std::fs::write(bin.join(name), script)?;
        std::fs::set_permissions(bin.join(name), Permissions::from_mode(0o755))
    };
    tool("tmux", &format!("#!/bin/sh\n: > '{}'\n", called.display()))?;
    if world != World::NextMajorWithoutTheWindow {
        tool("ob-gui", "#!/bin/sh\necho window\n")?;
    }

    let mut command = Command::new(env!("CARGO_BIN_EXE_ob"));

    command
        .args(words)
        .env_clear()
        .env("HOME", dir.path())
        .env("OVERBRIDGE_ROOT", dir.path())
        .env("OVERBRIDGE_NO_SERVER", "1")
        .env("PATH", &bin)
        .current_dir(dir.path());
    if world != World::Current {
        command.env("OVERBRIDGE_NEXT", "1");
    }
    let out = command.output()?;

    Ok((
        out.status.code(),
        String::from_utf8(out.stdout)?,
        String::from_utf8(out.stderr)?,
        called.exists(),
    ))
}

#[test]
fn a_bare_overbridge_and_up_open_the_window_without_tmux() -> Result<(), Box<dyn Error>> {
    let opened = (Some(0), "window\n".to_owned(), String::new(), false);

    assert_eq!(
        (run(World::NextMajor, &[])?, run(World::NextMajor, &["up"])?),
        (opened.clone(), opened)
    );

    Ok(())
}

#[test]
fn with_no_window_to_open_up_fails_rather_than_start_tmux() -> Result<(), Box<dyn Error>> {
    let (code, _out, err, tmux) = run(World::NextMajorWithoutTheWindow, &["up"])?;

    assert_eq!((code, tmux), (Some(1), false), "{err}");
    assert!(err.contains("ob-gui is not installed"), "{err}");

    Ok(())
}

#[test]
fn a_pane_command_points_at_the_window() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        run(World::NextMajor, &["sidebar"])?,
        (
            Some(1),
            String::new(),
            "overbridge: `sidebar` is a terminal pane, which the window replaces. Run `overbridge gui`\n"
                .to_owned(),
            false
        )
    );

    Ok(())
}

#[test]
fn before_the_next_major_a_bare_overbridge_still_prints_the_help() -> Result<(), Box<dyn Error>> {
    let (code, out, err, tmux) = run(World::Current, &[])?;

    assert_eq!((code, tmux), (Some(0), false), "{err}");
    assert!(out.starts_with("overbridge (alias: ws)"), "{out}");

    Ok(())
}
