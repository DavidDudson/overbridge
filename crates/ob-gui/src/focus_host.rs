//! Tells commands outside tmux what the window shows, and takes what they ask it to show.

use std::path::{Path, PathBuf};

use ob_fs::gui_focus;

#[derive(Debug, Default)]
pub(super) struct FocusChannel {
    /// None for a stub window and a test, which no command may move.
    meta: Option<PathBuf>,
    /// The last workspace recorded, empty for none.
    written: Option<String>,
    seen: Option<u64>,
    wanted: Option<String>,
}

impl FocusChannel {
    /// An ask made before the window opened is not repeated.
    pub(super) fn new(stub: bool, root: &Path) -> Self {
        let meta = (!stub && !cfg!(test)).then(|| root.join(".overbridge"));
        let seen = meta.as_deref().and_then(gui_focus::asked).map(|ask| ask.at);

        Self {
            meta,
            seen,
            ..Self::default()
        }
    }

    pub(super) fn show(&mut self, ws: Option<&str>) {
        let Some(meta) = &self.meta else {
            return;
        };
        let now = ws.unwrap_or_default();
        if self.written.as_deref() == Some(now) {
            return;
        }
        match gui_focus::show(meta, ws) {
            Ok(()) => self.written = Some(now.to_owned()),
            Err(error) => log::warn!("could not record what the window shows: {error}"),
        }
    }

    /// True when a new ask arrived.
    pub(super) fn read(&mut self) -> bool {
        let Some(ask) = self.meta.as_deref().and_then(gui_focus::asked) else {
            return false;
        };
        if self.seen == Some(ask.at) {
            return false;
        }
        self.seen = Some(ask.at);
        self.wanted = Some(ask.ws);

        true
    }

    pub(super) const fn take(&mut self) -> Option<String> {
        self.wanted.take()
    }
}

#[cfg(test)]
mod tests {
    use ob_fs::gui_focus;
    use pretty_assertions::assert_eq;

    use super::FocusChannel;

    #[test]
    fn each_ask_is_taken_once() {
        let dir = tempfile::tempdir().expect("tmp");
        let mut channel = FocusChannel {
            meta: Some(dir.path().to_owned()),
            ..FocusChannel::default()
        };
        gui_focus::ask(dir.path(), "w2", 7).expect("asked");

        let first = (channel.read(), channel.take());
        let again = (channel.read(), channel.take());

        assert_eq!(
            (first, again),
            ((true, Some("w2".to_owned())), (false, None))
        );
    }
}
