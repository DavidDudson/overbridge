//! The links of a claimed workspace: `readLinks` of `src/stats-links.ts` with no `gh` lookups, as `overbridge history --by prs` reads them.
//!
//! The claims in `state.json`, the top panel's cache (`<meta>/top/<ws>.json`), the workspace's previous snapshot, the git remote of each claimed
//! worktree and the recorded first-green times are merged as the TypeScript does. Anything it would read differently (a PR
//! entry of the wrong type, say, where TypeScript throws and the caller falls back to the snapshot) is `None`, so the
//! TypeScript command answers.

use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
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
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '@' | '.' | '-') {
                c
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
    let Some(o) = raw.as_object() else {
        return false;
    };
    let typed = |k: &str, ok: fn(&Value) -> bool| o.get(k).is_none_or(ok);

    ["headline", "title", "message", "priority", "priorityIcon"]
        .iter()
        .all(|k| typed(k, Value::is_string))
        && ["prsOpen", "draftOnly"]
            .iter()
            .all(|k| typed(k, Value::is_boolean))
        && ["prActiveAt", "restCheckedAt"]
            .iter()
            .all(|k| typed(k, Value::is_number))
        && ["merged", "branches", "buttons", "buttonRuns"]
            .iter()
            .all(|k| typed(k, Value::is_object))
        && o.get("links").is_some_and(Value::is_array)
        && o.get("at").is_some_and(Value::is_number)
}

