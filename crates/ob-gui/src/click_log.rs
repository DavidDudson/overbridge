//! Records each control run into `<meta>/clicks/clicks.jsonl`. A click only queues the record: a thread of its own
//! writes it, and a full queue drops it, so a press never waits on the disk.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::Duration;

use gpui::{App, ClickEvent, Global, StatefulInteractiveElement, Window};
use jiff::Timestamp;
use ob_gui_api::control_ids::ControlId;
use ob_proto::clicks::{ClickInput, ClickRecord};

use crate::screens::Screen;

const QUEUED: usize = 256;
/// The longest quitting waits for queued clicks, so a stuck disk cannot hang it.
const FLUSH: Duration = Duration::from_millis(500);

struct ClickLog {
    queue: SyncSender<ClickRecord>,
    screen: Cell<Screen>,
    /// Disconnects once the writer has written everything queued.
    written: Receiver<()>,
}

impl Global for ClickLog {}

impl ClickLog {
    fn new() -> (Self, Receiver<ClickRecord>, SyncSender<()>) {
        let (queue, queued) = sync_channel(QUEUED);
        let (done, written) = sync_channel(0);
        let screen = Cell::new(Screen::Fleet);
        let log = Self {
            queue,
            screen,
            written,
        };
        (log, queued, done)
    }

    fn start(meta: PathBuf) -> std::io::Result<Self> {
        let (log, queued, done) = Self::new();
        std::thread::Builder::new()
            .name("click-log".to_owned())
            .spawn(move || {
                write_all(queued, &meta);
                drop(done);
            })?;
        Ok(log)
    }

    fn flush(self, wait: Duration) {
        let Self { queue, written, .. } = self;
        drop(queue);
        if written.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
            log::warn!("click log: quit before every click was written");
        }
    }

    fn push(&self, id: ControlId, input: ClickInput, at: u64) {
        let record = ClickRecord {
            at,
            id: id.as_str().to_owned(),
            screen: self.screen.get().name().to_owned(),
            input,
            extra: serde_json::Map::new(),
        };
        // dropped when the writer is behind: a lost count is better than a stalled window
        self.queue.try_send(record).unwrap_or_default();
    }
}

fn write_all(queued: Receiver<ClickRecord>, meta: &Path) {
    for record in queued {
        if let Err(error) = ob_job::clicks::append(meta, &record) {
            log::warn!("click log: {error}");
        }
    }
}

/// Without this call nothing is recorded, as in a stub window.
pub(crate) fn install(meta: PathBuf, cx: &mut App) {
    match ClickLog::start(meta) {
        Ok(log) => {
            cx.set_global(log);
            cx.on_app_quit(flush_on_quit).detach();
        }
        Err(error) => log::warn!("click log: {error}"),
    }
}

fn flush_on_quit(cx: &mut App) -> std::future::Ready<()> {
    if cx.has_global::<ClickLog>() {
        cx.remove_global::<ClickLog>().flush(FLUSH);
    }
    std::future::ready(())
}

/// The screen later clicks are recorded on.
pub(crate) fn on_screen(screen: Screen, cx: &App) {
    if let Some(log) = cx.try_global::<ClickLog>() {
        log.screen.set(screen);
    }
}

/// For a control that runs from something other than [`Press::on_press`].
pub(crate) fn record(id: ControlId, window: &Window, cx: &App) {
    let Some(log) = cx.try_global::<ClickLog>() else {
        return;
    };
    let input = if window.last_input_was_keyboard() {
        ClickInput::Keyboard
    } else {
        ClickInput::Mouse
    };
    let at = u64::try_from(Timestamp::now().as_millisecond()).unwrap_or_default();
    log.push(id, input, at);
}

/// The only way an element outside `controls` takes a click.
pub(crate) trait Press: StatefulInteractiveElement {
    fn on_press(
        self,
        id: ControlId,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click(move |event, window, cx| {
            record(id, window, cx);
            handler(event, window, cx);
        })
    }
}

impl<E: StatefulInteractiveElement> Press for E {}

#[cfg(test)]
mod tests {
    use ob_gui_api::control_ids::SIDEBAR_TOGGLE;
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_click_never_waits_for_the_writer_and_is_dropped_once_the_queue_is_full() {
        let (log, queued, _done) = ClickLog::new();

        for at in (0..).take(QUEUED + 1) {
            log.push(SIDEBAR_TOGGLE, ClickInput::Mouse, at);
        }

        assert_eq!(queued.try_iter().count(), QUEUED);
    }

    #[test]
    fn a_flush_waits_until_every_queued_click_is_written() {
        let meta = tempfile::tempdir().unwrap();
        let log = ClickLog::start(meta.path().to_path_buf()).unwrap();
        for at in [1, 2, 3] {
            log.push(SIDEBAR_TOGGLE, ClickInput::Mouse, at);
        }

        log.flush(Duration::from_secs(60));

        let written = std::fs::read_to_string(meta.path().join("clicks/clicks.jsonl")).unwrap();
        assert_eq!(written.lines().count(), 3);
    }
}
