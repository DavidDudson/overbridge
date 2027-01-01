//! `overbridge pr receipts <repo> <manifest.json>`: check the evidence a PR owes, publish it as the `receipts` PR
//! artifact (`gh pr-artifact`) and repeat the screenshots, recordings and benchmarks in the PR body.
//!
//! `--check` only reports the gaps. Publishes only to a PR this workspace claims, only when the repo sets
//! `pr-artifacts: true`.

pub(crate) mod evidence;
pub(crate) mod html;
pub(crate) mod manifest;
mod record;
mod render;
#[cfg(test)]
mod tests;

use ob_forge::{CiRuns, Forge};
use std::collections::BTreeSet;
use std::path::PathBuf;

use ob_cli::{Env, Git};
use ob_ghcli::GhOut;
use serde_json::Value;

use ob_forge::strip_listen_hint;
use ob_state::StepRecord;

use self::evidence::Folder;
use self::html::Pair;
use self::manifest::{Contents, Kind, Manifest, copies};
use self::render::{Compared, Evidence, Media, Section, inline_part, markdown, spliced};
use crate::audited::{Audit, bound_workspace, fail};
use crate::gh::claims;
use crate::pr_target::Refusal;
use crate::pr_thread::{Host, Real, registered_slug};
use crate::registry::Failed;
use crate::{Exit, Io, Server};

const ARTIFACT: &str = "receipts";
const INTERACTIVE: &str = "receipts-interactive";
/// The most image bytes the interactive page embeds: each is written twice as base64, so the page stays near 4 MB.
const MAX_EMBEDDED: u64 = 3 * 512 * 1024;
const USAGE: &str = "usage: overbridge pr receipts <repo> <manifest.json> [--pr <n>] [--check]";
const INSTALL: &str =
    "the gh-pr-artifact extension is not installed (gh extension install github/gh-pr-artifact)";

/// The parsed command line.
#[derive(Debug)]
struct Words<'args> {
    repo: &'args str,
    manifest: &'args str,
    pr: Option<u64>,
    check: bool,
}

/// Where the receipts go.
#[derive(Debug)]
struct Target {
    slug: String,
    pr: u64,
    branch: Option<String>,
}

fn parse<'args>(args: &[&'args str]) -> Result<Words<'args>, Refusal> {
    let mut positionals = Vec::new();
    let mut pr = None;
    let mut check = false;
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
        } else if word == "--check" {
            check = true;
        } else if word.starts_with('-') {
            return Err(Refusal::new(USAGE));
        } else {
            positionals.push(word);
        }
    }
    let [repo, manifest] = positionals[..] else {
        return Err(Refusal::new(USAGE));
    };

    Ok(Words {
        repo,
        manifest,
        pr,
        check,
    })
}

/// The claimed PR of `repo`, or `--pr` when this workspace holds that one too.
fn target(env: &Env, host: &dyn Host, ws: &str, words: &Words<'_>) -> Result<Target, Refusal> {
    let repo = words.repo;
    let claim = claims(env, ws)
        .map_err(|why| Refusal(why.to_string()))?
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

    // another layer's receipts belong to its head branch; unknown reads as no branch, never the claimed one
    let branch = words
        .pr
        .filter(|&other| claim.2 != Some(other))
        .map(|other| {
            let path = format!("repos/{slug}/pulls/{other}");
            let out = host.gh(&["api", &path, "--jq", ".head.ref"]);

            if out.ok {
                out.stdout.trim().to_owned()
            } else {
                String::new()
            }
        });

    Ok(Target { slug, pr, branch })
}