/// `readTopCache`: a missing, unreadable or misshapen file is the empty cache.
fn top_cache(meta: &Path, ws: &str) -> Obj {
    std::fs::read_to_string(meta.join("top").join(format!("{ws}.json")))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(cache_ok)
        .and_then(|v| match v {
            Value::Object(o) => Some(o),
            _ => None,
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
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| match v {
            Value::Object(o) => Some(o),
            _ => None,
        })
        .map_or_else(Obj::new, |o| {
            o.into_iter()
                .filter(|(_, v)| v.as_str().is_some_and(|s| !s.is_empty()))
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

/// `cachePrs`: the PRs of `repo` the top panel knows, or none when an entry is not what the panel writes.
fn cache_prs(cache: &Obj, repo: &str) -> Option<Vec<Obj>> {
    let mut out = Vec::new();

    for l in cache.get("links")?.as_array()? {
        let Some(pr) = l.get("pr").filter(|p| !p.is_null()) else {
            continue;
        };

        if pr.get("repo").and_then(Value::as_str) != Some(repo) {
            continue;
        }
        let state = match l.get("status") {
            None | Some(Value::Null) => "unknown",
            Some(Value::String(s)) if s.is_empty() => "unknown",
            Some(Value::String(s)) => status_state(s)?,
            Some(_) => return None,
        };
        let mut p = Obj::new();

        p.insert(
            "number".to_owned(),
            pr.get("number").filter(|n| n.is_number())?.clone(),
        );
        let draft = pr
            .get("draft")
            .is_some_and(|d| d.as_bool().unwrap_or_else(|| !d.is_null()));
        let state = if draft && state == "open" {
            "draft"
        } else {
            state
        };

        p.insert("state".to_owned(), Value::from(state));

        if let Some(url) = l
            .get("url")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
        {
            p.insert("url".to_owned(), Value::from(url));
        }

        if let Some(layer) = pr.get("layer").filter(|v| !v.is_null()) {
            p.insert("layer".to_owned(), layer.clone());
        }
        let stack = pr.get("stack")?.as_array()?;

        if !stack.is_empty() {
            p.insert("stack".to_owned(), Value::Array(stack.clone()));
        }
        out.push(p);
    }
    Some(out)
}

/// The key of a map keyed by PR number.
fn number(p: &Obj) -> Option<f64> {
    p.get("number").and_then(Value::as_f64)
}

/// `prs.set(n, mergePr(prs.get(n), now))`: a later sighting wins, keeping what an earlier one knew.
fn merge_pr(prs: &mut Vec<Obj>, now: Obj) -> Option<()> {
    let n = number(&now)?;

    match prs.iter_mut().find(|p| number(p) == Some(n)) {
        Some(old) => old.extend(now),
        None => prs.push(now),
    }
    Some(())
}

/// `byNumber`: one entry per number, lowest first.
fn by_number(mut prs: Vec<Obj>) -> Vec<Obj> {
    prs.sort_by(|a, b| {
        number(a)
            .unwrap_or(0.0)
            .total_cmp(&number(b).unwrap_or(0.0))
    });
    prs
}

/// `keyOf`: `<slug>#<number>` as JavaScript prints the number.
fn key_of(slug: &str, n: f64) -> String {
    format!("{slug}#{}", js_str(n))
}

/// `providerOf`.
fn provider_of(id: &str) -> &'static str {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let jira = id.split_once('-').is_some_and(|(key, n)| {
        let mut chars = key.chars();

        chars.next().is_some_and(|c| c.is_ascii_uppercase())
            && key.len() >= 2
            && key
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            && digits(n)
    });
    let plain = |s: &str| !s.is_empty() && !s.chars().any(|c| c == '#' || c.is_whitespace());
    let github = id.split_once('#').is_some_and(|(repo, n)| {
        digits(n)
            && (repo.is_empty()
                || repo
                    .split_once('/')
                    .is_some_and(|(o, r)| plain(o) && plain(r)))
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
fn put<T>(entries: &mut Vec<(String, T)>, name: &str, value: T) {
    match entries.iter_mut().find(|(n, _)| n == name) {
        Some((_, slot)) => *slot = value,
        None => entries.push((name.to_owned(), value)),
    }
}

/// The objects in the array field `key` of `v`, none when one is not an object.
fn objects(v: Option<&Value>, key: &str) -> Option<Vec<Obj>> {
    v.and_then(|v| v.get(key))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|o| o.as_object().cloned())
        .collect()
}

/// One claimed repo's link: the claim over what the snapshot and the top cache know of its PRs.
fn claim_link(
    repo: &str,
    claim: &RepoClaim,
    prev: Option<&Obj>,
    slug: Option<String>,
    cache: &Obj,
) -> Option<Obj> {
    let mut prs: Vec<Obj> = Vec::new();

    for p in objects(prev.map(|p| Value::Object(p.clone())).as_ref(), "prs")? {
        merge_pr(&mut prs, p)?;
    }
    let claimed_pr = match &claim.pr {
        None => None,
        Some(n) if n.is_number() => Some(n.clone()),
        Some(_) => return None,
    };

    for p in cache_prs(cache, repo)? {
        merge_pr(&mut prs, p)?;
    }

    if let Some(n) = &claimed_pr {
        merge_pr(&mut prs, Obj::from_iter([("number".to_owned(), n.clone())]))?;
    }

    // the claim's own PR is merged once the cache says every claimed branch merged
    if let Some(n) = &claimed_pr
        && cache
            .get("merged")
            .and_then(Value::as_object)
            .is_some_and(|m| m.contains_key(repo))
        && cache
            .get("branches")
            .and_then(Value::as_object)
            .and_then(|b| b.get(repo))
            == claim.branch.as_ref()
    {
        merge_pr(
            &mut prs,
            Obj::from_iter([
                ("number".to_owned(), n.clone()),
                ("state".to_owned(), Value::from("merged")),
            ]),
        )?;
    }
    let mut link = Obj::new();

    link.insert("repo".to_owned(), Value::from(repo));
    link.insert(
        "prs".to_owned(),
        Value::Array(prs.into_iter().map(Value::Object).collect()),
    );

    if let Some(s) = slug.filter(|s| !s.is_empty()) {
        link.insert("slug".to_owned(), Value::from(s));
    }

    if let Some(b) = claim
        .branch
        .as_ref()
        .filter(|b| b.as_str().is_some_and(|s| !s.is_empty()))
    {
        link.insert("branch".to_owned(), b.clone());
    }

    if let Some(n) = claimed_pr {
        link.insert("claimedPr".to_owned(), n);
    }

    if let Some(r) = claim.rebound_from.as_ref().filter(|r| !r.is_null()) {
        link.insert("reboundFrom".to_owned(), r.clone());
    }
    Some(link)
}

const PR_FIELDS: &str =
    "mergedAt,createdAt,url,state,isDraft,author,reviews,commits,statusCheckRollup";

fn text_of(o: &Obj, key: &str) -> Option<String> {
    o.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// `earliest`: the first of the times that parse as dates, as the text it came in.
fn earliest<'a>(times: impl IntoIterator<Item = Option<&'a str>>) -> Option<String> {
    let mut best: Option<(f64, &str)> = None;

    for t in times.into_iter().flatten() {
        if let Some(ms) = parse_iso(t)
            && best.is_none_or(|(b, _)| ms < b)
        {
            best = Some((ms, t));
        }
    }
    best.map(|(_, t)| t.to_owned())
}

/// `latest`: the last of the times that parse as dates.
fn latest<'a>(times: impl IntoIterator<Item = Option<&'a str>>) -> Option<String> {
    let mut best: Option<(f64, &str)> = None;

    for t in times.into_iter().flatten() {
        if let Some(ms) = parse_iso(t)
            && best.is_none_or(|(b, _)| ms > b)
        {
            best = Some((ms, t));
        }
    }
    best.map(|(_, t)| t.to_owned())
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

fn str_of<'a>(o: &'a Obj, key: &str) -> Option<&'a str> {
    o.get(key).and_then(Value::as_str)
}

/// `rollupGreenAt`: when the newest check finished, if every check on the head commit passed.
fn rollup_green_at(checks: &[&Obj]) -> Option<String> {
    if checks.is_empty() {
        return None;
    }
    let outcomes: Vec<String> = checks
        .iter()
        .map(|c| {
            str_of(c, "conclusion")
                .filter(|s| !s.is_empty())
                .or_else(|| str_of(c, "state").filter(|s| !s.is_empty()))
                .unwrap_or_default()
                .to_uppercase()
        })
        .collect();
    let ok = |o: &String| matches!(o.as_str(), "SUCCESS" | "NEUTRAL" | "SKIPPED");

    if !outcomes.iter().all(ok) || !outcomes.iter().any(|o| o == "SUCCESS") {
        return None;
    }
    latest(checks.iter().map(|c| str_of(c, "completedAt")))
}

/// `lifecycleOf`: the lifecycle facts of a `gh pr view` reply, in the order the TypeScript sets them. `events` are the ready-for-review
/// times, none when they could not be read.
fn lifecycle_of(raw: &Obj, events: Option<&[String]>) -> Vec<(&'static str, Value)> {
    let created = text_of(raw, "createdAt");
    let own = raw
        .get("author")
        .and_then(Value::as_object)
        .and_then(|a| str_of(a, "login"))
        .filter(|s| !s.is_empty());
    let reviews: Vec<&Obj> = list(raw, "reviews")
        .into_iter()
        .filter(|r| str_of(r, "state") != Some("PENDING"))
        .filter(|r| {
            own.is_none_or(|me| {
                r.get("author")
                    .and_then(Value::as_object)
                    .and_then(|a| str_of(a, "login"))
                    != Some(me)
            })
        })
        .collect();
    let commits: Vec<Option<&str>> = list(raw, "commits")
        .into_iter()
        .map(|c| str_of(c, "committedDate"))
        .collect();
    let ready = events.and_then(|e| {
        earliest(e.iter().map(|t| Some(t.as_str()))).or_else(|| {
            if raw.get("isDraft") == Some(&Value::Bool(true)) {
                None
            } else {
                created.clone()
            }
        })
    });
    let first_review = earliest(reviews.iter().map(|r| str_of(r, "submittedAt")));
    let approved = earliest(
        reviews
            .iter()
            .filter(|r| str_of(r, "state") == Some("APPROVED"))
            .map(|r| str_of(r, "submittedAt")),
    );
    let first_commit = earliest(commits.iter().copied());
    let green = rollup_green_at(&list(raw, "statusCheckRollup"));
    let mut out = Vec::new();

    for (key, v) in [
        ("readyAt", ready),
        ("firstReviewAt", first_review),
        ("approvedAt", approved),
        ("firstCommitAt", first_commit),
        ("firstGreenAt", green),
    ] {
        if let Some(v) = v {
            out.push((key, Value::from(v)));
        }
    }

    if !commits.is_empty() {
        out.push(("commits", Value::from(commits.len())));

        if let Some(opened) = created.as_deref().and_then(parse_iso) {
            let after = commits
                .iter()
                .filter(|c| {
                    c.filter(|c| !c.is_empty())
                        .and_then(parse_iso)
                        .is_some_and(|t| t > opened)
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
    let Some(n) = number(&pr) else {
        return pr;
    };
    let number_text = js_str(n);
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
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    });
    let found = lifecycle_of(&raw, events.as_deref());
    let found_green = found
        .iter()
        .find(|(k, _)| *k == "firstGreenAt")
        .and_then(|(_, v)| v.as_str().map(str::to_owned));
    // the first green the server noted wins when it is earlier: the head may have been green before a later push
    let green = earliest([
        pr.get("firstGreenAt").and_then(Value::as_str),
        noted.get(&key_of(slug, n)).and_then(Value::as_str),
        found_green.as_deref(),
    ]);

    for (k, v) in found {
        pr.insert(k.to_owned(), v);
    }

    if let Some(g) = green {
        pr.insert("firstGreenAt".to_owned(), Value::from(g));
    }

    if events.is_some() {
        pr.insert("lifecycleAt".to_owned(), num(now));
    }
    pr
}

/// `withNoted` (or `enrich`, for a PR whose lifecycle is not known yet) over a repo's PRs, then `byNumber`.
fn with_greens(mut repo: Obj, noted: &Obj, gh: Option<Gh<'_>>, now: f64) -> Option<Value> {
    let slug = repo.get("slug").and_then(Value::as_str).map(str::to_owned);
    let mut prs = Vec::new();

    for mut p in objects(Some(&Value::Object(repo.clone())), "prs")? {
        let state = p.get("state").and_then(Value::as_str);
        let wants_lookup = state != Some("merged")
            || p.get("mergedAt")
                .is_none_or(|v| v.is_null() || v.as_str() == Some(""))
            || p.get("lifecycleAt").is_none_or(Value::is_null);

        if let (Some(run), Some(s)) = (gh, slug.as_deref().filter(|s| !s.is_empty()))
            && wants_lookup
            && state != Some("closed")
        {
            prs.push(enrich(p, s, run, noted, now));
            continue;
        }
        let green = slug
            .as_deref()
            .zip(number(&p))
            .and_then(|(s, n)| noted.get(&key_of(s, n)));

        if let Some(g) = green
            && p.get("firstGreenAt")
                .is_none_or(|v| v.is_null() || v.as_str() == Some(""))
        {
            p.insert("firstGreenAt".to_owned(), g.clone());
        }
        prs.push(p);
    }
    repo.insert(
        "prs".to_owned(),
        Value::Array(by_number(prs).into_iter().map(Value::Object).collect()),
    );
    Some(Value::Object(repo))
}

/// The work items of the snapshot, then those the top cache's item links name.
fn items_of(old: Option<&Value>, cache: &Obj) -> Option<Vec<Obj>> {
    let mut items = objects(old, "items")?;

    for l in cache.get("links")?.as_array()? {
        let Some(item) = l.get("item").filter(|i| !i.is_null()) else {
            continue;
        };
        let id = item.get("id")?.as_str()?;
        let mut next = Obj::new();

        next.insert("id".to_owned(), Value::from(id));
        next.insert("provider".to_owned(), Value::from(provider_of(id)));

        // an item link with no url takes the old url away, as the object spread in TypeScript does
        if let Some(url) = l.get("url") {
            next.insert("url".to_owned(), url.clone());
        }

        if let Some(title) = item
            .get("title")
            .filter(|t| t.as_str().is_some_and(|s| !s.is_empty()))
        {
            next.insert("title".to_owned(), title.clone());
        }

        match items
            .iter_mut()
            .find(|e| e.get("id").and_then(Value::as_str) == Some(id))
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
    Some(items)
}

/// The links of `ws` now, merged over its previous snapshot.
#[must_use]
pub(crate) fn read_links(
    ws: &str,
    state: &Claimed<'_>,
    src: &Sources<'_>,
    now: f64,
) -> Option<Value> {
    let cache = top_cache(src.meta, ws);
    let old = snapshot(src.meta, ws);
    let mut repos: Vec<(String, Obj)> = Vec::new();

    for r in objects(old.as_ref(), "repos")? {
        let name = r.get("repo")?.as_str()?.to_owned();

        put(&mut repos, &name, r);
    }

    for &(repo, claim) in &state.repos {
        let prev = repos.iter().find(|(n, _)| n == repo).map(|(_, r)| r);
        let slug = (src.slug)(&src.root.join(ws).join(repo)).or_else(|| {
            prev.and_then(|p| p.get("slug")?.as_str())
                .map(str::to_owned)
        });
        let link = claim_link(repo, claim, prev, slug, &cache)?;

        put(&mut repos, repo, link);
    }
    let noted = greens(src.meta);
    let full = repos
        .into_iter()
        .map(|(_, r)| with_greens(r, &noted, src.gh, now))
        .collect::<Option<Vec<_>>>()?;
    let items = items_of(old.as_ref(), &cache)?;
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
    Some(Value::Object(links))
}

/// `writeSnapshot`: keep `links` for `ws`, by rename, so a reader never sees half a file.
pub(crate) fn write_snapshot(meta: &Path, ws: &str, links: &Value) -> std::io::Result<()> {
    let dir = meta.join("links");

    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let file = dir.join(format!("{}.json", safe(ws)));
    let tmp = dir.join(format!("{}.json.{}.tmp", safe(ws), std::process::id()));
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;

    let text = serde_json::to_string(links)?;
    let done = out
        .write_all(text.as_bytes())
        .and_then(|()| std::fs::rename(&tmp, file));

    drop(out);
    if done.is_err() {
        std::fs::remove_file(&tmp).unwrap_or_default();
    }

    done
}

/// `ownerRepo`: `owner/name` of a GitHub remote URL (ssh or https).
#[must_use]
pub(crate) fn owner_repo(url: &str) -> Option<String> {
    let mut from = 0;

    while let Some(at) = url.get(from..)?.find("github.com") {
        let rest = url.get(from + at + "github.com".len()..)?;

        from += at + 1;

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
        let plain = |s: &str| !s.is_empty() && !s.chars().any(|c| c == '/' || c.is_whitespace());

        if plain(owner) && plain(name) {
            return Some(format!("{owner}/{name}"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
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
