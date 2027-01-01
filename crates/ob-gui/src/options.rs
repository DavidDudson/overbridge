#[expect(clippy::struct_excessive_bools, reason = "independent env switches")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) exit_after_first_frame: bool,
    pub(crate) report_first_frame: bool,
    /// Holds the window open this long after it settles, then prints the render counts on stderr and quits.
    pub(crate) idle_seconds: Option<u64>,
    /// After the idle hold, opens every workspace in turn this many times and prints what each round cost.
    pub(crate) visit_rounds: u32,
    /// Off by default: it keeps a thread looking at the file, which a window used for work does not need.
    pub(crate) watch_theme: bool,
    /// Prints a `frame` line on stderr for every render, which a scripted run waits on.
    pub(crate) report_frames: bool,
}

/// Set to anything but empty or `0`.
pub(crate) fn is_on(value: Option<String>) -> bool {
    value.is_some_and(|text| !text.is_empty() && text != "0")
}

impl Options {
    pub(crate) fn from_lookup(value: impl Fn(&str) -> Option<String>) -> Self {
        Self {
            exit_after_first_frame: is_on(value("OB_GUI_EXIT")),
            report_first_frame: is_on(value("OB_GUI_BENCH")),
            idle_seconds: value("OB_GUI_IDLE_SECONDS").and_then(|text| text.trim().parse().ok()),
            visit_rounds: value("OB_GUI_VISIT_ROUNDS")
                .and_then(|text| text.trim().parse().ok())
                .unwrap_or(0),
            watch_theme: is_on(value("OB_GUI_THEME_WATCH")),
            report_frames: is_on(value("OB_GUI_FRAMES")),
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
