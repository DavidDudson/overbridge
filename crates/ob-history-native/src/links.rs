//! The links of a claimed workspace, as `overbridge history --by prs` reads them.
//!
//! Merges the claims in `state.json`, the top panel's data obd holds, the previous snapshot, each claimed worktree's git remote and the recorded first-green times.

use std::collections::{BTreeSet, HashMap};
use std::os::unix::fs::DirBuilderExt as _;
use std::path::Path;

use ob_tickets::is_digits;
use serde::Deserialize;
use serde_json::{Map, Value};

use ob_history::num::{js_str, num};
use ob_history::time::parse_iso;

use crate::Gh;
use crate::lifecycle_query::{self, Looked};

#[derive(Deserialize)]
pub(crate) struct RepoClaim {
    pub(crate) branch: Option<Value>,
    pub(crate) pr: Option<Value>,
    #[serde(rename = "reboundFrom")]
    pub(crate) rebound_from: Option<Value>,
}

pub(crate) struct Claimed<'a> {
    pub(crate) repos: Vec<(&'a str, &'a RepoClaim)>,
    pub(crate) created: Option<&'a str>,
    pub(crate) agent: Option<&'a str>,
}

/// `slug` reads `owner/name` of a worktree's `origin` remote.
pub(crate) struct Sources<'a> {
    pub(crate) meta: &'a Path,
    pub(crate) root: &'a Path,
    pub(crate) slug: &'a dyn Fn(&Path) -> Option<String>,
    pub(crate) tops: &'a crate::Tops<'a>,
    /// None leaves the PRs as the snapshot and the top cache know them.
    pub(crate) gh: Option<Gh<'a>>,
}

type Obj = Map<String, Value>;

fn safe(ws: &str) -> String {
    ws.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '@' | '.' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

#[must_use]
pub(crate) fn snapshot(meta: &Path, ws: &str) -> Option<Value> {
    let text =
        std::fs::read_to_string(meta.join("links").join(format!("{}.json", safe(ws)))).ok()?;
    let raw: Value = serde_json::from_str(&text).ok()?;
    let shaped = raw.get("v").and_then(Value::as_f64) == Some(1.0)
        && raw.get("repos").is_some_and(Value::is_array)
        && raw.get("items").is_some_and(Value::is_array);

    shaped.then_some(raw)
}

fn cache_ok(raw: &Value) -> bool {
    let Some(obj) = raw.as_object() else {
        return false;
    };
    let typed = |key: &str, ok: fn(&Value) -> bool| obj.get(key).is_none_or(ok);

    ["headline", "title", "message", "priority", "priorityIcon"]
        .iter()
        .all(|key| typed(key, Value::is_string))
        && ["prsOpen", "draftOnly"]
            .iter()
            .all(|key| typed(key, Value::is_boolean))
        && ["prActiveAt", "restCheckedAt"]
            .iter()
            .all(|key| typed(key, Value::is_number))
        && ["merged", "branches", "buttons", "buttonRuns"]
            .iter()
            .all(|key| typed(key, Value::is_object))
        && obj.get("links").is_some_and(Value::is_array)
        && obj.get("at").is_some_and(Value::is_number)
}

fn top_cache(held: Option<Value>) -> Obj {
    held.filter(cache_ok)
        .and_then(|value| {
            if let Value::Object(obj) = value {
                Some(obj)
            } else {
                None
            }
        })
        .unwrap_or_else(|| {
            Obj::from_iter([
                ("links".to_owned(), Value::Array(Vec::new())),
                ("at".to_owned(), Value::from(0)),
            ])
        })
}

/// What obd noted from its own reads, each keyed by `owner/name#number`.
pub(crate) struct Noted {
    greens: Obj,
    times: Obj,
}

pub(crate) fn noted(meta: &Path) -> Noted {
    let read = |name: &str| {
        std::fs::read_to_string(meta.join(name))
            .ok()
            .and_then(|text| serde_json::from_str::<Obj>(&text).ok())
            .unwrap_or_default()
    };
    let greens = read("pr-green.json")
        .into_iter()
        .filter(|(_, value)| value.as_str().is_some_and(|text| !text.is_empty()))
        .collect();

    Noted {
        greens,
        times: read("pr-times.json"),
    }
}

/// A merge obd saw: the PR is merged, and keeps any time it already has.
fn with_times(mut pr: Obj, slug: Option<&str>, times: &Obj) -> Obj {
    let seen = slug
        .zip(number(&pr))
        .and_then(|(slug, num)| times.get(&key_of(slug, num))?.as_object());

    if let Some(seen) = seen {
        for (key, value) in seen {
            if text_of(&pr, key).is_none() {
                pr.insert(key.clone(), value.clone());
            }
        }
        pr.insert("state".to_owned(), Value::from("merged"));
    }
    pr
}

fn status_state(status: &str) -> Option<&'static str> {
    Some(match status {
        "merged" => "merged",
        "closed" => "closed",
        "blocked" => "draft",
        "mergeable" | "failing" | "conflict" | "pending" => "open",
        "unknown" => "unknown",
        _ => return None,
    })
}

