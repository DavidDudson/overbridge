//! The hint that new internal errors appeared.

#[cfg(test)]
mod cases {
    use ob_sidebar_run::ErrorHint;
    use pretty_assertions::assert_eq;

    const NOW: f64 = 100_000_000.0;

    fn line(at: f64, count: u32) -> String {
        format!(
            "{{\"kind\":\"engine-error\",\"at\":{at},\"fp\":\"f\",\"component\":\"c\",\"message\":\"m\",\"count\":{count}}}\n"
        )
    }

    fn meta_with(lines: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().join("engine-errors");

        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("@engine.jsonl"), lines).expect("errors");

        dir
    }

    #[test]
    fn counts_the_errors_after_the_last_look_and_the_last_day() {
        let old = NOW - 90_000_000.0;
        let dir =
            meta_with(&[line(old, 9), line(NOW - 5_000.0, 2), line(NOW - 1_000.0, 1)].concat());
        let mut hint = ErrorHint::new(dir.path(), Box::new(|| NOW));

        assert_eq!(
            hint.read().as_deref(),
            Some("3 new internal errors: overbridge history --by errors, or the Stats errors view")
        );
        std::fs::write(
            dir.path().join("engine-errors.seen"),
            format!("{}", NOW - 2_000.0),
        )
        .expect("seen");
        assert_eq!(
            hint.read().as_deref(),
            Some("1 new internal error: overbridge history --by errors, or the Stats errors view")
        );
        std::fs::write(dir.path().join("engine-errors.seen"), format!("{NOW}")).expect("seen");
        assert_eq!(hint.read(), None);
    }

    #[test]
    fn no_error_file_means_no_hint() {
        let dir = tempfile::tempdir().expect("tempdir");

        assert_eq!(ErrorHint::new(dir.path(), Box::new(|| NOW)).read(), None);
    }
}
