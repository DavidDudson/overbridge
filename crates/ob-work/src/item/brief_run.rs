//! `overbridge item brief <id> [--fresh]`: the process side of [`super::brief()`]. The GitHub reads go to the server's
//! `POST /gh/read` (the shared cache), else a store of this process alone.

use std::path::Path;

use ob_cli::Env;
use ob_gh::{GhReply, GhRequest, parse_reply, read_locally};
use serde_json::{Value, json};

use super::brief::{Claim, Facts, Inputs, Stopped, Unique, build};
use super::pm::{Cli, Provider, Settings};
use super::{Refusal, refuse};
use crate::{Exit, Io, Server};

/// The usage line of `item brief`.
pub(super) const USAGE: &str = "usage: overbridge item brief <id> [--fresh]   the item, comments, lineage, PRs, claim and branch as one JSON document";

/// The real reads of a brief.
pub(super) struct World<'run> {
    pub dir: &'run Path,
    pub env: &'run Env,
    pub server: &'run dyn Server,
}

fn git_out(dir: &Path, args: &[&str]) -> Option<String> {
    crate::git::run(dir, args)
}

impl Facts for World<'_> {
    fn ask(&self, request: &GhRequest) -> Result<GhReply, Refusal> {
        let served = self
            .server
            .post("/gh/read", &request.to_body())
            .filter(|(status, _)| *status == 200)
            .and_then(|(_, body)| parse_reply(&body).ok());

        if let Some(reply) = served {
            return Ok(reply);
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|why| Refusal(why.to_string()))?;

        runtime.block_on(read_locally(request)).map_err(Refusal)
    }

    fn branches(&self) -> Vec<String> {
        git_out(
            self.dir,
            &[
                "for-each-ref",
                "--format=%(refname:short)",
                "refs/heads",
                "refs/remotes/origin",
            ],
        )
        .map_or_default(|text| {
            text.split('\n')
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect()
        })
    }

    fn claims(&self) -> Vec<Claim> {
        let Some(state) = std::fs::read_to_string(self.env.meta().join("state.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        else {
            return Vec::new();
        };
        let Some(workspaces) = state.get("workspaces").and_then(Value::as_object) else {
            return Vec::new();
        };

        workspaces
            .iter()
            .flat_map(|(ws, held)| {
                held.get("repos")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flatten()
                    .filter_map(|(repo, claim)| {
                        let branch = claim.get("branch").and_then(Value::as_str)?;

                        (!branch.is_empty()).then(|| Claim {
                            ws: ws.clone(),
                            repo: repo.clone(),
                            branch: branch.to_owned(),
                        })
                    })
            })
            .collect()
    }

    fn ahead(&self, branch: &str) -> Option<u64> {
        let base = git_out(
            self.dir,
            &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
        )
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "origin/main".to_owned());
        let remote = format!("refs/remotes/origin/{branch}");
        let target = if git_out(self.dir, &["rev-parse", "--verify", "--quiet", &remote]).is_some()
        {
            format!("origin/{branch}")
        } else {
            branch.to_owned()
        };
        let count = git_out(
            self.dir,
            &["rev-list", "--count", &format!("{base}..{target}")],
        )?;

        count.parse().ok()
    }
}

/// What `item brief` runs over.
pub(super) struct Setup<'run> {
    pub dir: &'run Path,
    pub config: &'run Value,
    pub cli: &'run dyn Cli,
    pub facts: &'run dyn Facts,
    pub own: Option<String>,
}

/// `item brief`: the brief as one line of JSON, exit 1 when a step failed.
pub(super) fn run(setup: Setup<'_>, (id, fresh): (&str, bool), io: &mut Io<'_>) -> Exit {
    let Setup {
        dir,
        config,
        cli,
        facts,
        own,
    } = setup;
    let dir_text = dir.to_string_lossy();
    let Some(block) = config.get("projectManagement") else {
        return print(
            io,
            &json!({"ok": false, "step": "item", "error": format!("{dir_text}: no project-management in overbridge.yml"), "done": [], "next": "overbridge config show"}),
            false,
        );
    };
    let provider = Settings::from_json(block)
        .ok_or_else(|| format!("{dir_text}: no project-management in overbridge.yml"))
        .and_then(|settings| Provider::new(settings, cli).map_err(|why| why.0));
    let provider = match provider {
        Ok(found) => found,
        Err(message) => return refuse(io, &message),
    };
    let inputs = Inputs {
        slug: crate::gh::slug_of_dir(dir),
        own,
        fresh,
        unique: Unique::of(config.pointer("/branch/unique").and_then(Value::as_str)),
        now_ms: io.now_ms,
    };

    match build(id, &provider, facts, &inputs) {
        Ok(brief) => print(io, &brief, true),
        Err(Stopped::Other(message)) => refuse(io, &message),
        Err(failed) => failed
            .json()
            .map_or(Exit::Code(1), |failure| print(io, &failure, false)),
    }
}

fn print(io: &mut Io<'_>, value: &Value, ok: bool) -> Exit {
    if writeln!(io.out, "{value}").is_err() {
        return Exit::Code(1);
    }

    Exit::Code(i32::from(!ok))
}
