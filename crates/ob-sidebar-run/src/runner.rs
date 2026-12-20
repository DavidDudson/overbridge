//! The commands the sidebar's keys run as children, so a slow `git fetch` never freezes the pane (`runStart`, `runFreeze`, `goNext`, `review` of `src/sidebar.ts`).

use std::io::Read as _;
use std::process::{Child, Command, Stdio};

use ob_sidebar::Footer;

/// How a finished command ends the footer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ends {
    /// A success clears the footer: a start or a freeze that the footer showed as busy.
    Footer,
    /// A success says nothing: a key that only asked for something.
    Quietly,
}

#[derive(Debug)]
struct Running {
    child: Child,
    what: String,
    ends: Ends,
}

/// The last non-empty stderr line without the CLI's `overbridge: ` prefix, else a line naming `what` and the exit code.
#[must_use]
pub fn child_error(what: &str, stderr: &str, code: Option<i32>) -> String {
    stderr
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .map_or_else(
            || {
                format!(
                    "{what} failed with exit code {}",
                    code.map_or_else(|| "-1".to_owned(), |found| found.to_string())
                )
            },
            |last| last.strip_prefix("overbridge: ").unwrap_or(last).to_owned(),
        )
}

/// The children one sidebar started and has not seen end.
#[derive(Debug)]
pub struct ChildRunner {
    program: Vec<String>,
    running: Vec<Running>,
}

impl ChildRunner {
    /// A runner of `program` (the command that runs `overbridge`) with the arguments each start gives.
    #[must_use]
    pub const fn new(program: Vec<String>) -> Self {
        Self {
            program,
            running: Vec::new(),
        }
    }

    /// Starts `overbridge <args>`; `what` names it when it fails without a message. A command that cannot start is an error footer at once.
    pub fn start(&mut self, what: &str, ends: Ends, args: &[&str]) -> Option<Footer> {
        let Some((first, rest)) = self.program.split_first() else {
            return Some(Footer::Error {
                message: format!("could not run {what}: no overbridge command"),
            });
        };
        let spawned = Command::new(first)
            .args(rest)
            .args(args)
            .env("OVERBRIDGE_CALLER", "tui")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn();

        match spawned {
            Ok(child) => {
                self.running.push(Running {
                    child,
                    what: what.to_owned(),
                    ends,
                });

                None
            }
            Err(why) => Some(Footer::Error {
                message: format!("could not run {what}: {why}"),
            }),
        }
    }

    /// The footer a command that has ended leaves, if one has: idle after a success that clears the footer, else its error.
    pub fn finished(&mut self) -> Option<Footer> {
        let mut left = Vec::new();
        let mut footer = None;

        for mut run in std::mem::take(&mut self.running) {
            let ended = match run.child.try_wait() {
                Ok(None) => {
                    left.push(run);

                    continue;
                }
                Ok(Some(status)) => Self::ended(&mut run, status.code(), status.success()),
                Err(why) => Some(Footer::Error {
                    message: format!("{}: {why}", run.what),
                }),
            };

            footer = footer.or(ended);
        }

        self.running = left;

        footer
    }

    fn ended(run: &mut Running, code: Option<i32>, success: bool) -> Option<Footer> {
        if success {
            return (run.ends == Ends::Footer).then_some(Footer::Idle);
        }

        let mut stderr = String::new();

        if let Some(pipe) = run.child.stderr.as_mut() {
            // what could not be read is a message the footer does without
            let _read = pipe.read_to_string(&mut stderr);
        }

        Some(Footer::Error {
            message: child_error(&run.what, &stderr, code),
        })
    }
}
