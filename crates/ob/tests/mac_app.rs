//! Overbridge.app's launcher, run as Finder would: no shell PATH, only what the login shell adds.
#![expect(clippy::expect_used, reason = "a test fails by panicking")]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;

fn script(path: &Path, text: &str) {
    fs::write(path, text).expect("write");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

/// The system folders, plus the store folders the Nix sandbox keeps its tools in. No folder a user
/// installs `overbridge` to is here.
fn system_path() -> String {
    let inherited = std::env::var("PATH").unwrap_or_default();

    ["/usr/bin", "/bin", "/run/current-system/sw/bin"]
        .into_iter()
        .chain(
            inherited
                .split(':')
                .filter(|dir| dir.starts_with("/nix/store/")),
        )
        .collect::<Vec<_>>()
        .join(":")
}

#[test]
fn the_launcher_opens_a_bundled_copy_of_the_installed_window() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bin = dir.path().join("bin");
    let macos = dir.path().join("Sam's Apps/Overbridge.app/Contents/MacOS");
    fs::create_dir_all(&bin).expect("mkdir");
    fs::create_dir_all(&macos).expect("mkdir");
    script(&bin.join("ob-gui"), "#!/bin/sh\nexit 0\n");
    script(
        &bin.join("overbridge"),
        "#!/bin/sh\nprintf '%s %s\\n' \"$1\" \"$OB_GUI_APP_BIN\"\n",
    );
    let template = include_str!("../../../packaging/macos/launcher.sh");
    let launcher = macos.join("Overbridge");
    script(
        &launcher,
        &template.replace("@BIN@", &bin.to_string_lossy()),
    );

    let run = Command::new("/bin/sh")
        .arg(&launcher)
        .env_clear()
        .env("HOME", dir.path())
        .env("SHELL", "/bin/sh")
        .env("PATH", system_path())
        .status()
        .expect("run");

    let log = fs::read_to_string(dir.path().join("Library/Logs/Overbridge.log")).expect("log");
    let copy = macos.join("ob-gui");
    assert!(run.success(), "{log}");
    assert!(
        log.lines()
            .any(|line| line == format!("gui {}", copy.display())),
        "{log}"
    );
    assert_eq!(
        fs::read_to_string(copy).expect("copy"),
        "#!/bin/sh\nexit 0\n"
    );
}
