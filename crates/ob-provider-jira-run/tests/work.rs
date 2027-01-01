//! The work list reads of this provider, through the engine's plan and board reads.

use ob_provider_jira_run::WORK;
use ob_refresh::worklist_board::{Columns, Ctx, Out, Runner};
use ob_refresh::worklist_port::{ProjectBlock, RepoBoard, Source};
use ob_refresh::worklist_refresh::{Board, board_sources, read_board};
use ob_refresh::worklist_values::Values;
use pretty_assertions::assert_eq;
use serde_json::json;

#[test]
fn repos_on_one_project_share_a_read() {
    let board = |repo: &str, project: &str| RepoBoard {
        repo: repo.to_owned(),
        url: "u".to_owned(),
        pm: Some(ProjectBlock {
            name: "jira".to_owned(),
            project: project.to_owned(),
            url: None,
            jql: None,
            scope: None,
            worklist_project: None,
            statuses: None,
            join: true,
        }),
        columns: Columns::new(),
    };

    let (sources, notes) = board_sources(&[WORK], &[board("a", "eng"), board("b", "ENG")]).unwrap();

    assert_eq!(
        (sources, notes),
        (
            vec![Source::Tickets {
                provider: &WORK,
                project: "ENG".to_owned(),
                repos: vec!["a".to_owned(), "b".to_owned()],
                slugs: vec![],
                filter: None,
                site: None,
                scope: None,
            }],
            vec![]
        )
    );
}

#[test]
fn a_failed_jira_read_keeps_the_projects_last_rows() {
    struct Down;

    impl Runner for Down {
        fn run(&self, _: &[String]) -> Out {
            Out {
                ok: false,
                stdout: String::new(),
                stderr: "HTTP 502".to_owned(),
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let values = Values::new(dir.path());
    let ctx = Ctx {
        bots: ob_prlist::Bots(&[]),
        runner: &Down,
        values: &values,
        vars: &|_| None,
        now: &|| 0,
    };
    let source = Source::Tickets {
        provider: &WORK,
        project: "ENG".to_owned(),
        repos: vec!["app".to_owned()],
        slugs: vec![],
        filter: None,
        site: None,
        scope: None,
    };

    let read = read_board(&ctx, &Board::from(source), true);

    assert_eq!(read.failed, ["app", "ENG"]);
}

#[rstest::rstest]
#[case::github_reads_paused(false, false, vec![], vec![])]
#[case::walk_failed(
    true,
    true,
    vec!["ENG"],
    vec!["ENG: jira: reading the blocked tickets failed: HTTP 502. Check `jira me` works and project-management.worklist-jql is valid JQL".to_owned()]
)]
fn jira_edges_go_stale_only_when_the_walk_fails(
    #[case] walk_fails: bool,
    #[case] facts: bool,
    #[case] stale: Vec<&str>,
    #[case] partial: Vec<String>,
) {
    struct Jira {
        walk_fails: bool,
    }

    impl Runner for Jira {
        fn run(&self, cmd: &[String]) -> Out {
            let walking = cmd.join(" ").contains("key in (");
            let listed = json!([{"key":"ENG-1","fields":{"issueLinks":[{"type":{"name":"Blocks"},"outwardIssue":{"key":"OPS-2"}}]}}]);
            let ok = !(walking && self.walk_fails);
            let found = json!([{"key":"OPS-2","fields":{}}]);

            Out {
                ok,
                stdout: if walking {
                    found.to_string()
                } else {
                    listed.to_string()
                },
                stderr: if ok {
                    String::new()
                } else {
                    "HTTP 502".to_owned()
                },
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let values = Values::new(dir.path());
    let runner = Jira { walk_fails };
    let ctx = Ctx {
        bots: ob_prlist::Bots(&[]),
        runner: &runner,
        values: &values,
        vars: &|_| None,
        now: &|| 0,
    };
    let source = Source::Tickets {
        provider: &WORK,
        project: "ENG".to_owned(),
        repos: vec!["app".to_owned()],
        slugs: vec![],
        filter: None,
        site: None,
        scope: None,
    };

    let read = read_board(&ctx, &Board::from(source), facts);

    assert_eq!(
        (read.waits, read.stale_waits, read.partial),
        (
            vec![json!({"repo":"ENG","blocker":"ENG-1","blocked":"OPS-2"})],
            stale.into_iter().map(str::to_owned).collect::<Vec<_>>(),
            partial
        )
    );
}
