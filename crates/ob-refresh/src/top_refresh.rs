//! `overbridge top refresh [--ws name] [--force]`.
//!
//! Reads the claimed PRs (through an injected `gh`), the work item provider (GitHub or Jira),
//! buttons and check-queue priority rules, and hands the result to obd.
use ob_proto::state_view::{self, StateError, Workspaces};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use ob_config::{load_config_file, load_root_layers};
use ob_prlist::Bots;
use serde_json::Value;

use crate::prlist_refresh::{CommandGh, Gh};
use crate::refresh::{Exit, Server};
use crate::shared_read::Shared;
use crate::top_buttons;
use crate::top_item::{self, Item, Pm};
use crate::top_json::{Json, Unserved, parse};
use crate::top_port::TopProviders;
use crate::top_prs::{Claim, Gathered, Previous, REST_CHECK_MS, Reader, gather, rest_merged};
use ob_env::env::Env;
use ob_git::worktree::Git;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refreshed {
    pub ws: String,
    pub cache: Value,
    pub text: String,
    pub messages: Vec<String>,
}

pub struct Ports<'a> {
    pub bots: Bots,
    pub gh: &'a dyn Gh,
    pub worklist: &'a dyn Fn() -> Option<Value>,
    pub held: &'a dyn Fn(&str) -> Option<Value>,
    pub shared: Shared<'a>,
    pub trackers: TopProviders,
}

impl std::fmt::Debug for Ports<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Ports").finish_non_exhaustive()
    }
}

pub fn run(
    env: &Env,
    _git: &dyn Git,
    args: &[&str],
    server: &Server<'_>,
    log: &mut dyn FnMut(&str),
) -> Exit {
    let Some(ws) = workspace(env, args) else {
        return Exit::Fallback;
    };
    let old = match (server.ready)().and_then(|()| (server.top)(&ws)) {
        Ok(old) => old,
        Err(why) => {
            log(&format!("top: not saved: {why}"));

            return Exit::Code(1);
        }
    };
    let ports = Ports {
        bots: server.bots,
        gh: &CommandGh,
        worklist: server.fetch,
        held: &|_| old.clone(),
        shared: server.shared,
        trackers: server.top_providers,
    };
    let found = match read(env, args, &ports) {
        Ok(Some(found)) => found,
        Ok(None) => return Exit::Fallback,
        Err(fault) => {
            log(&format!("top: {fault}"));

            return Exit::Code(1);
        }
    };

    for line in &found.messages {
        log(line);
    }

    match (server.hand_top)(&found.ws, &found.cache) {
        Ok(()) => Exit::Code(0),
        Err(why) => {
            log(&format!("top: not saved: {why}"));

            Exit::Code(1)
        }
    }
}

/// A check queue class as the card carries it.
struct Class {
    rank: usize,
    name: String,
    icon: String,
}

impl Old {
    fn links_before(&self) -> &[Json] {
        match &self.links {
            Json::Arr(items) => items,
            Json::Null | Json::Bool(_) | Json::Int(_) | Json::Str(_) | Json::Obj(_) => &[],
        }
    }

    /// When each unread repo's rows were truly read.
    fn carried_of(&self, unread: &[String]) -> Vec<(String, Json)> {
        unread
            .iter()
            .filter_map(|repo| {
                let at = self
                    .carried
                    .as_ref()
                    .and_then(|carried| carried.get(repo))
                    .or(self.at.as_ref())?;

                Some((repo.clone(), at.clone()))
            })
            .collect()
    }

    fn links_after(&self, item: &[Json], gathered: &Gathered) -> Json {
        if gathered.links.is_empty() && item.is_empty() {
            return self.links.clone();
        }

        Json::Arr(
            item.iter()
                .chain(&gathered.links)
                .chain(&gathered.kept)
                .cloned()
                .collect(),
        )
    }
}

/// [`read`] with nothing taken from the server's shared reads.
///
/// # Errors
///
/// As [`read`].
pub fn read_live(
    env: &Env,
    (bots, trackers): (Bots, TopProviders),
    args: &[&str],
    worklist: &dyn Fn() -> Option<Value>,
    held: &dyn Fn(&str) -> Option<Value>,
) -> Result<Option<Refreshed>, StateError> {
    let ports = Ports {
        bots,
        gh: &CommandGh,
        worklist,
        held,
        // what decides a removal is read live
        shared: Shared::NONE,
        trackers,
    };

    read(env, args, &ports)
}

