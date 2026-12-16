//! `overbridge gh`: bulk, cached GitHub reads (port of `src/gh-bulk-cmd.ts`). Each subcommand is one request to the server, which
//! answers from its shared cache or one GraphQL call. Pure over [`GhDeps`]: the server, the directory and stdio are injected.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::api::{GhReply, GhRequest};
use crate::bulk::{ItemRead, Need, Source};
use crate::item::{
    DEFAULT_FIELDS, GhItem, ITEM_FIELDS, ItemKind, PR_ONLY_FIELDS, STATE_FIELDS, age_text,
    item_line, linked_lines, pick,
};
use crate::query::search_text;

/// The `overbridge gh` usage text.
pub const GH_USAGE: &str = "usage: overbridge gh issues <n|owner/repo#n>... [--repo r] [--fields a,b] [--body] [--json] [--fresh]   issues and PRs together, one query
       overbridge gh pr-state [<n>...] [--repo r] [--json] [--fresh]                 checks, mergeability, review decision, unresolved threads (no number: this workspace's PR)
       overbridge gh linked <n>... [--repo r] [--json]                               PRs that close an issue / issues a PR closes
       overbridge gh prs [--head <branch>... | --search <text>] [--state open|closed|merged|all] [--repo r] [--limit n] [--json] [--fresh]
       overbridge gh search <query> [--repo r] [--type issues|prs] [--limit n] [--json] [--fresh]
Reads come from the server's shared cache and say how old they are; --fresh reads live. Writes and bodies of comments are not here: use gh.";

/// The workspace's claimed PR, for `pr-state` with no number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedPr {
    /// `owner/name`.
    pub repo: String,
    /// PR number.
    pub pr: u64,
    /// The local head commit.
    pub head: Option<String>,
}

/// What the command needs from outside.
pub trait GhDeps {
    /// Answer a request: the server's reply, or a local one-shot store's when no server answers.
    fn ask(&self, req: &GhRequest) -> impl Future<Output = Result<GhReply, String>> + Send;
    /// The default repo: this directory's, else the workspace's only one.
    fn repo(&self) -> Option<String>;
    /// This workspace's claimed PR and the local head.
    fn claimed(&self) -> Option<ClaimedPr>;
    /// Standard output.
    fn out(&self, text: &str);
    /// Standard error.
    fn err(&self, text: &str);
}

fn all_fields() -> Vec<String> {
    ITEM_FIELDS
        .iter()
        .chain(PR_ONLY_FIELDS.iter())
        .chain(std::iter::once(&"closedBy"))
        .map(|text| (*text).to_owned())
        .collect()
}

fn is_slug(text: &str) -> bool {
    let part = |prefix: &str| {
        !prefix.is_empty()
            && prefix
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
    };
    text.split_once('/')
        .is_some_and(|(owner, number)| part(owner) && part(number))
}

/// A number as typed: `12`, `#12`, or `owner/name#12`.
///
/// # Errors
/// The token is no number, or names no repo and there is no default.
pub fn parse_ref(token: &str, repo: Option<&str>) -> Result<(String, u64), String> {
    let bad = || format!("'{token}' is not an issue or PR number");
    let (slug, rest) = match token.rsplit_once('#') {
        Some((slug, number)) if !slug.is_empty() => (Some(slug), number),
        Some((_, number)) => (None, number),
        None => (None, token),
    };
    if slug.is_some_and(|text| !is_slug(text))
        || rest.is_empty()
        || !rest.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(bad());
    }
    let number: u64 = rest.parse().ok().ok_or_else(bad)?;
    let Some(slug) = slug.or(repo) else {
        return Err(format!(
            "no repo for '{token}': pass --repo owner/name, or run inside a repo"
        ));
    };
    if number == 0 {
        return Err(bad());
    }
    Ok((slug.to_owned(), number))
}

/// The numbers grouped by repo, in the order first seen.
///
/// # Errors
/// As `parse_ref`.
pub fn group_refs(
    tokens: &[String],
    repo: Option<&str>,
) -> Result<Vec<(String, Vec<u64>)>, String> {
    let mut out: Vec<(String, Vec<u64>)> = Vec::new();
    for text in tokens {
        let (slug, number) = parse_ref(text, repo)?;
        match out.iter_mut().find(|(repo_name, _)| *repo_name == slug) {
            Some((_, list)) => {
                if !list.contains(&number) {
                    list.push(number);
                }
            }
            None => out.push((slug, vec![number])),
        }
    }
    Ok(out)
}

