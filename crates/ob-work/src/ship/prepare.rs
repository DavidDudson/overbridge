//! `overbridge ship prepare`: what ship-pr's first two steps gather, as one read-only JSON document.
//!
//! Reads sit behind [`Run`], [`Lookup`] and [`Plain`] so shaping is pure and golden-tested.

use std::cell::RefCell;

use ob_config::{Approvals, CommitStyle, PrOpen};
use serde_json::{Map, Value, json};

/// What one `git` or `gh` call said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Said {
    pub ok: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Said {
    /// Why it failed: its stderr, else its exit.
    fn why(&self) -> String {
        if self.stderr.is_empty() {
            format!(
                "exit {}",
                self.code
                    .map_or_else(|| "null".to_owned(), |code| code.to_string())
            )
        } else {
            self.stderr.clone()
        }
    }
}

/// The programs the document is read through.
pub(super) trait Run {
    fn git(&self, args: &[&str]) -> Said;
    fn gh(&self, args: &[&str]) -> Said;
    /// The pre-commit replacement with the base filled in.
    fn pre_commit(&self, base: &str) -> Option<String>;
    /// The `gh` user's login.
    fn viewer(&self) -> Option<String>;
    /// The viewer's role on the repo of the working folder, as `gh` printed it.
    fn viewer_permission(&self) -> Said {
        self.gh(&ob_cli::gh_facts::ROLE)
    }
}

/// What the claims, the stacks and the tracker say.
pub(super) trait Lookup {
    fn local_review(&self, repo: Option<&str>, permission: Option<&str>) -> bool;
    /// The branch this workspace has claimed in `repo`.
    fn claimed_branch(&self, repo: &str) -> Option<String>;
    /// The branch that claim was cut from, when not the default.
    fn claimed_base(&self, _repo: &str) -> Option<String> {
        None
    }
    /// The layers of the branch's local stack, bottom first.
    fn stack_of(&self, branch: &str) -> Option<Vec<String>>;
    fn item_from_branch(&self, branch: &str) -> Option<String>;
    fn item_title(&self, id: &str) -> Option<String>;
    fn item_link(&self, id: &str) -> String;
    /// Why the branch may not ship yet, its PR when it has one, else into `base`; none before the next major.
    fn blockers(&self, _pr: &Value, _branch: &str, _base: &str) -> Option<Vec<String>> {
        None
    }
}

/// What config and state said, read before the document is shaped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Plain {
    pub repo: Option<String>,
    pub default_branch: String,
    pub review_ship_pr: bool,
    pub approvals: Approvals,
    pub close_fully: Option<bool>,
    pub commit_style: CommitStyle,
    pub pr_open: PrOpen,
    pub watch: bool,
}

/// The viewer's role on the repo and whether `gh` could read it; a failed read is recorded in `errors`.
fn viewer_permission(run: &dyn Run, errors: &RefCell<Vec<String>>) -> (String, bool) {
    let viewed = run.viewer_permission();

    if !viewed.ok {
        errors.borrow_mut().push(format!(
            "gh repo view failed, so ownership is unknown: {}",
            viewed.why()
        ));
    }

    (viewed.stdout.clone(), viewed.ok)
}

/// The effective close-fully rule and why; a failed permission read counts as an unknown role.
fn close_fully_value(explicit: Option<bool>, read: bool, permission: &str) -> Value {
    let close = ob_config::close_fully(explicit, read.then_some(permission));

    json!({"on": close.on, "reason": close.reason})
}

fn ownership(
    lookup: &dyn Lookup,
    repo: Option<&str>,
    permission: &str,
    read: bool,
) -> [(String, Value); 3] {
    let review = lookup.local_review(repo, read.then_some(permission));

    [
        ("permission".to_owned(), json!(permission)),
        ("own".to_owned(), json!(permission == "ADMIN")),
        ("localReview".to_owned(), json!(review)),
    ]
}

/// `gh pr view` says this, with a failing exit, when the branch has no PR yet: that is an answer, not a failure.
fn no_pr(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();

    lower.contains("no pull request found") || lower.contains("no pull requests found")
}

fn is_pr(value: &Value) -> bool {
    value.as_object().is_some_and(|map| {
        ["number", "url", "isDraft", "baseRefName"]
            .iter()
            .all(|key| map.contains_key(*key))
    })
}

fn read_pr(said: &Said, errors: &mut Vec<String>) -> Value {
    if !said.ok {
        if !no_pr(&said.stderr) {
            errors.push(format!(
                "gh pr view failed, so the PR is unknown: {}",
                said.why()
            ));
        }

        return Value::Null;
    }

    if said.stdout.is_empty() {
        return Value::Null;
    }

    match serde_json::from_str::<Value>(&said.stdout) {
        Ok(found) if is_pr(&found) => found,
        Ok(_) => {
            errors.push("gh pr view printed something that is not a PR".to_owned());

            Value::Null
        }
        Err(_) => {
            errors.push("gh pr view printed something that is not JSON".to_owned());

            Value::Null
        }
    }
}

/// The `sha<TAB>subject` lines of `git log` as commits.
fn parse_ahead(log: &str) -> Vec<Value> {
    log.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let (sha, subject) = line.split_once('\t').unwrap_or((line, ""));

            json!({"sha": sha, "subject": subject})
        })
        .collect()
}