/// Entries with no PR number are left out.
fn cache_prs(cache: &Obj, repo: &str) -> Vec<Obj> {
    cache
        .get("links")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|link| {
            let pr = link.get("pr")?;

            (pr.get("repo").and_then(Value::as_str) == Some(repo)).then(|| cache_pr(link, pr))?
        })
        .collect()
}

/// `unknown` for anything else.
fn link_state(link: &Value) -> &'static str {
    link.get("status")
        .and_then(Value::as_str)
        .and_then(status_state)
        .unwrap_or("unknown")
}

fn cache_pr(link: &Value, pr: &Value) -> Option<Obj> {
    let state = link_state(link);
    let mut pair = Obj::new();

    pair.insert(
        "number".to_owned(),
        pr.get("number")
            .filter(|number| number.is_number())?
            .clone(),
    );
    let draft = pr
        .get("draft")
        .is_some_and(|dir| dir.as_bool().unwrap_or_else(|| !dir.is_null()));
    let state = if draft && state == "open" {
        "draft"
    } else {
        state
    };

    pair.insert("state".to_owned(), Value::from(state));

    if let Some(title) = pr
        .get("title")
        .filter(|title| title.as_str().is_some_and(|text| !text.is_empty()))
    {
        pair.insert("title".to_owned(), title.clone());
    }

    if let Some(url) = link
        .get("url")
        .and_then(Value::as_str)
        .filter(|url_val| !url_val.is_empty())
    {
        pair.insert("url".to_owned(), Value::from(url));
    }

    if let Some(layer) = pr.get("layer").filter(|value| !value.is_null()) {
        pair.insert("layer".to_owned(), layer.clone());
    }
    if let Some(stack) = pr
        .get("stack")
        .and_then(Value::as_array)
        .filter(|stack| !stack.is_empty())
    {
        pair.insert("stack".to_owned(), Value::Array(stack.clone()));
    }

    Some(pair)
}

fn number(pr: &Obj) -> Option<f64> {
    pr.get("number").and_then(Value::as_f64)
}

/// A later sighting wins, keeping what an earlier one knew. A PR with no number is left out.
fn merge_pr(prs: &mut Vec<Obj>, now: Obj) {
    let Some(num) = number(&now) else {
        return;
    };

    match prs.iter_mut().find(|pr| number(pr) == Some(num)) {
        Some(old) => old.extend(now),
        None => prs.push(now),
    }
}

/// Lowest number first.
fn by_number(mut prs: Vec<Obj>) -> Vec<Obj> {
    prs.sort_by(|arg, right| {
        number(arg)
            .unwrap_or(0.0)
            .total_cmp(&number(right).unwrap_or(0.0))
    });
    prs
}

/// The number as JavaScript prints it.
fn key_of(slug: &str, number: f64) -> String {
    format!("{slug}#{}", js_str(number))
}

fn put<Item>(entries: &mut Vec<(String, Item)>, name: &str, value: Item) {
    match entries.iter_mut().find(|(number, _)| number == name) {
        Some((_, slot)) => *slot = value,
        None => entries.push((name.to_owned(), value)),
    }
}

