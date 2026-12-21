//! `top run <id> --repo <repo> [--ws <ws>]`: run the `run` command of one configured button, as the panel would
//! as the panel would.

use ob_top_cmd::Failure;

use crate::snapshot::CustomButton;

/// What one button press said: the exit code and the line for the message row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonRun {
    pub code: i32,
    pub message: String,
}

/// The variable the TypeScript front sets on the `ob` it forwards to, so a command `ob` declines is not forwarded again. A child of the pane
/// must not inherit it, or a command of its that only the TypeScript serves would refuse to run.
const VIA_OB: &str = "OVERBRIDGE_VIA_OB";

/// Leave the forwarding mark out of the environment of `command`.
pub(crate) fn without_via_ob(command: &mut std::process::Command) {
    command.env_remove(VIA_OB);
}

/// Starts `command` detached in `dir` with `env` on top of ours.
pub trait Starter {
    /// # Errors
    ///
    /// Why the command could not start.
    fn start(
        &self,
        command: &str,
        dir: &str,
        env: &std::collections::BTreeMap<String, String>,
    ) -> Result<(), Failure>;
}

/// Run the button `found` names, or say why there is none.
pub fn run_button(
    found: Option<CustomButton>,
    repo: &str,
    id: &str,
    starter: &dyn Starter,
) -> ButtonRun {
    let Some(button) = found else {
        return ButtonRun {
            code: 1,
            message: format!("no button {id} in {repo}"),
        };
    };
    let Some(command) = button.spec.run.as_deref() else {
        return ButtonRun {
            code: 1,
            message: format!("button {id} has no run command"),
        };
    };

    match starter.start(command, &button.dir, &button.env) {
        Ok(()) => ButtonRun {
            code: 0,
            message: format!("ran {}", button.spec.label),
        },
        Err(why) => ButtonRun {
            code: 1,
            message: why.0,
        },
    }
}

/// Starts commands as `sh -c` in a process group of their own, with no stdio.
#[derive(Debug, Clone, Copy, Default)]
pub struct Detached;

impl Starter for Detached {
    fn start(
        &self,
        command: &str,
        dir: &str,
        env: &std::collections::BTreeMap<String, String>,
    ) -> Result<(), Failure> {
        use std::os::unix::process::CommandExt as _;
        use std::process::{Command, Stdio};

        Command::new("sh")
            .args(["-c", command])
            .current_dir(dir)
            .envs(env)
            .env_remove(VIA_OB)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map(drop)
            .map_err(|fault| Failure(fault.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use pretty_assertions::assert_eq;

    use super::*;
    use crate::snapshot::ButtonSpec;
    use ob_top_cmd::Side;

    type Started = Vec<(String, String, BTreeMap<String, String>)>;

    /// Records what it was asked to start, and fails when told to.
    struct Fake {
        started: RefCell<Started>,
        fail: Option<&'static str>,
    }

    impl Starter for Fake {
        fn start(
            &self,
            command: &str,
            dir: &str,
            env: &BTreeMap<String, String>,
        ) -> Result<(), Failure> {
            self.started
                .borrow_mut()
                .push((command.to_owned(), dir.to_owned(), env.clone()));

            self.fail.map_or(Ok(()), |why| Err(Failure(why.to_owned())))
        }
    }

    fn button(run: Option<&str>) -> CustomButton {
        CustomButton {
            repo: "api".to_owned(),
            spec: ButtonSpec {
                id: "deploy".to_owned(),
                label: "Deploy".to_owned(),
                status: None,
                run: run.map(str::to_owned),
                url: None,
                side: Side::Right,
            },
            dir: "/w/api".to_owned(),
            env: BTreeMap::from([("OVERBRIDGE_NAME".to_owned(), "w1".to_owned())]),
            state: None,
        }
    }

    #[test]
    fn a_press_reports_what_it_did() {
        let cases = [
            (None, None, 1, "no button deploy in api"),
            (
                Some(button(None)),
                None,
                1,
                "button deploy has no run command",
            ),
            (Some(button(Some("make"))), Some("no sh"), 1, "no sh"),
            (Some(button(Some("make"))), None, 0, "ran Deploy"),
        ];

        for (found, fail, code, message) in cases {
            let fake = Fake {
                started: RefCell::new(Vec::new()),
                fail,
            };

            assert_eq!(
                run_button(found, "api", "deploy", &fake),
                ButtonRun {
                    code,
                    message: message.to_owned()
                }
            );
        }
    }

    #[test]
    fn a_child_does_not_inherit_the_forwarding_mark() {
        let mut command = std::process::Command::new("ob");

        without_via_ob(&mut command);

        let env: Vec<_> = command.get_envs().collect();

        assert_eq!(env, vec![(std::ffi::OsStr::new("OVERBRIDGE_VIA_OB"), None)]);
    }

    #[test]
    fn the_command_starts_in_the_checkout_with_the_button_env() {
        let fake = Fake {
            started: RefCell::new(Vec::new()),
            fail: None,
        };

        run_button(Some(button(Some("make"))), "api", "deploy", &fake);

        assert_eq!(
            fake.started.into_inner(),
            vec![(
                "make".to_owned(),
                "/w/api".to_owned(),
                BTreeMap::from([("OVERBRIDGE_NAME".to_owned(), "w1".to_owned())])
            )]
        );
    }
}