/// The refreshed cache of one workspace; none when this path cannot serve the request.
///
/// # Errors
///
/// `state.json` is unreadable, or a value read from it has the wrong shape.
pub fn read(env: &Env, args: &[&str], ports: &Ports<'_>) -> Result<Option<Refreshed>, StateError> {
    let Some(ws) = workspace(env, args) else {
        return Ok(None);
    };
    let Some(claims) = claims_of(env, &ws)? else {
        return Ok(None);
    };

    Ok(refreshed(env, args, ports, ws, &claims))
}

fn refreshed(
    env: &Env,
    args: &[&str],
    ports: &Ports<'_>,
    ws: String,
    claims: &[Claim],
) -> Option<Refreshed> {
    let Ports {
        bots,
        gh,
        worklist,
        held,
        shared,
        trackers,
    } = *ports;
    let old = old_cache((held)(&ws).as_ref())?;
    let configs = repo_configs(env, &ws, claims)?;
    let class = if claims.is_empty() {
        None
    } else {
        match workspace_class(claims, &configs, worklist, trackers)? {
            Ranking::Ranked(class) => Some(class),
            Ranking::Unknown => old.priority.clone().map(|name| Class {
                rank: 0,
                name,
                icon: old.priority_icon.clone().unwrap_or_default(),
            }),
        }
    };
    let item = read_item(
        env,
        gh,
        &ws,
        claims.iter().zip(&configs),
        (trackers, shared, args.contains(&"--force")),
    )?;
    let claimed: Vec<(String, Json)> = claims
        .iter()
        .filter_map(|ch| match ch.branch.as_deref() {
            Some(second) if !second.is_empty() => {
                Some((ch.repo.clone(), Json::Str(second.to_owned())))
            }
            _ => None,
        })
        .collect();
    let links_before = old.links_before();
    let meta = env.meta();
    let reader = Reader {
        bots,
        gh,
        meta: &meta,
        root: &env.root,
        ws: &ws,
        claims,
        shared,
        force: args.contains(&"--force"),
        old: Previous {
            links: links_before,
            branches: old.branches.as_ref(),
        },
    };
    let gathered = if claims.iter().any(|claim| claim.pr.is_some()) {
        gather(&reader)?
    } else {
        Gathered::default()
    };
    let links = old.links_after(&item.links, &gathered);
    let mut cache = vec![
        ("links".to_owned(), links),
        ("branches".to_owned(), Json::Obj(claimed.clone())),
        ("at".to_owned(), Json::Int(now_ms()?)),
    ];
    let carried = old.carried_of(&gathered.unread_repos);

    if !carried.is_empty() {
        cache.push(("carried".to_owned(), Json::Obj(carried)));
    }

    cache.extend(identity(&old, &item, class));
    cache.extend(pr_facts(
        &reader,
        &gathered,
        claimed.len(),
        old.rest_checked_at,
    ));

    let ctx = ButtonsFor {
        env,
        gh,
        ws: &ws,
        force: args.contains(&"--force"),
        trackers,
    };
    cache.extend(button_entries(&ctx, claims, &configs, &gathered, &old)?);
    let message = (!gathered.problems.is_empty()).then(|| gathered.problems.join("; "));

    cache.extend(
        message
            .iter()
            .map(|text| ("message".to_owned(), Json::Str(text.clone()))),
    );

    let text = format!("{}\n", Json::Obj(cache).pretty());
    let cache: Value = serde_json::from_str(&text).ok()?;

    record_outcome(env, &ws, claims, &cache);

    Some(Refreshed {
        cache,
        ws,
        text,
        messages: message.into_iter().collect(),
    })
}

fn record_outcome(env: &Env, ws: &str, claims: &[Claim], cache: &Value) {
    let prs = claims
        .iter()
        .filter_map(|claim| Some((claim.repo.as_str(), claim.pr?)));
    let at = now_ms().and_then(|at| at.parse().ok()).unwrap_or_default();

    let stacked =
        crate::top_outcome::stacked(&env.root, claims.iter().map(|claim| claim.repo.as_str()));

    crate::top_outcome::keep(&env.meta(), ws, prs, (cache, &stacked), at);
}

