//! `item create|edit|comment|reopen`: pins each write's exact `gh` or `jira` command line; a recorder stands in for the programs (process boundary).

use std::cell::RefCell;

use ob_env::Env;
use ob_git::worktree::Cli as GitCli;
use pretty_assertions::assert_eq;
use rstest::rstest;

use super::pm::Ran;
use super::{Cli, Refusal, Seams, run};
use ob_cmd::{Exit, Io, NoServer, Server};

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
    item_on(&NoServer, config, args, replies, file)
}

fn item_on(
    server: &dyn Server,
    config: &str,
    args: &[&str],
    replies: Vec<(&'static str, Ran)>,
    file: Option<&str>,
) -> (Exit, String, String, Vec<String>) {
    item_telling((server, None), config, args, replies, file)
}

fn item_telling(
    (server, on_filed): (&dyn Server, Option<&crate::OnFiled<'_>>),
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
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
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
            server,
            on_filed,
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
    r#"{"id":"15","title":"Add it","url":"https://github.com/acme/app/issues/15","note":"If filing was your whole task, run cleanup_mark once every ticket you were asked for is filed (reason \"ticket filed\", items every id you filed, this one is 15). Not if you were asked for anything else, or changes are uncommitted or unpushed, a task is open or a question waits on the user."}"#,
    &["gh issue create -R acme/app --title Add it --body Why --label a --label b"],
)]
#[case::github_parent(
    GITHUB,
    &["create", "--title", "T", "--body", "B", "--parent", "#3"],
    vec![
        ("gh issue create", said("https://github.com/acme/app/issues/15")),
        ("gh api repos/acme/app/issues/15", said("9001")),
    ],
    r#"{"id":"15","title":"T","url":"https://github.com/acme/app/issues/15","note":"If filing was your whole task, run cleanup_mark once every ticket you were asked for is filed (reason \"ticket filed\", items every id you filed, this one is 15). Not if you were asked for anything else, or changes are uncommitted or unpushed, a task is open or a question waits on the user."}"#,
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
    r#"{"id":"16","title":"T","url":"https://github.com/acme/app/issues/16","note":"If filing was your whole task, run cleanup_mark once every ticket you were asked for is filed (reason \"ticket filed\", items every id you filed, this one is 16). Not if you were asked for anything else, or changes are uncommitted or unpushed, a task is open or a question waits on the user."}"#,
    &["gh issue create -R acme/app --title T --body B --label debt"],
)]
#[case::github_tech_debt_parent(
    GITHUB_PARENT,
    &["create", "--title", "T", "--body", "B", "--tech-debt"],
    vec![
        ("gh issue create", said("https://github.com/acme/app/issues/17")),
        ("gh api repos/acme/app/issues/17", said("42")),
    ],
    r#"{"id":"17","title":"T","url":"https://github.com/acme/app/issues/17","note":"If filing was your whole task, run cleanup_mark once every ticket you were asked for is filed (reason \"ticket filed\", items every id you filed, this one is 17). Not if you were asked for anything else, or changes are uncommitted or unpushed, a task is open or a question waits on the user."}"#,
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
    r#"{"id":"ENG-9","title":"T","url":"https://x.atlassian.net/browse/ENG-9","note":"If filing was your whole task, run cleanup_mark once every ticket you were asked for is filed (reason \"ticket filed\", items every id you filed, this one is ENG-9). Not if you were asked for anything else, or changes are uncommitted or unpushed, a task is open or a question waits on the user."}"#,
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
#[case::github_edit_all(
    GITHUB,
    &["edit", "12", "--title", "N", "--add-label", "a,b", "--remove-label", "c", "--add-assignee", "kim", "--remove-assignee", "lee"],
    vec![],
    "",
    &["gh issue edit 12 -R acme/app --title N --add-label a --add-label b --remove-label c --add-assignee kim --remove-assignee lee"],
)]
#[case::jira_edit_all(
    JIRA,
    &["edit", "5", "--title", "N", "--add-label", "a", "--remove-label", "c", "--add-assignee", "kim"],
    vec![],
    "",
    &["jira issue edit ENG-5 -s N -l a -l -c --no-input", "jira issue assign ENG-5 kim"],
)]
#[case::jira_unassign(
    JIRA,
    &["edit", "5", "--remove-assignee", "kim"],
    vec![("jira issue view", said(r#"{"fields":{"assignee":{"displayName":"Kim"}}}"#))],
    "",
    &["jira issue view ENG-5 --raw", "jira issue assign ENG-5 x"],
)]
#[case::jira_unassign_someone_else(
    JIRA,
    &["edit", "5", "--remove-assignee", "lee"],
    vec![("jira issue view", said(r#"{"fields":{"assignee":{"displayName":"Kim"}}}"#))],
    "",
    &["jira issue view ENG-5 --raw"],
)]
#[case::jira_unassign_me(
    JIRA,
    &["edit", "5", "--remove-assignee", "@me"],
    vec![
        ("jira me", said("kim@example.com")),
        ("jira issue view", said(r#"{"fields":{"assignee":{"emailAddress":"kim@example.com"}}}"#)),
    ],
    "",
    &["jira me", "jira issue view ENG-5 --raw", "jira issue assign ENG-5 x"],
)]
#[case::jira_assign_me(
    JIRA,
    &["edit", "5", "--add-assignee", "@me"],
    vec![("jira me", said("kim@example.com"))],
    "",
    &["jira me", "jira issue assign ENG-5 kim@example.com"],
)]
#[case::github_comment(
    GITHUB,
    &["comment", "#12", "--body", "Hi"],
    vec![],
    "",
    &["gh issue comment 12 -R acme/app --body Hi"],
)]
#[case::jira_comment(
    JIRA,
    &["comment", "eng-5", "--body", "Hi"],
    vec![],
    "",
    &["jira issue comment add --no-input -- ENG-5 Hi"],
)]
#[case::github_comment_bullet(
    GITHUB,
    &["comment", "12", "--body", "- done"],
    vec![],
    "",
    &["gh issue comment 12 -R acme/app --body - done"],
)]
#[case::github_reopen(
    GITHUB,
    &["reopen", "12"],
    vec![],
    "",
    &["gh issue reopen 12 -R acme/app"],
)]
#[case::jira_reopen(
    JIRA,
    &["reopen", "5", "--status", "Backlog"],
    vec![],
    "",
    &["jira issue move ENG-5 Backlog"],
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

