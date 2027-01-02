//! The real git, `gh`, config and state behind `ship prepare`.

use ob_prlist::Bots;
use ob_proto::state_view::{Record, StateError, Workspaces};
use ob_provider::Registry;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use ob_cli::env::repo_of;
use ob_cli::stack::{containing, read_stacks};
use ob_cli::{Env, Git};
use ob_config::{Approvals, CommitStyle};
use ob_refresh::gh_facts;
use ob_refresh::worklist_values::Values;
use ob_spawn::Group;
use ob_state::StepRecord;
use ob_ws::{pre_commit_replacement, with_base};
use serde_json::Value;

use super::prepare::{Lookup, Plain, Run, Said, no_pr, prepare};
use super::record::{base_of, ship_facts};
use crate::ship_block::{self, GitTree, PR_FIELDS, ReadError, Reads};
use ob_workitem::{ItemProviders, Proc, Provider, Refusal, Settings};

/// How long one `git` or `gh` call may run.
const LIMIT: Duration = Duration::from_secs(60);

fn spawn(program: &str, dir: &Path, args: &[&str]) -> Said {
    let failed = |why: String| Said {
        ok: false,
        code: None,
        stdout: String::new(),
        stderr: why,
    };
    let mut command = Command::new(program);

    command.args(args).current_dir(dir);
    // `gh` is counted with its outcome, by the caller
    if program != "gh" {
        ob_meter::count_spawn(program, args);
    }

    let Ok(done) = ob_spawn::run(&mut command, &[], LIMIT, Group::Shared) else {
        return failed(format!("{program} could not start"));
    };

    if done.timed_out {
        return failed(format!("{program} timed out after {}s", LIMIT.as_secs()));
    }

    Said {
        ok: done.status.success(),
        code: done.status.code(),
        stdout: text(&done.stdout),
        stderr: text(&done.stderr),
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

/// The lower-cased GitHub owner of `repo`'s remote in `repos.toml`.
fn owner_of(root: &Path, repo: &str) -> Option<String> {
    let text = std::fs::read_to_string(root.join("repos.toml")).ok()?;
    let data: toml::Table = toml::from_str(&text).ok()?;
    let url = data.get("repos")?.get(repo)?.get("url")?.as_str()?;
    let slug = ship_block::slug(url)?;

    slug.split_once('/')
        .map(|(owner, _)| owner.to_ascii_lowercase())
}

/// The default branch of `repo`: its registered one, else what its bare clone's HEAD names; `main` with no repo.
fn default_of(root: &Path, repo: Option<&str>) -> Result<String, Refusal> {
    let Some(name) = repo else {
        return Ok("main".to_owned());
    };
    let text = std::fs::read_to_string(root.join("repos.toml")).unwrap_or_default();
    let data: toml::Table = toml::from_str(&text).unwrap_or_default();
    let spec = data
        .get("repos")
        .and_then(|repos| repos.get(name))
        .ok_or_else(|| {
            Refusal(format!(
                "unknown repo '{name}'. Register it with `overbridge repo add {name} <url>`"
            ))
        })?;

    if let Some(branch) = spec
        .get("default_branch")
        .and_then(toml::Value::as_str)
        .filter(|text| !text.is_empty())
    {
        return Ok(branch.to_owned());
    }
    let bare = root.join(".bare").join(format!("{name}.git"));

    crate::git::run(&bare, &["symbolic-ref", "--short", "HEAD"])
        .ok_or_else(|| Refusal(format!("git symbolic-ref failed in {}", bare.display())))
}

pub(super) struct Real<'run> {
    bots: Bots,
    providers: Registry,
    dir: &'run Path,
    env: &'run Env,
    repo: Option<String>,
    default: String,
    config: Value,
    state: Value,
    provider: Option<Provider<'run>>,
}

impl Real<'_> {
    fn read_blockers(&self, branch: &str, base: &str) -> Vec<String> {
        let gh = |args: &[&str]| {
            let said = Run::gh(self, args);

            if said.ok {
                Ok(said.stdout)
            } else {
                Err(ReadError::Gh(said.why()))
            }
        };
        let Some(slug) = ship_block::base_repo(&gh) else {
            return vec!["could not tell which repo this ships to".to_owned()];
        };
        let at = ship_block::locate(&GitTree, &self.env.root, Some(self.dir), &slug);
        let reads = Reads {
            bots: self.bots,
            gh: &gh,
            tree: &GitTree,
            repo: &slug,
        };
        let pr = match gh(&["pr", "view", "--json", PR_FIELDS]) {
            Ok(reply) => serde_json::from_str::<Value>(&reply)
                .map(Some)
                .map_err(|err| err.to_string()),
            Err(why) if no_pr(&why.to_string()) => Ok(None),
            Err(why) => Err(why.to_string()),
        };
        let open = pr
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .filter(|found| found.get("state").and_then(Value::as_str) == Some("OPEN"));
        let number = open.and_then(|found| found.get("number")?.as_u64());
        let names: Vec<&str> = self
            .repo
            .as_deref()
            .into_iter()
            .chain(slug.rsplit('/').next())
            .collect();
        let findings = self.env.name.as_deref().map_or_else(Vec::new, |ws| {
            ob_findings::undecided(&self.env.meta(), ws, &names, branch, number)
        });
        let heads = ob_git::Git::default()
            .remote_url(self.dir)
            .and_then(|url| ship_block::slug(&url));
        let blockers = match (open, &pr, at.as_ref(), heads.as_deref()) {
            (Some(found), ..) => ship_block::pr_blockers(reads, at.as_ref(), found),
            (None, Err(why), ..) => vec![format!("could not read the PR: {why}")],
            (None, Ok(_), Some(at), Some(heads)) => {
                ship_block::branch_blockers(reads, at, heads, branch, Some(base))
            }
            _ => vec!["could not tell where this ships from".to_owned()],
        };

        ob_findings::refusal(branch, &findings)
            .into_iter()
            .chain(blockers)
            .collect()
    }

    fn workspace(&self) -> Option<Record<'_>> {
        Workspaces::of(&self.state)
            .ok()?
            .find(self.env.name.as_deref()?)
    }

    fn review_ship_pr(&self) -> bool {
        self.config
            .pointer("/review/shipPr")
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    fn close_fully(&self) -> Option<bool> {
        ob_config_run::config_get::resolve(
            self.env,
            &ob_cli::GitCli,
            Some(&self.dir.to_string_lossy()),
        )
        .and_then(|found| ob_config::explicit_close_fully(&found))
    }

    fn approvals(&self) -> Approvals {
        self.env
            .name
            .as_deref()
            .and_then(|name| Approvals::read_marker(&self.env.meta(), name))
            .unwrap_or_default()
    }

    fn watch(&self) -> bool {
        let Ok(layers) =
            ob_config::load_root_layers(&self.env.root.join("config.yml"), self.env.vocabulary)
        else {
            return false;
        };
        let json = layers.to_json();
        let on = json
            .pointer("/watch/enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let orgs: Vec<String> = json
            .get("githubOrgs")
            .and_then(Value::as_array)
            .map_or_default(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_ascii_lowercase)
                    .collect()
            });
        let owner = self
            .repo
            .as_deref()
            .and_then(|repo| owner_of(&self.env.root, repo));

        on && (orgs.is_empty() || owner.is_some_and(|name| orgs.contains(&name)))
    }

    /// Keep what was read for the step list; only a claimed branch says anything of this workspace's work.
    fn note(&self, prepared: &Value) {
        let claimed = prepared.get("claimed").and_then(Value::as_bool) == Some(true);
        let (Some(ws), Some(base)) = (
            self.env.name.as_deref().filter(|_| claimed),
            base_of(prepared),
        ) else {
            return;
        };
        // the working tree counts too: `ship prepare` runs before the commit
        let changed = self.git(&["diff", "--name-only", "--merge-base", &base]);
        let new = self.git(&["ls-files", "--others", "--exclude-standard"]);
        let Some(repo) = prepared.get("repo").and_then(Value::as_str) else {
            return;
        };

        if !changed.ok || !new.ok {
            return;
        }
        let ship = ship_facts(prepared, &format!("{}\n{}", changed.stdout, new.stdout));

        ob_fs::update_progress(&self.env.meta(), ws, |facts| {
            StepRecord::update_in(facts, repo, |held| StepRecord {
                ship: Some(ship),
                ..held
            });
        });
    }

    fn plain(&self) -> Plain {
        Plain {
            repo: self.repo.clone(),
            default_branch: self.default.clone(),
            review_ship_pr: self.review_ship_pr(),
            approvals: self.approvals(),
            close_fully: self.close_fully(),
            commit_style: CommitStyle::from_config(&self.config),
            pr_open: ob_config::pr_open(
                &self.env.root,
                self.env.name.as_deref(),
                self.repo.as_deref(),
                self.env.vocabulary,
            ),
            watch: self.watch(),
        }
    }
}