/// What every repo's button refresh shares.
struct ButtonsFor<'a> {
    env: &'a Env,
    gh: &'a dyn Gh,
    ws: &'a str,
    force: bool,
    trackers: TopProviders,
}

/// The `buttons` and `buttonRuns` cache entries, each only when it holds something.
fn button_entries(
    ctx: &ButtonsFor<'_>,
    claims: &[Claim],
    configs: &[Value],
    gathered: &Gathered,
    old: &Old,
) -> Option<Entries> {
    let (states, runs) = refresh_buttons(ctx, claims, configs, gathered, old)?;

    Some(
        [("buttons", states), ("buttonRuns", runs)]
            .into_iter()
            .filter(|(_, found)| !found.is_empty())
            .map(|(key, found)| (key.to_owned(), Json::Obj(found)))
            .collect(),
    )
}

type Entries = Vec<(String, Json)>;

/// The button states (keyed `<repo>/<id>`) and the runs to store, for each claimed repo that has buttons.
fn refresh_buttons(
    ctx: &ButtonsFor<'_>,
    claims: &[Claim],
    configs: &[Value],
    gathered: &Gathered,
    old: &Old,
) -> Option<(Entries, Entries)> {
    let (mut states, mut runs) = (Vec::new(), Vec::new());
    let meta = ctx.env.meta();

    for (claim, config) in claims.iter().zip(configs) {
        let specs = top_buttons::specs_of(config)?;

        if specs.is_empty() {
            continue;
        }
        let branch = claim.branch.as_deref().filter(|name| !name.is_empty());
        let item = Pm::of(config, ctx.trackers)
            .ok()?
            .zip(branch)
            .map_or_default(|(pm, name)| pm.item_id(name));
        let dir = ctx.env.root.join(ctx.ws).join(&claim.repo);
        let view = gathered
            .views
            .iter()
            .find(|(repo, _)| *repo == claim.repo)
            .and_then(|(_, seen)| seen.as_ref());
        let done = top_buttons::refresh(&top_buttons::Ask {
            gh: ctx.gh,
            meta: &meta,
            ws: ctx.ws,
            claim,
            dir: &dir,
            view,
            specs: &specs,
            last: top_buttons::Last {
                states: old.buttons.as_ref(),
                runs: old.button_runs.as_ref(),
            },
            item: &item,
            force: ctx.force,
        })?;

        states.extend(done.states);
        runs.extend(done.run.map(|run| (claim.repo.clone(), run)));
    }

    Some((states, runs))
}

/// What the previous cache carries over (the headline and title) and the check queue class.
fn identity(old: &Old, item: &Item, class: Option<Class>) -> Vec<(String, Json)> {
    let mut entries = Vec::new();
    let headline = item.headline.as_ref().or(old.headline.as_ref());
    let title = item.title.as_ref().or(old.title.as_ref());

    for (key, text) in [("headline", headline), ("title", title)] {
        if let Some(ticket) = text.filter(|ticket| !ticket.is_empty()) {
            entries.push((key.to_owned(), Json::Str(ticket.clone())));
        }
    }

    if let Some(ch) = class {
        entries.push(("priority".to_owned(), Json::Str(ch.name)));
        entries.push(("priorityIcon".to_owned(), Json::Str(ch.icon)));
    }

    entries
}

/// The cache entries the claimed PRs decide.
fn pr_facts(
    reader: &Reader<'_>,
    gathered: &Gathered,
    count: usize,
    rest_checked_at: Option<i64>,
) -> Vec<(String, Json)> {
    let open = gathered.open;
    let mut facts = vec![(
        "prsOpen".to_owned(),
        Json::Bool(count > 0 && open > 0 && open.saturating_add(gathered.merged) == count),
    )];

    if count > 0 && open == count && gathered.draft == count && !gathered.stack_ready {
        facts.push(("draftOnly".to_owned(), Json::Bool(true)));
    }

    if let Some(at) = gathered.active_at {
        facts.push(("prActiveAt".to_owned(), Json::Int(at.to_string())));
    }
    let known = (count > 0 && gathered.merged_heads.len() == count && gathered.stack_unmerged == 0)
        .then(|| gathered.merged_heads.clone());
    let (merged, checked) = rest_merge(reader, gathered, known, rest_checked_at);

    if let Some(heads) = merged {
        let heads = heads.into_iter().map(|(repo, oid)| (repo, Json::Str(oid)));

        facts.push(("merged".to_owned(), Json::Obj(heads.collect())));
    }

    if let Some(at) = checked {
        facts.push(("restCheckedAt".to_owned(), Json::Int(at.to_string())));
    }

    facts
}

