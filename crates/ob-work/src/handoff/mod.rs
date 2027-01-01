use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use ob_cli::Env;
use ob_ws::stamp;
use serde::Serialize;

use crate::gh::{Claim, claims};
use crate::git::run_out_within;
use crate::{Exit, Io};

const LIMIT: Duration = Duration::from_secs(30);
const LISTED: usize = 5;
const OLD_HOURS: u64 = 24;
const USAGE: &str =
    "usage: overbridge handoff latest [--list] | new [--reason context|manual] | picked-up [file]";

trait Repos {
    fn git(&self, dir: &Path, args: &[&str]) -> Option<String>;
}

struct Disk;

impl Repos for Disk {
    fn git(&self, dir: &Path, args: &[&str]) -> Option<String> {
        let out = run_out_within(dir, args, LIMIT);

        out.ok.then(|| out.stdout.trim().to_owned())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Verdict {
    Match,
    MovedForward,
    Drift,
}

#[derive(Debug, Serialize)]
struct RepoState {
    repo: String,
    verdict: Verdict,
    why: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    path: PathBuf,
    age_hours: u64,
    old: bool,
    picked_up: bool,
    next: String,
}

#[derive(Debug, Serialize)]
struct Latest {
    ok: bool,
    handoff: Option<Entry>,
    verdict: Option<Verdict>,
    repos: Vec<RepoState>,
}

#[derive(Debug, Serialize)]
struct Listing {
    ok: bool,
    handoffs: Vec<Entry>,
}

#[derive(Debug, Serialize)]
struct Written {
    ok: bool,
    path: PathBuf,
}

struct Recorded {
    repo: String,
    branch: String,
    head: String,
    uncommitted: String,
}

struct Context<'a> {
    env: &'a Env,
    repos: &'a dyn Repos,
    ws: &'a str,
    now_ms: u64,
}

impl Context<'_> {
    fn dir(&self) -> PathBuf {
        self.env
            .root
            .join(self.ws)
            .join(".overbridge")
            .join("handoffs")
    }

    fn claims(&self) -> Result<Vec<Claim>, String> {
        claims(self.env, self.ws)
            .map(Option::unwrap_or_default)
            .map_err(|why| why.to_string())
    }
}

fn modified_ms(file: &Path) -> u64 {
    fs::metadata(file)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

fn newest_first(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<(u64, PathBuf)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|file| file.extension().is_some_and(|ext| ext == "md"))
        .map(|file| (modified_ms(&file), file))
        .collect();

    found.sort_by(|left, right| right.cmp(left));
    found.into_iter().map(|(_, file)| file).collect()
}

fn marker(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();

    name.push(".picked-up");
    PathBuf::from(name)
}

fn next_of(body: &str) -> String {
    body.lines()
        .find_map(|line| line.strip_prefix("Next:"))
        .map_or_else(String::new, |rest| rest.trim().to_owned())
}

fn entry(file: PathBuf, body: &str, now_ms: u64) -> Entry {
    let age_ms = now_ms.saturating_sub(modified_ms(&file));
    let age_hours = ob_time::SignedDuration::from_millis(i64::try_from(age_ms).unwrap_or(i64::MAX))
        .as_hours()
        .unsigned_abs();

    Entry {
        age_hours,
        old: age_hours >= OLD_HOURS,
        picked_up: marker(&file).exists(),
        next: next_of(body),
        path: file,
    }
}

fn section<'a>(body: &'a str, title: &str) -> Vec<&'a str> {
    body.lines()
        .skip_while(|line| line.trim() != title)
        .skip(1)
        .take_while(|line| !line.starts_with("## "))
        .collect()
}

fn recorded(body: &str) -> Vec<Recorded> {
    section(body, "## State")
        .into_iter()
        .filter_map(|line| {
            let cells: Vec<&str> = line
                .trim()
                .strip_prefix('|')?
                .split('|')
                .map(|cell| cell.trim().trim_matches('`'))
                .collect();
            let [repo, branch, head, uncommitted, ..] = cells.as_slice() else {
                return None;
            };
            let heading = *repo == "Repo" || repo.starts_with("---");

            (!heading).then(|| Recorded {
                repo: (*repo).to_owned(),
                branch: (*branch).to_owned(),
                head: (*head).to_owned(),
                uncommitted: (*uncommitted).to_owned(),
            })
        })
        .collect()
}