fn fields_of(raw: Option<&str>, fallback: &[&str], body: bool) -> Result<Vec<String>, String> {
    let mut list: Vec<String> = match raw {
        None => fallback.iter().map(|text| (*text).to_owned()).collect(),
        Some(repo_name) => repo_name
            .split(',')
            .map(str::trim)
            .filter(|field| !field.is_empty())
            .map(str::to_owned)
            .collect(),
    };
    let all = all_fields();
    if let Some(bad) = list.iter().find(|field| !all.contains(field)) {
        return Err(format!("unknown field '{bad}'; fields: {}", all.join(", ")));
    }
    if body && !list.iter().any(|field| field == "body") {
        list.push("body".into());
    }
    Ok(list)
}

fn seen(item_read: &ItemRead) -> String {
    match item_read.source {
        Source::Live => "live".into(),
        Source::Cache => format!("cached {}", age_text(item_read.age_ms)),
        Source::Stale => format!("cached {}, refreshing", age_text(item_read.age_ms)),
    }
}

/// Render `asked` numbers' reads: a line per item (or one JSON document) with its age.
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the --json and --state flags of the command"
)]
pub fn render_items(
    asked: &[u64],
    items: &BTreeMap<u64, ItemRead>,
    json: bool,
    fields: &[String],
    state: bool,
) -> Vec<String> {
    if json {
        let rows: Vec<Value> = asked
            .iter()
            .map(|node| match items.get(node) {
                None => json!({ "number": node, "error": "not read" }),
                Some(ItemRead { item: None, .. }) => {
                    json!({ "number": node, "error": "not found" })
                }
                Some(read) => {
                    let mut row = pick(
                        read.item.as_ref().unwrap_or_else(|| unreachable_item()),
                        fields,
                    );
                    row.insert("source".into(), json!(read.source));
                    row.insert("ageSec".into(), json!((read.age_ms + 500) / 1000));
                    Value::Object(row)
                }
            })
            .collect();
        return vec![Value::Array(rows).to_string()];
    }
    asked
        .iter()
        .map(|node| match items.get(node) {
            None => format!("#{node} not read"),
            Some(read) => match &read.item {
                Some(item) => format!("{}  ({})", item_line(item, state), seen(read)),
                None => format!("#{node} not found  ({})", seen(read)),
            },
        })
        .collect()
}

fn unreachable_item() -> &'static GhItem {
    static EMPTY: std::sync::OnceLock<GhItem> = std::sync::OnceLock::new();
    EMPTY.get_or_init(|| GhItem {
        number: 0,
        kind: ItemKind::Issue,
        repo: String::new(),
        title: String::new(),
        state: String::new(),
        url: String::new(),
        labels: Vec::new(),
        author: None,
        updated_at: None,
        closed_at: None,
        merged_at: None,
        body: None,
        is_draft: None,
        head: None,
        base: None,
        head_sha: None,
        mergeable: None,
        merge_state_status: None,
        review_decision: None,
        checks: None,
        unresolved: None,
        closes: None,
        closed_by: None,
        comments: None,
        comment_count: None,
        complete: true,
    })
}

fn list_lines(
    items: &[GhItem],
    as_json: bool,
    fields: &[String],
    age: &str,
    total: Option<u64>,
) -> Vec<String> {
    if as_json {
        let rows: Vec<Value> = items
            .iter()
            .map(|index| {
                let mut row = pick(index, fields);
                row.insert("repo".into(), json!(index.repo));
                Value::Object(row)
            })
            .collect();
        return vec![Value::Array(rows).to_string()];
    }
    let mut lines: Vec<String> = items
        .iter()
        .map(|index| {
            if index.repo.is_empty() {
                item_line(index, false)
            } else {
                format!("{} {}", index.repo, item_line(index, false))
            }
        })
        .collect();
    lines.push(if items.is_empty() {
        format!("no matches  ({age})")
    } else {
        let more = match total {
            Some(text) if text > items.len() as u64 => {
                format!("; {text} match, showing {}", items.len())
            }
            _ => String::new(),
        };
        format!("({age}{more})")
    });
    lines
}