/// GraphQL could not say whether the PRs merged, so ask REST, whose budget is separate. Returns the merged heads and the `restCheckedAt` to store.
fn rest_merge(
    reader: &Reader<'_>,
    gathered: &Gathered,
    known: Option<Vec<(String, String)>>,
    rest_checked_at: Option<i64>,
) -> (Option<Vec<(String, String)>>, Option<i64>) {
    if known.is_some() || gathered.unread == 0 {
        return (known, None);
    }
    let started = reader.gh.now();

    if started.saturating_sub(rest_checked_at.unwrap_or(0)) < REST_CHECK_MS {
        return (None, rest_checked_at);
    }

    rest_merged(reader).map_or((None, Some(started)), |heads| (Some(heads), None))
}

/// The workspace: `--ws` or the bound one; None for any other argument.
fn workspace(env: &Env, args: &[&str]) -> Option<String> {
    let mut ws: Option<&str> = None;
    let mut rest = args.iter();

    while let Some(arg) = rest.next() {
        match *arg {
            "--force" => {}
            "--ws" if ws.is_none() => ws = Some(rest.next()?),
            _ => return None,
        }
    }
    let name = ws.map(str::to_owned).or_else(|| env.name.clone())?;

    (!name.is_empty()).then_some(name)
}

/// The repo claims of `ws` in state order; none when there is no such workspace, it writes no `repos`,
/// or a PR number is zero.
fn claims_of(env: &Env, ws: &str) -> Result<Option<Vec<Claim>>, StateError> {
    let Some(state) = state_view::read(std::fs::read_to_string(env.meta().join("state.json")))?
    else {
        return Ok(None);
    };
    let Some(record) = Workspaces::of(&state)?.record(ws)? else {
        return Ok(None);
    };

    if !record.has("repos") {
        return Ok(None);
    }
    let claims = record
        .claims()?
        .into_iter()
        .map(|claim| {
            Ok(Claim {
                repo: claim.repo().to_owned(),
                branch: claim.branch()?.map(str::to_owned),
                pr: claim.pr()?,
            })
        })
        .collect::<Result<Vec<_>, StateError>>()?;

    Ok(claims
        .iter()
        .all(|claim| claim.pr != Some(0))
        .then_some(claims))
}

/// What a refresh carries over from the previous cache.
struct Old {
    links: Json,
    branches: Option<Json>,
    rest_checked_at: Option<i64>,
    headline: Option<String>,
    title: Option<String>,
    buttons: Option<Json>,
    button_runs: Option<Json>,
    priority: Option<String>,
    priority_icon: Option<String>,
    at: Option<Json>,
    carried: Option<Json>,
}

/// The previous cache: the empty one when the file is missing; None for a shape that is not accepted.
fn old_cache(held: Option<&Value>) -> Option<Old> {
    let Some(value) = held else {
        return Some(Old {
            links: Json::Arr(Vec::new()),
            branches: None,
            rest_checked_at: None,
            headline: None,
            title: None,
            buttons: None,
            button_runs: None,
            priority: None,
            priority_icon: None,
            at: None,
            carried: None,
        });
    };
    let raw = parse(&value.to_string())?;
    let kind = |key: &str, ok: fn(&Json) -> bool| raw.get(key).is_none_or(ok);
    let well_formed = raw.fields().is_some()
        && ["headline", "title", "message", "priority", "priorityIcon"]
            .iter()
            .all(|key_k| kind(key_k, |value| matches!(value, Json::Str(_))))
        && ["prsOpen", "draftOnly"]
            .iter()
            .all(|key_k| kind(key_k, |value| matches!(value, Json::Bool(_))))
        && ["prActiveAt", "restCheckedAt"]
            .iter()
            .all(|key_k| kind(key_k, |value| matches!(value, Json::Int(_))))
        && ["merged", "branches", "buttons", "buttonRuns"]
            .iter()
            .all(|key_k| kind(key_k, |value| matches!(value, Json::Obj(_))))
        && matches!(raw.get("links"), Some(Json::Arr(_)))
        && matches!(raw.get("at"), Some(Json::Int(_)));

    if !well_formed {
        return None;
    }
    let text_of = |key: &str| raw.get(key).and_then(Json::as_str).map(str::to_owned);

    let rest_checked_at = match raw.get("restCheckedAt") {
        Some(Json::Int(digits)) => Some(digits.parse::<i64>().ok()?),
        Some(_) | None => None,
    };

    Some(Old {
        links: raw.get("links")?.clone(),
        branches: raw.get("branches").cloned(),
        at: raw.get("at").cloned(),
        carried: raw.get("carried").cloned(),
        rest_checked_at,
        headline: text_of("headline"),
        title: text_of("title"),
        buttons: raw.get("buttons").cloned(),
        button_runs: raw.get("buttonRuns").cloned(),
        priority: text_of("priority"),
        priority_icon: text_of("priorityIcon"),
    })
}

