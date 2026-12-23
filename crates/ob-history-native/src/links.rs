//! The links of a claimed workspace: `readLinks` of `src/stats-links.ts` with no `gh` lookups, as `overbridge history --by prs` reads them.
//!
//! The claims in `state.json`, the top panel's cache (`<meta>/top/<ws>.json`), the workspace's previous snapshot, the git remote of each claimed
//! worktree and the recorded first-green times are merged as the TypeScript does. Anything it would read differently (a PR
//! entry of the wrong type, say, where TypeScript throws and the caller falls back to the snapshot) is `None`, so the
//! TypeScript command answers.

use std::os::unix::fs::DirBuilderExt as _;
use std::path::Path;

use serde::Deserialize;
use serde_json::{Map, Value};

use ob_history::num::{js_str, num};
use ob_history::time::parse_iso;

use crate::Gh;

/// One repo's claim in `state.json`.
#[derive(Deserialize)]
pub(crate) struct RepoClaim {
    pub(crate) branch: Option<Value>,
    pub(crate) pr: Option<Value>,
    #[serde(rename = "reboundFrom")]
    pub(crate) rebound_from: Option<Value>,
}

/// The parts of a workspace's state the links read.
pub(crate) struct Claimed<'a> {
    pub(crate) repos: Vec<(&'a str, &'a RepoClaim)>,
    pub(crate) created: Option<&'a str>,
    pub(crate) agent: Option<&'a str>,
}

/// Where the links come from. `slug` reads `owner/name` of the `origin` remote of a worktree.
pub(crate) struct Sources<'a> {
    pub(crate) meta: &'a Path,
    pub(crate) root: &'a Path,
    pub(crate) slug: &'a dyn Fn(&Path) -> Option<String>,
    /// Runs `gh` with these arguments for the PR lookups; none leaves the PRs as the snapshot and the top cache know them.
    pub(crate) gh: Option<Gh<'a>>,
}

type Obj = Map<String, Value>;

/// `safe` of `stats-links.ts`: the file name of a workspace's snapshot.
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

/// `readSnapshot`: the saved links of `ws`, when the file is a snapshot.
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

/// `topCacheFault` is none: every field the panes read has its type.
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

/// `readTopCache`: a missing, unreadable or misshapen file is the empty cache.
fn top_cache(meta: &Path, ws: &str) -> Obj {
    std::fs::read_to_string(meta.join("top").join(format!("{ws}.json")))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(cache_ok)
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

/// `readGreens`: first-green times by `owner/name#number`.
fn greens(meta: &Path) -> Obj {
    std::fs::read_to_string(meta.join("pr-green.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| {
            if let Value::Object(obj) = value {
                Some(obj)
            } else {
                None
            }
        })
        .map_or_else(Obj::new, |obj| {
            obj.into_iter()
                .filter(|(_, value)| value.as_str().is_some_and(|str_val| !str_val.is_empty()))
                .collect()
        })
}

/// `STATUS_STATE`.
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

/// `cachePrs`: the PRs of `repo` the top panel knows; an entry with no PR number is left out.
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

/// The panel state a cache entry's `status` names; `unknown` for anything else.
fn link_state(link: &Value) -> &'static str {
    link.get("status")
        .and_then(Value::as_str)
        .and_then(status_state)
        .unwrap_or("unknown")
}

/// One cache entry's PR as the link keeps it.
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

/// The key of a map keyed by PR number.
fn number(pr: &Obj) -> Option<f64> {
    pr.get("number").and_then(Value::as_f64)
}

/// `prs.set(n, mergePr(prs.get(n), now))`: a later sighting wins, keeping what an earlier one knew. A PR with no number
/// is left out.
fn merge_pr(prs: &mut Vec<Obj>, now: Obj) {
    let Some(num) = number(&now) else {
        return;
    };

    match prs.iter_mut().find(|pr| number(pr) == Some(num)) {
        Some(old) => old.extend(now),
        None => prs.push(now),
    }
}

/// `byNumber`: one entry per number, lowest first.
fn by_number(mut prs: Vec<Obj>) -> Vec<Obj> {
    prs.sort_by(|arg, right| {
        number(arg)
            .unwrap_or(0.0)
            .total_cmp(&number(right).unwrap_or(0.0))
    });
    prs
}

/// `keyOf`: `<slug>#<number>` as JavaScript prints the number.
fn key_of(slug: &str, number: f64) -> String {
    format!("{slug}#{}", js_str(number))
}