/// Non-objects are left out.
fn objects(value: Option<&Value>, key: &str) -> Vec<Obj> {
    value
        .and_then(|value| value.get(key))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|obj| obj.as_object().cloned())
        .collect()
}

/// The claim overrides what the snapshot and the top cache know of its PRs.
fn claim_link(
    repo: &str,
    claim: &RepoClaim,
    prev: Option<&Obj>,
    slug: Option<String>,
    cache: &Obj,
) -> Obj {
    let mut prs: Vec<Obj> = Vec::new();

    for pair in objects(prev.map(|pair| Value::Object(pair.clone())).as_ref(), "prs") {
        merge_pr(&mut prs, pair);
    }
    let claimed_pr = claim.pr.clone().filter(Value::is_number);

    for pair in cache_prs(cache, repo) {
        merge_pr(&mut prs, pair);
    }

    if let Some(number) = &claimed_pr {
        merge_claimed_pr(&mut prs, repo, claim, cache, number);
    }
    let mut link = Obj::new();

    link.insert("repo".to_owned(), Value::from(repo));
    link.insert(
        "prs".to_owned(),
        Value::Array(prs.into_iter().map(Value::Object).collect()),
    );

    insert_claim_fields(&mut link, claim, slug, claimed_pr);
    link
}

/// Merged once the cache says every claimed branch merged.
fn merge_claimed_pr(
    prs: &mut Vec<Obj>,
    repo: &str,
    claim: &RepoClaim,
    cache: &Obj,
    number: &Value,
) {
    merge_pr(prs, Obj::from_iter([("number".to_owned(), number.clone())]));

    if cache
        .get("merged")
        .and_then(Value::as_object)
        .is_some_and(|found| found.contains_key(repo))
        && cache
            .get("branches")
            .and_then(Value::as_object)
            .and_then(|right| right.get(repo))
            == claim.branch.as_ref()
    {
        merge_pr(
            prs,
            Obj::from_iter([
                ("number".to_owned(), number.clone()),
                ("state".to_owned(), Value::from("merged")),
            ]),
        );
    }
}

fn insert_claim_fields(
    link: &mut Obj,
    claim: &RepoClaim,
    slug: Option<String>,
    claimed_pr: Option<Value>,
) {
    if let Some(text) = slug.filter(|text| !text.is_empty()) {
        link.insert("slug".to_owned(), Value::from(text));
    }

    if let Some(right) = claim
        .branch
        .as_ref()
        .filter(|right| right.as_str().is_some_and(|text| !text.is_empty()))
    {
        link.insert("branch".to_owned(), right.clone());
    }

    if let Some(number) = claimed_pr {
        link.insert("claimedPr".to_owned(), number);
    }

    if let Some(rule) = claim.rebound_from.as_ref().filter(|rule| !rule.is_null()) {
        link.insert("reboundFrom".to_owned(), rule.clone());
    }
}

fn text_of(obj: &Obj, key: &str) -> Option<String> {
    obj.get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// Only times that parse as dates count.
fn earliest<'a>(times: impl IntoIterator<Item = Option<&'a str>>) -> Option<String> {
    let mut best: Option<(f64, &str)> = None;

    for text in times.into_iter().flatten() {
        if let Some(ms) = parse_iso(text)
            && best.is_none_or(|(right, _)| ms < right)
        {
            best = Some((ms, text));
        }
    }
    best.map(|(_, text)| text.to_owned())
}

/// Only times that parse as dates count.
fn latest<'a>(times: impl IntoIterator<Item = Option<&'a str>>) -> Option<String> {
    let mut best: Option<(f64, &str)> = None;

    for text in times.into_iter().flatten() {
        if let Some(ms) = parse_iso(text)
            && best.is_none_or(|(right, _)| ms > right)
        {
            best = Some((ms, text));
        }
    }
    best.map(|(_, text)| text.to_owned())
}

/// Non-objects are left out.
fn list<'a>(raw: &'a Obj, key: &str) -> Vec<&'a Obj> {
    raw.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .collect()
}

