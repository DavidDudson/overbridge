//! The points a work list refresh costs: every closing PR is read light, and the detail of a picked
//! open one only once while its row is unchanged.
#[expect(dead_code, reason = "only the cost model is used here")]
mod points;

use std::cell::{Cell, RefCell};

use ob_env::Env;
use ob_git::worktree::Cli;
use ob_refresh::worklist_board::{Out, Runner};
use ob_refresh::worklist_refresh::{Ports, run_with};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

/// Issues on the board; each is closed by one merged and one open PR.
const ISSUES: u64 = 25;

#[derive(Default)]
struct GitHub {
    asked: RefCell<Vec<String>>,
}

fn open_pr(number: u64) -> Value {
    json!({ "number": number.saturating_add(100), "url": "https://github.com/acme/app/pull/1",
        "state": "OPEN", "updatedAt": "2026-01-02T00:00:00Z" })
}

fn reply(query: &str) -> Value {
    let repository = if query.contains("issues(first:100") {
        let nodes: Vec<Value> = (1..=ISSUES)
            .map(|number| {
                json!({ "number": number, "title": "t", "url": format!("https://github.com/acme/app/issues/{number}"),
                    "updatedAt": "2026-01-01T00:00:00Z", "labels": { "nodes": [] }, "blockedBy": { "nodes": [] },
                    "projectItems": { "nodes": [] } })
            })
            .collect();

        json!({ "issues": { "pageInfo": { "hasNextPage": false }, "nodes": nodes } })
    } else if query.contains("fragment I on Issue") {
        (1..=ISSUES)
            .map(|number| {
                let merged = json!({ "number": number, "url": "u", "state": "MERGED",
                    "updatedAt": "2026-01-01T00:00:00Z" });

                (
                    format!("i{number}"),
                    json!({ "assignees": { "nodes": [] }, "blockedBy": { "nodes": [] },
                    "closedByPullRequestsReferences": { "nodes": [merged, open_pr(number)] } }),
                )
            })
            .collect::<serde_json::Map<_, _>>()
            .into()
    } else {
        (1..=ISSUES)
            .map(|number| {
                let pr = open_pr(number);

                (format!("p{}", number.saturating_add(100)), pr)
            })
            .collect::<serde_json::Map<_, _>>()
            .into()
    };

    json!({ "data": { "repository": repository } })
}

impl Runner for GitHub {
    fn run(&self, cmd: &[String]) -> Out {
        let query = cmd.iter().find_map(|arg| arg.strip_prefix("query="));
        let stdout = query.map_or_else(
            || "tester".to_owned(),
            |query| {
                self.asked.borrow_mut().push(query.to_owned());
                reply(query).to_string()
            },
        );

        Out {
            ok: true,
            stdout,
            stderr: String::new(),
        }
    }
}

fn points_of(github: &GitHub) -> Result<Vec<u64>, points::Failure> {
    github
        .asked
        .take()
        .iter()
        .map(|query| points::query_cost(query, 0))
        .collect()
}

#[test]
fn a_second_refresh_reads_no_pr_detail() -> Result<(), points::Failure> {
    let dir = tempfile::tempdir()?;
    std::fs::write(
        dir.path().join("repos.toml"),
        "[repos.app]\nurl = \"git@github.com:acme/app.git\"\ndefault_branch = \"main\"\n",
    )?;
    std::fs::write(
        dir.path().join("config.yml"),
        "version: 1\ngithub-orgs: [acme]\ndefaults:\n  project-management:\n    name: github\n    project: acme/app\n",
    )?;
    let env = Env {
        root: dir.path().to_path_buf(),
        cwd: dir.path().to_path_buf(),
        name: None,
        vocabulary: obd::providers::PROVIDERS.vocabulary(),
    };
    let github = GitHub::default();
    let clock = Cell::new(1_000);
    let rows = RefCell::new(0);
    let refresh = |at: i64, forced: bool| {
        clock.set(at);
        let _ran = run_with(
            &env,
            &Cli,
            &Ports {
                bots: obd::providers::BOTS,
                runner: &github,
                vars: &|_| None,
                now: &|| clock.get(),
                ready: &|| Ok(()),
                forced,
                trackers: obd::providers::WORK,
                hand: &|batch| {
                    let text = batch.to_string();
                    rows.replace(text.matches("\"pr\":{").count());
                    Ok(0)
                },
            },
        );
        (points_of(&github), *rows.borrow())
    };

    let (first, linked) = refresh(1_000, false);
    let (second, held) = refresh(62_000, false);
    let (forced, _) = refresh(63_000, true);

    assert_eq!((linked, held), (25, 25), "every row keeps its PR");
    // board, light batch, then detail only on the first; full PR fields in the batch cost [7, 34]
    assert_eq!(
        (first?, second?),
        (vec![7, 1, 7], vec![7, 1]),
        "points per query"
    );
    assert_eq!(forced?, vec![7, 1, 7], "a forced refresh reads the detail");
    Ok(())
}
