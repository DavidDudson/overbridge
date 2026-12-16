//! One shared copy of the multiplexer's tab order and focused tab (`src/mux-view.ts`).
//!
//! Every sidebar and top panel
//! reads a file instead of starting its own client each poll. One reader per [`VIEW_MAX_AGE_MS`] refreshes it.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::tmux::Mux;

/// How old the shared view may be before a reader refreshes it.
pub const VIEW_MAX_AGE_MS: i64 = 1_000;

/// How often a pane on a hidden tab still gathers and draws, so it is close to current when shown.
pub const HIDDEN_POLL_MS: i64 = 30_000;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MuxView {
    pub order: Vec<String>,
    /// None when the multiplexer could not say, such as outside a session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused: Option<String>,
    pub at_ms: i64,
}

#[must_use]
pub fn view_path(dir: &Path) -> PathBuf {
    dir.join("mux-view.json")
}

fn lock_path(dir: &Path) -> PathBuf {
    dir.join("mux-view.lock")
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a millisecond timestamp fits f64 exactly"
)]
fn age_ms(path: &Path, now_ms: i64) -> f64 {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(f64::INFINITY, |since| {
            since.as_secs_f64().mul_add(-1000.0, now_ms as f64)
        })
}

fn read_cached(dir: &Path) -> Option<MuxView> {
    serde_json::from_str(&std::fs::read_to_string(view_path(dir)).ok()?).ok()
}

/// True when this caller should refresh the view; touches the lock so the other panes skip this round.
fn claim_refresh(dir: &Path, now_ms: i64) -> std::io::Result<bool> {
    let lock = lock_path(dir);

    #[expect(
        clippy::cast_precision_loss,
        reason = "the age bound is a small whole number"
    )]
    if age_ms(&lock, now_ms) < VIEW_MAX_AGE_MS as f64 {
        return Ok(false);
    }

    std::fs::create_dir_all(dir)?;
    let file = std::fs::File::create(&lock)?;
    let at = SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(now_ms).unwrap_or(0));
    file.set_modified(at)?;
    Ok(true)
}

fn write_view(dir: &Path, view: &MuxView) -> std::io::Result<()> {
    let file = view_path(dir);
    let text = serde_json::to_string(view).map_err(std::io::Error::other)?;
    ob_fs::write_atomic(&file, text.as_bytes()).map_err(Into::into)
}

fn refresh(dir: &Path, mux: &dyn Mux, now_ms: i64) -> std::io::Result<MuxView> {
    // one tmux call for both: the order and the active tab
    let (order, focused) = mux.view();
    let view = MuxView {
        order,
        focused,
        at_ms: now_ms,
    };
    write_view(dir, &view)?;
    Ok(view)
}

/// The shared view, refreshed from the multiplexer when stale and no other pane is refreshing it. Never fails: an
/// unreadable folder reads as an empty view.
pub fn read_view(dir: &Path, mux: &dyn Mux, now_ms: i64) -> MuxView {
    let cached = read_cached(dir);

    if let Some(view) = cached
        .as_ref()
        .filter(|snapshot| now_ms - snapshot.at_ms < VIEW_MAX_AGE_MS)
    {
        return view.clone();
    }

    match claim_refresh(dir, now_ms) {
        Ok(true) => refresh(dir, mux, now_ms).unwrap_or_default(),
        Ok(false) => cached.unwrap_or_default(),
        Err(_) => MuxView::default(),
    }
}

/// True when `tab` is the focused tab, or when the multiplexer could not say, so a pane never goes quiet by mistake.
#[must_use]
pub fn is_focused(tab: &str, view: &MuxView) -> bool {
    view.focused.as_deref().is_none_or(|focused| focused == tab)
}

