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

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub order: Vec<String>,
    /// None when the multiplexer could not say, such as outside a session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused: Option<String>,
    pub at_ms: i64,
}

#[must_use]
pub fn path(dir: &Path) -> PathBuf {
    dir.join("mux-view.json")
}

fn lock_path(dir: &Path) -> PathBuf {
    dir.join("mux-view.lock")
}

/// How old the file at `path` is at `now_ms`; None when it is missing or unreadable.
fn age_ms(path: &Path, now_ms: i64) -> Option<i64> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .map(|modified_ms| now_ms.saturating_sub(modified_ms))
}

fn read_cached(dir: &Path) -> Option<View> {
    serde_json::from_str(&std::fs::read_to_string(path(dir)).ok()?).ok()
}

/// True when this caller should refresh the view; touches the lock so the other panes skip this round.
fn claim_refresh(dir: &Path, now_ms: i64) -> std::io::Result<bool> {
    let lock = lock_path(dir);

    if age_ms(&lock, now_ms).is_some_and(|age| age < VIEW_MAX_AGE_MS) {
        return Ok(false);
    }

    std::fs::create_dir_all(dir)?;
    let file = std::fs::File::create(&lock)?;
    let at = SystemTime::UNIX_EPOCH
        .checked_add(Duration::from_millis(u64::try_from(now_ms).unwrap_or(0)))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    file.set_modified(at)?;
    Ok(true)
}

fn write_view(dir: &Path, view: &View) -> std::io::Result<()> {
    let file = path(dir);
    let text = serde_json::to_string(view).map_err(std::io::Error::other)?;
    ob_fs::write_atomic(&file, text.as_bytes()).map_err(Into::into)
}

fn refresh(dir: &Path, mux: &dyn Mux, now_ms: i64) -> std::io::Result<View> {
    // one tmux call for both: the order and the active tab
    let (order, focused) = mux.view();
    let view = View {
        order,
        focused,
        at_ms: now_ms,
    };
    write_view(dir, &view)?;
    Ok(view)
}

/// The shared view, refreshed from the multiplexer when stale and no other pane is refreshing it. Never fails: an
/// unreadable folder reads as an empty view.
pub fn read(dir: &Path, mux: &dyn Mux, now_ms: i64) -> View {
    let cached = read_cached(dir);

    if let Some(view) = cached
        .as_ref()
        .filter(|snapshot| now_ms.saturating_sub(snapshot.at_ms) < VIEW_MAX_AGE_MS)
    {
        return view.clone();
    }

    match claim_refresh(dir, now_ms) {
        Ok(true) => refresh(dir, mux, now_ms).unwrap_or_default(),
        Ok(false) => cached.unwrap_or_default(),
        Err(_) => View::default(),
    }
}

/// True when `tab` is the focused tab, or when the multiplexer could not say, so a pane never goes quiet by mistake.
#[must_use]
pub fn is_focused(tab: &str, view: &View) -> bool {
    view.focused.as_deref().is_none_or(|focused| focused == tab)
}

/// Whether a poll tick should do its full work.
///
/// Always on the focused tab; on a hidden one only every `hidden_poll_ms` (`mux.hidden-poll`).
#[must_use]
pub fn should_poll(
    tab: &str,
    view: &View,
    last_poll_at_ms: i64,
    now_ms: i64,
    hidden_poll_ms: i64,
) -> bool {
    is_focused(tab, view)
        || hidden_poll_ms <= 0
        || now_ms.saturating_sub(last_poll_at_ms) >= hidden_poll_ms
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::{Exec, Outcome};
    use crate::tmux::{Client, Options};
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::cell::Cell;
    use std::rc::Rc;

    #[derive(Clone, Default)]
    struct Counting(Rc<Cell<usize>>);

    impl Exec for Counting {
        fn run(&self, _cmd: &[String]) -> Outcome {
            self.0.set(self.0.get().saturating_add(1));
            Outcome::success("@1|||@root|||0\n@2|||a|||1\n")
        }
    }

    fn mux(counter: &Counting) -> Client<Counting> {
        Client::new(
            counter.clone(),
            Options {
                session: "ob".to_owned(),
                ..Options::default()
            },
        )
    }

    fn view(focused: Option<&str>) -> View {
        View {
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

        let first = read(dir.path(), &mux_handle, now);
        assert_eq!(
            first,
            View {
                order: vec!["@root".to_owned(), "a".to_owned()],
                focused: Some("a".to_owned()),
                at_ms: now
            }
        );

        assert_eq!(
            read(dir.path(), &mux_handle, now + 500),
            first,
            "a fresh view is served from the file"
        );
        assert_eq!(spawns.0.get(), 1);

        let stale = read(dir.path(), &mux_handle, now + 1_500);
        assert_eq!((stale.at_ms, spawns.0.get()), (now + 1_500, 2));
    }

    #[test]
    fn a_reader_that_loses_the_lock_gets_the_stale_view() {
        let dir = tempfile::tempdir().unwrap();
        let spawns = Counting::default();
        let mux_handle = mux(&spawns);
        let now = 1_700_000_000_000;

        let first = read(dir.path(), &mux_handle, now);
        // another pane refreshed the lock just now but has not written the view yet
        std::fs::write(path(dir.path()), serde_json::to_string(&first).unwrap()).unwrap();
        claim_refresh(dir.path(), now + 1_400).unwrap();

        assert_eq!(read(dir.path(), &mux_handle, now + 1_500), first);
        assert_eq!(spawns.0.get(), 1);
    }

    #[test]
    fn the_file_format_matches_the_typescript_side() {
        let snapshot = View {
            order: vec!["a".to_owned()],
            focused: None,
            at_ms: 5,
        };
        assert_eq!(
            serde_json::to_string(&snapshot).unwrap(),
            r#"{"order":["a"],"atMs":5}"#
        );
        let parsed: View =
            serde_json::from_str(r#"{"order":["a","b"],"focused":"b","atMs":7}"#).unwrap();
        assert_eq!(
            parsed,
            View {
                order: vec!["a".to_owned(), "b".to_owned()],
                focused: Some("b".to_owned()),
                at_ms: 7
            }
        );
    }

    #[test]
    fn a_zero_interval_polls_a_hidden_tab_every_tick_whatever_the_clock_does() {
        assert!(should_poll("a", &view(Some("b")), 1_000, 999, 0));
    }

    #[rstest]
    #[case::focused(Some("a"), (0, 0), true)]
    #[case::unknown_focus_never_goes_quiet(None, (0, 0), true)]
    #[case::hidden_waits(Some("b"), (0, 29_999), false)]
    #[case::hidden_polls_at_the_interval(Some("b"), (0, 30_000), true)]
    #[case::hidden_after_a_backward_clock_waits(Some("b"), (1_000, 999), false)]
    fn polling(
        #[case] focused: Option<&str>,
        #[case] last_and_now: (i64, i64),
        #[case] expected: bool,
    ) {
        let (last, now) = last_and_now;
        assert_eq!(
            should_poll("a", &view(focused), last, now, 30_000),
            expected
        );
    }
}