fn var(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .unwrap_or_default()
}

impl Run for Real<'_> {
    // Unchecked git spawn: `spawn` below time-limits and counts it
    fn git(&self, args: &[&str]) -> Said {
        spawn("git", self.dir, args)
    }

    fn gh(&self, args: &[&str]) -> Said {
        let said = spawn("gh", self.dir, args);
        ob_meter::gh::spawned("gh", args, said.ok, &said.stderr);
        said
    }

    fn pre_commit(&self, base: &str) -> Option<String> {
        let skip = self
            .config
            .pointer("/preCommit/skip")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let run = self
            .config
            .pointer("/preCommit/run")
            .and_then(Value::as_str);

        pre_commit_replacement(self.providers, self.dir, skip, run, &crate::git::run)
            .map(|replacement| with_base(&replacement, base))
    }

    fn viewer(&self) -> Option<String> {
        gh_facts::login(&Values::new(&self.env.meta()), &var, now_ms(), |args| {
            let said = self.gh(args);

            said.ok.then_some(said.stdout)
        })
    }

    fn viewer_permission(&self) -> Said {
        let mut said = None;
        let role = gh_facts::role(
            &Values::new(&self.env.meta()),
            &var,
            now_ms(),
            self.dir,
            |args| {
                let reply = self.gh(args);
                let read = reply.ok.then(|| reply.stdout.clone());
                said = Some(reply);

                read
            },
        );

        match (role, said) {
            (Some(stdout), _) => Said {
                ok: true,
                code: Some(0),
                stdout,
                stderr: String::new(),
            },
            (None, Some(said)) => said,
            (None, None) => self.gh(&gh_facts::ROLE),
        }
    }
}

