use std::time::{Duration, Instant};

use crate::client::Attachment;
use crate::client::{ExitInfo, PtydClient, SessionError, SpawnRequest};
use crate::frame::Frame;
use crate::screen::{Notice, Screen, ScreenConfig};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pumped {
    /// Needs a new snapshot.
    pub changed: bool,
    /// Without the replies the session already wrote back.
    pub notices: Vec<Notice>,
    /// Set once; the stream is then over.
    pub exit: Option<ExitInfo>,
}

#[derive(Debug)]
pub struct Session {
    client: PtydClient,
    id: String,
    screen: Screen,
    attachment: Attachment,
    columns: u16,
    rows: u16,
    /// Only for a session this client just started, whose queries are unanswered; a running one was answered by the
    /// previous client.
    answer_replay: bool,
    /// The daemon sends the replay as the first output frame, none when its screen is empty, so a reattached
    /// session's first frame counts as the replay even when it is live output.
    replay_pending: bool,
}

impl Session {
    /// Starts `id` from `spawn` when not running. A session already running is told a size one row short, so the
    /// pane's first [`Session::resize`] makes it redraw.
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

    /// Never starts one: the daemon owns the program.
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
        // a program redraws only on a new size, while the replay is read at the pane's own
        let told = if fresh {
            rows
        } else {
            rows.saturating_sub(1).max(1)
        };
        client.resize(id, columns, told)?;
        Ok(Self {
            id: id.to_owned(),
            screen: Screen::new(usize::from(columns), usize::from(rows), screen),
            attachment,
            columns,
            rows: told,
            answer_replay: fresh,
            replay_pending: true,
            client,
        })
    }

    #[must_use]
    pub const fn screen(&self) -> &Screen {
        &self.screen
    }

    pub const fn screen_mut(&mut self) -> &mut Screen {
        &mut self.screen
    }

    /// # Errors
    /// [`SessionError`] when the daemon cannot be reached or refuses.
    pub fn write(&self, bytes: &[u8]) -> Result<(), SessionError> {
        self.client.input(&self.id, bytes)
    }

    /// Sends the program nothing when the size did not change.
    ///
    /// # Errors
    /// [`SessionError`] when the daemon cannot be reached or refuses.
    pub fn resize(&mut self, columns: u16, rows: u16) -> Result<(), SessionError> {
        if (columns, rows) != (self.columns, self.rows) {
            self.client.resize(&self.id, columns, rows)?;
            self.columns = columns;
            self.rows = rows;
        }
        self.screen.resize(usize::from(columns), usize::from(rows));
        Ok(())
    }

    /// Answers the terminal's queries. Call it from the pane's reader thread, and again after a synchronized
    /// update's deadline.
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