/// `pr-artifacts` of the repo's config: its own file under the root layers.
fn enabled(env: &Env, ws: &str, repo: &str, slug: &str) -> Result<bool, Refusal> {
    let broken = |why: &dyn std::fmt::Display| Refusal(why.to_string());
    let layers = ob_config::load_root_layers(&env.root.join("config.yml"), env.vocabulary)
        .map_err(|why| broken(&why))?;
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

/// The uploaded document and page URL of the published artifact `name`.
fn read_back(host: &dyn Host, at: &Target, name: &str) -> Result<(String, String), Refusal> {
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
        .filter(|row| row.get("name").and_then(Value::as_str) == Some(name))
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

/// Put the inline receipts into the PR body.
fn write_body(host: &dyn Host, at: &Target, inline: &str) -> Result<(), Refusal> {
    let path = format!("repos/{}/pulls/{}", at.slug, at.pr);
    let old = said(
        host.gh(&["api", &path, "--jq", ".body // \"\""]),
        "read the PR body",
    )?;
    let old = old.strip_suffix('\n').unwrap_or(&old);
    let cleaned = strip_listen_hint(old);
    let new = spliced(cleaned.as_deref().unwrap_or(old), inline);

    said(
        host.gh(&["api", "-X", "PATCH", &path, "-f", &format!("body={new}")]),
        "update the PR body",
    )
    .map(drop)
}

/// Every gap, one line each.
fn gaps(manifest: &Manifest) -> Vec<String> {
    manifest
        .receipts
        .iter()
        .filter_map(|receipt| {
            let why = receipt.gap()?;

            Some(format!("{} {}: {why}", receipt.id, receipt.title))
        })
        .collect()
}

/// The changed stills that fit in one page, and the titles of those that do not.
fn pairs<'doc>(sections: &[Section<'doc>]) -> (Vec<Pair<'doc>>, Vec<&'doc str>) {
    let mut embedded = 0_u64;
    let mut omitted = Vec::new();
    let pairs = sections
        .iter()
        .enumerate()
        .filter_map(|(at, section)| {
            let Evidence::Media {
                before: Some(before),
                after,
            } = &section.evidence
            else {
                return None;
            };
            // A GIF recording is a moving picture, not a still.
            if section.kind != Kind::Screenshot {
                return None;
            }
            let (old, new) = (
                std::fs::read(&before.path).ok()?,
                std::fs::read(&after.path).ok()?,
            );
            let size = u64::try_from(old.len().saturating_add(new.len())).ok()?;
            let total = embedded.saturating_add(size);

            if total > MAX_EMBEDDED {
                omitted.push(section.title);
                return None;
            }
            embedded = total;

            Some(Pair {
                at,
                title: section.title,
                before: old,
                after: new,
            })
        })
        .collect();

    (pairs, omitted)
}

/// Write `text` to `draft`, publish it as `name` with its attachments, and remove the draft.
fn upload(
    host: &dyn Host,
    at: &Target,
    (name, text): (&str, &str),
    draft: &PathBuf,
    extra: &[&str],
) -> Result<(), Refusal> {
    std::fs::write(draft, text)
        .map_err(|why| Refusal(format!("{} cannot be written: {why}", draft.display())))?;
    let pr = at.pr.to_string();
    let file = draft.display().to_string();
    let mut args = vec![
        "pr-artifact",
        "publish",
        &pr,
        "-R",
        &at.slug,
        "--name",
        name,
        "--body-file",
        &file,
    ];

    args.extend(extra);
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
    sent.map(drop)
}

/// Publish the page that compares the changed stills, when there are any.
fn publish_diff_page<'doc>(
    host: &dyn Host,
    at: &Target,
    sections: &[Section<'doc>],
    scratch: &std::path::Path,
) -> Result<Option<Compared<'doc>>, Refusal> {
    let (pairs, omitted) = pairs(sections);
    let url = if pairs.is_empty() {
        None
    } else {
        upload(
            host,
            at,
            (INTERACTIVE, &html::page(&pairs)),
            &scratch.join("pr-receipts.html"),
            &["--type", "embedded_html"],
        )?;
        Some(read_back(host, at, INTERACTIVE)?.1)
    };

    Ok((url.is_some() || !omitted.is_empty()).then(|| Compared {
        url,
        sections: pairs.iter().map(|pair| pair.at).collect(),
        omitted,
    }))
}

