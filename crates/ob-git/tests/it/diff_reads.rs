//! `numstat` and `unified` against a fixture repo, and the numstat parser on literal text.

use std::io;

use crate::support::Fixture;
use ob_git::{Backends, CliGit, Git, GitRead as _, Numstat, parse_numstat};
use pretty_assertions::assert_eq;
use rstest::rstest;

#[rstest]
#[case::empty("", Numstat { files: 0, added: 0, deleted: 0 })]
#[case::two_files("3\t1\ta.ts\n10\t0\tb.ts\n", Numstat { files: 2, added: 13, deleted: 1 })]
#[case::binary_adds_nothing("-\t-\timg.png\n2\t2\tc.ts\n", Numstat { files: 2, added: 2, deleted: 2 })]
#[case::rename("1\t1\told => new\n", Numstat { files: 1, added: 1, deleted: 1 })]
#[case::junk_skipped("hello\n1\tx\tf\n4\t5\tg\n", Numstat { files: 1, added: 4, deleted: 5 })]
fn parses_numstat(#[case] text: &str, #[case] want: Numstat) {
    assert_eq!(parse_numstat(text), want);
}

#[test]
fn reads_a_branch_diff() -> io::Result<()> {
    let fixture = Fixture::new()?;
    let base = fixture.sha()?;
    let git = Git::new(Backends::default(), CliGit::default());

    fixture.write("added.txt", "one\ntwo\nthree\n")?;
    fixture.commit("add a file")?;

    assert_eq!(
        git.numstat(fixture.wt(), &base, None),
        Some(Numstat {
            files: 1,
            added: 3,
            deleted: 0
        })
    );
    assert_eq!(
        git.numstat(fixture.wt(), &base, Some("HEAD")),
        Some(Numstat {
            files: 1,
            added: 3,
            deleted: 0
        })
    );

    let diff = git.unified(fixture.wt(), &base, None).unwrap_or_default();

    assert!(
        diff.starts_with("diff --git a/added.txt b/added.txt\nnew file mode 100644\n"),
        "header: {diff}"
    );
    assert!(diff.ends_with("+one\n+two\n+three\n"), "body: {diff}");

    Ok(())
}

#[test]
fn an_unknown_revision_is_unknown() -> io::Result<()> {
    let fixture = Fixture::new()?;
    let git = Git::new(Backends::default(), CliGit::default());

    assert_eq!(git.numstat(fixture.wt(), "no-such-rev", None), None);
    assert_eq!(git.unified(fixture.wt(), "no-such-rev", None), None);

    Ok(())
}
