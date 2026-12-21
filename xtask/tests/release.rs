//! `cargo xtask release-next`, run as the release workflow runs it: the log on stdin, the version on stdout.

use std::io::Write as _;
use std::process::{Command, Stdio};

use rstest::rstest;

fn release_next(tag: &str, log: &str) -> Result<(i32, String), std::io::Error> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["release-next", tag])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(log.as_bytes())?;
    }

    let out = child.wait_with_output()?;

    Ok((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    ))
}

#[rstest]
#[case::fix("fix(guard): x\n\0", "1.2.4\n")]
#[case::perf("perf: faster\0", "1.2.4\n")]
#[case::feat("feat(ui): y\0", "1.3.0\n")]
#[case::bang("refactor(api)!: drop it\0", "2.0.0\n")]
#[case::note("fix: z\n\nBREAKING CHANGE: gone\0", "2.0.0\n")]
#[case::bullet_note("fix: z\n\n* BREAKING CHANGE: gone\0", "2.0.0\n")]
#[case::largest_wins("fix: a\0feat: b\0chore: c\0", "1.3.0\n")]
#[case::chore("chore: bump\0docs: words\0test: more\0", "")]
#[case::merge("Merge branch 'main' into x\0", "")]
#[case::free_text("update things\0", "")]
#[case::note_in_prose("chore: x\n\nthis is not a BREAKING CHANGE: line\0", "")]
#[case::empty("", "")]
fn the_log_decides_the_version(
    #[case] log: &str,
    #[case] want: &str,
) -> Result<(), std::io::Error> {
    assert_eq!(release_next("v1.2.3", log)?, (0, want.to_owned()));

    Ok(())
}

#[rstest]
#[case("1.2.3")]
#[case("v1.2")]
#[case("v1.2.3.4")]
#[case("v1.x.3")]
fn a_malformed_last_tag_is_refused(#[case] tag: &str) -> Result<(), std::io::Error> {
    assert_eq!(release_next(tag, "feat: a\0")?, (2, String::new()));

    Ok(())
}