impl Lookup for Real<'_> {
    fn blockers(&self, branch: &str, base: &str) -> Option<Vec<String>> {
        ob_proc::next_major().then(|| self.read_blockers(branch, base))
    }

    fn local_review(&self, repo: Option<&str>, permission: Option<&str>) -> bool {
        if let Some(name) = repo {
            ob_ws::record_repo_role(&self.env.root, name, permission);
        }
        let repos = self
            .workspace()
            .and_then(Record::repo_names)
            .unwrap_or_default();

        ob_config::needs_local_review(
            &self.env.root,
            self.env.name.as_deref(),
            repos,
            self.env.vocabulary,
        )
    }

    fn claimed_branch(&self, repo: &str) -> Option<String> {
        let claim = self.workspace()?.claim(repo).ok()??;

        claim.branch().ok()?.map(str::to_owned)
    }

    fn claimed_base(&self, repo: &str) -> Option<String> {
        let claim = self.workspace()?.claim(repo).ok()??;

        claim.base().ok()?.map(str::to_owned)
    }

    fn stack_of(&self, branch: &str) -> Option<Vec<String>> {
        let repo = self.repo.as_deref()?;
        let stacks = read_stacks(&self.env.root.join(".bare").join(format!("{repo}.git")))?;

        containing(&stacks, branch).map(|found| {
            found
                .layers
                .iter()
                .map(|layer| layer.branch.clone())
                .collect()
        })
    }

    fn item_from_branch(&self, branch: &str) -> Option<String> {
        self.provider
            .as_ref()
            .map(|provider| provider.id_from_branch(branch))
            .filter(|id| !id.is_empty())
    }

    fn item_title(&self, id: &str) -> Option<String> {
        self.provider.as_ref()?.title(id).ok().flatten()
    }

    fn item_link(&self, id: &str) -> String {
        self.provider
            .as_ref()
            .and_then(|provider| provider.link(id).ok())
            .unwrap_or_default()
    }
}