#[rstest]
#[case::done(
    GITHUB,
    &["close", "12", "--done"],
    vec![("gh issue view 12 -R acme/app --json state", said("OPEN"))],
    r#"{"ok":true,"id":"12","url":"https://github.com/acme/app/issues/12","closed":true,"commented":false}"#,
    &["gh issue view 12 -R acme/app --json state -q .state", "gh issue close 12 -R acme/app"],
)]
#[case::done_already(
    GITHUB,
    &["close", "#12", "--done"],
    vec![("gh issue view 12 -R acme/app --json state", said("CLOSED"))],
    r##"{"ok":true,"id":"#12","url":"https://github.com/acme/app/issues/12","closed":false,"commented":false}"##,
    &["gh issue view 12 -R acme/app --json state -q .state"],
)]
#[case::partial(
    GITHUB,
    &["close", "12", "--partial"],
    vec![],
    r#"{"ok":true,"id":"12","url":"https://github.com/acme/app/issues/12","closed":false,"commented":true}"#,
    &[
        "gh issue view 12 -R acme/app --json comments -q .comments[].body",
        "gh issue comment 12 -R acme/app --body Partly done.",
    ],
)]
#[case::partial_repeat(
    GITHUB,
    &["close", "12", "--partial"],
    vec![("gh issue view 12 -R acme/app --json comments", said("hi\n Partly done. \n"))],
    r#"{"ok":true,"id":"12","url":"https://github.com/acme/app/issues/12","closed":false,"commented":false}"#,
    &["gh issue view 12 -R acme/app --json comments -q .comments[].body"],
)]
#[case::gap_filed_under_the_parent(
    GITHUB,
    &["close", "12", "--done", "--gap", "## Left over\nmore"],
    vec![
        ("gh api repos/acme/app/issues/12", said(r#"{"parent_issue_url":"https://api.github.com/repos/Acme/app/issues/3"}"#)),
        ("gh issue create", said("https://github.com/acme/app/issues/20")),
        ("gh api repos/acme/app/issues/20", said("9001")),
        ("gh issue view 12 -R acme/app --json state", said("OPEN")),
    ],
    r#"{"ok":true,"id":"12","url":"https://github.com/acme/app/issues/12","closed":true,"commented":false,"gap":{"id":"20","url":"https://github.com/acme/app/issues/20","existed":false}}"#,
    &[
        r#"gh issue list -R acme/app --state all --limit 5 --search "[overbridge-gap-of: 12]" in:body --json number,title,url,body"#,
        "gh api repos/acme/app/issues/12",
        "gh issue create -R acme/app --title Left over --body ## Left over\nmore\n\nFollow-up to https://github.com/acme/app/issues/12.\n\n[overbridge-gap-of: 12]",
        "gh api repos/acme/app/issues/20 -q .id",
        "gh api -X POST repos/acme/app/issues/3/sub_issues -F sub_issue_id=9001",
        "gh issue view 12 -R acme/app --json state -q .state",
        "gh issue close 12 -R acme/app",
    ],
)]
#[case::gap_in_another_repo_has_no_parent(
    GITHUB,
    &["close", "12", "--partial", "--gap", "rest"],
    vec![
        ("gh api repos/acme/app/issues/12", said(r#"{"parent_issue_url":"https://api.github.com/repos/other/app/issues/3"}"#)),
        ("gh issue create", said("https://github.com/acme/app/issues/21")),
    ],
    r#"{"ok":true,"id":"12","url":"https://github.com/acme/app/issues/12","closed":false,"commented":true,"gap":{"id":"21","url":"https://github.com/acme/app/issues/21","existed":false}}"#,
    &[
        r#"gh issue list -R acme/app --state all --limit 5 --search "[overbridge-gap-of: 12]" in:body --json number,title,url,body"#,
        "gh api repos/acme/app/issues/12",
        "gh issue create -R acme/app --title rest --body rest\n\nFollow-up to https://github.com/acme/app/issues/12.\n\n[overbridge-gap-of: 12]",
        "gh issue view 12 -R acme/app --json comments -q .comments[].body",
        "gh issue comment 12 -R acme/app --body Partly done. The rest: https://github.com/acme/app/issues/21",
    ],
)]
#[case::gap_found_by_its_marker(
    GITHUB,
    &["close", "12", "--partial", "--gap", "rest"],
    vec![(
        "gh issue list",
        said(r#"[{"number":9,"title":"x","url":"https://github.com/acme/app/issues/9","body":"no"},{"number":22,"title":"T","url":"https://github.com/acme/app/issues/22","body":"a [overbridge-gap-of: 12] b"}]"#),
    )],
    r#"{"ok":true,"id":"12","url":"https://github.com/acme/app/issues/12","closed":false,"commented":true,"gap":{"id":"22","url":"https://github.com/acme/app/issues/22","existed":true}}"#,
    &[
        r#"gh issue list -R acme/app --state all --limit 5 --search "[overbridge-gap-of: 12]" in:body --json number,title,url,body"#,
        "gh issue view 12 -R acme/app --json comments -q .comments[].body",
        "gh issue comment 12 -R acme/app --body Partly done. The rest: https://github.com/acme/app/issues/22",
    ],
)]
#[case::jira(
    JIRA,
    &["close", "eng-5", "--done"],
    vec![("jira issue view ENG-5 --raw", said(r#"{"fields":{"status":{"statusCategory":{"key":"indeterminate"}}}}"#))],
    r#"{"ok":true,"id":"eng-5","url":"https://x.atlassian.net/browse/ENG-5","closed":true,"commented":false}"#,
    &["jira issue view ENG-5 --raw", "jira issue move ENG-5 Done"],
)]
#[case::jira_partial_gap(
    JIRA,
    &["close", "5", "--partial", "--gap", "rest"],
    vec![
        ("jira issue list", said(r#"[{"key":"ENG-8","fields":{"summary":"S"}},{"key":"ENG-9","fields":{"summary":"G"}}]"#)),
        ("jira issue view ENG-8 --raw", said("nothing")),
        ("jira issue view ENG-9 --raw", said("has [overbridge-gap-of: 5]")),
    ],
    r#"{"ok":true,"id":"5","url":"https://x.atlassian.net/browse/ENG-5","closed":false,"commented":true,"gap":{"id":"ENG-9","url":"https://x.atlassian.net/browse/ENG-9","existed":true}}"#,
    &[
        r#"jira issue list --jql project = ENG AND text ~ "\"[overbridge-gap-of: 5]\"" --raw"#,
        "jira issue view ENG-8 --raw",
        "jira issue view ENG-9 --raw",
        "jira issue view ENG-5 --comments 50 --plain",
        "jira issue comment add ENG-5 Partly done. The rest: https://x.atlassian.net/browse/ENG-9 --no-input",
    ],
)]
fn close_runs_each_step_once(
    #[case] config: &str,
    #[case] args: &[&str],
    #[case] replies: Vec<(&'static str, Ran)>,
    #[case] printed: &str,
    #[case] calls: &[&str],
) {
    let (exit, out, err, ran) = item(config, args, replies, None);

    assert_eq!((exit, err), (Exit::Code(0), String::new()));
    assert_eq!(out, format!("{printed}\n"));
    assert_eq!(ran, calls);
}

#[rstest]
#[case::close_failed_after_the_gap(
    &["close", "12", "--done", "--gap", "it's left"],
    None,
    vec![
        ("gh issue list", said(r#"[{"number":22,"title":"T","url":"https://github.com/acme/app/issues/22","body":"[overbridge-gap-of: 12]"}]"#)),
        ("gh issue close", failed("HTTP 403")),
    ],
    r#"{"ok":false,"step":"close","done":["gap"],"error":"github: closing #12 failed: HTTP 403","next":"overbridge item close 12 --done --gap 'it'\\''s left'"}"#,
)]
#[case::gap_failed_first(
    &["close", "12", "--partial", "--gap-file", "-"],
    Some("rest\n"),
    vec![("gh issue list", failed("rate limited"))],
    r#"{"ok":false,"step":"gap","done":[],"error":"github: searching for '[overbridge-gap-of: 12]' failed: rate limited","next":"overbridge item close 12 --partial --gap-file -"}"#,
)]
#[case::not_an_issue_number(
    &["close", "abc", "--done"],
    None,
    vec![],
    r#"{"ok":false,"step":"close","done":[],"error":"github: 'abc' is not an issue number","next":"overbridge item close abc --done"}"#,
)]
fn a_stopped_close_prints_where_and_how_to_rerun(
    #[case] args: &[&str],
    #[case] file: Option<&str>,
    #[case] replies: Vec<(&'static str, Ran)>,
    #[case] printed: &str,
) {
    let (exit, out, err, _) = item(GITHUB, args, replies, file);

    assert_eq!((exit, err), (Exit::Code(1), String::new()));
    assert_eq!(out, format!("{printed}\n"));
}