#[derive(Default)]
struct Flags {
    repo: Option<String>,
    fields: Option<String>,
    body: bool,
    json: bool,
    fresh: bool,
    head: Vec<String>,
    search: Option<String>,
    state: Option<String>,
    kind: Option<String>,
    limit: Option<String>,
}

fn parse_flags(args: &[String]) -> Result<(Flags, Vec<String>), String> {
    let mut flags = Flags::default();
    let mut positionals = Vec::new();
    let mut it = args.iter();
    let usage = |msg: String| format!("{msg}\n{GH_USAGE}");
    while let Some(arg) = it.next() {
        let Some(flag) = arg.strip_prefix("--").filter(|text| !text.is_empty()) else {
            positionals.push(arg.clone());
            continue;
        };
        let (name, inline) = match flag.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (flag, None),
        };
        match name {
            "body" | "json" | "fresh" => {
                if inline.is_some() {
                    return Err(usage(format!(
                        "Option '--{name}' does not take an argument"
                    )));
                }
                match name {
                    "body" => flags.body = true,
                    "json" => flags.json = true,
                    _ => flags.fresh = true,
                }
            }
            "repo" | "fields" | "head" | "search" | "state" | "type" | "limit" => {
                let value = match inline {
                    Some(value) => value,
                    None => it.next().cloned().ok_or_else(|| {
                        usage(format!("Option '--{name} <value>' argument missing"))
                    })?,
                };
                match name {
                    "repo" => flags.repo = Some(value),
                    "fields" => flags.fields = Some(value),
                    "head" => flags.head.push(value),
                    "search" => flags.search = Some(value),
                    "state" => flags.state = Some(value),
                    "type" => flags.kind = Some(value),
                    _ => flags.limit = Some(value),
                }
            }
            _ => return Err(usage(format!("Unknown option '--{name}'"))),
        }
    }
    Ok((flags, positionals))
}

struct Run<'a, Deps: GhDeps> {
    deps: &'a Deps,
    flags: Flags,
    repo: Option<String>,
}

impl<Deps: GhDeps> Run<'_, Deps> {
    #[expect(
        clippy::future_not_send,
        reason = "deps are the caller's and run on its thread"
    )]
    async fn items(
        &self,
        tokens: &[String],
        need: Need,
        fields: &[String],
        state: bool,
    ) -> Result<i32, String> {
        let groups = group_refs(tokens, self.repo.as_deref())?;
        let mut replies = Vec::new();
        for (repo, numbers) in groups {
            let req = GhRequest::Items {
                repo,
                numbers: numbers.clone(),
                need,
                fresh: self.flags.fresh,
                body: self.flags.body,
                links: false,
                heads: BTreeMap::new(),
            };
            replies.push((numbers, self.deps.ask(&req).await?));
        }
        let mut lines = Vec::new();
        let mut failed = 0;
        let empty = BTreeMap::new();
        for (numbers, reply) in &replies {
            lines.extend(render_items(
                numbers,
                reply.items.as_ref().unwrap_or(&empty),
                self.flags.json,
                fields,
                state,
            ));
            if let Some(error) = &reply.error {
                self.deps.err(&format!("overbridge gh: {error}"));
            }
            if numbers.iter().any(|number| {
                reply
                    .items
                    .as_ref()
                    .is_none_or(|items| !items.contains_key(number))
            }) {
                failed = 1;
            }
        }
        // one JSON document, not one per repo
        let text = if self.flags.json && replies.len() > 1 {
            let inner: Vec<&str> = lines
                .iter()
                .filter_map(|line| line.get(1..line.len().saturating_sub(1)))
                .filter(|text| !text.is_empty())
                .collect();
            format!("[{}]", inner.join(","))
        } else {
            lines.join("\n")
        };
        self.deps.out(&format!("{text}\n"));
        Ok(failed)
    }

    fn age(reply: &GhReply) -> String {
        match reply.age_ms {
            Some(ms) if ms > 0 => format!("cached {}", age_text(ms)),
            _ => "live".into(),
        }
    }
}

