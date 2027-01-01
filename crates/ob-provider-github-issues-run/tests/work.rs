//! The work list reads of this provider, through the engine's plan and board reads.

#![expect(clippy::unwrap_used, reason = "a test fails by panicking")]

use ob_provider_github_issues_run::WORK;
use ob_refresh::worklist_board::{Columns, Ctx, Out, Runner, Scope, parse_project};
use ob_refresh::worklist_port::{ProjectBlock, RepoBoard, Source};
use ob_refresh::worklist_refresh::{Board, Read, board_sources, read_board};
use ob_refresh::worklist_values::Values;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn repo_board(url: &str, project: &str, worklist_project: Option<&str>) -> RepoBoard {
    RepoBoard {
        repo: "a".to_owned(),
        url: url.to_owned(),
        pm: Some(ProjectBlock {
            name: "github".to_owned(),
            project: project.to_owned(),
            url: None,
            jql: None,
            scope: None,
            worklist_project: worklist_project.map(str::to_owned),
            statuses: None,
            join: true,
        }),
        columns: Columns::new(),
    }
}

#[rstest::rstest]
#[case::bad_remote(
    repo_board("elsewhere", "nope", None),
    0,
    "a: cannot tell the GitHub repo from elsewhere"
)]
#[case::bad_worklist_project(
    repo_board("git@github.com:acme/a.git", "x", Some("acme/two")),
    1,
    "a: bad worklist-project acme/two"
)]
fn a_repo_it_cannot_fully_plan_gets_a_note(
    #[case] board: RepoBoard,
    #[case] reads: usize,
    #[case] note: &str,
) {
    let (sources, notes) = board_sources(&[WORK], &[board]).unwrap();

    assert_eq!((sources.len(), notes), (reads, vec![note.to_owned()]));
}

#[test]
fn the_cache_key_digests_the_text_earlier_builds_did() {
    let (sources, _) = board_sources(
        &[WORK],
        &[repo_board("git@github.com:acme/a.git", "acme/a", None)],
    )
    .unwrap();

    assert_eq!(
        format!("{:?}", sources[0]),
        "Github { repo: \"a\", slug: \"acme/a\", columns: {}, scope: None, project: None, list_pulls: false, join: true }"
    );
}

