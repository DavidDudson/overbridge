//! The keys `top press` queues for a panel: `<meta>/top-press/<tab>` holds one `<ms> <key>` line per press, and the panel of that tab
//! takes them.

use std::path::Path;

/// A press older than this is dropped, so one made while no panel ran never fires later.
pub(crate) const PRESS_MAX_AGE_MS: u64 = 3_000;

/// The keys a press may carry: a button key of the panel, plus its `r` and `o`.
const PRESS_KEYS: &str = "123456789ipuwcetDCbymro";

/// The keys in `text` that are fresh at `now_ms`.
#[must_use]
pub(crate) fn parse_presses(text: &str, now_ms: u64) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let (at, key) = line.split_once(' ')?;
            let at: u64 = at.parse().ok()?;
            let mut letters = key.chars();
            let letter = letters.next().filter(|_| letters.next().is_none())?;

            (now_ms.saturating_sub(at) <= PRESS_MAX_AGE_MS && PRESS_KEYS.contains(letter))
                .then(|| letter.to_string())
        })
        .collect()
}

/// Take the fresh presses queued for `tab` under `meta`, emptying the queue. A rename claims the file, so two readers never both act on a line.
#[must_use]
pub(crate) fn drain_presses(meta: &Path, tab: &str, now_ms: u64) -> Vec<String> {
    if tab.is_empty() || tab == "." || tab == ".." || tab.contains('/') {
        return Vec::new();
    }
    let file = meta.join("top-press").join(tab);
    let taken = file.with_file_name(format!("{tab}.{}.taken", std::process::id()));

    if std::fs::rename(&file, &taken).is_err() {
        return Vec::new();
    }
    let text = std::fs::read_to_string(&taken).unwrap_or_default();

    // a file that cannot be removed is claimed by our pid and read again by nobody
    drop(std::fs::remove_file(&taken));

    parse_presses(&text, now_ms)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn only_fresh_known_keys_count() {
        let text = "1000 y\n9000 p\n9500 z\n9800 yy\nbad line\n9900 C\n";

        assert_eq!(parse_presses(text, 10_000), vec!["p", "C"]);
    }

    #[test]
    fn a_press_is_kept_at_the_max_age_and_dropped_past_it() {
        let text = "7000 p\n6999 C\n";

        assert_eq!(parse_presses(text, 10_000), vec!["p"]);
    }

    #[test]
    fn the_keys_are_the_ones_ob_life_queues() {
        assert_eq!(PRESS_KEYS, "123456789ipuwcetDCbymro");
    }

    #[test]
    fn a_drain_empties_the_queue() {
        let meta = tempfile::tempdir().expect("tempdir");
        let queue = meta.path().join("top-press");

        std::fs::create_dir_all(&queue).expect("dir");
        std::fs::write(queue.join("w1"), "500 b\n600 m\n").expect("write");

        assert_eq!(drain_presses(meta.path(), "w1", 1_000), vec!["b", "m"]);
        assert_eq!(
            drain_presses(meta.path(), "w1", 1_000),
            Vec::<String>::new()
        );
        assert_eq!(
            std::fs::read_dir(&queue).expect("dir").count(),
            0,
            "no taken file stays behind"
        );
    }

    #[test]
    fn a_tab_name_cannot_leave_the_folder() {
        let meta = tempfile::tempdir().expect("tempdir");

        assert_eq!(drain_presses(meta.path(), "../x", 0), Vec::<String>::new());
    }
}
