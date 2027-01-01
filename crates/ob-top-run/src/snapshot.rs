use std::collections::BTreeMap;

use ob_env::editors::IdeEnv;
use ob_top_cmd::{App, AppStatus, Custom, Failure, Ide, Link, Project, Side, Snapshot};
use serde::Deserialize;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Claim {
    pub branch: Option<String>,
    pub pr: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RepoAt {
    pub repo: String,
    pub dir: String,
    #[serde(default)]
    pub claim: Claim,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Scope {
    pub dir: String,
    pub repos: Vec<RepoAt>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ButtonState {
    pub text: Option<String>,
    pub color: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Cache {
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(default)]
    pub buttons: BTreeMap<String, ButtonState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ButtonSpec {
    pub id: String,
    pub label: String,
    pub status: Option<String>,
    pub run: Option<String>,
    pub url: Option<String>,
    pub side: Side,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AppRead {
    pub id: String,
    pub label: String,
    /// The `ready: http:` url, with its `{port}` unfilled.
    pub ready_url: Option<String>,
    pub available: bool,
    pub status: AppStatus,
    pub port: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RepoRead {
    pub ide: Option<Ide>,
    /// Empty when the claimed branch names none.
    pub item_id: String,
    pub buttons: Vec<ButtonSpec>,
    pub apps: Vec<AppRead>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomButton {
    pub repo: String,
    pub spec: ButtonSpec,
    pub dir: String,
    pub env: BTreeMap<String, String>,
    pub state: Option<ButtonState>,
}

pub trait Reads {
    /// # Errors
    ///
    /// Why the repo cannot be read.
    fn repo(&self, ws: &str, at: &RepoAt) -> Result<RepoRead, Failure>;
    fn pr_json(&self, ws: &str, repo: &str, pr: u64) -> Option<String>;
}

/// Used when the repo config names none, in the order of [`IdeEnv::named`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditorEnv {
    pub ide: Option<String>,
    pub ide_editor: Option<String>,
    pub editor: Option<String>,
    pub next_major: bool,
}

fn button_env(
    ws: &str,
    repo: &str,
    claim: &Claim,
    item: &str,
    pr_json: &str,
) -> BTreeMap<String, String> {
    [
        ("OVERBRIDGE_NAME", ws.to_owned()),
        ("OVERBRIDGE_REPO", repo.to_owned()),
        (
            "OVERBRIDGE_BRANCH",
            claim.branch.clone().unwrap_or_default(),
        ),
        (
            "OVERBRIDGE_PR",
            claim.pr.map_or_else(String::new, |pr| pr.to_string()),
        ),
        ("OVERBRIDGE_ITEM", item.to_owned()),
        ("OVERBRIDGE_PR_JSON", pr_json.to_owned()),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value))
    .collect()
}

#[derive(Debug, Default)]
struct Scan {
    apps: Vec<App>,
    custom: Vec<CustomButton>,
    ide: Option<Ide>,
    /// Each repo with its configured IDE.
    projects: Vec<(String, String, Option<Ide>)>,
}

fn app_url(app: &AppRead) -> Option<String> {
    let port = app.port.and_then(|part| u16::try_from(part).ok());

    ob_apps::url_of(app.ready_url.as_deref(), port)
}

fn scan_repo(ws: &str, at: &RepoAt, cache: &Cache, reads: &dyn Reads, scan: &mut Scan) {
    let read = reads.repo(ws, at);
    // a repo that cannot be read still has a folder to open
    let ide = read.as_ref().ok().and_then(|read| read.ide);
    scan.projects.push((at.repo.clone(), at.dir.clone(), ide));
    // and offers nothing else
    let Ok(read) = read else {
        return;
    };

    if scan.ide.is_none() {
        scan.ide = read.ide;
    }

    for spec in read.buttons {
        let state = cache.buttons.get(&format!("{}/{}", at.repo, spec.id));

        // a button with a status command waits for it to print something
        if spec.status.is_some() && state.is_none() {
            continue;
        }
        let pr_json = at
            .claim
            .pr
            .and_then(|pr| reads.pr_json(ws, &at.repo, pr))
            .unwrap_or_default();

        scan.custom.push(CustomButton {
            repo: at.repo.clone(),
            env: button_env(ws, &at.repo, &at.claim, &read.item_id, &pr_json),
            dir: at.dir.clone(),
            state: state.cloned(),
            spec,
        });
    }

    for app in read.apps {
        scan.apps.push(App {
            repo: at.repo.clone(),
            url: app_url(&app),
            id: app.id,
            label: app.label,
            status: app.status,
            available: app.available,
            port: app.port,
        });
    }
}

/// `want` is (repo, id). A button whose `status` has printed nothing is not offered, so not found either.
#[must_use]
pub fn custom_button_for(
    ws: &str,
    scope: &Scope,
    cache: &Cache,
    reads: &dyn Reads,
    want: (&str, &str),
) -> Option<CustomButton> {
    let (repo, id) = want;
    let at = scope.repos.iter().find(|at| at.repo == repo)?;
    let mut scan = Scan::default();

    scan_repo(ws, at, cache, reads, &mut scan);

    scan.custom.into_iter().find(|button| button.spec.id == id)
}

fn editor_of(ide: Option<Ide>, env: &EditorEnv) -> Option<String> {
    if ide.is_some() {
        return None;
    }
    IdeEnv {
        overbridge_ide: env.ide.as_deref(),
        ide_editor: env.ide_editor.as_deref(),
        editor: env.editor.as_deref(),
    }
    .named(env.next_major)
    .map(str::to_owned)
}

#[must_use]
pub fn snapshot(
    ws: &str,
    scope: &Scope,
    cache: &Cache,
    reads: &dyn Reads,
    env: &EditorEnv,
) -> Snapshot {
    let mut scan = Scan::default();

    for at in &scope.repos {
        scan_repo(ws, at, cache, reads, &mut scan);
    }
    let editor = editor_of(scan.ide, env);
    // $EDITOR may be a terminal editor, which the window cannot show
    let graphical = EditorEnv {
        editor: None,
        ..env.clone()
    };

    Snapshot {
        ws: ws.to_owned(),
        dir: scope.dir.clone(),
        links: cache.links.clone(),
        apps: scan.apps,
        ide: scan.ide,
        editor,
        projects: scan
            .projects
            .into_iter()
            .map(|(repo, dir, ide)| Project {
                repo,
                dir,
                ide,
                editor: editor_of(ide, &graphical),
            })
            .collect(),
        custom: scan
            .custom
            .into_iter()
            .map(|button| Custom {
                repo: button.repo,
                id: button.spec.id,
                label: button.spec.label,
                side: button.spec.side,
                run: button.spec.run.is_some(),
                env: button.env,
                url: button.spec.url,
                text: button.state.as_ref().and_then(|state| state.text.clone()),
                color: button.state.and_then(|state| state.color),
            })
            .collect(),
    }
}