/// `providerOf`.
fn provider_of(id: &str) -> &'static str {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|right| right.is_ascii_digit());
    let jira = id.split_once('-').is_some_and(|(key, number)| {
        let mut chars = key.chars();

        chars.next().is_some_and(|ch| ch.is_ascii_uppercase())
            && key.len() >= 2
            && key
                .chars()
                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
            && digits(number)
    });
    let plain =
        |text: &str| !text.is_empty() && !text.chars().any(|ch| ch == '#' || ch.is_whitespace());
    let github = id.split_once('#').is_some_and(|(repo, number)| {
        digits(number)
            && (repo.is_empty()
                || repo
                    .split_once('/')
                    .is_some_and(|(obj, rule)| plain(obj) && plain(rule)))
    }) || digits(id);

    if jira {
        "jira"
    } else if github {
        "github"
    } else {
        "unknown"
    }
}

/// An entry of a map keyed by name, replaced when present and appended when not.
fn put<Item>(entries: &mut Vec<(String, Item)>, name: &str, value: Item) {
    match entries.iter_mut().find(|(number, _)| number == name) {
        Some((_, slot)) => *slot = value,
        None => entries.push((name.to_owned(), value)),
    }
}

/// The objects in the array field `key` of `v`; what is not an object is left out.
fn objects(value: Option<&Value>, key: &str) -> Vec<Obj> {
    value
        .and_then(|value| value.get(key))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|obj| obj.as_object().cloned())
        .collect()
}

/// One claimed repo's link: the claim over what the snapshot and the top cache know of its PRs.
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

/// The claim's own PR, merged once the cache says every claimed branch merged.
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

/// The slug, branch, claimed PR and rebound-from of a link, for the ones that have them.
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

const PR_FIELDS: &str =
    "mergedAt,createdAt,url,state,isDraft,author,reviews,commits,statusCheckRollup";

fn text_of(obj: &Obj, key: &str) -> Option<String> {
    obj.get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// `earliest`: the first of the times that parse as dates, as the text it came in.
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

/// `latest`: the last of the times that parse as dates.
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

/// The objects in the array field `key` of `raw`; what is not an object is left out.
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

/// `rollupGreenAt`: when the newest check finished, if every check on the head commit passed.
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

/// `lifecycleOf`: the lifecycle facts of a `gh pr view` reply, in the order the TypeScript sets them. `events` are the ready-for-review
/// times, none when they could not be read.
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

/// `prState`.
fn pr_state(state: Option<&str>, draft: bool) -> &'static str {
    match state {
        Some("MERGED") => "merged",
        Some("CLOSED") => "closed",
        Some("OPEN") if draft => "draft",
        Some("OPEN") => "open",
        _ => "unknown",
    }
}