/// Each claim's resolved repo config, in claim order; None when one cannot be read here.
fn repo_configs(env: &Env, ws: &str, claims: &[Claim]) -> Option<Vec<Value>> {
    let layers = load_root_layers(&env.root.join("config.yml"), env.vocabulary).ok()?;

    claims
        .iter()
        .map(|claim| {
            let file = env.root.join(ws).join(&claim.repo).join("overbridge.yml");
            let owner = ob_env::repos::owner_of(env, layers.to_json(), &claim.repo)?;

            load_config_file(&file, Some(&claim.repo), &layers, owner.as_deref()).ok()
        })
        .collect()
}

/// The work item of the first claim whose branch names one.
fn read_item<'a>(
    env: &Env,
    gh: &dyn Gh,
    ws: &str,
    claims: impl Iterator<Item = (&'a Claim, &'a Value)>,
    (trackers, shared, force): (TopProviders, Shared<'_>, bool),
) -> Option<Item> {
    for (claim, config) in claims {
        let (Some(pm), Some(branch)) = (
            Pm::of(config, trackers).ok()?,
            claim.branch.as_deref().filter(|name| !name.is_empty()),
        ) else {
            continue;
        };
        let dir = env.root.join(ws).join(&claim.repo);
        let read = top_item::Read {
            gh,
            meta: &env.meta(),
            dir: &dir,
            force,
            shared,
        };

        if let Some(found) = top_item::read(&pm, &read, branch).ok()? {
            return Some(found);
        }
    }

    Some(Item::default())
}

enum Listed {
    Unread,
    Unknown,
    Rows(Vec<crate::worklist::Row>),
}

enum Ranking {
    Ranked(Class),
    Unknown,
}

/// The highest class of a workspace's claims; None when a repo's config needs more than this reads, or there is no claim.
fn workspace_class(
    claims: &[Claim],
    configs: &[Value],
    worklist: &dyn Fn() -> Option<Value>,
    trackers: TopProviders,
) -> Option<Ranking> {
    let mut best: Option<Class> = None;
    let mut listed = Listed::Unread;

    for (claim, config) in claims.iter().zip(configs) {
        let facts = facts_of(claim, config, (worklist, trackers), &mut listed)?;

        if facts.unknown {
            return Some(Ranking::Unknown);
        }
        let class = claim_class(config, &facts)?;

        if best.as_ref().is_none_or(|second| class.rank < second.rank) {
            best = Some(class);
        }
    }

    best.map(Ranking::Ranked)
}

/// What a claim's class rules see of it: its branch and item, and the item's type and labels from the work list cache.
struct Facts {
    branch: Option<String>,
    item: Option<String>,
    kind: Option<String>,
    labels: Vec<String>,
    unknown: bool,
}

