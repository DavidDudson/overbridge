//! The sidebar's merged-PR sweep turn as a state machine the pane loop drives.
//!
//! While the server runs the sweep on its timer the sidebar does nothing; with the server down it claims the interval and
//! starts a detached sweep, once it has been seen to be down. The server's answer is asked for at most every
//! [`SERVER_CHECK_MS`] and read on a later turn, so a turn never waits on a socket.

/// How long a sidebar trusts its last answer on whether the server runs the sweep.
pub const SERVER_CHECK_MS: f64 = 10_000.0;

/// What one poll's sweep turn asks of the pane loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SweepTurn {
    /// Ask the server whether it runs the sweep, and hand the answer to [`SweepTrigger::answered`].
    pub ask_server: bool,
    /// Try to claim the interval, and start a detached sweep when the claim is won.
    pub claim: bool,
}

/// What a sidebar knows about who runs the sweep.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SweepTrigger {
    /// Unknown until the first answer: a turn before it must not start a child sweep the server would have run batched.
    owned: Option<bool>,
    checked_at: f64,
    checking: bool,
}

impl Default for SweepTrigger {
    fn default() -> Self {
        Self {
            owned: None,
            checked_at: f64::NEG_INFINITY,
            checking: false,
        }
    }
}

impl SweepTrigger {
    /// The turn at `now` (epoch milliseconds).
    pub fn turn(&mut self, now: f64) -> SweepTurn {
        let ask_server = !self.checking && now - self.checked_at >= SERVER_CHECK_MS;

        if ask_server {
            self.checking = true;
            self.checked_at = now;
        }

        SweepTurn {
            ask_server,
            claim: self.owned == Some(false),
        }
    }

    /// The server's answer to the last ask: `Some(owns)`, or none when it could not be asked (then the sidebar takes the sweep).
    pub const fn answered(&mut self, owns: Option<bool>) {
        self.owned = Some(match owns {
            Some(owns) => owns,
            None => false,
        });
        self.checking = false;
    }
}
