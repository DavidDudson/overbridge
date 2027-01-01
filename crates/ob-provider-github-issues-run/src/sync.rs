//! The tracker sync's port over GitHub Issues and a Projects board, run through `gh` in the claim's worktree, or at
//! the root once that is gone.

use ob_env::Env;
use ob_git::worktree::Cli as GitCli;
use ob_refresh::gh_facts;
use ob_refresh::worklist_values::Values;
use ob_workitem::{
    Cli as _, Edit, Proc, Provider, Refusal, Settings, StatusWrite, SyncProvider, SyncTarget,
};
use serde_json::{Value, json};

use crate::board::set_status;
use crate::issues;
use crate::items::{ITEMS, edit};

pub const SYNC: SyncProvider = SyncProvider {
    name: "github",
    tickets: false,
    slug,
    assign,
    unassign,
    open,
    status,
    // config gives a repo's issues no fields or labels to fill
    fill: None,
};

/// Run `work` on the claim's provider.
fn with<Out>(
    target: &SyncTarget<'_>,
    work: impl FnOnce(&Provider<'_>, &Proc<'_>) -> Result<Out, String>,
) -> Result<Out, String> {
    let env: &Env = target.env;
    let worktree = env.root.join(target.ws).join(target.repo);
    let dir = if worktree.is_dir() {
        worktree
    } else {
        env.root.clone()
    };
    let proc = Proc(&dir);
    // without a slug yet, the repo is read from the worktree's own config and remote
    let block = target.slug.map_or_else(
        || {
            ob_config_run::config_get::resolve(env, &GitCli, Some(&dir.to_string_lossy()))
                .and_then(|config| config.get("projectManagement").cloned())
                .unwrap_or(Value::Null)
        },
        |slug| json!({"name": "github", "project": slug}),
    );
    let settings = Settings::from_json(&block)
        .ok_or_else(|| "project-management names no tracker".to_owned())?;
    let provider = Provider::new(settings, &proc, &[ITEMS]).map_err(|refusal| refusal.0)?;

    work(&provider, &proc)
}

fn slug(target: &SyncTarget<'_>) -> Result<String, String> {
    with(target, |provider, _| {
        issues::repo(provider).map_err(|refusal| refusal.0)
    })
}

fn assign(target: &SyncTarget<'_>) -> Result<bool, String> {
    let meta = target.env.meta();
    let now = i64::try_from(target.now_ms).unwrap_or(i64::MAX);

    with(target, |provider, proc| {
        let login = gh_facts::login(
            &Values::new(&meta),
            &|key: &str| std::env::var(key).ok(),
            now,
            |args| {
                let said = proc.run("gh", args);
                said.ok.then_some(said.stdout)
            },
        )
        .ok_or("cannot read your GitHub login")?;

        assign_issue(provider, target.id, &login).map_err(|refusal| refusal.0)
    })
}

fn unassign(target: &SyncTarget<'_>) -> Result<(), String> {
    let removed = Edit {
        remove_assignees: vec!["@me".to_owned()],
        ..Edit::default()
    };

    with(target, |provider, _| {
        edit(provider, target.id, &removed).map_err(|refusal| refusal.0)
    })
}

fn open(target: &SyncTarget<'_>) -> Result<bool, String> {
    with(target, |provider, _| {
        read_issue(provider, target.id)
            .map(|issue| is_open(&issue))
            .map_err(|refusal| refusal.0)
    })
}

fn status(target: &SyncTarget<'_>, option: &str, _later: &[&str]) -> Option<StatusWrite> {
    let board = target.board?.get("project")?.as_str()?;
    let moved = with(target, |provider, _| {
        set_status(provider, target.id, board, option)
            .map(|()| true)
            .map_err(|refusal| refusal.0)
    });

    Some(StatusWrite {
        warning: None,
        moved,
    })
}

/// The issue's `assignees` and `state`.
fn read_issue(provider: &Provider<'_>, id: &str) -> Result<Value, Refusal> {
    let number = provider.normalize(id);
    let repo = issues::repo(provider)?;
    let what = format!("github: reading #{number} failed");
    let said = provider.run(
        "gh",
        &[
            "issue",
            "view",
            &number,
            "-R",
            &repo,
            "--json",
            "assignees,state",
        ],
    );

    serde_json::from_str(&said.stdout)
        .ok()
        .filter(|_| said.ok)
        .ok_or(Refusal(what))
}

fn is_open(issue: &Value) -> bool {
    issue.get("state").and_then(Value::as_str) == Some("OPEN")
}

/// Add `login` to the open issue `id` unless they hold it; whether this call added them.
fn assign_issue(provider: &Provider<'_>, id: &str, login: &str) -> Result<bool, Refusal> {
    let issue = read_issue(provider, id)?;
    let held = issue
        .get("assignees")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|who| who.get("login")?.as_str())
        .any(|name| name.eq_ignore_ascii_case(login));

    if held || !is_open(&issue) {
        return Ok(false);
    }
    let added = Edit {
        add_assignees: vec!["@me".to_owned()],
        ..Edit::default()
    };

    edit(provider, id, &added).map(|()| true)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use ob_workitem::{Cli, Ran};
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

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
            Settings::from_json(&serde_json::json!({"name": "github", "project": "acme/app"}));
        let provider = Provider::new(settings.unwrap(), &cli, &[ITEMS]).unwrap();

        let added = assign_issue(&provider, "12", "kim").unwrap();

        assert_eq!(added, wrote);
        assert_eq!(cli.calls.into_inner(), ran);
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
            Settings::from_json(&serde_json::json!({"name": "github", "project": "acme/app"}));
        let provider = Provider::new(settings.unwrap(), &cli, &[ITEMS]).unwrap();

        set_status(&provider, "12", "acme/3", "in progress").unwrap();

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
}
