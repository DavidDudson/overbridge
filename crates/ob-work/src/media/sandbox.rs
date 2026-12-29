//! The argv that runs one external program with no network and one writable folder. Pure: never spawns.

use std::path::Path;

/// Read-only system folders a program needs to start and find its fonts.
const SYSTEM_DIRS: [&str; 8] = [
    "/nix",
    "/usr",
    "/bin",
    "/lib",
    "/lib64",
    "/etc",
    "/opt",
    "/run/current-system",
];

/// What the sandbox lets the program reach.
pub(super) struct Reach<'a> {
    /// The workspace and its temp folder.
    pub(super) read: [&'a Path; 2],
    /// The only folder the program can write.
    pub(super) write: &'a Path,
    /// The `PATH` the program sees.
    pub(super) path: &'a str,
}

/// The `bwrap` arguments that run `program` with `args` inside `reach`: every namespace is new, so there is no network.
pub(super) fn argv(reach: &Reach<'_>, program: &Path, args: &[String]) -> Vec<String> {
    let text = |path: &Path| path.display().to_string();
    let mut out: Vec<String> = [
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
        "--setenv",
        "HOME",
        "/tmp",
        "--setenv",
        "PATH",
    ]
    .map(str::to_owned)
    .to_vec();

    out.push(reach.path.to_owned());
    for dir in SYSTEM_DIRS {
        out.extend(["--ro-bind-try", dir, dir].map(str::to_owned));
    }
    // later binds win, so the writable folder goes after the read-only ones that hold it
    for dir in reach.read {
        out.extend(["--ro-bind".to_owned(), text(dir), text(dir)]);
    }
    out.extend(["--bind".to_owned(), text(reach.write), text(reach.write)]);
    out.push("--".to_owned());
    out.push(text(program));
    out.extend_from_slice(args);

    out
}