#[rstest]
#[case::no_id(&["close", "--done"], "overbridge item close: an item id is required")]
#[case::neither(&["close", "1"], "overbridge item close: pass exactly one of --done or --partial")]
#[case::both(&["close", "1", "--done", "--partial"], "overbridge item close: pass exactly one of --done or --partial")]
#[case::two_gaps(&["close", "1", "--done", "--gap", "a", "--gap-file", "b"], "overbridge item close: pass --gap or --gap-file, not both")]
#[case::empty_gap(&["close", "1", "--done", "--gap", "  "], "overbridge item close: the gap is empty. Leave --gap out to file none")]
fn a_bad_close_request_changes_nothing(#[case] args: &[&str], #[case] message: &str) {
    let (exit, out, err, ran) = item(GITHUB, args, vec![], None);

    assert_eq!((exit, out, ran.len()), (Exit::Code(1), String::new(), 0));
    assert_eq!(err, format!("overbridge: {message}\n"));
}

#[rstest]
#[case::plain("Handle it", "Handle it")]
#[case::heading("\n\n## Heading\nbody", "Heading")]
#[case::windows("first\r\nsecond", "first")]
#[case::long(&"x".repeat(100), &format!("{}...", "x".repeat(77)))]
fn a_gap_title_is_its_first_line(#[case] gap: &str, #[case] title: &str) {
    assert_eq!(super::close::gap_title(gap), title);
}

