//! The machine side of the panel's reads: the top cache, state, each repo's config, its apps' records and probes, the
//! usage sample and whether the workspace can be wiped.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_apps::{Found, Ready, Spec};
use ob_cli::Env;
use ob_config::load_config_file;
use ob_sidebar::top_cache_fault;
use ob_top_cmd::{AppStatus, Failure, Ide, Snapshot};
use serde_json::Value;

use crate::limits::{Limits, RootCache};
use crate::snapshot::{
    AppRead, ButtonSpec, Cache, Claim, EditorEnv, Extras, Reads, RepoAt, RepoRead, Scope, snapshot,
};
use crate::usage::{fresh, parse_usage, usage_title};

/// Whether `ws` can be wiped now; the front supplies it, since the check lives above this crate.
pub type Cleanable<'cleanable> = &'cleanable dyn Fn(&str) -> bool;

/// This machine's files, children and probes behind the panel's [`Reads`].
pub struct System<'sys> {
    env: &'sys Env,
    root: RefCell<RootCache<'static>>,
    cleanable: Cleanable<'sys>,
}

impl std::fmt::Debug for System<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("System")
            .field("root", &self.env.root)
            .finish_non_exhaustive()
    }
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64() * 1000.0)
}

fn json_file(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// The top cache of `ws`: the empty one when the file is missing, unreadable or not what the panes accept.
#[must_use]
pub fn read_cache(meta: &Path, ws: &str) -> Cache {
    let Some(raw) = json_file(&meta.join("top").join(format!("{ws}.json"))) else {
        return Cache::default();
    };

    if top_cache_fault(&raw).is_some() {
        return Cache::default();
    }
    let text = |key: &str| raw.get(key).and_then(Value::as_str).map(str::to_owned);
    let links = raw
        .get("links")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|link| serde_json::from_value(link.clone()).ok())
        .collect();
    let buttons = raw
        .get("buttons")
        .and_then(|found| serde_json::from_value(found.clone()).ok())
        .unwrap_or_default();

    Cache {
        headline: text("headline"),
        title: text("title"),
        links,
        buttons,
        message: text("message"),
    }
}

/// What a workspace's panel covers: its folder and each claimed repo's checkout and claim, in state order.
#[must_use]
pub fn workspace_scope(env: &Env, ws: &str) -> Scope {
    let state = json_file(&env.meta().join("state.json"));
    let repos = state
        .as_ref()
        .and_then(|found| found.get("workspaces")?.get(ws)?.get("repos")?.as_object())
        .map_or_default(|claims| {
            claims
                .iter()
                .map(|(repo, claim)| RepoAt {
                    repo: repo.clone(),
                    dir: env.root.join(ws).join(repo).to_string_lossy().into_owned(),
                    claim: Claim {
                        branch: claim
                            .get("branch")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        pr: claim.get("pr").and_then(Value::as_u64),
                    },
                })
                .collect()
        });

    Scope {
        dir: env.root.join(ws).to_string_lossy().into_owned(),
        repos,
        panes: None,
    }
}

fn ide_of(config: &Value) -> Option<Ide> {
    let named = config.get("ide")?;
    let name = named.as_str().or_else(|| named.get("name")?.as_str())?;

    serde_json::from_value(Value::String(name.to_owned())).ok()
}

const fn status_word(status: ob_apps::Status) -> AppStatus {
    match status {
        ob_apps::Status::Stopped => AppStatus::Stopped,
        ob_apps::Status::Starting => AppStatus::Starting,
        ob_apps::Status::Running => AppStatus::Running,
        ob_apps::Status::Exited => AppStatus::Exited,
    }
}

/// Whether the repo's checkout is on a branch other than the repo's default; a detached or missing checkout is not.
fn on_feature_branch(root: &Path, repo: &str, dir: &Path, git: Duration) -> bool {
    if !dir.exists() {
        return false;
    }
    let mut command = Command::new("git");

    command
        .arg("-C")
        .arg(dir)
        .args(["branch", "--show-current"]);
    let current = ob_spawn::capture(&mut command, git)
        .ok()
        .filter(|got| got.success)
        .map(|got| got.stdout.trim().to_owned())
        .filter(|name| !name.is_empty());
    let Some(current) = current else { return false };
    let default = ob_git::bare_git(root, repo, &["symbolic-ref", "--short", "HEAD"], git)
        .map(|out| out.trim().to_owned());

    default.is_ok_and(|name| name != current)
}

