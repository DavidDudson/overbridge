use std::collections::BTreeMap;

use ob_sidebar::{Headline, sidebar_label};
use ob_top_cmd::{App, AppStatus, Custom, Failure, Ide, Link, Side, Snapshot};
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
    pub panes: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ButtonState {
    pub text: Option<String>,
    pub color: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Cache {
    pub headline: Option<String>,
    pub title: Option<String>,
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(default)]
    pub buttons: BTreeMap<String, ButtonState>,
    pub message: Option<String>,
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
    /// The message the panel shows for the repo.
    fn repo(&self, ws: &str, at: &RepoAt) -> Result<RepoRead, Failure>;
    fn pr_json(&self, ws: &str, repo: &str, pr: u64) -> Option<String>;
}

/// Used when the repo config names none: `$OVERBRIDGE_IDE`, else `$EDITOR`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditorEnv {
    pub ide: Option<String>,
    pub editor: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Extras {
    pub usage: Option<String>,
    pub cleanup: bool,
    pub env: EditorEnv,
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
    problems: Vec<String>,
}

fn app_url(app: &AppRead) -> Option<String> {
    let port = app.port.and_then(|part| u16::try_from(part).ok());

    ob_apps::url_of(app.ready_url.as_deref(), port)
}

fn scan_repo(ws: &str, at: &RepoAt, cache: &Cache, reads: &dyn Reads, scan: &mut Scan) {
    let read = match reads.repo(ws, at) {
        Ok(found) => found,
        Err(why) => {
            scan.problems.push(format!("{}: {why}", at.repo));

            return;
        }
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

/// `want` is (repo, id). A button whose `status` has printed nothing is not drawn, so not found either.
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
    let named = |text: &Option<String>| {
        text.as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };

    named(&env.ide).or_else(|| named(&env.editor))
}

#[must_use]
pub fn snapshot(
    ws: &str,
    scope: &Scope,
    cache: &Cache,
    reads: &dyn Reads,
    extras: &Extras,
) -> Snapshot {
    let mut scan = Scan {
        problems: cache.message.iter().cloned().collect(),
        ..Scan::default()
    };

    for at in &scope.repos {
        scan_repo(ws, at, cache, reads, &mut scan);
    }
    let editor = editor_of(scan.ide, &extras.env);
    let headline = Headline {
        headline: cache.headline.clone(),
        title: cache.title.clone(),
    };

    Snapshot {
        ws: ws.to_owned(),
        dir: scope.dir.clone(),
        links: cache.links.clone(),
        apps: scan.apps,
        headline: cache.headline.clone().filter(|text| !text.is_empty()),
        title: Some(sidebar_label(ws, &headline)),
        usage: extras.usage.clone(),
        ide: scan.ide,
        editor,
        panes: scope.panes.clone(),
        back: None,
        cleanup: extras.cleanup,
        message: (!scan.problems.is_empty()).then(|| scan.problems.join("; ")),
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