fn changed(repos: &dyn Repos, dir: &Path) -> Vec<String> {
    let lists = [
        repos.git(dir, &["diff", "--name-only", "HEAD"]),
        repos.git(dir, &["ls-files", "--others", "--exclude-standard"]),
    ];

    lists
        .into_iter()
        .flatten()
        .flat_map(|text| text.lines().map(str::to_owned).collect::<Vec<_>>())
        .filter(|line| !line.is_empty())
        .collect()
}

fn lost_claim(held: &[Claim], row: &Recorded) -> Option<String> {
    let kept = held
        .iter()
        .any(|(repo, branch, _)| *repo == row.repo && (row.branch == "-" || branch.is_some()));

    (!kept).then(|| "the workspace no longer claims it".to_owned())
}

fn other_branch(repos: &dyn Repos, dir: &Path, row: &Recorded) -> Option<String> {
    let actual = repos.git(dir, &["rev-parse", "--abbrev-ref", "HEAD"]);
    let actual = actual.as_deref().unwrap_or("-");

    (row.branch != "-" && actual != row.branch)
        .then(|| format!("on {actual}, recorded {}", row.branch))
}

fn head_verdict(repos: &dyn Repos, dir: &Path, row: &Recorded) -> (Verdict, Option<String>) {
    let head = repos.git(dir, &["rev-parse", "HEAD"]).unwrap_or_default();

    if row.head == "-" || head.starts_with(&row.head) {
        return (Verdict::Match, None);
    }
    let older = repos
        .git(dir, &["merge-base", "--is-ancestor", &row.head, "HEAD"])
        .is_some();

    if older {
        let why = format!("HEAD moved forward from {}", row.head);

        return (Verdict::MovedForward, Some(why));
    }

    (
        Verdict::Drift,
        Some(format!("recorded commit {} is not in HEAD", row.head)),
    )
}

fn names(noted: &str, file: &str) -> bool {
    noted
        .split(|found: char| found == ',' || found.is_whitespace())
        .map(|word| {
            word.trim_start_matches(['`', '(', ')', ':', ';'])
                .trim_end_matches(['`', '(', ')', ':', ';', '.'])
        })
        .any(|word| word == file)
}

fn unlisted(repos: &dyn Repos, dir: &Path, row: &Recorded, noted: &str) -> Option<String> {
    let missing: Vec<String> = changed(repos, dir)
        .into_iter()
        .filter(|file| !names(&row.uncommitted, file) && !names(noted, file))
        .collect();

    (!missing.is_empty()).then(|| format!("unlisted changes: {}", missing.join(", ")))
}

fn check_repo(context: &Context<'_>, held: &[Claim], row: &Recorded, noted: &str) -> RepoState {
    let dir = context.env.root.join(context.ws).join(&row.repo);
    let (mut verdict, moved) = head_verdict(context.repos, &dir, row);
    let broken: Vec<String> = [
        lost_claim(held, row),
        other_branch(context.repos, &dir, row),
        unlisted(context.repos, &dir, row, noted),
    ]
    .into_iter()
    .flatten()
    .collect();

    if !broken.is_empty() {
        verdict = Verdict::Drift;
    }

    RepoState {
        repo: row.repo.clone(),
        verdict,
        why: broken.into_iter().chain(moved).collect(),
    }
}

fn latest(context: &Context<'_>) -> Result<Latest, String> {
    let Some(file) = newest_first(&context.dir()).into_iter().next() else {
        return Ok(Latest {
            ok: true,
            handoff: None,
            verdict: None,
            repos: Vec::new(),
        });
    };
    let body = fs::read_to_string(&file).map_err(|fault| format!("{}: {fault}", file.display()))?;
    let noted = section(&body, "## In progress").join("\n");
    let held = context.claims()?;
    let repos: Vec<RepoState> = recorded(&body)
        .iter()
        .map(|row| check_repo(context, &held, row, &noted))
        .collect();

    Ok(Latest {
        ok: true,
        handoff: Some(entry(file, &body, context.now_ms)),
        verdict: repos.iter().map(|repo| repo.verdict).max(),
        repos,
    })
}