/// The state, null when there is none. Every claim this workspace holds is readable in it.
fn checked_state(env: &Env) -> Result<Value, StateError> {
    let Some(state) = crate::state::load(&env.meta())? else {
        return Ok(Value::Null);
    };

    let all = Workspaces::of(&state)?;

    if let Some(name) = env.name.as_deref()
        && let Some(record) = all.record(name)?
    {
        for claim in record.claims()? {
            claim.branch()?;
            claim.base()?;
        }
    }

    Ok(state)
}

/// The document for the repo folder of the working directory, as the text to print.
pub(super) fn document(
    env: &Env,
    git: &dyn Git,
    (providers, items): (Registry, ItemProviders),
    bots: Bots,
) -> Result<String, Refusal> {
    let dir: PathBuf = git
        .toplevel(&env.cwd)
        .ok_or_else(|| Refusal("run this from inside a repo worktree".to_owned()))?;
    let repo = repo_of(&env.root, &dir);
    let dir_text = dir.to_string_lossy().into_owned();
    let config = ob_config_run::config_get::resolve(env, git, Some(&dir_text))
        .ok_or_else(|| Refusal(format!("cannot read the config of {dir_text}")))?;
    let proc = Proc(&dir);
    let provider = match config
        .get("projectManagement")
        .and_then(Settings::from_json)
    {
        Some(settings) => Some(Provider::new(settings, &proc, items)?),
        None => None,
    };
    let state = checked_state(env).map_err(|why| Refusal(why.to_string()))?;
    let real = Real {
        bots,
        providers,
        dir: &dir,
        env,
        repo: repo.clone(),
        default: default_of(&env.root, repo.as_deref())?,
        config,
        state,
        provider,
    };

    let prepared = prepare(&real, &real, &real.plain());

    real.note(&prepared);
    Ok(prepared.to_string())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn root_with(repos: &str, config: &str) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();

        std::fs::write(root.path().join("repos.toml"), repos).unwrap();
        std::fs::write(root.path().join("config.yml"), config).unwrap();

        root
    }

    fn real(env: &Env, state: Value) -> Real<'_> {
        Real {
            bots: crate::testkit_bots::BOTS,
            providers: ob_provider::registry![ob_provider_git_hooks::PROVIDER],
            dir: &env.cwd,
            env,
            repo: Some("app".to_owned()),
            default: "main".to_owned(),
            config: json!({}),
            state,
            provider: None,
        }
    }

    fn env_in(root: &Path, name: Option<&str>) -> Env {
        Env {
            root: root.to_path_buf(),
            cwd: root.to_path_buf(),
            name: name.map(str::to_owned),
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        }
    }

    #[test]
    fn the_default_branch_is_the_registered_one_or_the_bare_clones_head() {
        let root = root_with(
            "[repos.app]\nurl = \"u\"\ndefault_branch = \"trunk\"\n[repos.other]\nurl = \"u\"\n",
            "version: 1\n",
        );
        let bare = root.path().join(".bare/other.git");

        std::fs::create_dir_all(&bare).unwrap();
        assert!(
            Command::new("git")
                .args(["init", "-q", "--bare", "-b", "develop"])
                .current_dir(&bare)
                .status()
                .unwrap()
                .success()
        );

        assert_eq!(default_of(root.path(), Some("app")), Ok("trunk".to_owned()));
        assert_eq!(
            default_of(root.path(), Some("other")),
            Ok("develop".to_owned())
        );
        assert_eq!(default_of(root.path(), None), Ok("main".to_owned()));
        assert_eq!(
            default_of(root.path(), Some("gone")),
            Err(Refusal(
                "unknown repo 'gone'. Register it with `overbridge repo add gone <url>`".to_owned()
            ))
        );
    }

    #[test]
    fn the_claim_comes_from_state_and_the_approvals_from_the_marker() {
        let root = tempfile::tempdir().unwrap();
        let env = env_in(root.path(), Some("ws1"));
        let state = json!({"workspaces": {
            "ws1": {"repos": {"app": {"branch": "feat/12-x"}}},
        }});
        let deps = real(&env, state);

        assert_eq!(deps.claimed_branch("app"), Some("feat/12-x".to_owned()));
        assert_eq!(deps.claimed_branch("other"), None);
        assert_eq!(deps.approvals().kinds(), ["comments"]);

        std::fs::create_dir_all(env.meta().join("agent")).unwrap();
        std::fs::write(Approvals::marker(&env.meta(), "ws1"), "docs\n").unwrap();

        assert_eq!(deps.approvals().kinds(), ["docs"]);
    }

    #[rstest::rstest]
    #[case(
        "version: 1\nwatch:\n  enabled: false\n",
        "git@github.com:Acme/app.git",
        false
    )]
    #[case("version: 1\n", "git@github.com:Acme/app.git", true)]
    #[case(
        "version: 1\ngithub-orgs: [acme]\n",
        "git@github.com:Acme/app.git",
        true
    )]
    #[case(
        "version: 1\ngithub-orgs: [other]\n",
        "https://github.com/Acme/app",
        false
    )]
    #[case("version: 1\ngithub-orgs: [acme]\n", "https://example.com/app", false)]
    fn the_watch_covers_a_repo_by_its_enabled_flag_and_owner(
        #[case] config: &str,
        #[case] url: &str,
        #[case] want: bool,
    ) {
        let root = root_with(&format!("[repos.app]\nurl = \"{url}\"\n"), config);
        let env = env_in(root.path(), None);

        assert_eq!(real(&env, json!({})).watch(), want);
    }
    #[test]
    fn a_damaged_claim_stops_the_ship_read() {
        let root = tempfile::tempdir().unwrap();
        let env = Env {
            root: root.path().to_path_buf(),
            cwd: root.path().to_path_buf(),
            name: Some("ws1".to_owned()),
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        std::fs::create_dir_all(env.meta()).unwrap();
        std::fs::write(
            env.meta().join("state.json"),
            r#"{"workspaces":{"ws1":{"repos":{"app":{"base":7}}}}}"#,
        )
        .unwrap();

        assert_eq!(
            checked_state(&env).map_err(|why| why.to_string()),
            Err("state.json: workspaces.ws1.repos.app.base is a number, not a string".to_owned())
        );
    }
    #[test]
    fn a_damaged_state_stops_the_ship_read_outside_a_workspace() {
        let root = tempfile::tempdir().unwrap();
        let env = env_in(root.path(), None);
        std::fs::create_dir_all(env.meta()).unwrap();
        std::fs::write(env.meta().join("state.json"), r#"{"workspaces":[]}"#).unwrap();

        assert_eq!(
            checked_state(&env).map_err(|why| why.to_string()),
            Err("state.json: workspaces is an array, not a mapping".to_owned())
        );
    }
}