/// Publish the receipts, then show the inline ones in the PR body. `scratch` holds the drafts `gh` reads.
fn publish(
    host: &dyn Host,
    at: &Target,
    sections: &[Section<'_>],
    scratch: &std::path::Path,
) -> Result<String, Refusal> {
    let files: Vec<&str> = sections
        .iter()
        .filter_map(|section| match &section.evidence {
            Evidence::Media { before, after } => Some(before.iter().chain([after])),
            Evidence::Perf { .. } | Evidence::Text { .. } => None,
        })
        .flatten()
        .map(|media| media.path.as_str())
        .collect();
    // the paths are local ones that the upload replaces, so they are not part of the text
    let shown = files.iter().fold(markdown(sections, None), |text, path| {
        text.replace(path, "")
    });
    host.publishable(&at.slug, &[("receipts", &shown)])
        .and_then(|()| {
            files
                .iter()
                .try_for_each(|path| host.publishable_file(&at.slug, path))
        })
        .map_err(Refusal)?;
    let mut seen = BTreeSet::new();
    let attach: Vec<&str> = files
        .iter()
        .filter(|path| seen.insert(**path))
        .flat_map(|path| ["--attach", path])
        .collect();
    // First, so the body can link to it. Without it the body shows both pictures instead.
    let compared = publish_diff_page(host, at, sections, scratch);
    let page = compared.as_ref().ok().and_then(Option::as_ref);

    upload(
        host,
        at,
        (ARTIFACT, &markdown(sections, page)),
        &scratch.join("pr-receipts.md"),
        &attach,
    )?;
    let (document, url) = read_back(host, at, ARTIFACT)?;

    if files.iter().any(|path| document.contains(path)) {
        return Err(Refusal(format!(
            "published {url}, but a file was not uploaded; the PR body is unchanged"
        )));
    }
    let published = |why: String| Refusal(format!("published {url}, but {why}"));
    let inline = inline_part(&document)
        .ok_or_else(|| published("its inline markers are gone".to_owned()))?;
    write_body(host, at, inline).map_err(|Refusal(why)| published(why))?;
    compared.map_err(|Refusal(why)| {
        published(format!(
            "the screenshot diff is not linked, though the PR body was updated: {why}"
        ))
    })?;

    Ok(url)
}

/// Check the manifest, then publish it unless `--check`. Returns what to print.
fn deliver(
    env: &Env,
    host: &dyn Host,
    ws: &str,
    words: &Words<'_>,
    (at, now_ms): (&Target, u64),
) -> Result<String, Refusal> {
    if !enabled(env, ws, words.repo, &at.slug)? {
        return Err(Refusal(format!(
            "{} does not set `pr-artifacts: true`. Attach the receipts by hand",
            words.repo
        )));
    }
    let (folder, manifest) = evidence::load(env, ws, words.manifest)?;
    let layer = (ws, words.repo, at.branch.as_deref());
    record::keep(env, layer, (&folder, &manifest), None, now_ms);
    let sections = checked(&folder, &manifest)?;

    if sections.is_empty() {
        return Err(Refusal::new("the manifest has nothing to publish"));
    }
    let scratch = env.meta().join("tmp").join(ws);

    std::fs::create_dir_all(&scratch)
        .map_err(|why| Refusal(format!("the scratch folder cannot be made: {why}")))?;

    let url = publish(host, at, &sections, &scratch)?;

    record::keep(env, layer, (&folder, &manifest), Some(&url), now_ms);
    Ok(url)
}

fn contents<'doc>(
    manifest: &'doc Manifest,
    sections: &[Section<'_>],
) -> Result<Vec<Contents<'doc>>, Refusal> {
    let read = |media: &Media| {
        std::fs::read(&media.path).map_err(|_why| Refusal(format!("{} cannot be read", media.path)))
    };

    manifest
        .receipts
        .iter()
        .filter(|receipt| receipt.waived.is_none())
        .zip(sections)
        .filter_map(|(receipt, section)| {
            let pair = match &section.evidence {
                Evidence::Media { before, after } => before
                    .as_ref()
                    .map(read)
                    .transpose()
                    .and_then(|before| Ok((before, read(after)?))),
                Evidence::Text { before, after } => Ok((
                    before.as_ref().map(|text| text.clone().into_bytes()),
                    after.clone().into_bytes(),
                )),
                Evidence::Perf { .. } => return None,
            };

            Some(pair.map(|(before, after)| Contents {
                receipt,
                before,
                after,
            }))
        })
        .collect()
}

fn checked<'doc>(folder: &Folder, manifest: &'doc Manifest) -> Result<Vec<Section<'doc>>, Refusal> {
    refuse(&gaps(manifest))?;
    let sections = folder.sections(manifest)?;

    refuse(&copies(&contents(manifest, &sections)?))?;

    Ok(sections)
}

fn refuse(gaps: &[String]) -> Result<(), Refusal> {
    if gaps.is_empty() {
        return Ok(());
    }

    Err(Refusal(format!(
        "{} receipt gap(s):\n{}",
        gaps.len(),
        gaps.join("\n")
    )))
}

