//! `ob worklist guess` and `levels` refuse a call with no words and say how to call them.

use std::error::Error;

use assert_cmd::Command;
use ob_testkit::temp_dir;
use rstest::rstest;

type Res = Result<(), Box<dyn Error>>;

#[rstest]
#[case::guess(
    "guess",
    "overbridge: usage: overbridge worklist guess <blocked> <blocker> link|not-blocked [<blocked-url> <blocker-url>]\n"
)]
#[case::levels(
    "levels",
    "overbridge: usage: overbridge worklist levels <mapping-json>\n"
)]
fn an_answer_with_no_words_is_refused(#[case] answer: &str, #[case] usage: &str) -> Res {
    let dir = temp_dir()?;

    Command::cargo_bin("ob")?
        .args(["worklist", answer])
        .env("OVERBRIDGE_ROOT", dir.path())
        .env_remove("OVERBRIDGE_NAME")
        .assert()
        .code(1)
        .stderr(usage.to_owned());

    Ok(())
}