/// The facts class rules match. The work list is read once, and only when a `type` or `label` rule needs it.
fn facts_of(
    claim: &Claim,
    config: &Value,
    (worklist, trackers): (&dyn Fn() -> Option<Value>, TopProviders),
    listed: &mut Listed,
) -> Option<Facts> {
    let branch = claim.branch.clone().filter(|name| !name.is_empty());
    let item = match (Pm::of(config, trackers).ok()?, branch.as_deref()) {
        (Some(pm), Some(name)) => Some(pm.item_id(name)).filter(|id| !id.is_empty()),
        _ => None,
    };
    let mut facts = Facts {
        branch,
        item,
        kind: None,
        labels: Vec::new(),
        unknown: false,
    };
    let needs = config
        .pointer("/checkQueue/priorityRules")?
        .as_array()?
        .iter()
        .any(|rule| rule.get("type").is_some() || rule.get("label").is_some());

    if let (true, Some(id)) = (needs, facts.item.as_deref()) {
        if matches!(listed, Listed::Unread) {
            *listed = worklist().map_or(Listed::Unknown, |cache| {
                Listed::Rows(crate::worklist::read_cache(&cache).0)
            });
        }
        let Listed::Rows(held) = listed else {
            facts.unknown = true;

            return Some(facts);
        };
        let found = held.iter().find(|row| {
            row.id == id
                && row.repos.as_ref().map_or_else(
                    || row.repo == claim.repo,
                    |repos| repos.contains(&claim.repo),
                )
        });

        if let Some(row) = found {
            facts.kind.clone_from(&row.kind);
            facts.labels.clone_from(&row.labels);
        }
    }

    Some(facts)
}

/// The class name the first matching `priorityRules` entry gives; Ok(None) when none matches, None when a pattern is not one
/// this can judge.
fn rule_priority<'a>(queue: &'a Value, facts: &Facts) -> Result<Option<&'a str>, Unserved> {
    let branch: Vec<&str> = facts.branch.as_deref().into_iter().collect();
    let item: Vec<&str> = facts.item.as_deref().into_iter().collect();
    let kind: Vec<&str> = facts.kind.as_deref().into_iter().collect();
    let labels: Vec<&str> = facts.labels.iter().map(String::as_str).collect();

    let rules = queue
        .get("priorityRules")
        .and_then(Value::as_array)
        .ok_or(Unserved)?;

    for rule in rules {
        let pat = |key: &str| rule.get(key).and_then(Value::as_str);
        let judge =
            |key: &str, values: &[&str]| crate::worklist::matches(pat(key), values).ok_or(Unserved);
        let hit = judge("branch", &branch)?
            && judge("item", &item)?
            && judge("type", &kind)?
            && judge("label", &labels)?;

        if hit && let Some(name) = pat("priority") {
            return Ok(Some(name));
        }
    }

    Ok(None)
}

/// One claim's class from its resolved config: the first matching rule, else the repo's `priority`, else the default class.
fn claim_class(config: &Value, facts: &Facts) -> Option<Class> {
    let queue = config.get("checkQueue")?;
    let ruled = rule_priority(queue, facts).ok()?;
    let classes = queue.get("classes")?.as_array()?;
    let names: Vec<&str> = classes
        .iter()
        .map(|ch| ch.get("name").and_then(Value::as_str))
        .collect::<Option<_>>()?;
    let default = classes
        .iter()
        .position(|ch| ch.get("default").and_then(Value::as_bool) == Some(true))
        .or(if names.is_empty() { None } else { Some(0) })
        .and_then(|idx| names.get(idx).copied())
        .unwrap_or_default();
    let want = match queue.get("priority") {
        _ if ruled.is_some() => ruled.unwrap_or_default(),
        None | Some(Value::Null) => default,
        Some(pred) => pred.as_str()?,
    };
    let default_rank = names
        .iter()
        .position(|count| *count == default)
        .unwrap_or(0);
    let rank = names
        .iter()
        .position(|count| *count == want)
        .unwrap_or(default_rank);
    let class = classes.get(rank)?;

    Some(Class {
        rank,
        name: class.get("name")?.as_str()?.to_owned(),
        icon: class
            .get("icon")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    })
}

fn now_ms() -> Option<String> {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis();

    Some(ms.to_string())
}