/// `enrich`: a PR's url, state, merge time and lifecycle from `gh pr view`. A failed lookup leaves it as it was.
fn enrich(mut pr: Obj, slug: &str, gh: Gh<'_>, noted: &Obj, now: f64) -> Obj {
    let Some(name) = number(&pr) else {
        return pr;
    };
    let number_text = js_str(name);
    let Some(reply) = gh(&["pr", "view", &number_text, "-R", slug, "--json", PR_FIELDS]) else {
        return pr;
    };
    let Ok(Value::Object(raw)) = serde_json::from_str::<Value>(&reply) else {
        return pr;
    };

    if let Some(url) = text_of(&raw, "url") {
        pr.insert("url".to_owned(), Value::from(url));
    }

    if let Some(created) = text_of(&raw, "createdAt") {
        pr.insert("createdAt".to_owned(), Value::from(created));
    }

    if let Some(merged) = text_of(&raw, "mergedAt") {
        pr.insert("mergedAt".to_owned(), Value::from(merged));
    }
    let draft = raw.get("isDraft") == Some(&Value::Bool(true));

    pr.insert(
        "state".to_owned(),
        Value::from(pr_state(text_of(&raw, "state").as_deref(), draft)),
    );
    let events = gh(&[
        "api",
        &format!("repos/{slug}/issues/{number_text}/events"),
        "--paginate",
        "--jq",
        r#".[] | select(.event=="ready_for_review") | .created_at"#,
    ])
    .map(|out| {
        out.lines()
            .map(str::trim)
            .filter(|link| !link.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    });
    let found = lifecycle_of(&raw, events.as_deref());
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

    if events.is_some() {
        pr.insert("lifecycleAt".to_owned(), num(now));
    }
    pr
}

/// `withNoted` (or `enrich`, for a PR whose lifecycle is not known yet) over a repo's PRs, then `byNumber`.
fn with_greens(mut repo: Obj, noted: &Obj, gh: Option<Gh<'_>>, now: f64) -> Value {
    let slug = repo.get("slug").and_then(Value::as_str).map(str::to_owned);
    let mut prs = Vec::new();

    for mut pr in objects(Some(&Value::Object(repo.clone())), "prs") {
        let state = pr.get("state").and_then(Value::as_str);
        let wants_lookup = state != Some("merged")
            || pr
                .get("mergedAt")
                .is_none_or(|value| value.is_null() || value.as_str() == Some(""))
            || pr.get("lifecycleAt").is_none_or(Value::is_null);

        if let (Some(run), Some(text)) = (gh, slug.as_deref().filter(|text| !text.is_empty()))
            && wants_lookup
            && state != Some("closed")
        {
            prs.push(enrich(pr, text, run, noted, now));
            continue;
        }
        let green = slug
            .as_deref()
            .zip(number(&pr))
            .and_then(|(text, num)| noted.get(&key_of(text, num)));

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

/// The work items of the snapshot, then those the top cache's item links name.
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

        // an item link with no url takes the old url away, as the object spread in TypeScript does
        if let Some(url) = link.get("url") {
            next.insert("url".to_owned(), url.clone());
        }

        if let Some(title) = item
            .get("title")
            .filter(|text| text.as_str().is_some_and(|str_val| !str_val.is_empty()))
        {
            next.insert("title".to_owned(), title.clone());
        }

        match items
            .iter_mut()
            .find(|events| events.get("id").and_then(Value::as_str) == Some(id))
        {
            Some(slot) => {
                if next.get("url").is_none() {
                    slot.remove("url");
                }
                slot.extend(next);
            }
            None => items.push(next),
        }
    }
    items
}

/// The links of `ws` now, merged over its previous snapshot.
#[must_use]
pub(crate) fn read_links(ws: &str, state: &Claimed<'_>, src: &Sources<'_>, now: f64) -> Value {
    let cache = top_cache(src.meta, ws);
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
    let noted = greens(src.meta);
    let full = repos
        .into_iter()
        .map(|(_, rule)| with_greens(rule, &noted, src.gh, now))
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

/// `writeSnapshot`: keep `links` for `ws`, by rename, so a reader never sees half a file.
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

/// `ownerRepo`: `owner/name` of a GitHub remote URL (ssh or https).
#[must_use]
pub(crate) fn owner_repo(url: &str) -> Option<String> {
    let mut from = 0;

    while let Some(at) = url.get(from..)?.find("github.com") {
        let rest = url.get(from.saturating_add(at).saturating_add("github.com".len())..)?;

        from = from.saturating_add(at).saturating_add(1);

        let Some(rest) = rest.strip_prefix([':', '/']) else {
            continue;
        };
        let Some((owner, name)) = rest.split_once('/') else {
            continue;
        };
        let name = name.strip_suffix('/').unwrap_or(name);
        let name = if name.len() > 4 {
            name.strip_suffix(".git").unwrap_or(name)
        } else {
            name
        };
        let plain = |text: &str| {
            !text.is_empty() && !text.chars().any(|ch| ch == '/' || ch.is_whitespace())
        };

        if plain(owner) && plain(name) {
            return Some(format!("{owner}/{name}"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn malformed_entries_are_left_out_of_the_links() {
        use super::{Claimed, RepoClaim, Sources, read_links};

        let dir = tempfile::tempdir().expect("tempdir");
        let meta = dir.path();
        std::fs::create_dir_all(meta.join("top")).expect("top");
        std::fs::write(
            meta.join("top/w1.json"),
            r#"{"at":1,"links":[
                {"status":7,"pr":{"repo":"app","number":3}},
                {"status":"merged","pr":{"repo":"app"}},
                {"item":{}}
            ]}"#,
        )
        .expect("cache");
        let claim: RepoClaim = serde_json::from_str(r#"{"pr":"12"}"#).expect("claim");

        let links = read_links(
            "w1",
            &Claimed {
                repos: vec![("app", &claim)],
                created: None,
                agent: None,
            },
            &Sources {
                meta,
                root: meta,
                slug: &|_| None,
                gh: None,
            },
            0.0,
        );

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

    #[rstest]
    #[case("git@github.com:o/r.git", Some("o/r"))]
    #[case("https://github.com/o/r", Some("o/r"))]
    #[case("https://github.com/o/r/", Some("o/r"))]
    #[case("https://github.com/o/.git", Some("o/.git"))]
    #[case("https://github.com/o/r.git/", Some("o/r"))]
    #[case("https://gitlab.com/o/r.git", None)]
    #[case("https://github.com/o", None)]
    #[case("https://github.com/o/r/extra", None)]
    fn the_slug_of_a_remote(#[case] url: &str, #[case] want: Option<&str>) {
        assert_eq!(owner_repo(url).as_deref(), want);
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
