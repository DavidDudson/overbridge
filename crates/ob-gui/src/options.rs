/// What the environment asks of this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent environment flags, not a state"
)]
pub(crate) struct Options {
    /// Quit once the first frame is presented.
    pub(crate) exit_after_first_frame: bool,
    /// Print the time to the first frame on stderr.
    pub(crate) report_first_frame: bool,
    /// Hold the window open this many seconds after it settles, then print its render counts on stderr and quit.
    pub(crate) idle_seconds: Option<u64>,
    /// Reload the `OB_GUI_THEME` file when it is saved. Off by default: it keeps a thread that looks at the file, which a
    /// window used for work has no need of.
    pub(crate) watch_theme: bool,
    /// Hold every animation still. GPUI does not read the desktop's setting on Linux.
    pub(crate) reduce_motion: bool,
}

/// A flag is on when it is set to anything but nothing or `0`.
fn is_on(value: Option<String>) -> bool {
    value.is_some_and(|text| !text.is_empty() && text != "0")
}

impl Options {
    /// Reads the flags through `value`, so tests need no real environment.
    pub(crate) fn from_lookup(value: impl Fn(&str) -> Option<String>) -> Self {
        Self {
            exit_after_first_frame: is_on(value("OB_GUI_EXIT")),
            report_first_frame: is_on(value("OB_GUI_BENCH")),
            idle_seconds: value("OB_GUI_IDLE_SECONDS").and_then(|text| text.trim().parse().ok()),
            watch_theme: is_on(value("OB_GUI_THEME_WATCH")),
            reduce_motion: is_on(value("OB_GUI_REDUCE_MOTION")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flag_is_on_unless_unset_empty_or_zero() {
        let cases = [
            (None, false),
            (Some(""), false),
            (Some("0"), false),
            (Some("1"), true),
            (Some("yes"), true),
        ];
        for (raw, want) in cases {
            let options = Options::from_lookup(|name| {
                (name == "OB_GUI_EXIT")
                    .then(|| raw.map(str::to_owned))
                    .flatten()
            });
            assert_eq!(options.exit_after_first_frame, want, "OB_GUI_EXIT={raw:?}");
            assert!(!options.report_first_frame, "the other flag stays off");
        }
    }

    #[test]
    fn reduced_motion_is_its_own_flag() {
        let options = Options::from_lookup(|name| {
            (name == "OB_GUI_REDUCE_MOTION").then(|| "1".to_owned())
        });

        assert!(options.reduce_motion);
        assert!(!options.watch_theme);
    }

    #[test]
    fn the_idle_hold_is_a_whole_number_of_seconds() {
        let cases = [
            (None, None),
            (Some("60"), Some(60)),
            (Some(" 5 "), Some(5)),
            (Some("soon"), None),
            (Some("-1"), None),
        ];
        for (raw, want) in cases {
            let options = Options::from_lookup(|name| {
                (name == "OB_GUI_IDLE_SECONDS")
                    .then(|| raw.map(str::to_owned))
                    .flatten()
            });
            assert_eq!(options.idle_seconds, want, "OB_GUI_IDLE_SECONDS={raw:?}");
        }
    }
}
