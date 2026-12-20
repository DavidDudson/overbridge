//! The `[sidebar]` motion setting: what it names, and what a bad value does.

#[cfg(test)]
mod cases {
    use ob_sidebar::{Motion, Pace};
    use ob_sidebar_run::pace_of;
    use pretty_assertions::assert_eq;

    const BAD_MOTION: &str = "repos.toml: sidebar.motion must be one of \"off\", \"while-active\"";
    const BAD_FRAME: &str =
        "repos.toml: sidebar.frame-ms must be a whole number of milliseconds above 0";

    const BOTH_BAD: &str = "repos.toml: sidebar.motion must be one of \"off\", \"while-active\"; repos.toml: sidebar.frame-ms must be a whole number of milliseconds above 0";

    /// A name, the file's text, the motion and frame the pane takes, and why a value was not taken.
    type Case = (
        &'static str,
        Option<&'static str>,
        Motion,
        f64,
        Option<&'static str>,
    );

    #[test]
    fn each_setting_gives_its_pace_and_a_bad_one_runs_still_with_a_reason() {
        let cases: [Case; 9] = [
            ("no file", None, Motion::WhileActive, 1000.0, None),
            (
                "no table",
                Some("[keys]\n"),
                Motion::WhileActive,
                1000.0,
                None,
            ),
            (
                "off",
                Some("[sidebar]\nmotion = \"off\"\n"),
                Motion::Off,
                1000.0,
                None,
            ),
            (
                "named",
                Some("[sidebar]\nmotion = \"while-active\"\n"),
                Motion::WhileActive,
                1000.0,
                None,
            ),
            (
                "frame",
                Some("[sidebar]\nframe-ms = 250\n"),
                Motion::WhileActive,
                250.0,
                None,
            ),
            (
                "unknown",
                Some("[sidebar]\nmotion = \"always\"\n"),
                Motion::Off,
                1000.0,
                Some(BAD_MOTION),
            ),
            (
                "not text",
                Some("[sidebar]\nmotion = true\n"),
                Motion::Off,
                1000.0,
                Some(BAD_MOTION),
            ),
            (
                "zero frame",
                Some("[sidebar]\nframe-ms = 0\n"),
                Motion::WhileActive,
                1000.0,
                Some(BAD_FRAME),
            ),
            (
                "both bad",
                Some("[sidebar]\nmotion = \"x\"\nframe-ms = 0\n"),
                Motion::Off,
                1000.0,
                Some(BOTH_BAD),
            ),
        ];

        for (name, text, motion, frame_ms, fault) in cases {
            let (pace, said) = pace_of(text);

            assert_eq!(pace, Pace { motion, frame_ms }, "{name}");
            assert_eq!(said.as_deref(), fault, "{name}");
        }
    }
}
