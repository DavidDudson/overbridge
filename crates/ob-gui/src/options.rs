/// What the environment asks of this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Options {
    /// Quit once the first frame is presented.
    pub(crate) exit_after_first_frame: bool,
    /// Print the time to the first frame on stderr.
    pub(crate) report_first_frame: bool,
}

impl Options {
    /// Reads the flags through `is_set`, so tests need no real environment.
    pub(crate) fn from_lookup(is_set: impl Fn(&str) -> bool) -> Self {
        Self {
            exit_after_first_frame: is_set("OB_GUI_EXIT"),
            report_first_frame: is_set("OB_GUI_BENCH"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_flag_is_read_on_its_own() {
        let only_exit = Options::from_lookup(|name| name == "OB_GUI_EXIT");
        let only_bench = Options::from_lookup(|name| name == "OB_GUI_BENCH");
        assert_eq!(
            (
                only_exit.exit_after_first_frame,
                only_exit.report_first_frame
            ),
            (true, false)
        );
        assert_eq!(
            (
                only_bench.exit_after_first_frame,
                only_bench.report_first_frame
            ),
            (false, true)
        );
    }
}
