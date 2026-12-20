//! Two frontends on one obd event hub: the real hub, frames read as the socket would carry them.

use std::time::Duration;

use ob_feed::{Feed, Frames, Update};
use obd::events::{EventStream, Events, HEARTBEAT};
use pretty_assertions::assert_eq;

type Res = Result<(), Box<dyn std::error::Error>>;

/// A frontend: its feed, and the stream it is connected to, if any.
struct Frontend {
    feed: Feed,
    stream: Option<EventStream>,
    seen: Vec<Update>,
}

impl Frontend {
    fn new() -> Self {
        Self {
            feed: Feed::new(),
            stream: None,
            seen: Vec::new(),
        }
    }

    fn connect(&mut self, hub: &Events) {
        self.stream = Some(hub.subscribe(HEARTBEAT, self.feed.resume_id()));
    }

    /// Read the next `count` frames of the stream.
    async fn read(&mut self, count: usize) -> Res {
        let mut frames = Frames::new();
        for _ in 0..count {
            let bytes = self
                .stream
                .as_mut()
                .ok_or("not connected")?
                .next()
                .await
                .ok_or("the stream ended")?;
            for frame in frames.push(&bytes) {
                self.seen.extend(self.feed.apply(&frame));
            }
        }

        Ok(())
    }

    fn take(&mut self) -> Vec<Update> {
        std::mem::take(&mut self.seen)
    }
}

fn changed(key: &str) -> Update {
    Update::Changed(key.to_owned())
}

/// The hello and connected frames, then the snapshot of a stream with nothing to resume.
const OPENING: usize = 3;

#[tokio::test]
async fn the_gui_and_the_tui_see_the_same_changes() -> Res {
    let hub = Events::starting_at(100);
    let (mut gui, mut tui) = (Frontend::new(), Frontend::new());
    gui.connect(&hub);
    tui.connect(&hub);
    gui.read(OPENING).await?;
    tui.read(OPENING).await?;
    hub.publish("top:w1");
    hub.publish("worklist");
    gui.read(2).await?;
    tui.read(2).await?;

    let want = vec![
        Update::Hello(1),
        Update::Reload,
        changed("top:w1"),
        changed("worklist"),
    ];
    assert_eq!((gui.take(), tui.take()), (want.clone(), want));

    Ok(())
}

#[tokio::test]
async fn a_frontend_that_reconnects_gets_only_what_it_missed() -> Res {
    let hub = Events::starting_at(100);
    let (mut gui, mut tui) = (Frontend::new(), Frontend::new());
    gui.connect(&hub);
    tui.connect(&hub);
    gui.read(OPENING).await?;
    tui.read(OPENING).await?;
    hub.publish("a");
    gui.read(1).await?;
    tui.read(1).await?;
    gui.take();
    tui.take();

    gui.stream = None;
    hub.publish("b");
    hub.publish("c");
    tui.read(2).await?;
    gui.connect(&hub);
    gui.read(2 + 2).await?;

    assert_eq!(
        gui.take(),
        [Update::Hello(1), changed("b"), changed("c")],
        "a reconnect says hello again, then only the two it missed"
    );
    assert_eq!(tui.take(), [changed("b"), changed("c")]);

    Ok(())
}

#[tokio::test]
async fn a_frontend_dropped_for_being_slow_reloads_and_the_other_is_untouched() -> Res {
    let hub = Events::starting_at(100);
    let (mut gui, mut tui) = (Frontend::new(), Frontend::new());
    gui.connect(&hub);
    tui.connect(&hub);
    gui.read(OPENING).await?;
    tui.read(OPENING).await?;
    gui.take();
    tui.take();

    // the GUI stops reading; the TUI keeps up
    let mut tui_seen = 0_usize;
    for round in 0..1000 {
        hub.publish(&format!("k{}", round % 3));
        tui.read(1).await?;
        tui_seen = tui_seen.saturating_add(1);
        if hub.count() == 1 {
            break;
        }
    }
    assert_eq!(hub.count(), 1, "the stuck GUI was dropped");
    assert_eq!(tui.take().len(), tui_seen, "the TUI heard every change");

    // the GUI drains what it was sent: its stream ends, then it reconnects with what it last saw
    let mut stuck = gui.stream.take().ok_or("the GUI was never connected")?;
    let mut frames = Frames::new();
    while let Some(bytes) = tokio::time::timeout(Duration::from_secs(1), stuck.next()).await? {
        for frame in frames.push(&bytes) {
            gui.seen.extend(gui.feed.apply(&frame));
        }
    }
    gui.take();
    gui.connect(&hub);
    gui.read(2 + 2).await?;
    assert_eq!(gui.take(), [Update::Hello(1), Update::Reload]);

    Ok(())
}