#[rstest]
#[case::plain("12", "[overbridge-gap-of: 12]")]
#[case::hash("#12", "[overbridge-gap-of: 12]")]
#[case::jira("eng-5", "[overbridge-gap-of: ENG-5]")]
fn a_gap_marker_names_its_item(#[case] id: &str, #[case] marker: &str) {
    assert_eq!(super::close::gap_marker(id), marker);
}

/// Records each path posted to the server.
#[derive(Default)]
struct Posted(std::sync::Mutex<Vec<String>>);

impl Server for Posted {
    fn post(&self, path: &str, _body: &str) -> Option<(u16, String)> {
        self.0.lock().unwrap().push(path.to_owned());
        None
    }
}

#[rstest]
#[case::edit(GITHUB, &["edit", "12", "--body", "B"], vec![], &["/gh/invalidate?repo=acme/app&numbers=12"])]
#[case::comment(GITHUB, &["comment", "12", "--body", "B"], vec![], &["/gh/invalidate?repo=acme/app&numbers=12"])]
#[case::reopen(GITHUB, &["reopen", "#12"], vec![], &["/gh/invalidate?repo=acme/app&numbers=12"])]
#[case::close(GITHUB, &["close", "12", "--done"], vec![], &["/gh/invalidate?repo=acme/app&numbers=12"])]
#[case::create_under_a_parent(
    GITHUB,
    &["create", "--title", "T", "--body", "B", "--parent", "3"],
    vec![
        ("gh issue create", said("https://github.com/acme/app/issues/15")),
        ("gh api repos/acme/app/issues/15", said("9001")),
    ],
    &["/gh/invalidate?repo=acme/app&numbers=3,15"],
)]
#[case::failed_edit(GITHUB, &["edit", "12", "--body", "B"], vec![("gh issue edit", failed("no"))], &["/gh/invalidate?repo=acme/app&numbers=12"])]
#[case::a_read(GITHUB, &["view", "12"], vec![], &[])]
#[case::jira_is_not_cached(JIRA, &["comment", "5", "--body", "B"], vec![], &[])]
fn a_write_drops_the_cached_reads_of_what_it_changed(
    #[case] config: &str,
    #[case] args: &[&str],
    #[case] replies: Vec<(&'static str, Ran)>,
    #[case] posted: &[&str],
) {
    let server = Posted::default();

    item_on(&server, config, args, replies, None);

    assert_eq!(*server.0.lock().unwrap(), posted);
}

