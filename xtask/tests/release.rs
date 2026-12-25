use std::io::Write as _;
use std::process::{Command, Stdio};

use rstest::rstest;

fn release_next(
    mode: &str,
    tag: &str,
    date: &str,
    log: &str,
) -> Result<(i32, String), std::io::Error> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["release-next", mode, tag, date])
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
#[case::fix("fix(guard): x\n\0", true)]
#[case::perf("perf: faster\0", true)]
#[case::fix_among_features("feat: b\0fix: a\0", true)]
// `git log --format=%B%x00` puts a newline after each NUL
#[case::older_commit_as_git_prints_it("chore: bump\n\0\nfix: b\n\0\n", true)]
#[case::note_in_prose("fix: x\n\nthis is not a BREAKING CHANGE: line\0", true)]
#[case::feat("feat(ui): y\0", false)]
#[case::breaking_fix("fix(api)!: drop it\0", false)]
#[case::breaking_note("fix: z\n\nBREAKING CHANGE: gone\0", false)]
#[case::bullet_note("fix: z\n\n* BREAKING CHANGE: gone\0", false)]
#[case::chore("chore: bump\0docs: words\0", false)]
#[case::empty("", false)]
fn only_a_compatible_fix_releases_by_itself(
    #[case] log: &str,
    #[case] releases: bool,
) -> Result<(), std::io::Error> {
    let want = if releases { "2026.12.4\n" } else { "" };

    assert_eq!(
        release_next("auto", "v2026.12.3", "20261226", log)?,
        (0, want.to_owned())
    );

    Ok(())
}

#[rstest]
#[case::feat("feat: y\0", "2026.12.4\n")]
#[case::breaking("feat!: y\0", "2026.12.4\n")]
#[case::chore("chore: bump\0", "2026.12.4\n")]
#[case::nothing_new("", "")]
#[case::only_separators("\n\0\n", "")]
fn a_requested_release_takes_any_commit(
    #[case] log: &str,
    #[case] want: &str,
) -> Result<(), std::io::Error> {
    assert_eq!(
        release_next("any", "v2026.12.3", "20261226", log)?,
        (0, want.to_owned())
    );

    Ok(())
}

#[rstest]
#[case::from_semver("v6.0.2", "20261226", "2026.12.0\n")]
#[case::same_month("v2026.12.9", "20261231", "2026.12.10\n")]
#[case::new_month("v2026.9.4", "20261001", "2026.10.0\n")]
#[case::new_year("v2026.12.4", "20270101", "2027.1.0\n")]
fn the_date_picks_the_number(
    #[case] tag: &str,
    #[case] date: &str,
    #[case] want: &str,
) -> Result<(), std::io::Error> {
    assert_eq!(
        release_next("any", tag, date, "fix: a\0")?,
        (0, want.to_owned())
    );

    Ok(())
}

#[rstest]
#[case::mode("major", "v1.2.3", "20261226")]
#[case::no_v("any", "1.2.3", "20261226")]
#[case::short_tag("any", "v1.2", "20261226")]
#[case::long_tag("any", "v1.2.3.4", "20261226")]
#[case::prerelease_tag("any", "v2026.12.1-nightly.20261226", "20261226")]
#[case::short_date("any", "v1.2.3", "202612")]
#[case::month_13("any", "v1.2.3", "20261301")]
fn bad_input_is_refused(
    #[case] mode: &str,
    #[case] tag: &str,
    #[case] date: &str,
) -> Result<(), std::io::Error> {
    assert_eq!(
        release_next(mode, tag, date, "fix: a\0")?,
        (2, String::new())
    );

    Ok(())
}
