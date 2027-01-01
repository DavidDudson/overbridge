//! The real process boundary of `pr reply|resolve`: `gh`, the workspace's claims and the PR's bundle.

use ob_forge::{CiRuns, Forge};
use ob_prlist::Bots;
use ob_proto::state_view::StateError;
use ob_workitem::{Cli as _, Proc};
use std::collections::BTreeSet;
use std::time::Duration;

use ob_cli::stack::{cover, read_stacks};
use ob_cli::{Env, Git};
use ob_tickets::Said;

use super::Host;
use super::facts::Held;
use crate::Server;
use crate::gh::claims;
use crate::pr_context::{Answer, answer_for};
use crate::pr_target::Refusal;
use ob_ghcli::{GhOut, gh_run, gh_run_within};

/// Twenty attachments of 10 MB each on a slow uplink.
const UPLOAD_LIMIT: Duration = Duration::from_secs(600);

pub(crate) struct Real<'real> {
    pub bots: Bots,
    pub env: &'real Env,
    pub git: &'real dyn Git,
    pub server: &'real dyn Server,
    pub runs: CiRuns,
    pub forge: Forge,
}

fn repos_table(env: &Env) -> Option<toml::Table> {
    let text = std::fs::read_to_string(env.root.join("repos.toml")).ok()?;

    toml::from_str::<toml::Table>(&text)
        .ok()?
        .remove("repos")?
        .try_into()
        .ok()
}

/// The registered repo whose remote is GitHub `slug` (case-insensitive), if any.
pub(crate) fn repo_by_slug(env: &Env, slug: &str) -> Option<String> {
    let want = slug.to_lowercase();

    repos_table(env)?
        .keys()
        .find(|name| registered_slug(env, name).is_some_and(|found| found.to_lowercase() == want))
        .cloned()
}

/// GitHub `owner/name` of a registered repo, none when it is not registered or not on GitHub.
pub(crate) fn registered_slug(env: &Env, name: &str) -> Option<String> {
    let repos = repos_table(env)?;

    let url = repos.get(name)?.as_table()?.get("url")?.as_str()?;

    url.parse::<ob_ids::GithubRepo>()
        .ok()
        .map(|repo| repo.to_string())
}

/// Whether a registered repo is named `name`, so `pr <name>` is not the built-in subcommand.
pub(crate) fn shadowed(env: &Env, name: &str) -> bool {
    repos_table(env).is_some_and(|repos| repos.contains_key(name))
}

impl Host for Real<'_> {
    fn gh(&self, args: &[&str]) -> GhOut {
        gh_run(None, args)
    }

    fn publishable(&self, slug: &str, fields: &[(&str, &str)]) -> Result<(), String> {
        crate::private::fields(&self.env.root, Some(slug), fields)
    }

    fn publishable_file(&self, slug: &str, path: &str) -> Result<(), String> {
        crate::private::file(&self.env.root, slug, std::path::Path::new(path))
    }

    fn tracker(&self, argv: &[&str]) -> Said {
        let Some((program, rest)) = argv.split_first() else {
            return Said::default();
        };
        let ran = Proc(&self.env.root).run(program, rest);

        Said {
            ok: ran.ok,
            stdout: ran.stdout,
            stderr: ran.stderr,
        }
    }

    fn upload(&self, args: &[&str]) -> GhOut {
        gh_run_within(None, args, UPLOAD_LIMIT)
    }

    fn held(&self, ws: &str) -> Result<Vec<Held>, Refusal> {
        let mut held = Vec::new();

        let claimed = claims(self.env, ws).map_err(|why| Refusal::new(why.to_string()))?;

        for (repo, branch, pr) in claimed.unwrap_or_default() {
            let Some(slug) = registered_slug(self.env, &repo) else {
                continue;
            };
            let bare = self.env.root.join(".bare").join(format!("{repo}.git"));
            let stacks = read_stacks(&bare)
                .ok_or_else(|| Refusal::new(format!("could not read the stacks of {repo}")))?;
            let current = self.git.head(&self.env.root.join(ws).join(&repo));
            let covered = cover(&stacks, &[branch.as_deref(), Some(current.as_str())], &[pr]);

            held.push(Held {
                slug,
                prs: covered.prs,
                branches: covered.branches.into_iter().collect::<BTreeSet<_>>(),
            });
        }

        Ok(held)
    }

    fn is_review(&self, ws: &str) -> Result<bool, StateError> {
        crate::state::is_review(&self.env.meta(), ws)
    }

    fn refresh(&self, slug: &str, pr: u64) -> String {
        let said = |note: &str| format!("context of {slug}#{pr} {note}");

        match answer_for(
            (self.env, self.bots),
            (self.server, self.runs, self.forge),
            slug,
            pr,
            true,
        ) {
            Answer::Bundle { stale, .. } if stale != Some(true) => said("refreshed"),
            Answer::Bundle { note, .. } => said(&format!(
                "not refreshed: {}",
                note.unwrap_or_else(|| "stale".to_owned())
            )),
            Answer::Missing { reason } => said(&format!("not refreshed: {reason}")),
        }
    }
}
