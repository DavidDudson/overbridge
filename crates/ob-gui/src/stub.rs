//! `OB_GUI_STUB=<scenario>` (or `--demo`) runs the window against `ob-gui-fixture` instead of obd, and the palette switches
//! the scenario while the window is open. Nothing here touches a real server, repo or agent.

use std::path::PathBuf;

use ob_gui_api::{Command, Target};
use ob_gui_fixture::Scenario;

/// Never reaches a server.
const PREFIX: &str = "stub:";

/// None without `OB_GUI_STUB` or `--demo`; an error naming the choices for an unknown name. `--demo` is the `full` scenario.
pub(crate) fn requested(
    value: impl Fn(&str) -> Option<String>,
    mut args: impl Iterator<Item = String>,
) -> Result<Option<Scenario>, String> {
    let Some(name) = value("OB_GUI_STUB").filter(|text| !text.is_empty()) else {
        return Ok(args.any(|arg| arg == "--demo").then_some(Scenario::Full));
    };

    Scenario::parse(name.trim()).map(Some).ok_or_else(|| {
        format!(
            "OB_GUI_STUB={name}: no such scenario; one of {}",
            Scenario::names()
        )
    })
}

/// The longest path that fits `sockaddr_un` everywhere (104 bytes on macOS, with the terminating null).
const MAX_SOCKET_PATH: usize = 103;

/// The runtime directory, else the temporary directory, and `/tmp` when either is too deep for a unix socket path.
pub(crate) fn socket_path(value: impl Fn(&str) -> Option<String>, pid: u32) -> PathBuf {
    let name = format!("ob-gui-stub-{pid}.sock");
    let dir = value("XDG_RUNTIME_DIR")
        .filter(|text| !text.is_empty())
        .map_or_else(std::env::temp_dir, PathBuf::from);
    let path = dir.join(&name);

    if path.as_os_str().len() > MAX_SOCKET_PATH {
        PathBuf::from("/tmp").join(name)
    } else {
        path
    }
}

pub(crate) fn commands() -> Vec<Command> {
    Scenario::ALL
        .into_iter()
        .map(|scenario| Command {
            title: format!("Scenario: {}", scenario.name()),
            target: Target::Button(format!("{PREFIX}{}", scenario.name())),
        })
        .collect()
}

pub(crate) fn scenario_of(button: &str) -> Option<Scenario> {
    button.strip_prefix(PREFIX).and_then(Scenario::parse)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ob_terminal::{ClientConfig, Frame, PtydClient};
    use pretty_assertions::assert_eq;

    use super::*;

    fn lookup(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, text)| (*text).to_owned())
        }
    }

    #[test]
    fn the_terminals_client_attaches_to_the_stubs_session_host() {
        let dir = PathBuf::from("/tmp").join(format!("obg-stub-host-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let server =
            ob_gui_fixture::Server::start(&dir.join("s.sock"), Scenario::Demo).expect("starts");
        let client = PtydClient::new(server.session_sock(), ClientConfig::default());

        assert!(client.running("agent-ws1").expect("lists"));
        let mut attached = client.attach("agent-ws1").expect("attaches");
        let replay = attached.read(Duration::from_secs(5)).expect("reads");

        assert!(matches!(replay.first(), Some(Frame::Output(bytes)) if bytes.ends_with(b"> ")));
        client.input("agent-ws1", b"go\r").expect("types");
        std::fs::remove_dir_all(&dir).expect("cleans up");
    }

    #[test]
    fn a_scenario_comes_from_the_variable_or_demo_and_a_bad_name_lists_the_choices() {
        let none = || std::iter::empty::<String>();
        let demo = || ["--demo".to_owned()].into_iter();

        assert_eq!(requested(lookup(&[]), none()), Ok(None));
        assert_eq!(requested(lookup(&[]), demo()), Ok(Some(Scenario::Full)));
        assert_eq!(
            requested(lookup(&[("OB_GUI_STUB", "many")]), demo()),
            Ok(Some(Scenario::Many))
        );
        assert_eq!(requested(lookup(&[("OB_GUI_STUB", "")]), none()), Ok(None));
        assert_eq!(
            requested(lookup(&[("OB_GUI_STUB", "nope")]), none()),
            Err("OB_GUI_STUB=nope: no such scenario; one of full, shared-browser, empty, many, long, unicode, waiting, login-expired, ci-failing, action-fails, errors, old-server, offline, groups, requests, vacant, restoring, headers, orchestrator, finished, armada-running, armada-blocked, armada-finished, loop-running, audit, changelog, checks, perf, work, running, demo, bench, prs, stuck, armada-fleet, key-changes, signatures, plan-approval, matters, screensaver, held-review, handed, sdk-view".to_owned())
        );
    }

    #[test]
    fn the_socket_sits_in_the_runtime_directory_else_the_temporary_one() {
        assert_eq!(
            socket_path(lookup(&[("XDG_RUNTIME_DIR", "/run/user/1")]), 7),
            PathBuf::from("/run/user/1/ob-gui-stub-7.sock")
        );
        assert_eq!(
            socket_path(lookup(&[]), 7),
            std::env::temp_dir().join("ob-gui-stub-7.sock")
        );
    }

    #[test]
    fn a_directory_too_deep_for_a_unix_socket_falls_back_to_tmp() {
        let deep = format!("/run/user/{}", "d".repeat(100));

        assert_eq!(
            socket_path(|name| (name == "XDG_RUNTIME_DIR").then(|| deep.clone()), 7),
            PathBuf::from("/tmp/ob-gui-stub-7.sock")
        );
    }

    #[test]
    fn each_scenario_has_a_palette_entry_that_names_it_back() {
        let commands = commands();

        assert_eq!(commands.len(), Scenario::ALL.len());
        assert_eq!(
            commands.first().map(|command| command.title.as_str()),
            Some("Scenario: full")
        );
        for command in commands {
            let Target::Button(key) = command.target else {
                panic!("a scenario entry is a button");
            };
            assert!(scenario_of(&key).is_some(), "{key} names a scenario");
        }
        assert_eq!(scenario_of("app/open"), None);
        assert_eq!(scenario_of("stub:nope"), None);
    }
}