fn app_read(
    env: &Env,
    ws: &str,
    at: &RepoAt,
    raw: &Value,
    git: Duration,
) -> Result<AppRead, Failure> {
    let spec: Spec = ob_apps::spec_of(raw)
        .ok_or_else(|| Failure("apps: not in the shape the schema allows".to_owned()))?;
    let dir = PathBuf::from(&at.dir);
    let label = raw
        .get("label")
        .and_then(Value::as_str)
        .map_or_else(|| spec.id.clone(), str::to_owned);
    let ready_url = match &spec.ready {
        Some(Ready::Http(url)) => Some(url.clone()),
        Some(Ready::Tcp(_)) | None => None,
    };
    let available = !spec.feature_branch || on_feature_branch(&env.root, &at.repo, &dir, git);
    let found = Found {
        repo: at.repo.clone(),
        dir,
        spec,
    };
    let status = ob_apps::status_of(&env.root, &ob_apps::System, ws, &found);
    let port = ob_apps::read_record(&env.root, ws, &at.repo, &found.spec.id)
        .and_then(|record| record.port)
        .map(u32::from);

    Ok(AppRead {
        id: found.spec.id,
        label,
        ready_url,
        available,
        status: status_word(status),
        port,
    })
}

impl<'sys> System<'sys> {
    /// The reads of `env`'s root; `cleanable` answers whether a workspace can be wiped.
    #[must_use]
    pub fn new(env: &'sys Env, cleanable: Cleanable<'sys>) -> Self {
        Self {
            env,
            root: RefCell::new(RootCache::new(env.root.join("config.yml"))),
            cleanable,
        }
    }

    /// The time limits of the root config now.
    pub(crate) fn limits(&self) -> Limits {
        self.root.borrow_mut().limits()
    }

    /// The server's usage line for `ws`'s title; none when the server is switched off.
    fn usage(&self, ws: &str) -> Option<String> {
        if std::env::var_os("OVERBRIDGE_NO_SERVER").is_some_and(|set| !set.is_empty()) {
            return None;
        }
        let sample =
            json_file(&self.env.meta().join("usage.json")).and_then(|raw| parse_usage(&raw));

        Some(usage_title(fresh(sample, now_ms()).as_ref(), ws))
    }

    /// Everything the panel draws for `ws` over `scope`, read now.
    #[must_use]
    pub fn snapshot(&self, ws: &str, scope: &Scope) -> Snapshot {
        let env_var = |key: &str| std::env::var(key).ok();
        let extras = Extras {
            usage: self.usage(ws),
            cleanup: (self.cleanable)(ws),
            env: EditorEnv {
                ide: env_var("OVERBRIDGE_IDE"),
                editor: env_var("EDITOR"),
            },
        };

        snapshot(ws, scope, &read_cache(&self.env.meta(), ws), self, &extras)
    }

    /// The cache of `ws`, as the snapshot reads it.
    #[must_use]
    pub fn cache(&self, ws: &str) -> Cache {
        read_cache(&self.env.meta(), ws)
    }
}

impl Reads for System<'_> {
    fn repo(&self, ws: &str, at: &RepoAt) -> Result<RepoRead, Failure> {
        let layers = self.root.borrow_mut().layers();
        let limits = Limits::of(&layers);
        let layers = layers.as_ref().as_ref().map_err(Clone::clone)?;
        let owner = ob_cli::repos::owner_of(self.env, layers, &at.repo)
            .ok_or_else(|| Failure("cannot read the repo registry".to_owned()))?;
        let file = Path::new(&at.dir).join("overbridge.yml");
        let config = load_config_file(&file, Some(&at.repo), layers, owner.as_deref())
            .map_err(|fault| Failure(fault.to_string()))?;
        let buttons: Vec<ButtonSpec> = match config.get("buttons") {
            Some(list) if !list.is_null() => serde_json::from_value(list.clone())
                .map_err(|fault| Failure(format!("buttons: {fault}")))?,
            Some(_) | None => Vec::new(),
        };
        let apps = config
            .get("apps")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|raw| app_read(self.env, ws, at, raw, limits.git))
            .collect::<Result<Vec<_>, _>>()?;

        Ok(RepoRead {
            ide: ide_of(&config),
            item_id: ob_cli::item_id_of(&config, at.claim.branch.as_deref().unwrap_or_default()),
            buttons,
            apps,
        })
    }

    fn pr_json(&self, ws: &str, repo: &str, pr: u64) -> Option<String> {
        let file = self
            .env
            .meta()
            .join("pr-view")
            .join(ws)
            .join(format!("{repo}.pr{pr}.json"));

        file.exists().then(|| file.to_string_lossy().into_owned())
    }
}
