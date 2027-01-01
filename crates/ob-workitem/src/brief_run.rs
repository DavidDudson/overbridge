//! `overbridge item brief <id> [--fresh]`: the process side of [`super::brief()`]. GitHub reads use the
//! server's `POST /gh/read` (shared cache), else a store of this process alone.

use std::path::Path;

use ob_env::Env;
use ob_gh::{GhReply, GhRequest, parse_reply, read_locally};
use ob_proto::state_view::{self, Record, StateError, Workspaces};
use serde_json::{Value, json};

use super::brief::{Claim, Facts, Inputs, Stopped, Unique, build};
use super::pm::{Cli, ItemProviders, Provider, Settings};
use super::{Refusal, refuse};
use ob_cmd::{Exit, Io, Server};

/// The usage line of `item brief`.
pub(super) const USAGE: &str = "usage: overbridge item brief <id> [--fresh]   the item, comments, lineage, PRs, claim and branch as one JSON document";

/// The real reads of a brief.
pub(super) struct World<'run> {
    pub dir: &'run Path,
    pub env: &'run Env,
    pub server: &'run dyn Server,
}

fn git_out(dir: &Path, args: &[&str]) -> Option<String> {
    ob_git::git_text(dir, args, super::GIT_LIMIT)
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

        runtime
            .block_on(read_locally(request))
            .map_err(|why| Refusal(why.to_string()))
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

    fn claims(&self) -> Result<Vec<Claim>, StateError> {
        let Some(state) =
            state_view::read(std::fs::read_to_string(self.env.meta().join("state.json")))?
        else {
            return Ok(Vec::new());
        };
        let claims = Workspaces::of(&state)?
            .all()?
            .into_iter()
            .map(claims_of)
            .collect::<Result<Vec<_>, _>>()?;

        Ok(claims.concat())
    }
}

/// The claims of one workspace that name a branch.
fn claims_of(record: Record<'_>) -> Result<Vec<Claim>, StateError> {
    record
        .claims()?
        .into_iter()
        .filter_map(|claim| {
            claim
                .branch()
                .map(|branch| {
                    let branch = branch.filter(|name| !name.is_empty())?;

                    Some(Claim {
                        ws: record.name().to_owned(),
                        repo: claim.repo().to_owned(),
                        branch: branch.to_owned(),
                    })
                })
                .transpose()
        })
        .collect()
}

/// What `item brief` runs over.
pub(super) struct Setup<'run> {
    pub dir: &'run Path,
    pub config: &'run Value,
    pub items: ItemProviders,
    pub cli: &'run dyn Cli,
    pub facts: &'run dyn Facts,
    pub own: Option<String>,
    pub repo: Option<String>,
}

/// `item brief`: the brief as one line of JSON, exit 1 when a step failed.
pub(super) fn run(setup: Setup<'_>, (id, fresh): (&str, bool), io: &mut Io<'_>) -> Exit {
    let Setup {
        dir,
        config,
        items,
        cli,
        facts,
        own,
        repo,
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
        .and_then(|settings| Provider::new(settings, cli, items).map_err(|why| why.0));
    let provider = match provider {
        Ok(found) => found,
        Err(message) => return refuse(io, &message),
    };
    let inputs = Inputs {
        slug: ob_cmd::slug_of_dir(dir),
        own,
        repo,
        fresh,
        unique: Unique::of(config.pointer("/branch/unique").and_then(Value::as_str)),
        owner_wide: config
            .pointer("/projectManagement/prScope")
            .and_then(Value::as_str)
            == Some("owner"),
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