/// Write `text` through a temp file and a rename; None when it fails.
pub(crate) fn write_atomic(file: &Path, text: &str) -> Option<()> {
    std::fs::create_dir_all(file.parent()?).ok()?;
    ob_fs::write_atomic(file, text.as_bytes()).ok()?;

    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    const STATE: &str = r#"{"version":1,"workspaces":{"ws":{"repos":{"app":{"branch":"feat/x"},"lib":{}}},"pr":{"repos":{"app":{"branch":"b","pr":4}}}}}"#;

    fn fixture(state: &str, old: Option<&str>) -> (tempfile::TempDir, Env) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let meta = root.join(".overbridge");
        std::fs::create_dir_all(meta.join("top")).unwrap();
        std::fs::write(meta.join("state.json"), state).unwrap();
        if let Some(old) = old {
            std::fs::write(meta.join("top/ws.json"), old).unwrap();
        }
        let env = Env {
            cwd: root.clone(),
            root,
            name: Some("ws".to_owned()),
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };

        (dir, env)
    }

    fn mask_at(line: &str) -> &str {
        if line.starts_with("  \"at\": ") {
            "  \"at\": 0,"
        } else {
            line
        }
    }

    fn refreshed(env: &Env, args: &[&str]) -> Option<String> {
        let held = |ws: &str| {
            let file = env.meta().join(format!("top/{ws}.json"));

            serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()
        };
        let found = read_live(env, (crate::testkit_bots::BOTS, &[]), args, &|| None, &held)
            .expect("state")?;

        Some(
            found
                .text
                .lines()
                .map(mask_at)
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    #[test]
    fn rewrites_the_cache_keeping_links_headline_and_key_order() {
        let old = "{\n  \"links\": [\n    {\n      \"label\": \"ENG-1\",\n      \"url\": \"u\"\n    }\n  ],\n  \"branches\": {},\n  \"at\": 5,\n  \"headline\": \"ENG-1 old\",\n  \"prsOpen\": true,\n  \"message\": \"gone\"\n}\n";
        let (_d, env) = fixture(STATE, Some(old));

        let want = "{\n  \"links\": [\n    {\n      \"label\": \"ENG-1\",\n      \"url\": \"u\"\n    }\n  ],\n  \"branches\": {\n    \"app\": \"feat/x\"\n  },\n  \"at\": 0,\n  \"headline\": \"ENG-1 old\",\n  \"priority\": \"normal\",\n  \"priorityIcon\": \"\u{f070b}\",\n  \"prsOpen\": false\n}";

        assert_eq!(refreshed(&env, &[]), Some(want.to_owned()));
    }

    #[test]
    fn a_workspace_with_no_claim_has_no_class() {
        let (_d, env) = fixture(r#"{"version":1,"workspaces":{"ws":{"repos":{}}}}"#, None);
        let want =
            "{\n  \"links\": [],\n  \"branches\": {},\n  \"at\": 0,\n  \"prsOpen\": false\n}";

        assert_eq!(
            refreshed(&env, &["--ws", "ws", "--force"]),
            Some(want.to_owned())
        );
    }

    #[test]
    fn what_needs_a_read_or_cannot_be_printed_back_is_left_alone() {
        let (_d, env) = fixture(STATE, None);
        let cases: [(&[&str], &str); 3] = [
            (&["--ws", "missing"], "an unknown workspace"),
            (&["--bogus"], "an unknown flag"),
            (&["--ws"], "a flag with no value"),
        ];

        for (args, why) in cases {
            assert_eq!(refreshed(&env, args), None, "{why}");
        }

        let (_d, env) = fixture(STATE, Some("{\"links\":[],\"at\":1.5}"));
        assert_eq!(refreshed(&env, &[]), None);
    }

    #[test]
    fn a_rule_pattern_it_cannot_compile_is_left_to_typescript() {
        let (_d, env) = fixture(STATE, None);
        let repo = env.root.join("ws/app");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(
            repo.join("overbridge.yml"),
            "version: 1\ncheck-queue:\n  priority-rules:\n    - branch: '(?<'\n      priority: high\n",
        )
        .unwrap();

        assert_eq!(refreshed(&env, &[]), None);
    }

    #[test]
    fn an_unread_repo_keeps_the_time_its_rows_were_read() {
        let old = serde_json::json!({ "links": [], "at": 5, "carried": { "lib": 2 } });
        let old = old_cache(Some(&old)).unwrap();

        assert_eq!(
            Json::Obj(old.carried_of(&["app".to_owned(), "lib".to_owned()])).pretty(),
            "{\n  \"app\": 5,\n  \"lib\": 2\n}"
        );
    }

    #[test]
    fn a_damaged_state_is_reported() {
        let (_dir, env) = fixture("not json", None);

        assert_eq!(
            claims_of(&env, "ws").err().map(|fault| fault.to_string()),
            Some("state.json: expected ident at line 1 column 2".to_owned())
        );
    }
}
