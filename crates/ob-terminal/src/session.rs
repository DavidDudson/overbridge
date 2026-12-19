//! A terminal pane's session: a [`Screen`] kept in step with a program hosted by `ptyd`.

use std::time::{Duration, Instant};

use crate::client::Attachment;
use crate::client::{ExitInfo, PtydClient, SessionError, SpawnRequest};
use crate::frame::Frame;
use crate::screen::{Notice, Screen, ScreenConfig};

/// What one [`Session::pump`] saw.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pumped {
    /// Output reached the screen, so it needs a new snapshot.
    pub changed: bool,
    /// What the terminal asked of the host, other than the replies the session already wrote back.
    pub notices: Vec<Notice>,
    /// The session ended; set once, then the stream is over.
    pub exit: Option<ExitInfo>,
}

/// A program on `ptyd` and the screen that shows it.
#[derive(Debug)]
pub struct Session {
    client: PtydClient,
    id: String,
    screen: Screen,
    attachment: Attachment,
    columns: u16,
    rows: u16,
    /// Whether replies to queries in the replay are written: only for a session this client just started, whose
    /// program has not been answered yet. A running one was answered by the previous client.
    answer_replay: bool,
    /// The daemon sends the replay as the first output frame and none when its screen is empty, so a first frame
    /// on a reattached session is taken for the replay even when it is live output.
    replay_pending: bool,
}

impl Session {
    /// Attaches to the session `id`, starting it from `spawn` when it is not running.
    ///
    /// The terminal is resized to the pane right after the attach, so a program that draws inline redraws for it.
    ///
    /// # Errors
    /// [`SessionError`] when the daemon cannot be reached, refuses, or the stream breaks.
    pub fn open(
        client: PtydClient,
        id: &str,
        spawn: &SpawnRequest,
        screen: ScreenConfig,
    ) -> Result<Self, SessionError> {
        let fresh = !client.running(id)?;
        if fresh {
            client.spawn(id, spawn)?;
        }
        Self::join(client, id, (spawn.columns, spawn.rows), (screen, fresh))
    }

    /// Attaches to the running session `id` and never starts one: the daemon owns the program, this client only views it.
    ///
    /// # Errors
    /// [`SessionError::Daemon`] when no session called `id` runs; otherwise as [`Session::open`].
    pub fn attach(
        client: PtydClient,
        id: &str,
        size: (u16, u16),
        screen: ScreenConfig,
    ) -> Result<Self, SessionError> {
        if !client.running(id)? {
            return Err(SessionError::Daemon(format!("no session {id} is running")));
        }
        Self::join(client, id, size, (screen, false))
    }

    fn join(
        client: PtydClient,
        id: &str,
        (columns, rows): (u16, u16),
        (screen, fresh): (ScreenConfig, bool),
    ) -> Result<Self, SessionError> {
        let attachment = client.attach(id)?;
        client.resize(id, columns, rows)?;
        Ok(Self {
            id: id.to_owned(),
            screen: Screen::new(usize::from(columns), usize::from(rows), screen),
            attachment,
            columns,
            rows,
            answer_replay: fresh,
            replay_pending: true,
            client,
        })
    }

    /// The screen, for a snapshot or a selection.
    #[must_use]
    pub const fn screen(&self) -> &Screen {
        &self.screen
    }

    /// The screen, to select, scroll or read its modes.
    pub const fn screen_mut(&mut self) -> &mut Screen {
        &mut self.screen
    }

    /// Writes bytes the host encoded (keys, a paste, a mouse report) to the program.
    ///
    /// # Errors
    /// [`SessionError`] when the daemon cannot be reached or refuses.
    pub fn write(&self, bytes: &[u8]) -> Result<(), SessionError> {
        self.client.input(&self.id, bytes)
    }

    /// Resizes the screen and the terminal; nothing is sent when the size did not change.
    ///
    /// # Errors
    /// [`SessionError`] when the daemon cannot be reached or refuses.
    pub fn resize(&mut self, columns: u16, rows: u16) -> Result<(), SessionError> {
        if (columns, rows) == (self.columns, self.rows) {
            return Ok(());
        }
        self.client.resize(&self.id, columns, rows)?;
        self.columns = columns;
        self.rows = rows;
        self.screen.resize(usize::from(columns), usize::from(rows));
        Ok(())
    }

    /// Waits up to `wait` for output, feeds it to the screen, answers the terminal's queries and returns what the
    /// host must act on. Call it from the pane's reader thread, and again after a synchronized update's deadline.
    ///
    /// # Errors
    /// [`SessionError`] when the stream breaks before an exit frame, or the daemon refuses a reply.
    pub fn pump(&mut self, wait: Duration) -> Result<Pumped, SessionError> {
        let mut pumped = Pumped::default();
        for frame in self.attachment.read(wait)? {
            match frame {
                Frame::Output(bytes) => {
                    self.screen.feed(&bytes);
                    pumped.changed = true;
                    let replay = std::mem::take(&mut self.replay_pending);
                    self.route(replay, &mut pumped)?;
                }
                Frame::Exit(payload) => pumped.exit = Some(ExitInfo::parse(&payload)?),
            }
        }
        if self.screen.flush_sync_due(Instant::now()) {
            pumped.changed = true;
            self.route(false, &mut pumped)?;
        }
        Ok(pumped)
    }

    fn route(&mut self, replay: bool, pumped: &mut Pumped) -> Result<(), SessionError> {
        let answer = !replay || self.answer_replay;
        for notice in self.screen.take_notices() {
            match notice {
                Notice::Reply(bytes) if answer => self.client.input(&self.id, &bytes)?,
                Notice::Reply(_) => {}
                Notice::Bell | Notice::Clipboard { .. } | Notice::ColorRequest(_) if !answer => {}
                other @ (Notice::Title(_)
                | Notice::ResetTitle
                | Notice::Bell
                | Notice::Clipboard { .. }
                | Notice::ColorRequest(_)) => pumped.notices.push(other),
            }
        }
        Ok(())
    }
}