/// Whether a poll tick should do its full work: always on the focused tab, every [`HIDDEN_POLL_MS`] on a hidden one. A
/// hidden pane that holds a live event stream (`live`) does not poll at all.
#[must_use]
pub fn should_poll(
    tab: &str,
    view: &MuxView,
    last_poll_at_ms: i64,
    now_ms: i64,
    live: bool,
) -> bool {
    is_focused(tab, view) || (!live && now_ms - last_poll_at_ms >= HIDDEN_POLL_MS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::{Exec, ExecResult};
    use crate::tmux::{TmuxMux, TmuxOptions};
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::cell::Cell;
    use std::rc::Rc;

    #[derive(Clone, Default)]
    struct Counting(Rc<Cell<usize>>);

    impl Exec for Counting {
        fn run(&self, _cmd: &[String]) -> ExecResult {
            self.0.set(self.0.get() + 1);
            ExecResult::success("@1|||@root|||0\n@2|||a|||1\n")
        }
    }

    fn mux(counter: &Counting) -> TmuxMux<Counting> {
        TmuxMux::new(
            counter.clone(),
            TmuxOptions {
                session: "ob".to_owned(),
                ..TmuxOptions::default()
            },
        )
    }

    fn view(focused: Option<&str>) -> MuxView {
        MuxView {
            order: vec!["a".to_owned()],
            focused: focused.map(str::to_owned),
            at_ms: 0,
        }
    }

    #[test]
    fn a_poll_costs_one_spawn_for_the_first_reader_and_none_for_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let spawns = Counting::default();
        let mux_handle = mux(&spawns);
        let now = 1_700_000_000_000;

        let first = read_view(dir.path(), &mux_handle, now);
        assert_eq!(
            first,
            MuxView {
                order: vec!["@root".to_owned(), "a".to_owned()],
                focused: Some("a".to_owned()),
                at_ms: now
            }
        );

        assert_eq!(
            read_view(dir.path(), &mux_handle, now + 500),
            first,
            "a fresh view is served from the file"
        );
        assert_eq!(spawns.0.get(), 1);

        let stale = read_view(dir.path(), &mux_handle, now + 1_500);
        assert_eq!((stale.at_ms, spawns.0.get()), (now + 1_500, 2));
    }

    #[test]
    fn a_reader_that_loses_the_lock_gets_the_stale_view() {
        let dir = tempfile::tempdir().unwrap();
        let spawns = Counting::default();
        let mux_handle = mux(&spawns);
        let now = 1_700_000_000_000;

        let first = read_view(dir.path(), &mux_handle, now);
        // another pane refreshed the lock just now but has not written the view yet
        std::fs::write(
            view_path(dir.path()),
            serde_json::to_string(&first).unwrap(),
        )
        .unwrap();
        claim_refresh(dir.path(), now + 1_400).unwrap();

        assert_eq!(read_view(dir.path(), &mux_handle, now + 1_500), first);
        assert_eq!(spawns.0.get(), 1);
    }

    #[test]
    fn the_file_format_matches_the_typescript_side() {
        let snapshot = MuxView {
            order: vec!["a".to_owned()],
            focused: None,
            at_ms: 5,
        };
        assert_eq!(
            serde_json::to_string(&snapshot).unwrap(),
            r#"{"order":["a"],"atMs":5}"#
        );
        let parsed: MuxView =
            serde_json::from_str(r#"{"order":["a","b"],"focused":"b","atMs":7}"#).unwrap();
        assert_eq!(
            parsed,
            MuxView {
                order: vec!["a".to_owned(), "b".to_owned()],
                focused: Some("b".to_owned()),
                at_ms: 7
            }
        );
    }

    #[rstest]
    #[case::focused(Some("a"), (0, 0), false, true)]
    #[case::unknown_focus_never_goes_quiet(None, (0, 0), false, true)]
    #[case::hidden_waits(Some("b"), (0, 29_999), false, false)]
    #[case::hidden_polls_every_thirty_seconds(Some("b"), (0, 30_000), false, true)]
    #[case::hidden_live_stream_never_polls(Some("b"), (0, 99_000), true, false)]
    fn polling(
        #[case] focused: Option<&str>,
        #[case] last_and_now: (i64, i64),
        #[case] live: bool,
        #[case] expected: bool,
    ) {
        let (last, now) = last_and_now;
        assert_eq!(should_poll("a", &view(focused), last, now, live), expected);
    }
}
