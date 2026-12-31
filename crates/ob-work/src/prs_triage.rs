//! `overbridge prs triage [--json] [--cached]`: one decision per open PR on the @prs list, recorded in
//! `pr-triage.json`.
//!
//! Unless `--cached`, refreshes first (server if it answers, else in process); on failure the cached rows are
//! used and the reason recorded. Rows with no `repo` or `number` are left out.

use ob_prlist::Bots;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use ob_cli::Env;
use ob_proto::state::{Standing, record_standing};
use ob_refresh::prlist_refresh::{CommandGh, Held, Kind, run_with as refresh_in_process};
use ob_refresh::prlist_rows::iso;
use ob_stacks::{cover, display_stacks};
use ob_time::parse_utc;
use ob_view::read::Probe;
use ob_watch::{Holder, duplicates_of, match_watch_key};
use ob_ws::{agent_state, at_rest};
use serde_json::{Map, Value, json};

use crate::pr_stage::{Facts, needs_me, next_of, stage_of};
use crate::pr_thread::{registered_slug, repo_by_slug};
use crate::silence::{is_silenced, read_mentions, read_store, row_of};
use crate::{Exit, Io, Server, held_list};
use ob_fs::liveness::pid_alive;

const USAGE: &str = "usage: overbridge prs triage [--json] [--cached]";

/// A removal with no worker pid counts for this long after it began.
const REMOVING_GRACE_MS: u64 = 30_000;

/// The PRs one workspace holds, stack layers included.
#[derive(Debug, Clone)]
pub(crate) struct Claim {
    pub ws: String,
    pub slug: String,
    pub prs: BTreeSet<u64>,
    /// How it is held, none for one that is not.
    pub held: Option<&'static str>,
    pub idle: bool,
    pub watched: bool,
}

/// What the world says about the rows: the claims, the watch, the silences and the registered repos.
struct World<'world> {
    env: &'world Env,
    claims: Vec<Claim>,
    watching: Map<String, Value>,
    store: crate::silence::Store,
    mentions: std::collections::BTreeMap<String, String>,
}

impl World<'_> {
    /// Whether an unpaused watch entry holds `slug#pr`.
    fn watched(&self, slug: &str, pr: u64) -> bool {
        match_watch_key(self.watching.keys(), slug, pr)
            .and_then(|key| self.watching.get(key))
            .is_some_and(|entry| entry.get("paused").is_none())
    }
}

/// Whether the workspace is being removed in the background right now.
fn is_removing(workspace: &Value, now_ms: u64) -> bool {
    let Some(removing) = workspace.get("removing").filter(|mark| !mark.is_null()) else {
        return false;
    };

    removing.get("pid").and_then(Value::as_u64).map_or_else(
        || {
            removing
                .get("since")
                .and_then(Value::as_str)
                .and_then(parse_utc)
                .is_some_and(|since| now_ms.saturating_sub(since) < REMOVING_GRACE_MS)
        },
        |pid| u32::try_from(pid).is_ok_and(pid_alive),
    )
}

/// How a stored workspace is held, none for one that is not.
pub(crate) fn held_of(meta: &Path, record: &Value) -> Option<&'static str> {
    record.get("iceboxed").filter(|held| !held.is_null())?;

    let standing = record
        .as_object()
        .and_then(|record| record_standing(record, |armada| ob_fs::armada_items(meta, armada)));

    Some(standing.unwrap_or(Standing::Iceboxed).phrase())
}

/// Every claim's PRs, widened to the whole stack it sits in. A stack catalog that cannot be read counts only the claimed PR.
#[must_use]
pub(crate) fn claims_of(
    env: &Env,
    state: &Value,
    watching: &Map<String, Value>,
    now_ms: u64,
) -> Vec<Claim> {
    let Some(workspaces) = state.get("workspaces").and_then(Value::as_object) else {
        return Vec::new();
    };
    let now = Duration::from_millis(now_ms).as_secs_f64() * 1000.0;
    let mut claims = Vec::new();

    for (ws, workspace) in workspaces {
        if is_removing(workspace, now_ms) {
            continue;
        }
        let Some(repos) = workspace.get("repos").and_then(Value::as_object) else {
            continue;
        };

        for (repo, held) in repos {
            let branch = held
                .get("branch")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty());
            let pr = held.get("pr").and_then(Value::as_u64);
            let Some(slug) = registered_slug(env, repo) else {
                continue;
            };

            if branch.is_none() && held.get("pr").is_none() {
                continue;
            }
            let watched = watching.values().any(|entry| {
                entry.get("ws").and_then(Value::as_str) == Some(ws.as_str())
                    && entry
                        .get("slug")
                        .and_then(Value::as_str)
                        .is_some_and(|found| found.to_lowercase() == slug.to_lowercase())
            });
            let stacks = display_stacks(&env.root, repo).unwrap_or_default();
            let idle = agent_state(&env.meta(), ws, now, &pid_alive)
                .is_some_and(|state| at_rest(Some(&state)));

            claims.push(Claim {
                ws: ws.clone(),
                slug,
                prs: cover(&stacks, &[branch], &[pr]).prs,
                held: held_of(&env.meta(), workspace),
                idle,
                watched,
            });
        }
    }

    claims
}

