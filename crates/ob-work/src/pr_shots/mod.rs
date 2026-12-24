//! `overbridge pr screenshots <repo> <shot>...`: publish before/after images as the `screenshots` pull request artifact
//! (`gh pr-artifact`), then copy the uploaded images into the PR body. Only image files from this workspace are sent, only to a
//! PR it claims, and only when the repo sets `pr-artifacts: true`.

mod body;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use ob_cli::{Env, Git};
use ob_gh::GhOut;
use serde_json::Value;

use ob_gh::strip_listen_hint;

use self::body::{Shot, markdown, spliced};
use crate::audited::{Audit, bound_workspace, fail, real_path, resolve};
use crate::gh::claims;
use crate::pr_target::Refusal;
use crate::pr_thread::{Host, Real, registered_slug};
use crate::registry::Failed;
use crate::{Exit, Io, Server};

const ARTIFACT: &str = "screenshots";
const MAX_SHOTS: usize = 10;
/// GitHub's limit on an image attachment.
const MAX_IMAGE: u64 = 10 * 1024 * 1024;
const USAGE: &str =
    "usage: overbridge pr screenshots <repo> <label>=[<before>:]<after>... [--pr <n>]";
const INSTALL: &str =
    "the gh-pr-artifact extension is not installed (gh extension install github/gh-pr-artifact)";

/// The parsed command line.
#[derive(Debug)]
struct Words<'args> {
    repo: &'args str,
    shots: Vec<&'args str>,
    pr: Option<u64>,
}

/// Where the images go.
#[derive(Debug)]
struct Target {
    slug: String,
    pr: u64,
}

fn parse<'args>(args: &[&'args str]) -> Result<Words<'args>, Refusal> {
    let mut positionals = Vec::new();
    let mut pr = None;
    let mut rest = args.iter().copied();

    while let Some(word) = rest.next() {
        let value = if word == "--pr" {
            rest.next()
        } else {
            word.strip_prefix("--pr=")
        };

        if word == "--pr" || value.is_some() {
            pr = Some(
                value
                    .and_then(|text| text.parse().ok())
                    .ok_or_else(|| Refusal::new("--pr needs a number"))?,
            );
        } else if word.starts_with('-') {
            return Err(Refusal::new(USAGE));
        } else {
            positionals.push(word);
        }
    }
    let mut positionals = positionals.into_iter();
    let repo = positionals.next().ok_or_else(|| Refusal::new(USAGE))?;
    let shots: Vec<_> = positionals.collect();

    if shots.is_empty() || shots.len() > MAX_SHOTS {
        return Err(Refusal(format!("{USAGE} (1 to {MAX_SHOTS} shots)")));
    }

    Ok(Words { repo, shots, pr })
}

