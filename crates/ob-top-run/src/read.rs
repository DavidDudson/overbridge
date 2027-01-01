use ob_proto::state_view::{self, Record, StateError, Workspaces};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_apps::{Found, Spec};
use ob_cli::Env;
use ob_config::load_config_file;
use ob_top_cmd::{AppStatus, Failure, Ide, Snapshot};
use ob_view::cache_shape::top_cache_fault;
use serde_json::Value;

use crate::limits::{Limits, RootCache};
use crate::snapshot::{
    AppRead, ButtonSpec, Cache, Claim, EditorEnv, Reads, RepoAt, RepoRead, Scope, snapshot,
};

pub type Tops<'tops> = &'tops dyn Fn(&str) -> Option<Value>;

pub struct System<'sys> {
    env: &'sys Env,
    root: RefCell<RootCache<'static>>,
    tops: Tops<'sys>,
}

impl std::fmt::Debug for System<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("System")
            .field("root", &self.env.root)
            .finish_non_exhaustive()
    }
}

#[must_use]
pub fn read_cache(held: Option<Value>) -> Cache {
    let Some(raw) = held else {
        return Cache::default();
    };

    if top_cache_fault(&raw).is_some() {
        return Cache::default();
    }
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

    Cache { links, buttons }
}

/// The workspace folder and each claimed repo's checkout and claim, in state order.
///
/// # Errors
///
/// `state.json` is unreadable, or a value read from it has the wrong shape.
pub fn workspace_scope(env: &Env, ws: &str) -> Result<Scope, StateError> {
    let state = state_view::read(std::fs::read_to_string(env.meta().join("state.json")))?;
    let claims = match &state {
        Some(state) => Workspaces::of(state)?
            .record(ws)?
            .map(Record::claims)
            .transpose()?
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let repos = claims
        .into_iter()
        .map(|claim| {
            Ok(RepoAt {
                repo: claim.repo().to_owned(),
                dir: env
                    .root
                    .join(ws)
                    .join(claim.repo())
                    .to_string_lossy()
                    .into_owned(),
                claim: Claim {
                    branch: claim.branch()?.map(str::to_owned),
                    pr: claim.pr()?,
                },
            })
        })
        .collect::<Result<_, StateError>>()?;

    Ok(Scope {
        dir: env.root.join(ws).to_string_lossy().into_owned(),
        repos,
    })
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
    let label = ob_apps::label_of(raw, &spec.id);
    let ready_url = spec.ready_url().map(str::to_owned);
    let available =
        !spec.feature_branch || ob_git::on_feature_branch(&env.root, &at.repo, &dir, git);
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
    #[must_use]
    pub fn new(env: &'sys Env, tops: Tops<'sys>) -> Self {
        Self {
            env,
            root: RefCell::new(RootCache::new(env.root.join("config.yml"), env.vocabulary)),
            tops,
        }
    }

    #[must_use]
    pub fn snapshot(&self, ws: &str, scope: &Scope) -> Snapshot {
        let env_var = |key: &str| std::env::var(key).ok();
        let env = EditorEnv {
            ide: env_var("OVERBRIDGE_IDE"),
            ide_editor: env_var("IDE_EDITOR"),
            editor: env_var("EDITOR"),
            next_major: ob_proc::next_major(),
        };

        snapshot(ws, scope, &self.cache(ws), self, &env)
    }

    #[must_use]
    pub fn cache(&self, ws: &str) -> Cache {
        read_cache((self.tops)(ws))
    }
}

impl Reads for System<'_> {
    fn repo(&self, ws: &str, at: &RepoAt) -> Result<RepoRead, Failure> {
        let layers = self.root.borrow_mut().layers();
        let limits = Limits::of(&layers);
        let layers = layers.as_ref().as_ref().map_err(Clone::clone)?;
        let owner = ob_cli::repos::owner_of(self.env, layers.to_json(), &at.repo)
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
            item_id: ob_config::item_id_of(
                config.get("projectManagement"),
                at.claim.branch.as_deref(),
            ),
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
