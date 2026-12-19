//! A private tmux server for the e2e tests: its own socket, so nothing here touches the user's sessions.

use ob_mux::exec::{Exec, Outcome, System};
use ob_mux::tmux::{Client, Options};

/// Runs tmux on the test's own socket.
pub(crate) struct Socketed {
    socket: String,
}

impl Exec for Socketed {
    fn run(&self, cmd: &[String]) -> Outcome {
        let mut argv = cmd.to_vec();
        argv.splice(1..1, ["-L".to_owned(), self.socket.clone()]);

        System::default().run(&argv)
    }
}

/// A private tmux server that is killed when this drops.
pub(crate) struct Server {
    exec: Socketed,
}

impl Server {
    pub(crate) fn start(name: &str) -> Self {
        Self {
            exec: Socketed {
                socket: format!("ob-life-{}-{name}", std::process::id()),
            },
        }
    }

    pub(crate) fn tmux(&self, words: &[&str]) -> Outcome {
        let argv: Vec<String> = std::iter::once("tmux")
            .chain(words.iter().copied())
            .map(str::to_owned)
            .collect();

        self.exec.run(&argv)
    }

    pub(crate) fn client(&self, session: &str) -> Client<Socketed> {
        self.client_with(session, true, None)
    }

    /// A client of this server that is (or is not) inside its session, and starts a new session with config `conf`.
    pub(crate) fn client_with(
        &self,
        session: &str,
        in_session: bool,
        conf: Option<String>,
    ) -> Client<Socketed> {
        Client::new(
            Socketed {
                socket: self.exec.socket.clone(),
            },
            Options {
                session: session.to_owned(),
                in_session,
                conf,
                ..Options::default()
            },
        )
        .with_pause(|_ms| {})
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.tmux(&["kill-server"]);
    }
}

pub(crate) fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}
