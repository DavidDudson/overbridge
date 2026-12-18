//! `item create|edit`: each write is the exact `gh` or `jira` command line the TypeScript provider ran, recorded here as the
//! contract. The programs are the process boundary, so a recorder answers in their place.

use std::cell::RefCell;

use ob_cli::{Env, GitCli};
use pretty_assertions::assert_eq;
use rstest::rstest;

use super::pm::Ran;
use super::{Cli, Refusal, Seams, run};
use crate::{Exit, Io, NoServer};

const GITHUB: &str = "version: 1\nproject-management:\n  name: github\n  project: acme/app\n  tech-debt: label:debt\n";
const GITHUB_PARENT: &str =
    "version: 1\nproject-management:\n  name: github\n  project: acme/app\n  tech-debt: '7'\n";
const JIRA: &str = "version: 1\nproject-management:\n  name: jira\n  project: ENG\n  url: https://x.atlassian.net/\n  issue-type: Story\n";

/// Answers each call with the first reply whose key starts the joined command line, and records every call.
struct Recorder {
    replies: Vec<(&'static str, Ran)>,
    calls: RefCell<Vec<String>>,
}

fn said(stdout: &str) -> Ran {
    Ran {
        ok: true,
        stdout: stdout.to_owned(),
        stderr: String::new(),
    }
}

fn failed(stderr: &str) -> Ran {
    Ran {
        ok: false,
        stdout: String::new(),
        stderr: stderr.to_owned(),
    }
}

impl Cli for Recorder {
    fn run(&self, program: &str, args: &[&str]) -> Ran {
        let line = format!("{program} {}", args.join(" "));
        let reply = self
            .replies
            .iter()
            .find(|(key, _)| line.starts_with(key))
            .map(|(_, ran)| ran.clone());

        self.calls.borrow_mut().push(line);

        reply.unwrap_or_else(|| said(""))
    }
}

/// What `item <args>` printed and exited with, and the command lines it ran.
fn item(
    config: &str,
    args: &[&str],
    replies: Vec<(&'static str, Ran)>,
    file: Option<&str>,
) -> (Exit, String, String, Vec<String>) {
    let scratch = tempfile::tempdir().unwrap();
    let dir = scratch.path().canonicalize().unwrap();
    let recorder = Recorder {
        replies,
        calls: RefCell::new(Vec::new()),
    };
    let text = file.map(str::to_owned);
    let read = move |_: &str| text.clone().ok_or_else(|| Refusal("no file".to_owned()));
    let env = Env {
        cwd: dir.clone(),
        root: dir.join("root"),
        name: None,
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());

    std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&dir)
        .status()
        .unwrap();
    std::fs::write(dir.join("overbridge.yml"), config).unwrap();
    let exit = run(
        &env,
        &GitCli,
        Seams {
            cli: Some(&recorder),
            facts: None,
            read: Some(&read),
            server: &NoServer,
        },
        args,
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
    );

    (
        exit,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
        recorder.calls.into_inner(),
    )
}

#[rstest]
#[case::github(
    GITHUB,
    &["create", "--title", "Add it", "--body", "Why", "--label", "a", "--label", "b"],
    vec![("gh issue create", said("https://github.com/acme/app/issues/15\n"))],
    r#"{"id":"15","title":"Add it","url":"https://github.com/acme/app/issues/15"}"#,
    &["gh issue create -R acme/app --title Add it --body Why --label a --label b"],
)]
#[case::github_parent(
    GITHUB,
    &["create", "--title", "T", "--body", "B", "--parent", "#3"],
    vec![
        ("gh issue create", said("https://github.com/acme/app/issues/15")),
        ("gh api repos/acme/app/issues/15", said("9001")),
    ],
    r#"{"id":"15","title":"T","url":"https://github.com/acme/app/issues/15"}"#,
    &[
        "gh issue create -R acme/app --title T --body B",
        "gh api repos/acme/app/issues/15 -q .id",
        "gh api -X POST repos/acme/app/issues/3/sub_issues -F sub_issue_id=9001",
    ],
)]
#[case::github_tech_debt_label(
    GITHUB,
    &["create", "--title", "T", "--body", "B", "--tech-debt"],
    vec![("gh issue create", said("https://github.com/acme/app/issues/16"))],
    r#"{"id":"16","title":"T","url":"https://github.com/acme/app/issues/16"}"#,
    &["gh issue create -R acme/app --title T --body B --label debt"],
)]
#[case::github_tech_debt_parent(
    GITHUB_PARENT,
    &["create", "--title", "T", "--body", "B", "--tech-debt"],
    vec![
        ("gh issue create", said("https://github.com/acme/app/issues/17")),
        ("gh api repos/acme/app/issues/17", said("42")),
    ],
    r#"{"id":"17","title":"T","url":"https://github.com/acme/app/issues/17"}"#,
    &[
        "gh issue create -R acme/app --title T --body B",
        "gh api repos/acme/app/issues/17 -q .id",
        "gh api -X POST repos/acme/app/issues/7/sub_issues -F sub_issue_id=42",
    ],
)]
#[case::jira(
    JIRA,
    &["create", "--title", "T", "--body", "B", "--label", "x", "--parent", "5"],
    vec![("jira issue create", said("created\nhttps://x.atlassian.net/browse/ENG-9\n"))],
    r#"{"id":"ENG-9","title":"T","url":"https://x.atlassian.net/browse/ENG-9"}"#,
    &["jira issue create -p ENG -t Story -s T -b B --no-input -l x -P ENG-5"],
)]
#[case::github_edit(
    GITHUB,
    &["edit", "#12", "--body", "New"],
    vec![],
    "",
    &["gh issue edit 12 -R acme/app --body New"],
)]
#[case::jira_edit(
    JIRA,
    &["edit", "eng-5", "--body", "New"],
    vec![],
    "",
    &["jira issue edit ENG-5 -b New --no-input"],
)]
fn writes_run_the_command_lines_typescript_ran(
    #[case] config: &str,
    #[case] args: &[&str],
    #[case] replies: Vec<(&'static str, Ran)>,
    #[case] printed: &str,
    #[case] calls: &[&str],
) {
    let (exit, out, err, ran) = item(config, args, replies, None);

    assert_eq!((exit, err), (Exit::Code(0), String::new()));
    assert_eq!(
        out,
        if printed.is_empty() {
            String::new()
        } else {
            format!("{printed}\n")
        }
    );
    assert_eq!(ran, calls);
}