fn str_of<'a>(obj: &'a Obj, key: &str) -> Option<&'a str> {
    obj.get(key).and_then(Value::as_str)
}

/// None unless every check on the head commit passed.
fn rollup_green_at(checks: &[&Obj]) -> Option<String> {
    if checks.is_empty() {
        return None;
    }
    let outcomes: Vec<String> = checks
        .iter()
        .map(|ch| {
            str_of(ch, "conclusion")
                .filter(|text| !text.is_empty())
                .or_else(|| str_of(ch, "state").filter(|text| !text.is_empty()))
                .unwrap_or_default()
                .to_uppercase()
        })
        .collect();
    let ok = |obj: &String| matches!(obj.as_str(), "SUCCESS" | "NEUTRAL" | "SKIPPED");

    if !outcomes.iter().all(ok) || !outcomes.iter().any(|obj| obj == "SUCCESS") {
        return None;
    }
    latest(checks.iter().map(|ch| str_of(ch, "completedAt")))
}

/// Keys are in a fixed order. `events` are the ready-for-review times, none when they could not be read.
fn lifecycle_of(raw: &Obj, events: Option<&[String]>) -> Vec<(&'static str, Value)> {
    let created = text_of(raw, "createdAt");
    let own = raw
        .get("author")
        .and_then(Value::as_object)
        .and_then(|arg| str_of(arg, "login"))
        .filter(|text| !text.is_empty());
    let reviews: Vec<&Obj> = list(raw, "reviews")
        .into_iter()
        .filter(|rule| str_of(rule, "state") != Some("PENDING"))
        .filter(|rule| {
            own.is_none_or(|me| {
                rule.get("author")
                    .and_then(Value::as_object)
                    .and_then(|arg| str_of(arg, "login"))
                    != Some(me)
            })
        })
        .collect();
    let commits: Vec<Option<&str>> = list(raw, "commits")
        .into_iter()
        .map(|ch| str_of(ch, "committedDate"))
        .collect();
    let ready = events.and_then(|event| {
        earliest(event.iter().map(|tail| Some(tail.as_str()))).or_else(|| {
            if raw.get("isDraft") == Some(&Value::Bool(true)) {
                None
            } else {
                created.clone()
            }
        })
    });
    let first_review = earliest(reviews.iter().map(|rule| str_of(rule, "submittedAt")));
    let approved = earliest(
        reviews
            .iter()
            .filter(|rule| str_of(rule, "state") == Some("APPROVED"))
            .map(|rule| str_of(rule, "submittedAt")),
    );
    let first_commit = earliest(commits.iter().copied());
    let green = rollup_green_at(&list(raw, "statusCheckRollup"));
    let mut out = Vec::new();

    for (key, value) in [
        ("readyAt", ready),
        ("firstReviewAt", first_review),
        ("approvedAt", approved),
        ("firstCommitAt", first_commit),
        ("firstGreenAt", green),
    ] {
        if let Some(value) = value {
            out.push((key, Value::from(value)));
        }
    }

    if !commits.is_empty() {
        out.push(("commits", Value::from(commits.len())));

        if let Some(opened) = created.as_deref().and_then(parse_iso) {
            let after = commits
                .iter()
                .filter(|ch| {
                    ch.filter(|ch| !ch.is_empty())
                        .and_then(parse_iso)
                        .is_some_and(|tail| tail > opened)
                })
                .count();

            out.push(("commitsAfterOpen", Value::from(after)));
        }
    }
    out
}

fn pr_state(state: Option<&str>, draft: bool) -> &'static str {
    match state {
        Some("MERGED") => "merged",
        Some("CLOSED") => "closed",
        Some("OPEN") if draft => "draft",
        Some("OPEN") => "open",
        _ => "unknown",
    }
}