/// `--check`: no gaps and every file is usable.
fn check(env: &Env, ws: &str, words: &Words<'_>, now_ms: u64) -> Result<String, Refusal> {
    let (folder, manifest) = evidence::load(env, ws, words.manifest)?;

    // a check of another layer cannot name its branch; publishing records it
    if words.pr.is_none() {
        let layer = (ws, words.repo, None);

        record::keep(env, layer, (&folder, &manifest), None, now_ms);
    }
    let sections = checked(&folder, &manifest)?;
    let count = sections.len();
    let benchmarks: Vec<_> = sections
        .into_iter()
        .filter(|section| matches!(section.evidence, Evidence::Perf { .. }))
        .collect();
    let mut said = format!("{count} receipt(s), no gaps");

    // The benchmark tables are printed so a PR body written by hand carries the same numbers.
    if let Some(tables) = inline_part(&markdown(&benchmarks, None)).filter(|text| !text.is_empty())
    {
        said = format!("{said}\n\n{tables}");
    }

    Ok(said)
}

fn post(env: &Env, host: &dyn Host, ws: &str, words: &Words<'_>, io: &mut Io<'_>) -> Exit {
    match host.is_review(ws) {
        Ok(false) => {}
        Ok(true) => {
            return fail(
                io,
                "this is a review environment: nothing is posted to GitHub from here",
            );
        }
        Err(why) => return fail(io, &why.to_string()),
    }
    let audit = Audit {
        history: env.meta().join("history"),
        ws,
        now_ms: io.now_ms,
        action: "pr-receipts",
    };
    let outcome = target(env, host, ws, words)
        .and_then(|at| deliver(env, host, ws, words, (&at, io.now_ms)).map(|url| (at, url)));
    let (subject, ok, detail) = match &outcome {
        Ok((at, url)) => (format!("{}#{}", at.slug, at.pr), true, url.clone()),
        // the finding stays out of the audit record
        Err(Refusal(why)) => (
            words.repo.to_owned(),
            false,
            ob_private::gate::recorded(why).to_owned(),
        ),
    };
    let mut err = Vec::new();

    audit.record(&subject, ok, Some(&detail), &mut err);
    drop(io.err.write_all(&err));
    match outcome {
        Ok((at, url)) => {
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

/// Record what the manifest owes and holds for the step list. A manifest that cannot be read records nothing.
fn note(env: &Env, ws: &str, words: &Words<'_>, now_ms: u64, published: bool) {
    let Ok((_folder, manifest)) = evidence::load(env, ws, words.manifest) else {
        return;
    };
    let read = manifest.facts();

    ob_fs::update_progress(&env.meta(), ws, |facts| {
        StepRecord::update_in(facts, words.repo, |held| {
            held.with_receipts(read, now_ms, published)
        });
    });
}

fn execute(env: &Env, host: &dyn Host, ws: &str, args: &[&str], io: &mut Io<'_>) -> Exit {
    let words = match parse(args) {
        Ok(words) => words,
        Err(Refusal(why)) => return fail(io, &why),
    };

    if !words.check {
        let exit = post(env, host, ws, &words, io);

        note(env, ws, &words, io.now_ms, matches!(exit, Exit::Code(0)));
        return exit;
    }
    note(env, ws, &words, io.now_ms, false);
    match check(env, ws, &words, io.now_ms) {
        Ok(said) => {
            drop(writeln!(io.out, "{said}"));
            Exit::Code(0)
        }
        Err(Refusal(why)) => fail(io, &why),
    }
}

/// `overbridge pr receipts`; `args` are the words after it.
pub(crate) fn run(
    env: &Env,
    git: &dyn Git,
    (server, runs, forge, bots): (&dyn Server, CiRuns, Forge, ob_prlist::Bots),
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let ws = match bound_workspace(env) {
        Ok(ws) => match crate::state::exists(&env.meta(), ws) {
            Ok(true) => ws,
            Ok(false) => return fail(io, &format!("no workspace '{ws}'")),
            Err(why) => return fail(io, &why.to_string()),
        },
        Err(Failed(why)) => return fail(io, &why),
    };

    execute(
        env,
        &Real {
            bots,
            env,
            git,
            server,
            runs,
            forge,
        },
        ws,
        args,
        io,
    )
}