#[test]
fn a_body_file_is_read_through_the_reader() {
    let (exit, _, _, ran) = item(
        GITHUB,
        &["edit", "12", "--body-file", "-"],
        vec![],
        Some("from file\n"),
    );

    assert_eq!(exit, Exit::Code(0));
    assert_eq!(ran, ["gh issue edit 12 -R acme/app --body from file\n"]);
}

#[rstest]
#[case::no_title(GITHUB, &["create", "--body", "B"], vec![], "overbridge item create: --title is required")]
#[case::no_body(GITHUB, &["create", "--title", "T"], vec![], "pass --body or --body-file (use - for stdin)")]
#[case::edit_no_id(GITHUB, &["edit", "--body", "B"], vec![], "overbridge item edit: an item id is required")]
#[case::create_failed(
    GITHUB,
    &["create", "--title", "T", "--body", "B"],
    vec![("gh issue create", failed("boom"))],
    "github: creating the issue failed: boom"
)]
#[case::no_url(
    GITHUB,
    &["create", "--title", "T", "--body", "B"],
    vec![("gh issue create", said("done"))],
    "github: gh created an issue but printed no issue URL: done"
)]
#[case::link_failed(
    GITHUB,
    &["create", "--title", "T", "--body", "B", "--parent", "3"],
    vec![
        ("gh issue create", said("https://github.com/acme/app/issues/15")),
        ("gh api repos/acme/app/issues/15", failed("no")),
    ],
    "github: created https://github.com/acme/app/issues/15 but could not attach it to #3: no"
)]
#[case::edit_failed(GITHUB, &["edit", "12", "--body", "B"], vec![("gh issue edit", failed("nope"))], "github: updating #12 failed: nope")]
#[case::jira_no_key(
    JIRA,
    &["create", "--title", "T", "--body", "B"],
    vec![("jira issue create", said("created"))],
    "jira: jira-cli created a ticket but printed no key: created"
)]
fn a_failed_write_says_why_and_exits_1(
    #[case] config: &str,
    #[case] args: &[&str],
    #[case] replies: Vec<(&'static str, Ran)>,
    #[case] message: &str,
) {
    let (exit, out, err, _) = item(config, args, replies, None);

    assert_eq!((exit, out), (Exit::Code(1), String::new()));
    assert_eq!(err, format!("overbridge: {message}\n"));
}