/// Run `overbridge gh <args>`; the exit code, or the text of a usage error.
///
/// # Errors
/// A usage error (bad flag, bad number, no repo), or a failed read.
#[expect(
    clippy::too_many_lines,
    clippy::future_not_send,
    reason = "one flat flag parser; deps are the caller's and run on its thread"
)]
pub async fn gh_command<Deps: GhDeps>(args: &[String], deps: &Deps) -> Result<i32, String> {
    let Some((sub, rest)) = args.split_first() else {
        return Err(GH_USAGE.into());
    };
    let (flags, positionals) = parse_flags(rest)?;
    let limit = match flags.limit.as_deref() {
        None => 30,
        Some(line) => line
            .parse::<usize>()
            .ok()
            .filter(|number| *number > 0)
            .ok_or("--limit takes a positive number")?,
    };
    let repo = flags.repo.clone().or_else(|| deps.repo());
    if let Some(read) = &flags.repo
        && !is_slug(read)
    {
        return Err(format!(
            "--repo must be owner/name, got '{read}'; for example: overbridge gh issues 12 --repo acme/app"
        ));
    }
    let run = Run { deps, flags, repo };
    let flags = &run.flags;
    match sub.as_str() {
        "issues" | "items" | "view" => {
            if positionals.is_empty() {
                return Err(GH_USAGE.into());
            }
            run.items(
                &positionals,
                Need::Meta,
                &fields_of(flags.fields.as_deref(), &DEFAULT_FIELDS, flags.body)?,
                false,
            )
            .await
        }
        "pr-state" => {
            let claim = if positionals.is_empty() {
                deps.claimed()
            } else {
                None
            };
            if positionals.is_empty() && claim.is_none() {
                return Err("no PR number given and this workspace has no single claimed PR: overbridge gh pr-state <n>...".into());
            }
            if let Some(ClaimedPr {
                repo,
                pr,
                head: Some(head),
            }) = &claim
            {
                let req = GhRequest::Items {
                    repo: repo.clone(),
                    numbers: vec![*pr],
                    need: Need::State,
                    fresh: flags.fresh,
                    body: false,
                    links: false,
                    heads: BTreeMap::from([(*pr, head.clone())]),
                };
                let reply = deps.ask(&req).await?;
                let fields = fields_of(flags.fields.as_deref(), &STATE_FIELDS, false)?;
                let empty = BTreeMap::new();
                let lines = render_items(
                    &[*pr],
                    reply.items.as_ref().unwrap_or(&empty),
                    flags.json,
                    &fields,
                    true,
                );
                deps.out(&format!("{}\n", lines.join("\n")));
                if let Some(error) = &reply.error {
                    deps.err(&format!("overbridge gh: {error}"));
                }
                return Ok(i32::from(
                    reply
                        .items
                        .as_ref()
                        .is_none_or(|items| !items.contains_key(pr)),
                ));
            }
            let tokens = match (&positionals[..], &claim) {
                ([], Some(claim)) => vec![format!("{}#{}", claim.repo, claim.pr)],
                _ => positionals.clone(),
            };
            run.items(
                &tokens,
                Need::State,
                &fields_of(flags.fields.as_deref(), &STATE_FIELDS, false)?,
                true,
            )
            .await
        }
        "linked" => {
            if positionals.is_empty() {
                return Err(GH_USAGE.into());
            }
            let mut lines = Vec::new();
            for (repo_name, numbers) in group_refs(&positionals, run.repo.as_deref())? {
                let req = GhRequest::Items {
                    repo: repo_name,
                    numbers: numbers.clone(),
                    need: Need::Meta,
                    fresh: flags.fresh,
                    body: false,
                    links: true,
                    heads: BTreeMap::new(),
                };
                let reply = deps.ask(&req).await?;
                let reads: Vec<Option<&ItemRead>> = numbers
                    .iter()
                    .map(|number| reply.items.as_ref().and_then(|items| items.get(number)))
                    .collect();
                if flags.json {
                    let rows: Vec<Value> = numbers
                        .iter()
                        .zip(&reads)
                        .map(|(number, read)| {
                            let item = read.and_then(|row| row.item.as_ref());
                            let mut row = Map::new();
                            row.insert("number".into(), json!(number));
                            if let Some(index) = item {
                                row.insert("kind".into(), json!(index.kind));
                                if let Some(closes) = &index.closes {
                                    row.insert("closes".into(), json!(closes));
                                }
                                if let Some(closed_by) = &index.closed_by {
                                    row.insert("closedBy".into(), json!(closed_by));
                                }
                            }
                            Value::Object(row)
                        })
                        .collect();
                    lines.push(Value::Array(rows).to_string());
                } else {
                    let items: Vec<Option<&GhItem>> = reads
                        .iter()
                        .map(|read| read.and_then(|read| read.item.as_ref()))
                        .collect();
                    lines.extend(linked_lines(&items, &numbers));
                }
                if let Some(error) = &reply.error {
                    deps.err(&format!("overbridge gh: {error}"));
                }
            }
            deps.out(&format!("{}\n", lines.join("\n")));
            Ok(0)
        }
        "prs" => {
            let state = flags.state.clone().unwrap_or_else(|| "open".into());
            let defaults: Vec<&str> = DEFAULT_FIELDS
                .iter()
                .copied()
                .chain(["head", "checks", "mergeable"])
                .collect();
            let fields = fields_of(flags.fields.as_deref(), &defaults, false)?;
            if !flags.head.is_empty() {
                let Some(repo) = &run.repo else {
                    return Err("no repo: pass --repo owner/name, or run inside a repo".into());
                };
                let req = GhRequest::Heads {
                    repo: repo.clone(),
                    heads: flags.head.clone(),
                    state,
                    limit,
                    fresh: flags.fresh,
                };
                let reply = deps.ask(&req).await?;
                let lines = list_lines(
                    reply.list.as_deref().unwrap_or(&[]),
                    flags.json,
                    &fields,
                    &Run::<Deps>::age(&reply),
                    None,
                );
                deps.out(&format!("{}\n", lines.join("\n")));
                if let Some(error) = &reply.error {
                    deps.err(&format!("overbridge gh: {error}"));
                }
                return Ok(0);
            }
            let Some(text) = &flags.search else {
                return Err(GH_USAGE.into());
            };
            let query = search_text(
                run.repo.as_deref(),
                Some(ItemKind::Pr),
                Some(&state),
                Some(text),
            );
            let reply = deps
                .ask(&GhRequest::Search {
                    query,
                    limit,
                    fresh: flags.fresh,
                })
                .await?;
            let lines = list_lines(
                reply.list.as_deref().unwrap_or(&[]),
                flags.json,
                &fields,
                &Run::<Deps>::age(&reply),
                reply.total,
            );
            deps.out(&format!("{}\n", lines.join("\n")));
            if let Some(error) = &reply.error {
                deps.err(&format!("overbridge gh: {error}"));
            }
            Ok(0)
        }
        "search" => {
            if positionals.is_empty() {
                return Err(GH_USAGE.into());
            }
            let kind = match flags.kind.as_deref() {
                Some("prs") => Some(ItemKind::Pr),
                Some("issues") => Some(ItemKind::Issue),
                Some(_) => return Err("--type takes issues or prs".into()),
                None => None,
            };
            // an explicit --repo only: a search is the one read that may span repos
            let query = search_text(
                flags.repo.as_deref(),
                kind,
                flags.state.as_deref(),
                Some(&positionals.join(" ")),
            );
            let reply = deps
                .ask(&GhRequest::Search {
                    query,
                    limit,
                    fresh: flags.fresh,
                })
                .await?;
            let fields = fields_of(flags.fields.as_deref(), &DEFAULT_FIELDS, false)?;
            let lines = list_lines(
                reply.list.as_deref().unwrap_or(&[]),
                flags.json,
                &fields,
                &Run::<Deps>::age(&reply),
                reply.total,
            );
            deps.out(&format!("{}\n", lines.join("\n")));
            if let Some(error) = &reply.error {
                deps.err(&format!("overbridge gh: {error}"));
            }
            Ok(0)
        }
        _ => Err(GH_USAGE.into()),
    }
}