/// One decision for `row`: its words, the workspace that holds it, or the repo to start a workspace in.
fn decide(
    row: &Value,
    slug: &str,
    pr: u64,
    facts: &Facts<'_>,
    world: &World<'_>,
) -> Map<String, Value> {
    let mut decided = Map::new();
    let mut put = |decision: &str, reason: String| {
        decided.insert("decision".to_owned(), json!(decision));
        decided.insert("reason".to_owned(), json!(reason));
    };

    if row_of(row).is_some_and(|silent| is_silenced(&silent, &world.store, &world.mentions)) {
        put(
            "silenced",
            if world.watched(slug, pr) {
                "silenced: badges muted, still watched".to_owned()
            } else {
                "silenced: no action".to_owned()
            },
        );

        return decided;
    }

    if let Some(claim) = world
        .claims
        .iter()
        .find(|held| held.slug.to_lowercase() == slug.to_lowercase() && held.prs.contains(&pr))
    {
        put(
            "claimed",
            claim.held.map_or_else(
                || format!("claimed by {}", claim.ws),
                |held| format!("claimed by {} ({held}: thaw it)", claim.ws),
            ),
        );
        decided.insert("ws".to_owned(), json!(claim.ws));

        return decided;
    }

    if world.watched(slug, pr) {
        put(
            "watched",
            "watched: the watch reopens its workspace on a trigger".to_owned(),
        );

        return decided;
    }

    if !needs_me(facts) {
        put("waiting", format!("waiting: {}", next_of(facts)));

        return decided;
    }

    match repo_by_slug(world.env, slug) {
        None => put(
            "unregistered",
            format!(
                "{}, but {slug} is not registered (overbridge repo add)",
                next_of(facts)
            ),
        ),
        Some(repo) => {
            put("pickup", format!("unclaimed: {}", next_of(facts)));
            decided.insert("registeredRepo".to_owned(), json!(repo));
        }
    }

    decided
}

/// One decision per open PR in `rows`, in the order given; merged rows are left out.
fn triage(rows: &[Value], world: &World<'_>) -> Vec<Value> {
    rows.iter()
        .filter_map(|row| {
            let slug = row.get("repo").and_then(Value::as_str)?;
            let pr = row.get("number").and_then(Value::as_u64)?;

            if row.get("merged").and_then(Value::as_bool) == Some(true) {
                return None;
            }
            let facts = Facts::of(row);
            let mut entry = Map::new();

            if let Some(url) = row.get("url") {
                entry.insert("url".to_owned(), url.clone());
            }
            entry.insert("slug".to_owned(), json!(slug));
            entry.insert("pr".to_owned(), json!(pr));
            if let Some(title) = row.get("title") {
                entry.insert("title".to_owned(), title.clone());
            }
            entry.insert("stage".to_owned(), json!(stage_of(&facts).name()));
            entry.insert("next".to_owned(), json!(next_of(&facts)));
            entry.extend(decide(row, slug, pr, &facts, world));

            if let Some(head) = row
                .get("head")
                .and_then(Value::as_str)
                .filter(|head| !head.is_empty())
            {
                entry.insert("head".to_owned(), json!(head));
            }

            Some(Value::Object(entry))
        })
        .collect()
}