#[rstest]
#[case::no_such_issue(
    "GraphQL: Could not resolve to an issue or pull request with the number of 7. (repository.issue)",
    "7: not found"
)]
#[case::rate_limit(
    "GraphQL: API rate limit exceeded",
    "7: could not read from github: GraphQL: API rate limit exceeded"
)]
#[case::silent_failure("", "7: could not read from github: it failed and said nothing")]
fn only_a_missing_issue_reads_as_not_found(#[case] stderr: &str, #[case] want: &str) {
    let (_exit, out, err, _calls) = item(
        GITHUB,
        &["view", "7"],
        vec![("gh issue view", failed(stderr))],
        None,
    );

    assert!(format!("{out}{err}").contains(want), "{out}{err}");
}

#[rstest]
#[case::free(
    r#"{"assignees":[{"login":"lee"}],"state":"OPEN"}"#,
    true,
    &["gh issue view 12 -R acme/app --json assignees,state", "gh issue edit 12 -R acme/app --add-assignee @me"]
)]
#[case::already_held(r#"{"assignees":[{"login":"Kim"}],"state":"OPEN"}"#, false, &["gh issue view 12 -R acme/app --json assignees,state"])]
#[case::closed(r#"{"assignees":[],"state":"CLOSED"}"#, false, &["gh issue view 12 -R acme/app --json assignees,state"])]
fn assigning_adds_only_a_missing_user_to_an_open_issue(
    #[case] issue: &'static str,
    #[case] wrote: bool,
    #[case] ran: &[&str],
) {
    let cli = Recorder {
        replies: vec![("gh issue view", said(issue))],
        calls: RefCell::default(),
    };
    let settings =
        super::Settings::from_json(&serde_json::json!({"name": "github", "project": "acme/app"}));
    let provider = super::Provider::new(settings.unwrap(), &cli).unwrap();

    let added = provider.assign_issue("12", "kim").unwrap();

    assert_eq!(added, wrote);
    assert_eq!(cli.calls.into_inner(), ran);
}