pub(crate) fn enrich(mut pr: Obj, slug: &str, looked: &Looked, noted: &Obj, now: f64) -> Obj {
    let Some(name) = number(&pr) else {
        return pr;
    };
    let raw = &looked.raw;

    if let Some(url) = text_of(raw, "url") {
        pr.insert("url".to_owned(), Value::from(url));
    }

    if let Some(created) = text_of(raw, "createdAt") {
        pr.insert("createdAt".to_owned(), Value::from(created));
    }

    if let Some(merged) = text_of(raw, "mergedAt") {
        pr.insert("mergedAt".to_owned(), Value::from(merged));
    }
    let draft = raw.get("isDraft") == Some(&Value::Bool(true));

    pr.insert(
        "state".to_owned(),
        Value::from(pr_state(text_of(raw, "state").as_deref(), draft)),
    );
    let found = lifecycle_of(raw, Some(&looked.ready));
    let found_green = found
        .iter()
        .find(|(key, _)| *key == "firstGreenAt")
        .and_then(|(_, value)| value.as_str().map(str::to_owned));
    // the first green the server noted wins when it is earlier: the head may have been green before a later push
    let green = earliest([
        pr.get("firstGreenAt").and_then(Value::as_str),
        noted.get(&key_of(slug, name)).and_then(Value::as_str),
        found_green.as_deref(),
    ]);

    for (key, value) in found {
        pr.insert(key.to_owned(), value);
    }

    if let Some(guard) = green {
        pr.insert("firstGreenAt".to_owned(), Value::from(guard));
    }

    pr.insert("lifecycleAt".to_owned(), num(now));
    pr
}

pub(crate) fn wants_lookup(pr: &Obj) -> bool {
    let state = pr.get("state").and_then(Value::as_str);

    state != Some("closed")
        && (state != Some("merged")
            || pr
                .get("mergedAt")
                .is_none_or(|value| value.is_null() || value.as_str() == Some(""))
            || pr.get("lifecycleAt").is_none_or(Value::is_null))
}

/// The slug and number of each PR of `repo` that GitHub has to be asked about.
fn wanted_of(repo: &Obj) -> impl Iterator<Item = (String, u64)> {
    let slug = repo
        .get("slug")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);

    objects(Some(&Value::Object(repo.clone())), "prs")
        .into_iter()
        .filter(wants_lookup)
        .filter_map(move |pr| Some((slug.clone()?, pr.get("number")?.as_u64()?)))
}

/// `looked` is none when nothing may be asked; ordered by number.
pub(crate) fn with_greens(
    mut repo: Obj,
    noted: &Noted,
    looked: Option<&HashMap<(String, u64), Looked>>,
    now: f64,
) -> Value {
    let slug = repo.get("slug").and_then(Value::as_str).map(str::to_owned);
    let mut prs = Vec::new();

    for pr in objects(Some(&Value::Object(repo.clone())), "prs") {
        let mut pr = with_times(pr, slug.as_deref(), &noted.times);

        if let (Some(found), Some(text)) = (looked, slug.as_deref().filter(|text| !text.is_empty()))
            && wants_lookup(&pr)
        {
            let read = pr
                .get("number")
                .and_then(Value::as_u64)
                .and_then(|num| found.get(&(text.to_owned(), num)));

            // a failed lookup leaves the PR as it was
            prs.push(match read {
                Some(read) => enrich(pr, text, read, &noted.greens, now),
                None => pr,
            });
            continue;
        }
        let green = slug
            .as_deref()
            .zip(number(&pr))
            .and_then(|(text, num)| noted.greens.get(&key_of(text, num)));

        if let Some(guard) = green
            && pr
                .get("firstGreenAt")
                .is_none_or(|value| value.is_null() || value.as_str() == Some(""))
        {
            pr.insert("firstGreenAt".to_owned(), guard.clone());
        }
        prs.push(pr);
    }
    repo.insert(
        "prs".to_owned(),
        Value::Array(by_number(prs).into_iter().map(Value::Object).collect()),
    );
    Value::Object(repo)
}

