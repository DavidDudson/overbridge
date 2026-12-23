//! `cargo xtask release-next`, run as the release workflow runs it: the log on stdin, the version on stdout.

use std::io::Write as _;
use std::process::{Command, Stdio};

use rstest::rstest;

fn release_next(tag: &str, log: &str) -> Result<(i32, String), std::io::Error> {
    release_next_with(tag, None, log)
}

fn release_next_with(
    tag: &str,
    manifest: Option<&str>,
    log: &str,
) -> Result<(i32, String), std::io::Error> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["release-next", tag])
        .args(manifest)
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
// `git log --format=%B%x00` puts a newline after each NUL.
#[case::older_commit_as_git_prints_it("chore: bump\n\0\nfeat: b\n\0\n", "1.3.0\n")]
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

/// A manifest ahead of the last tag is the next release, whatever bump the commits ask for; one at or behind it changes nothing.
#[rstest]
#[case::jump_over_fix("2.0.0", "fix: a\0", "2.0.0\n")]
#[case::jump_over_feat("2.0.0", "feat: a\0", "2.0.0\n")]
#[case::jump_needs_a_releasing_commit("2.0.0", "chore: a\0", "")]
#[case::unfinished_release("1.143.0", "chore(release): v1.143.0\0fix: a\0", "1.143.0\n")]
#[case::equal_follows_the_log("1.2.3", "feat: a\0", "1.3.0\n")]
#[case::behind_follows_the_log("1.0.0", "fix: a\0", "1.2.4\n")]
#[case::unreadable_follows_the_log("two", "fix: a\0", "1.2.4\n")]
fn a_manifest_ahead_of_the_tag_is_the_release(
    #[case] manifest: &str,
    #[case] log: &str,
    #[case] want: &str,
) -> Result<(), std::io::Error> {
    assert_eq!(
        release_next_with("v1.2.3", Some(manifest), log)?,
        (0, want.to_owned())
    );

    Ok(())
}