#[test]
fn a_reply_of_the_wrong_shape_fails_its_source_with_a_note_and_keeps_its_repo_for_last_good_rows() {
    struct Odd;

    impl Runner for Odd {
        fn run(&self, _: &[String]) -> Out {
            Out {
                ok: true,
                stdout: r#"{"data":{"repository":{"issues":{"nodes":[{"number":1}]}}}}"#.to_owned(),
                stderr: String::new(),
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let values = Values::new(dir.path());
    let ctx = Ctx {
        bots: ob_prlist::Bots(&[]),
        runner: &Odd,
        values: &values,
        vars: &|_| None,
        now: &|| 0,
    };
    let source = Source::Repo {
        provider: &WORK,
        repo: "app".to_owned(),
        slug: "acme/app".to_owned(),
        columns: Columns::new(),
        scope: Some(Scope::All),
        project: None,
        list_pulls: false,
        join: true,
    };
    let read = read_board(&ctx, &Board::from(source), true);

    assert_eq!(
        (read.rows, read.notes, read.failed),
        (
            vec![],
            vec!["app: unexpected reply shape".to_owned()],
            vec!["app".to_owned()]
        )
    );
}

#[test]
fn a_failed_hierarchy_read_keeps_the_board_rows() {
    struct Down;

    impl Runner for Down {
        fn run(&self, cmd: &[String]) -> Out {
            let graphql = cmd.iter().any(|arg| arg == "graphql");

            Out {
                ok: !graphql,
                stdout: r#"{"items":[{"status":"Todo","content":{"type":"Issue","number":5,"repository":"acme/app"}}]}"#
                    .to_owned(),
                stderr: "502".to_owned(),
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
    let source = Source::Repo {
        provider: &WORK,
        repo: "app".to_owned(),
        slug: "acme/app".to_owned(),
        columns: Columns::new(),
        scope: None,
        project: parse_project("acme/3", None, None),
        list_pulls: false,
        join: true,
    };
    let read = read_board(&ctx, &Board::from(source), true);

    assert_eq!(
        (read.rows.len(), read.failed, read.partial),
        (
            1,
            vec![],
            vec!["app: github: reading acme/app failed: 502".to_owned()]
        )
    );
}

#[derive(Clone, Copy)]
struct Chain {
    walk_fails: bool,
}

impl Runner for Chain {
    fn run(&self, cmd: &[String]) -> Out {
        let line = cmd.join(" ");
        let node = |number| json!({"number":number,"url":format!("u{number}"),"state":"OPEN","repository":{"nameWithOwner":"acme/app"}});
        let (ok, reply) = if line.contains("fragment I on Issue") {
            (true, json!({"i1":{"blocking":{"nodes":[node(2)]}}}))
        } else if line.contains("i2:issue(number:2){url blocking") {
            (
                !self.walk_fails,
                json!({"i2":{"url":"u2","blocking":{"nodes":[node(3)]}}}),
            )
        } else if line.contains("i3:issue(number:3){url blocking") {
            (true, json!({"i3":{"url":"u3","blocking":{"nodes":[]}}}))
        } else {
            return Out {
                ok: true,
                stdout: json!({"data":{"repository":{"issues":{"pageInfo":{"hasNextPage":false},"nodes":[
                    {"number":1,"title":"a","url":"u1","updatedAt":"t","projectItems":{"nodes":[]},
                     "labels":{"nodes":[]},"blockedBy":{"nodes":[]}}
                ]}}}})
                .to_string(),
                stderr: String::new(),
            };
        };

        Out {
            ok,
            stdout: json!({"data":{"repository":reply}}).to_string(),
            stderr: if ok {
                String::new()
            } else {
                "API rate limit exceeded".to_owned()
            },
        }
    }
}

fn read_chain(runner: Chain, facts: bool) -> Read {
    let dir = tempfile::tempdir().unwrap();
    let values = Values::new(dir.path());
    let ctx = Ctx {
        bots: ob_prlist::Bots(&[]),
        runner: &runner,
        values: &values,
        vars: &|_| None,
        now: &|| 0,
    };
    let source = Source::Repo {
        provider: &WORK,
        repo: "app".to_owned(),
        slug: "acme/app".to_owned(),
        columns: Columns::new(),
        scope: Some(Scope::All),
        project: None,
        list_pulls: false,
        join: true,
    };

    read_board(&ctx, &Board::from(source), facts)
}

#[rstest::rstest]
#[case::whole_chain(Chain { walk_fails: false }, true, vec![wait("u1", "u2"), wait("u2", "u3")], vec![], vec![])]
#[case::paused(Chain { walk_fails: false }, false, vec![], vec!["app"], vec![])]
#[case::rate_limited(
    Chain { walk_fails: true },
    true,
    vec![wait("u1", "u2")],
    vec!["app"],
    vec!["app: reading the blocked tickets of acme/app failed: API rate limit exceeded".to_owned()]
)]
fn blocked_tickets_are_followed_outside_the_list_behind_the_gate(
    #[case] runner: Chain,
    #[case] facts: bool,
    #[case] waits: Vec<Value>,
    #[case] stale: Vec<&str>,
    #[case] partial: Vec<String>,
) {
    let read = read_chain(runner, facts);

    assert_eq!(
        (read.waits, read.stale_waits, read.partial),
        (
            waits,
            stale.into_iter().map(str::to_owned).collect::<Vec<_>>(),
            partial
        )
    );
}

fn wait(from: &str, to: &str) -> Value {
    json!({"repo":"app","blocker":from,"blocked":to})
}