fn is_image(head: &[u8]) -> bool {
    head.starts_with(b"\x89PNG\r\n\x1a\n")
        || head.starts_with(b"\xff\xd8\xff")
        || head.starts_with(b"GIF87a")
        || head.starts_with(b"GIF89a")
        || (head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP".as_slice()))
}

/// The image at `path`, which must sit in this workspace's folder or its scratch folder: nothing else is ever uploaded.
fn image(env: &Env, ws: &str, path: &str) -> Result<String, Refusal> {
    let unreadable = || Refusal(format!("{path} cannot be read"));
    let file = real_path(&resolve(&env.cwd, Path::new(path))).ok_or_else(unreadable)?;
    let inside = [env.root.join(ws), env.meta().join("tmp").join(ws)]
        .iter()
        .filter_map(|root| real_path(root))
        .any(|root| file.starts_with(root));

    if !inside {
        return Err(Refusal(format!(
            "screenshots must be inside this workspace's folder or its scratch folder; {path} is not"
        )));
    }
    let size = std::fs::metadata(&file).map_err(|_why| unreadable())?.len();
    let mut head = Vec::new();

    std::fs::File::open(&file)
        .and_then(|open| open.take(12).read_to_end(&mut head))
        .map_err(|_why| unreadable())?;
    if size > MAX_IMAGE || !is_image(&head) {
        return Err(Refusal(format!(
            "{path} is not a PNG, JPEG, GIF or WebP image of at most 10 MB"
        )));
    }
    let text = file.to_str().ok_or_else(unreadable)?;

    if text.contains(|ch: char| ch.is_whitespace() || matches!(ch, '(' | ')' | '<' | '>')) {
        return Err(Refusal(format!(
            "{path}: a screenshot path cannot hold spaces or brackets"
        )));
    }

    Ok(text.to_owned())
}

fn shot(env: &Env, ws: &str, word: &str) -> Result<Shot, Refusal> {
    let (label, files) = word.split_once('=').ok_or_else(|| Refusal::new(USAGE))?;
    let label = label.trim();

    if label.is_empty() || label.contains(['|', '[', ']', '<', '>', '\n']) {
        return Err(Refusal(format!(
            "'{label}' is not a label: plain text with no | [ ] < >"
        )));
    }
    let (before, after) = files
        .split_once(':')
        .map_or((None, files), |(before, after)| (Some(before), after));

    Ok(Shot {
        label: label.to_owned(),
        before: before.map(|path| image(env, ws, path)).transpose()?,
        after: image(env, ws, after)?,
    })
}

/// The claimed PR of `repo`, or `--pr` when this workspace holds that one too.
fn target(env: &Env, host: &dyn Host, ws: &str, words: &Words<'_>) -> Result<Target, Refusal> {
    let repo = words.repo;
    let claim = claims(env, ws)
        .unwrap_or_default()
        .into_iter()
        .find(|(name, ..)| name == repo)
        .ok_or_else(|| Refusal(format!("{ws} does not claim {repo}")))?;
    let slug = registered_slug(env, repo)
        .ok_or_else(|| Refusal(format!("{repo} is not a GitHub repo")))?;
    let pr = words.pr.or(claim.2).ok_or_else(|| {
        Refusal(format!(
            "{repo} has no recorded PR: run `overbridge pr {repo}` first"
        ))
    })?;
    let held = host
        .held(ws)?
        .iter()
        .any(|held| held.slug.eq_ignore_ascii_case(&slug) && held.prs.contains(&pr));

    if !held {
        return Err(Refusal(format!("{ws} does not claim {slug}#{pr}")));
    }

    Ok(Target { slug, pr })
}

/// `pr-artifacts` of the repo's config: its own file under the root layers.
fn enabled(env: &Env, ws: &str, repo: &str, slug: &str) -> Result<bool, Refusal> {
    let broken = |why: &dyn std::fmt::Display| Refusal(why.to_string());
    let layers =
        ob_config::load_root_layers(&env.root.join("config.yml")).map_err(|why| broken(&why))?;
    let config = ob_config::load_config_file(
        &env.root.join(ws).join(repo).join(ob_config::CONFIG_FILE),
        Some(repo),
        &layers,
        slug.split('/').next(),
    )
    .map_err(|why| broken(&why))?;

    Ok(config.pointer("/prArtifacts").and_then(Value::as_bool) == Some(true))
}

fn said(out: GhOut, step: &str) -> Result<String, Refusal> {
    if out.ok {
        return Ok(out.stdout);
    }
    if out.stderr.contains("unknown command") {
        return Err(Refusal::new(INSTALL));
    }
    let why = out.stderr.trim().lines().next().unwrap_or("gh failed");

    Err(Refusal(format!("could not {step}: {why}")))
}

fn json(text: &str) -> Result<Value, Refusal> {
    serde_json::from_str(text).map_err(|_why| Refusal::new("gh printed no JSON"))
}

/// The published artifact's uploaded Markdown and page URL.
fn read_back(host: &dyn Host, at: &Target) -> Result<(String, String), Refusal> {
    let pr = at.pr.to_string();
    let list = json(&said(
        host.gh(&[
            "pr-artifact",
            "list",
            &pr,
            "-R",
            &at.slug,
            "--json",
            "number,name,updatedAt",
        ]),
        "list the artifacts",
    )?)?;
    let number = list
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row.get("name").and_then(Value::as_str) == Some(ARTIFACT))
        .max_by_key(|row| row.get("updatedAt").and_then(Value::as_str))
        .and_then(|row| row.get("number")?.as_u64())
        .ok_or_else(|| Refusal::new("the artifact is not listed yet"))?
        .to_string();
    let view = json(&said(
        host.gh(&[
            "pr-artifact",
            "view",
            &pr,
            &number,
            "-R",
            &at.slug,
            "--json",
            "body,url",
        ]),
        "read the artifact",
    )?)?;
    let field = |key: &str| {
        view.get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Refusal(format!("the artifact has no {key}")))
    };

    Ok((field("body")?, field("url")?))
}

/// Put the uploaded images into the PR body.
fn write_body(host: &dyn Host, at: &Target, images: &str, url: &str) -> Result<(), Refusal> {
    let path = format!("repos/{}/pulls/{}", at.slug, at.pr);
    let old = said(
        host.gh(&["api", &path, "--jq", ".body // \"\""]),
        "read the PR body",
    )?;
    let old = old.strip_suffix('\n').unwrap_or(&old);
    let cleaned = strip_listen_hint(old);
    let new = spliced(cleaned.as_deref().unwrap_or(old), images, url);

    said(
        host.gh(&["api", "-X", "PATCH", &path, "-f", &format!("body={new}")]),
        "update the PR body",
    )
    .map(drop)
}