/// The layer below `branch` in a stack of more than one layer, bottom first.
fn stack_base(branch: &str, stack: Option<&[String]>) -> Option<String> {
    let layers = stack?;
    let at = layers
        .iter()
        .position(|layer| layer == branch)
        .filter(|at| *at > 0)?;

    layers.get(at.saturating_sub(1)).cloned()
}

/// What the settings say the agent does; a commit setting left at its default is left out.
fn setting_fields(
    plain: &Plain,
    close_fully: Value,
    watch: bool,
) -> impl Iterator<Item = (String, Value)> {
    let style = &plain.commit_style;

    [
        Some(("reviewShipPr", json!(plain.review_ship_pr))),
        Some(("approvals", plain.approvals.to_json())),
        Some(("closeFully", close_fully)),
        style
            .subject
            .as_ref()
            .map(|subject| ("commitSubject", json!(subject))),
        (!style.attribution).then(|| ("attribution", json!(false))),
        Some(("prOpen", json!(plain.pr_open.name()))),
        Some(("watch", json!(watch))),
    ]
    .into_iter()
    .flatten()
    .map(|(key, value)| (key.to_owned(), value))
}

/// The `blockers` entry of the branch, from the next major.
fn blockers_field(
    lookup: &dyn Lookup,
    pr: &Value,
    branch: Option<&str>,
    base: &str,
) -> Option<(String, Value)> {
    let base = base.strip_prefix("origin/").unwrap_or(base);
    let found = lookup.blockers(pr, branch?, base)?;

    Some(("blockers".to_owned(), json!(found)))
}

/// The document, its keys in the order the goldens hold.
pub(super) fn prepare(run: &dyn Run, lookup: &dyn Lookup, plain: &Plain) -> Value {
    let errors: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let git = |args: &[&str]| {
        let said = run.git(args);

        if !said.ok {
            errors.borrow_mut().push(format!(
                "git {} failed: {}",
                args.first().copied().unwrap_or_default(),
                said.why()
            ));
        }

        said.stdout
    };
    let name = git(&["branch", "--show-current"]);
    let branch = Some(name).filter(|text| !text.is_empty());
    let layers = branch
        .as_deref()
        .and_then(|current| lookup.stack_of(current));
    let stack = layers.filter(|found| found.len() > 1);
    let below = branch
        .as_deref()
        .and_then(|current| stack_base(current, stack.as_deref()));
    let claimed_base = plain
        .repo
        .as_deref()
        .and_then(|name| lookup.claimed_base(name));
    let base = below.clone().unwrap_or_else(|| {
        format!(
            "origin/{}",
            claimed_base.as_deref().unwrap_or(&plain.default_branch)
        )
    });
    let (permission, permission_read) = viewer_permission(run, &errors);
    let range = format!("{base}..HEAD");
    let ahead = parse_ahead(&git(&["log", "--format=%h%x09%s", &range]));
    let pre_commit = run.pre_commit(&base);
    let pr = read_pr(
        &run.gh(&[
            "pr",
            "view",
            "--json",
            "number,url,isDraft,baseRefName,author",
        ]),
        &mut errors.borrow_mut(),
    );
    let dirty = !git(&["status", "--porcelain"]).is_empty();
    let claimed = match (&plain.repo, &branch) {
        (Some(name), Some(current)) => {
            lookup.claimed_branch(name).as_deref() == Some(current.as_str())
        }
        _ => false,
    };
    let item = branch
        .as_deref()
        .and_then(|current| lookup.item_from_branch(current))
        .map_or(
            Value::Null,
            |id| json!({"id": id, "title": lookup.item_title(&id), "url": lookup.item_link(&id)}),
        );
    let author = pr
        .get("author")
        .and_then(|who| who.get("login"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let watch = plain.watch && (pr.is_null() || author == run.viewer());
    let blockers = blockers_field(lookup, &pr, branch.as_deref(), &base);
    let mut out = Map::new();

    out.insert("repo".to_owned(), json!(plain.repo));
    out.insert("branch".to_owned(), json!(branch));
    out.insert("detached".to_owned(), json!(branch.is_none()));
    let on_default = branch.as_deref() == Some(plain.default_branch.as_str());

    out.insert("onDefault".to_owned(), json!(on_default));
    out.insert("defaultBranch".to_owned(), json!(plain.default_branch));
    out.insert("claimed".to_owned(), json!(claimed));
    out.insert("stack".to_owned(), json!(stack));
    out.insert("stackBase".to_owned(), json!(below));
    out.extend(ownership(
        lookup,
        plain.repo.as_deref(),
        &permission,
        permission_read,
    ));
    out.insert("item".to_owned(), item);
    out.insert("ahead".to_owned(), Value::Array(ahead));
    out.insert("dirty".to_owned(), json!(dirty));
    out.insert("pr".to_owned(), pr);
    out.extend(blockers);
    out.extend(setting_fields(
        plain,
        close_fully_value(plain.close_fully, permission_read, &permission),
        watch,
    ));
    out.insert("errors".to_owned(), json!(errors.into_inner()));

    if let Some(parent) = claimed_base {
        out.insert("baseBranch".to_owned(), json!(parent));
    }

    if let Some(run) = pre_commit {
        out.insert("preCommit".to_owned(), json!(run));
    }

    Value::Object(out)
}
