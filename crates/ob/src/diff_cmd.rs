//! `diff blocks` and `diff judge`: the change blocks no rule decided, and the agent's verdicts on them. obd reads the
//! diff; the verdicts are kept under `<meta>`, where obd reads them back.

use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::io::Write as _;

use ob_cli::Env;
use ob_diff::{DiffLine, Hunk, LineKind};
use ob_fs::{LockPolicy, SystemPace, UpdateError, update_json};
use ob_proto::gui::{Decider, DiffView, HunkNote, Judged, RepoDiff, VERDICTS_DIR};
use serde::{Deserialize, Serialize};

/// The rules an agent may give for a block that matters; a routine one has the rule `routine`.
const RULES: &[&str] = &["security", "errors", "concurrency", "performance", "core"];

#[derive(Debug, Serialize, PartialEq, Eq)]
struct Open {
    key: String,
    repo: String,
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    item: Option<String>,
    removed: Vec<String>,
    added: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Verdict {
    key: String,
    matters: bool,
    #[serde(default)]
    rule: Option<String>,
    why: String,
}

pub(crate) fn run(args: &[std::ffi::OsString]) -> Option<i32> {
    let words: Vec<&str> = args.iter().map_while(|arg| arg.to_str()).collect();
    let env = Env::from_process(ob::providers::PROVIDERS.vocabulary());
    let done = match words.as_slice() {
        ["diff", "blocks"] => blocks(env.as_ref()),
        ["diff", "judge", "--verdicts", json] => judge(env.as_ref(), json),
        ["diff", "blocks" | "judge", ..] => {
            Err("usage: diff blocks | diff judge --verdicts <json>".to_owned())
        }
        _ => return None,
    };

    Some(match done {
        Ok(text) => i32::from(writeln!(std::io::stdout(), "{text}").is_err()),
        Err(why) => {
            writeln!(std::io::stderr(), "overbridge: {why}").unwrap_or_default();
            1
        }
    })
}

fn workspace(env: Option<&Env>) -> Result<(&Env, &str), String> {
    env.and_then(|env| Some((env, env.name.as_deref()?)))
        .ok_or_else(|| "not in a workspace".to_owned())
}

fn blocks(env: Option<&Env>) -> Result<String, String> {
    let (_, ws) = workspace(env)?;
    let (_, body) = crate::worklist_cmd::shared_get(&format!("/view/diff/{ws}?scope=branch"))
        .filter(|(status, _)| *status == 200)
        .ok_or("the server gave no diff")?;
    let view: DiffView = serde_json::from_str(&body).map_err(|err| err.to_string())?;

    serde_json::to_string(&open_blocks(&view)).map_err(|err| err.to_string())
}

/// The blocks left to judge: no verdict yet and not hidden as noise. A key is listed once.
fn open_blocks(view: &DiffView) -> Vec<Open> {
    let mut seen = BTreeSet::new();

    view.repos
        .iter()
        .flat_map(open_in)
        .filter(|open| seen.insert(open.key.clone()))
        .collect()
}

fn open_in(repo: &RepoDiff) -> Vec<Open> {
    let Some(notes) = &repo.notes else {
        return Vec::new();
    };
    let files = ob_diff::parse_diff(&repo.diff).unwrap_or_default();

    notes
        .files
        .iter()
        .zip(&files)
        .filter(|(note, _)| note.reason.is_none())
        .flat_map(|(note, file)| {
            note.hunks
                .iter()
                .zip(&file.hunks)
                .flat_map(|(hunk_note, hunk)| open_of(&repo.repo, &file.path, hunk_note, hunk))
        })
        .collect()
}

fn open_of<'a>(
    repo: &'a str,
    path: &'a str,
    note: &'a HunkNote,
    hunk: &'a Hunk,
) -> impl Iterator<Item = Open> + 'a {
    let runs = hunk
        .lines
        .split(|line| line.kind == LineKind::Context)
        .filter(|run| !run.is_empty());

    note.blocks
        .iter()
        .zip(runs)
        .filter_map(move |(block, run)| {
            let undecided = block.judged.is_none() && block.reason.is_none();
            let key = block.key.clone().filter(|_| undecided)?;

            Some(Open {
                key,
                repo: repo.to_owned(),
                path: path.to_owned(),
                item: note.item.clone(),
                removed: text_of(run, LineKind::Removed),
                added: text_of(run, LineKind::Added),
            })
        })
}

fn text_of(run: &[DiffLine], kind: LineKind) -> Vec<String> {
    run.iter()
        .filter(|line| line.kind == kind)
        .map(|line| line.text.clone())
        .collect()
}

/// One verdict as it is stored, or why it is refused.
fn judged(verdict: Verdict) -> Result<(String, Judged), String> {
    let Verdict {
        key,
        matters,
        rule,
        why,
    } = verdict;
    let why = why.trim();

    if why.is_empty() || why.lines().count() > 1 {
        return Err(format!("{key}: why is one line"));
    }

    let rule = match (matters, rule) {
        (false, _) => "routine".to_owned(),
        (true, Some(rule)) if RULES.contains(&rule.as_str()) => rule,
        (true, _) => return Err(format!("{key}: rule is one of {}", RULES.join(", "))),
    };

    Ok((
        key,
        Judged {
            matters,
            rule,
            by: Decider::Agent,
            why: why.to_owned(),
        },
    ))
}

/// Records every verdict in `json`, or none when one is refused.
fn judge(env: Option<&Env>, json: &str) -> Result<String, String> {
    let (env, ws) = workspace(env)?;
    let verdicts: Vec<Verdict> = serde_json::from_str(json).map_err(|err| err.to_string())?;
    let new: BTreeMap<String, Judged> =
        verdicts.into_iter().map(judged).collect::<Result<_, _>>()?;
    let count = new.len();
    let path = env.meta().join(VERDICTS_DIR).join(format!("{ws}.json"));

    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    }

    update_json(
        &path,
        (&path.with_extension("lock"), LockPolicy::default()),
        &SystemPace,
        BTreeMap::new,
        |all: &mut BTreeMap<String, Judged>| {
            all.extend(new);
            Ok::<_, Infallible>(())
        },
    )
    .map_err(|err| match err {
        UpdateError::Aborted(never) => match never {},
        UpdateError::Fs(fault) => format!("{}: {fault}", path.display()),
    })?;

    Ok(format!("recorded {count}"))
}
