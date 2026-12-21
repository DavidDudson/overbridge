//! How Chromium is started: the profile directory, the window class and the argument list.
//!
//! Pure: it builds strings and paths and never spawns. The sandbox is never turned off, and no debugging port is ever
//! opened; CDP, when asked for, is the pipe, which only the parent process holds.

use std::path::{Path, PathBuf};

use crate::config::ProfileScope;

/// `TMPDIR` for the browser: under a nix shell the inherited one is long enough to abort it ("Socket path too long").
pub const BROWSER_TMPDIR: &str = "/tmp";

/// A name that cannot be used in a path or a window class.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("{what} {name:?} is not a plain name")]
pub struct NameError {
    what: &'static str,
    name: String,
}

/// Whether the browser is driven over CDP by this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Cdp {
    /// No CDP: the browser is driven only by the extension in its profile.
    #[default]
    Off,
    /// `--remote-debugging-pipe`: the parent writes fd 3 and reads fd 4.
    Pipe,
}

/// What to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch<'a> {
    pub url: &'a str,
    pub profile_dir: &'a Path,
    pub class: &'a str,
    pub headless: bool,
    pub cdp: Cdp,
}

pub(crate) fn plain(what: &'static str, name: &str) -> Result<(), NameError> {
    let ok = !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
    if ok {
        Ok(())
    } else {
        Err(NameError {
            what,
            name: name.to_owned(),
        })
    }
}

/// The profile directory under `meta`: `browser/<repo>` for a repo scope, `browser/<repo>/<workspace>` otherwise.
///
/// # Errors
///
/// A repo or workspace name that holds a separator, a dot-only name or anything but letters, digits, `-`, `_` and `.`.
pub fn profile_dir(
    meta: &Path,
    scope: ProfileScope,
    repo: &str,
    workspace: &str,
) -> Result<PathBuf, NameError> {
    plain("repo", repo)?;
    let base = meta.join("browser").join(repo);
    match scope {
        ProfileScope::Repo => Ok(base),
        ProfileScope::Workspace => {
            plain("workspace", workspace)?;
            Ok(base.join(workspace))
        }
    }
}

/// The window class a compositor rule matches the panel by.
///
/// # Errors
///
/// A workspace name that is not a plain name.
pub fn window_class(workspace: &str) -> Result<String, NameError> {
    plain("workspace", workspace)?;
    Ok(format!("overbridge-browser-{workspace}"))
}

/// The arguments of the browser binary.
#[must_use]
pub fn args(launch: &Launch<'_>) -> Vec<String> {
    let mut list = vec![
        format!("--app={}", launch.url),
        format!("--class={}", launch.class),
        format!("--user-data-dir={}", launch.profile_dir.display()),
        "--no-first-run".to_owned(),
        "--no-default-browser-check".to_owned(),
    ];
    if launch.headless {
        list.push("--headless=new".to_owned());
    }
    if launch.cdp == Cdp::Pipe {
        list.push("--remote-debugging-pipe".to_owned());
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_dirs_follow_the_scope() {
        let meta = Path::new("/meta");
        assert_eq!(
            profile_dir(
                meta,
                ProfileScope::Workspace,
                "overbridge",
                "gui-stack-browser"
            )
            .unwrap(),
            Path::new("/meta/browser/overbridge/gui-stack-browser")
        );
        assert_eq!(
            profile_dir(meta, ProfileScope::Repo, "overbridge", "gui-stack-browser").unwrap(),
            Path::new("/meta/browser/overbridge")
        );
    }

    #[test]
    fn names_that_escape_the_profile_root_are_refused() {
        let meta = Path::new("/meta");
        for (repo, workspace) in [
            ("..", "ws"),
            ("a/b", "ws"),
            ("repo", "../x"),
            ("repo", ""),
            ("", "ws"),
            ("repo", "a b"),
            ("repo", "."),
        ] {
            assert!(
                profile_dir(meta, ProfileScope::Workspace, repo, workspace).is_err(),
                "{repo} {workspace}"
            );
        }
        window_class("a/b").unwrap_err();
        assert_eq!(window_class("ws-1").unwrap(), "overbridge-browser-ws-1");
    }

    #[test]
    fn arguments_keep_the_sandbox_and_open_no_port() {
        let profile = Path::new("/meta/browser/r/w");
        let base = Launch {
            url: "http://localhost:3000/",
            profile_dir: profile,
            class: "overbridge-browser-w",
            headless: false,
            cdp: Cdp::Off,
        };
        let plain_args = args(&base);
        assert_eq!(
            plain_args,
            [
                "--app=http://localhost:3000/",
                "--class=overbridge-browser-w",
                "--user-data-dir=/meta/browser/r/w",
                "--no-first-run",
                "--no-default-browser-check",
            ]
        );
        let piped = args(&Launch {
            headless: true,
            cdp: Cdp::Pipe,
            ..base
        });
        assert_eq!(&piped[5..], ["--headless=new", "--remote-debugging-pipe"]);
        for list in [&plain_args, &piped] {
            assert!(
                !list
                    .iter()
                    .any(|arg| arg.contains("no-sandbox") || arg.contains("remote-debugging-port")),
                "{list:?}"
            );
        }
    }
}