#[rstest]
#[case::stable(false, None, "ENG-5", false)]
#[case::next_major(true, None, "fix-the-login", true)]
#[case::configured(false, Some("{id}-{title}"), "ENG-5-fix-the-login", true)]
fn a_jira_workspace_is_named_from_the_title_by_default_on_the_next_major(
    #[case] next_major: bool,
    #[case] template: Option<&str>,
    #[case] name: &str,
    #[case] reads: bool,
) {
    let cli = Recorder {
        replies: vec![(
            "jira issue view ENG-5",
            said(r#"{"fields":{"summary":"Fix the login"}}"#),
        )],
        calls: RefCell::default(),
    };
    let settings = super::Settings::from_json(
        &serde_json::json!({"name": "jira", "project": "ENG", "workspace": template}),
    );
    let provider = super::Provider::new(settings.unwrap(), &cli).unwrap();

    assert_eq!(provider.workspace_name("5", "app", None, next_major), name);
    assert_eq!(!cli.calls.into_inner().is_empty(), reads);
}

#[test]
fn a_status_write_adds_the_issue_to_the_board_first() {
    let board = r#"{"data":{"repository":{"issue":{"id":"I_1","projectItems":{"nodes":[]}}},"repositoryOwner":{"projectV2":{"id":"P_1","field":{"id":"F_1","options":[{"id":"O_1","name":"In Progress"}]}}}}}"#;
    let cli = Recorder {
        replies: vec![
            ("gh api graphql -f query=query(", said(board)),
            (
                "gh api graphql -f query=mutation($project:ID!,$content",
                said(r#"{"data":{"addProjectV2ItemById":{"item":{"id":"IT_1"}}}}"#),
            ),
            (
                "gh api graphql -f query=mutation($project:ID!,$item",
                said("{}"),
            ),
        ],
        calls: RefCell::default(),
    };
    let settings =
        super::Settings::from_json(&serde_json::json!({"name": "github", "project": "acme/app"}));
    let provider = super::Provider::new(settings.unwrap(), &cli).unwrap();

    super::pm::set_status(&provider, "12", "acme/3", "in progress").unwrap();

    let sent: Vec<String> = cli
        .calls
        .into_inner()
        .iter()
        .filter_map(|line| {
            line.split_once("}} -f ")
                .map(|(_, fields)| fields.to_owned())
        })
        .collect();
    assert_eq!(
        sent.last().map(String::as_str),
        Some("project=P_1 -f item=IT_1 -f field=F_1 -f option=O_1")
    );
}

#[test]
fn a_filed_item_prints_what_it_joined() {
    let joined = |filed: &crate::Filed<'_>| {
        Some(format!(
            "{} {} under {}",
            filed.id,
            filed.title,
            filed.parent.unwrap_or_default()
        ))
    };
    let (_, out, _, _) = item_telling(
        (&NoServer, Some(&joined)),
        GITHUB,
        &["create", "--title", "T", "--body", "B", "--parent", "3"],
        vec![
            (
                "gh issue create",
                said("https://github.com/acme/app/issues/15"),
            ),
            ("gh api repos/acme/app/issues/15", said("9001")),
        ],
        None,
    );
    let printed: serde_json::Value = serde_json::from_str(out.trim()).unwrap();

    assert_eq!(printed["armada"], "15 T under 3");
}