/// The workspaces that duplicate another's PRs (every PR they hold is held by the one named in `of`).
fn duplicate_holders(claims: &[Claim]) -> Vec<Value> {
    let mut slugs: Vec<String> = Vec::new();

    for claim in claims {
        let lower = claim.slug.to_lowercase();

        if !slugs.contains(&lower) {
            slugs.push(lower);
        }
    }

    slugs
        .iter()
        .flat_map(|slug| {
            let mine: Vec<&Claim> = claims
                .iter()
                .filter(|claim| claim.slug.to_lowercase() == *slug && !claim.prs.is_empty())
                .collect();
            let holders: Vec<Holder> = mine
                .iter()
                .map(|claim| Holder {
                    ws: claim.ws.clone(),
                    prs: claim.prs.clone(),
                    idle: claim.idle,
                    watched: claim.watched,
                })
                .collect();
            let dupes = duplicates_of(&holders);

            mine.into_iter()
                .filter_map(|claim| {
                    let keeper = dupes.get(&claim.ws)?;

                    let mut row = json!({
                        "ws": claim.ws,
                        "of": keeper,
                        "slug": claim.slug,
                        "prs": claim.prs.iter().collect::<Vec<_>>(),
                        "idle": claim.idle,
                        "iceboxed": claim.held.is_some(),
                    });
                    if let (Some(held), Some(fields)) = (claim.held, row.as_object_mut()) {
                        fields.insert("held".to_owned(), held.into());
                    }

                    Some(row)
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn text<'value>(value: &'value Value, key: &str) -> &'value str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// One line per entry for the terminal: decision, PR, then the reason.
fn triage_lines(entries: &[Value]) -> Vec<String> {
    if entries.is_empty() {
        return vec!["no open PRs".to_owned()];
    }
    let width = entries
        .iter()
        .map(|entry| text(entry, "decision").chars().count())
        .max()
        .unwrap_or(0);

    entries
        .iter()
        .map(|entry| {
            format!(
                "{:<width$}  {}#{}  {}  ({})",
                text(entry, "decision"),
                text(entry, "slug"),
                entry.get("pr").and_then(Value::as_u64).unwrap_or(0),
                text(entry, "title"),
                text(entry, "reason"),
            )
        })
        .collect()
}

/// One line per duplicate: which workspace repeats which, and whether it is idle.
fn duplicate_lines(dupes: &[Value]) -> Vec<String> {
    dupes
        .iter()
        .map(|dupe| {
            let prs: Vec<String> = dupe
                .get("prs")
                .and_then(Value::as_array)
                .map_or_default(|list| list.iter().map(ToString::to_string).collect());
            let held = dupe
                .get("held")
                .and_then(Value::as_str)
                .map_or_else(String::new, |held| format!(", {held}"));
            let activity = if dupe.get("idle").and_then(Value::as_bool) == Some(true) {
                "idle"
            } else {
                "active"
            };

            format!(
                "duplicate  {ws}  holds {slug}#{prs}, which {of} holds too ({activity}{held}). Remove it with overbridge rm {ws}",
                ws = text(dupe, "ws"),
                slug = text(dupe, "slug"),
                prs = prs.join(", #"),
                of = text(dupe, "of"),
            )
        })
        .collect()
}

/// Refresh the @prs list through the server when it runs, else in this process; returns why it failed, if it did.
fn refresh_list(env: &Env, bots: Bots, server: &dyn Server) -> (Option<String>, Option<Value>) {
    if let Some((status, body)) = server.post("/refresh/prlist/prs", "")
        && (status == 200 || status == 502)
    {
        let error = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|reply| {
                reply
                    .get("error")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_default();

        return ((status != 200 || !error.is_empty()).then_some(error), None);
    }
    let read = RefCell::new(None);
    let save = |cache: &Value| {
        drop(server.post("/refresh/prlist/prs/result", &cache.to_string()));
        read.replace(Some(cache.clone()));

        Ok(())
    };
    let held = Held {
        old: held_list(server, "prs"),
        save: &save,
    };
    let (exit, line) = refresh_in_process(env, (bots, &CommandGh), Kind::Prs, &[], held);
    let error = match exit {
        ob_refresh::refresh::Exit::Code(0) => None,
        ob_refresh::refresh::Exit::Code(_) | ob_refresh::refresh::Exit::Fallback => {
            Some(line.unwrap_or_default())
        }
    };

    (error, read.into_inner())
}

fn iso_of(ms: &Value) -> Option<String> {
    let millis = ms.as_f64().filter(|number| *number > 0.0)?;

    iso(Duration::from_secs_f64(millis / 1000.0)
        .as_millis()
        .try_into()
        .ok()?)
}

fn marked_busy(mut row: Value, busy: &BTreeSet<(String, u64)>) -> Value {
    let held = row
        .get("repo")
        .and_then(Value::as_str)
        .zip(row.get("number").and_then(Value::as_u64))
        .is_some_and(|(repo, pr)| busy.contains(&(repo.to_lowercase(), pr)));

    if held && let Some(fields) = row.as_object_mut() {
        fields.insert("busy".to_owned(), json!(true));
    }

    row
}

/// Triage every open PR from the @prs cache; `refresh_error` is a failed refresh the cache does not show.
fn record_of(
    env: &Env,
    now_ms: u64,
    refresh_error: Option<String>,
    listed: Option<Value>,
) -> std::io::Result<Value> {
    let state = match std::fs::read_to_string(env.meta().join("state.json")) {
        Ok(raw) => serde_json::from_str::<Value>(&raw)
            .map_err(|error| std::io::Error::other(format!("state.json: {error}")))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(error) => return Err(std::io::Error::other(format!("state.json: {error}"))),
    };
    let watching = state
        .get("watching")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let cache = listed.unwrap_or_else(|| json!({}));
    let busy = ob_view::read::busy_prs(
        &env.meta(),
        Probe {
            now_ms,
            alive: &pid_alive,
        },
        &ob_view::read::Tops::new(),
    );
    let rows: Vec<Value> = cache
        .get("rows")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|row| marked_busy(row, &busy))
        .collect();
    let claims = claims_of(env, &state, &watching, now_ms);
    let world = World {
        env,
        claims,
        watching,
        store: read_store(&env.meta()),
        mentions: read_mentions(&env.meta()).by_url,
    };
    let entries = triage(&rows, &world);
    let read_never = cache
        .get("at")
        .and_then(Value::as_f64)
        .is_none_or(|at| at == 0.0);
    let error = cache
        .get("error")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or(refresh_error)
        .or_else(|| read_never.then(|| "the @prs list has never been read".to_owned()))
        .filter(|why| !why.is_empty());
    let duplicates = duplicate_holders(&world.claims);
    let mut record = Map::new();

    record.insert(
        "at".to_owned(),
        json!(iso(i64::try_from(now_ms).unwrap_or_default())),
    );
    record.insert("entries".to_owned(), Value::Array(entries));
    if !duplicates.is_empty() {
        record.insert("duplicates".to_owned(), Value::Array(duplicates));
    }
    if let Some(read_at) = cache
        .get("fullAt")
        .filter(|at| iso_of(at).is_some())
        .or_else(|| cache.get("at"))
        .and_then(iso_of)
    {
        record.insert("listAt".to_owned(), json!(read_at));
    }
    if let Some(why) = error {
        record.insert("error".to_owned(), json!(why));
    }

    Ok(Value::Object(record))
}

fn write_record(env: &Env, record: &Value) -> std::io::Result<()> {
    let meta = env.meta();
    let file = meta.join("pr-triage.json");
    let text = serde_json::to_string_pretty(record).map_err(std::io::Error::other)?;

    std::fs::create_dir_all(&meta)?;
    Ok(ob_fs::write_atomic(&file, format!("{text}\n").as_bytes())?)
}

fn fail(io: &mut Io<'_>, message: &str) -> Exit {
    drop(writeln!(io.err, "overbridge: {message}"));

    Exit::Code(1)
}

/// `prs triage`: the words after `triage`.
pub(crate) fn run(
    env: &Env,
    bots: Bots,
    server: &dyn Server,
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    if args.iter().any(|arg| !["--json", "--cached"].contains(arg)) {
        return fail(io, USAGE);
    }
    let (refresh_error, read) = if args.contains(&"--cached") {
        (None, None)
    } else {
        refresh_list(env, bots, server)
    };
    let listed = read.or_else(|| held_list(server, "prs"));
    let record = match record_of(env, io.now_ms, refresh_error, listed) {
        Ok(record) => record,
        Err(error) => return fail(io, &error.to_string()),
    };

    if let Err(error) = write_record(env, &record) {
        return fail(io, &error.to_string());
    }

    if args.contains(&"--json") {
        let text = serde_json::to_string_pretty(&record).unwrap_or_default();

        drop(writeln!(io.out, "{text}"));

        return Exit::Code(0);
    }
    let entries = record
        .get("entries")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let dupes = record
        .get("duplicates")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let lines: Vec<String> = triage_lines(entries)
        .into_iter()
        .chain(duplicate_lines(dupes))
        .collect();

    drop(writeln!(io.out, "{}", lines.join("\n")));

    if let Some(why) = record.get("error").and_then(Value::as_str) {
        let listed = record
            .get("listAt")
            .and_then(Value::as_str)
            .unwrap_or("never");

        drop(writeln!(
            io.err,
            "prs triage: {why}. The decisions come from the list read at {listed}"
        ));
    }

    Exit::Code(0)
}