// A guess from a recorded id that has no config beside it, so stricter than a tracker's own key shape.
fn provider_of(id: &str) -> &'static str {
    let plain =
        |text: &str| !text.is_empty() && !text.chars().any(|ch| ch == '#' || ch.is_whitespace());
    let ticket = id.split_once('-').is_some_and(|(key, number)| {
        key.len() >= 2
            && key.starts_with(|first: char| first.is_ascii_uppercase())
            && key
                .chars()
                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
            && is_digits(number)
    });
    let issue = is_digits(id)
        || id.split_once('#').is_some_and(|(repo, number)| {
            is_digits(number)
                && (repo.is_empty()
                    || repo
                        .split_once('/')
                        .is_some_and(|(owner, name)| plain(owner) && plain(name)))
        });

    match (ticket, issue) {
        (true, _) => "jira",
        (false, true) => "github",
        (false, false) => "unknown",
    }
}

/// The snapshot's items, then those the top cache's item links name.
fn items_of(old: Option<&Value>, cache: &Obj) -> Vec<Obj> {
    let mut items = objects(old, "items");

    for link in cache
        .get("links")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(item) = link.get("item") else {
            continue;
        };
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let mut next = Obj::new();

        next.insert("id".to_owned(), Value::from(id));
        next.insert("provider".to_owned(), Value::from(provider_of(id)));

        // an item link with no url takes the old url away
        if let Some(url) = link.get("url") {
            next.insert("url".to_owned(), url.clone());
        }

        if let Some(title) = item
            .get("title")
            .filter(|text| text.as_str().is_some_and(|str_val| !str_val.is_empty()))
        {
            next.insert("title".to_owned(), title.clone());
        }

        if let Some(labels) = item.get("labels") {
            next.insert("labels".to_owned(), labels.clone());
        }

        let held = items
            .iter()
            .position(|events| events.get("id").and_then(Value::as_str) == Some(id));
        let mut slot = held.map_or_else(Obj::new, |at| items.remove(at));

        for gone in ["url", "labels"] {
            if !next.contains_key(gone) {
                slot.remove(gone);
            }
        }
        slot.extend(next);
        items.push(slot);
    }
    items
}

struct Gathered {
    cache: Obj,
    old: Option<Value>,
    repos: Vec<(String, Obj)>,
}

fn gather(ws: &str, state: &Claimed<'_>, src: &Sources<'_>) -> Gathered {
    let cache = top_cache((src.tops)(ws));
    let old = snapshot(src.meta, ws);
    let mut repos: Vec<(String, Obj)> = Vec::new();

    for rule in objects(old.as_ref(), "repos") {
        let Some(name) = rule.get("repo").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };

        put(&mut repos, &name, rule);
    }

    for &(repo, claim) in &state.repos {
        let prev = repos
            .iter()
            .find(|(number, _)| number == repo)
            .map(|(_, rule)| rule);
        let slug = (src.slug)(&src.root.join(ws).join(repo)).or_else(|| {
            prev.and_then(|pr| pr.get("slug")?.as_str())
                .map(str::to_owned)
        });
        let link = claim_link(repo, claim, prev, slug, &cache);

        put(&mut repos, repo, link);
    }
    Gathered { cache, old, repos }
}