/// Publish the shots, then show them in the PR body. `draft` is where the Markdown is written for `gh`.
fn publish(host: &dyn Host, at: &Target, shots: &[Shot], draft: &Path) -> Result<String, Refusal> {
    std::fs::write(draft, markdown(shots))
        .map_err(|why| Refusal(format!("{} cannot be written: {why}", draft.display())))?;
    let pr = at.pr.to_string();
    let file = draft.display().to_string();
    let files: Vec<&str> = shots
        .iter()
        .flat_map(|shot| shot.before.iter().chain([&shot.after]))
        .map(String::as_str)
        .collect();
    let mut args = vec![
        "pr-artifact",
        "publish",
        &pr,
        "-R",
        &at.slug,
        "--name",
        ARTIFACT,
        "--body-file",
        &file,
    ];

    let mut seen = BTreeSet::new();

    args.extend(
        files
            .iter()
            .filter(|path| seen.insert(**path))
            .flat_map(|path| ["--attach", path]),
    );
    let sent = said(host.upload(&args), "publish the artifact").map_err(|Refusal(why)| {
        if why == INSTALL {
            return Refusal(why);
        }
        Refusal(format!(
            "{why}; an artifact may still have been saved on {}#{}. Check the PR",
            at.slug, at.pr
        ))
    });

    drop(std::fs::remove_file(draft));
    sent?;
    let (images, url) = read_back(host, at)?;

    if files.iter().any(|path| images.contains(path)) {
        return Err(Refusal(format!(
            "published {url}, but an image was not uploaded; the PR body is unchanged"
        )));
    }
    write_body(host, at, &images, &url)
        .map_err(|Refusal(why)| Refusal(format!("published {url}, but {why}")))?;

    Ok(url)
}

fn prepare(
    env: &Env,
    host: &dyn Host,
    ws: &str,
    words: &Words<'_>,
) -> Result<(Target, Vec<Shot>, PathBuf), Refusal> {
    if host.is_review(ws) {
        return Err(Refusal::new(
            "this is a review environment: nothing is posted to GitHub from here",
        ));
    }
    let at = target(env, host, ws, words)?;

    if !enabled(env, ws, words.repo, &at.slug)? {
        return Err(Refusal(format!(
            "{} does not set `pr-artifacts: true`. Attach the images by hand",
            words.repo
        )));
    }
    let shots = words
        .shots
        .iter()
        .map(|word| shot(env, ws, word))
        .collect::<Result<_, _>>()?;
    let scratch = env.meta().join("tmp").join(ws);

    std::fs::create_dir_all(&scratch)
        .map_err(|why| Refusal(format!("the scratch folder cannot be made: {why}")))?;

    Ok((at, shots, scratch.join("pr-screenshots.md")))
}

fn execute(env: &Env, host: &dyn Host, ws: &str, args: &[&str], io: &mut Io<'_>) -> Exit {
    let words = match parse(args) {
        Ok(words) => words,
        Err(Refusal(why)) => return fail(io, &why),
    };
    let audit = Audit {
        history: env.meta().join("history"),
        ws,
        now_ms: io.now_ms,
        action: "pr-screenshots",
    };
    let outcome = prepare(env, host, ws, &words).and_then(|(at, shots, draft)| {
        publish(host, &at, &shots, &draft).map(|url| (at, shots.len(), url))
    });
    let (target, ok, detail) = match &outcome {
        Ok((at, count, _)) => (
            format!("{}#{}", at.slug, at.pr),
            true,
            format!("{count} shots"),
        ),
        Err(Refusal(why)) => (words.repo.to_owned(), false, why.clone()),
    };
    let mut err = Vec::new();

    audit.record(&target, ok, Some(&detail), &mut err);
    drop(io.err.write_all(&err));
    match outcome {
        Ok((at, _, url)) => {
            drop(writeln!(
                io.out,
                "published {url} and updated the body of {}#{}",
                at.slug, at.pr
            ));
            drop(writeln!(io.out, "{}", host.refresh(&at.slug, at.pr)));
            Exit::Code(0)
        }
        Err(Refusal(why)) => fail(io, &why),
    }
}

/// `overbridge pr screenshots`; `args` are the words after it.
pub(crate) fn run(
    env: &Env,
    git: &dyn Git,
    server: &dyn Server,
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let ws = match bound_workspace(env) {
        Ok(ws) if claims(env, ws).is_some() => ws,
        Ok(ws) => return fail(io, &format!("no workspace '{ws}'")),
        Err(Failed(why)) => return fail(io, &why),
    };

    execute(env, &Real { env, git, server }, ws, args, io)
}