fn listing(context: &Context<'_>) -> Listing {
    let handoffs = newest_first(&context.dir())
        .into_iter()
        .take(LISTED)
        .map(|file| {
            let body = fs::read_to_string(&file).unwrap_or_default();

            entry(file, &body, context.now_ms)
        })
        .collect();

    Listing { ok: true, handoffs }
}

fn row_of(context: &Context<'_>, repo: &str) -> String {
    let dir = context.env.root.join(context.ws).join(repo);
    let read = |args: &[&str]| {
        context
            .repos
            .git(&dir, args)
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| "-".to_owned())
    };
    let files = changed(context.repos, &dir);
    let uncommitted = if files.is_empty() {
        "none".to_owned()
    } else {
        files.join(", ")
    };

    format!(
        "| {repo} | {} | {} | {uncommitted} |",
        read(&["rev-parse", "--abbrev-ref", "HEAD"]),
        read(&["rev-parse", "--short", "HEAD"])
    )
}

fn skeleton(context: &Context<'_>, reason: &str) -> Result<String, String> {
    let rows: String = context
        .claims()?
        .iter()
        .flat_map(|(repo, _, _)| [row_of(context, repo), "\n".to_owned()])
        .collect();

    Ok(format!(
        "# Handoff: <item id or PR title> <goal in one line>\n\nNext: <skill or command>\nReason: {reason}\nWorkspace: {}\n\n## State\n\n| Repo | Branch | HEAD | Uncommitted |\n| --- | --- | --- | --- |\n{rows}",
        context.ws
    ))
}

fn create(context: &Context<'_>, reason: &str, session: &str) -> Result<Written, String> {
    let dir = context.dir();
    let short: String = session.chars().take(8).collect();
    let path = dir.join(format!("{}-{short}.md", stamp(context.now_ms)));
    let failed = |fault: std::io::Error| format!("{}: {fault}", path.display());

    let body = skeleton(context, reason)?;

    fs::create_dir_all(&dir).map_err(failed)?;
    fs::File::create_new(&path)
        .and_then(|mut file| file.write_all(body.as_bytes()))
        .map_err(failed)?;

    Ok(Written { ok: true, path })
}

fn picked_up(context: &Context<'_>, named: Option<&str>) -> Result<Written, String> {
    let dir = context.dir();
    let file = named.map_or_else(
        || newest_first(&dir).into_iter().next(),
        |named| Path::new(named).file_name().map(|name| dir.join(name)),
    );
    let file = file
        .filter(|file| file.is_file())
        .ok_or_else(|| "no such handoff in this workspace".to_owned())?;
    let path = marker(&file);

    fs::write(&path, "").map_err(|fault| format!("{}: {fault}", path.display()))?;

    Ok(Written { ok: true, path })
}

fn line<Answer: Serialize>(answer: &Answer) -> Result<String, String> {
    serde_json::to_string(answer).map_err(|fault| fault.to_string())
}

fn answer(context: &Context<'_>, args: &[&str], session: &str) -> Result<String, String> {
    match args {
        ["latest"] => line(&latest(context)?),
        ["latest", "--list"] => line(&listing(context)),
        ["new"] => line(&create(context, "manual", session)?),
        ["new", "--reason", reason @ ("context" | "manual")] => {
            line(&create(context, reason, session)?)
        }
        ["picked-up"] => line(&picked_up(context, None)?),
        ["picked-up", file] => line(&picked_up(context, Some(file))?),
        _ => Err(USAGE.to_owned()),
    }
}

pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let session = std::env::var("CLAUDE_CODE_SESSION_ID")
        .ok()
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| "manual".to_owned());
    let done = env
        .name
        .as_deref()
        .ok_or_else(|| "not inside a workspace".to_owned())
        .and_then(|ws| {
            let context = Context {
                env,
                repos: &Disk,
                ws,
                now_ms: io.now_ms,
            };

            answer(&context, args, &session)
        });
    let written = match &done {
        Ok(text) => writeln!(io.out, "{text}"),
        Err(why) => writeln!(io.err, "overbridge: {why}"),
    };

    Exit::Code(i32::from(done.is_err() || written.is_err()))
}

#[cfg(test)]
mod tests;