/// Each workspace's links, merged over its previous snapshot. The PRs of all of them are asked about together.
#[must_use]
pub(crate) fn read_all(claimed: &[(&str, Claimed<'_>)], src: &Sources<'_>, now: f64) -> Vec<Value> {
    let gathered: Vec<Gathered> = claimed
        .iter()
        .map(|(ws, state)| gather(ws, state, src))
        .collect();
    let looked = src.gh.map(|gh| {
        let wanted: BTreeSet<(String, u64)> = gathered
            .iter()
            .flat_map(|one| &one.repos)
            .flat_map(|(_, rule)| wanted_of(rule))
            .collect();

        lifecycle_query::read(gh, &wanted)
    });
    let noted = noted(src.meta);

    claimed
        .iter()
        .zip(gathered)
        .map(|((ws, state), one)| {
            let seen = Seen {
                looked: looked.as_ref(),
                noted: &noted,
                now,
            };

            finish(ws, state, one, &seen)
        })
        .collect()
}

/// What was read once for every workspace.
struct Seen<'a> {
    looked: Option<&'a HashMap<(String, u64), Looked>>,
    noted: &'a Noted,
    now: f64,
}

fn finish(ws: &str, state: &Claimed<'_>, gathered: Gathered, seen: &Seen<'_>) -> Value {
    let &Seen { looked, noted, now } = seen;
    let Gathered { cache, old, repos } = gathered;
    let full = repos
        .into_iter()
        .map(|(_, rule)| with_greens(rule, noted, looked, now))
        .collect::<Vec<_>>();
    let items = items_of(old.as_ref(), &cache);
    let mut links = Obj::new();

    links.insert("v".to_owned(), Value::from(1));
    links.insert("ws".to_owned(), Value::from(ws));
    links.insert("observedAt".to_owned(), num(now));
    links.insert(
        "agent".to_owned(),
        Value::from(state.agent.unwrap_or("claude")),
    );
    links.insert("repos".to_owned(), Value::Array(full));
    links.insert(
        "items".to_owned(),
        Value::Array(items.into_iter().map(Value::Object).collect()),
    );

    if let Some(created) = state
        .created
        .map(str::to_owned)
        .or_else(|| old.as_ref()?.get("created")?.as_str().map(str::to_owned))
    {
        links.insert("created".to_owned(), Value::from(created));
    }
    Value::Object(links)
}

/// By rename, so a reader never sees half a file.
pub(crate) fn write_snapshot(meta: &Path, ws: &str, links: &Value) -> std::io::Result<()> {
    let dir = meta.join("links");

    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let file = dir.join(format!("{}.json", safe(ws)));
    let text = serde_json::to_string(links)?;
    ob_fs::write_atomic_mode(&file, text.as_bytes(), 0o600).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    #[test]
    fn malformed_entries_are_left_out_of_the_links() {
        use super::{Claimed, RepoClaim, Sources, read_all};

        let dir = tempfile::tempdir().expect("tempdir");
        let meta = dir.path();
        let held: Value = serde_json::from_str(
            r#"{"at":1,"links":[
                {"status":7,"pr":{"repo":"app","number":3}},
                {"status":"merged","pr":{"repo":"app"}},
                {"item":{}}
            ]}"#,
        )
        .expect("cache");
        let claim: RepoClaim = serde_json::from_str(r#"{"pr":"12"}"#).expect("claim");

        let claimed = Claimed {
            repos: vec![("app", &claim)],
            created: None,
            agent: None,
        };
        let links = &read_all(
            &[("w1", claimed)],
            &Sources {
                meta,
                root: meta,
                slug: &|_| None,
                tops: &|_| Some(held.clone()),
                gh: None,
            },
            0.0,
        )[0];

        assert_eq!(
            (&links["repos"], &links["items"]),
            (
                &serde_json::json!([{ "repo": "app", "prs": [{ "number": 3, "state": "unknown" }] }]),
                &serde_json::json!([])
            )
        );
    }

    use super::*;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[test]
    fn the_cache_reading_orders_the_items_and_drops_removed_labels() {
        let old = serde_json::json!({ "items": [{ "id": "2", "labels": ["bug"] }] });
        let cache =
            serde_json::json!({ "links": [{ "item": { "id": "1" } }, { "item": { "id": "2" } }] });
        let cache = cache.as_object().cloned().unwrap_or_default();

        assert_eq!(
            Value::from(
                items_of(Some(&old), &cache)
                    .into_iter()
                    .map(Value::Object)
                    .collect::<Vec<_>>()
            ),
            serde_json::json!([
                { "id": "1", "provider": "github" },
                { "id": "2", "provider": "github" }
            ])
        );
    }

    #[rstest]
    #[case("ENG-123", "jira")]
    #[case("A-1", "unknown")]
    #[case("#12", "github")]
    #[case("12", "github")]
    #[case("o/r#12", "github")]
    #[case("o/r", "unknown")]
    #[case("ENG-x", "unknown")]
    fn the_provider_of_an_item(#[case] id: &str, #[case] want: &str) {
        assert_eq!(provider_of(id), want);
    }

    #[rstest]
    #[case("a b/c", "a_b_c")]
    #[case("ws@1.x-y_z", "ws@1.x-y_z")]
    fn snapshot_file_names(#[case] ws: &str, #[case] want: &str) {
        assert_eq!(safe(ws), want);
    }
}
