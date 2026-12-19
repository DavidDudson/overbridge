//! `overbridge branches prune [--repo <name>] [--dry-run] [--auto]`.
//!
//! `--auto` is what the server's sweep runs: it does nothing unless `life.branches` is enabled and its interval has passed, and its first run
//! only reports when `dry-run-first` is set. Each run of a repo also runs `git worktree prune` and `git remote prune origin`.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::Ctx;
use crate::add::read_repos;
use crate::args::parse;
use crate::branches::{Keep, Report, prune};
use crate::branches_run::{Real, word};
use crate::cleanup::root_limits;
use crate::cleanup_rounds::Processes;
use crate::config::LifeSection;
use crate::failure::Failure;
use crate::rm::claimed_by_others;

const USAGE: &str = "usage: overbridge branches prune [--repo <name>] [--dry-run] [--auto]";

/// The report of one repo as lines: a summary, then each culled branch with its tip (so it can be recovered) and each branch kept for unpushed work.
fn describe(repo: &str, report: &Report, dry_run: bool, extra: &str) -> String {
    let count = |want: fn(Keep) -> bool| {
        report
            .kept
            .iter()
            .filter(|(_branch, why)| want(*why))
            .count()
    };
    let unique = count(|why| matches!(why, Keep::Unique(_) | Keep::Unknown));
    let mut lines = vec![format!(
        "{repo}: {} {}, {unique} kept with unpushed work, {} with an open PR, {} failed{extra}",
        report.culled.len(),
        if dry_run { "to cull" } else { "culled" },
        count(|why| why == Keep::OpenPr),
        report.failed.len(),
    )];

    lines.extend(
        report
            .culled
            .iter()
            .map(|(local, why)| format!("  cull {} {} {}", local.name, local.tip, word(*why))),
    );
    lines.extend(report.kept.iter().filter_map(|(local, why)| match why {
        Keep::Unique(commits) => Some(format!("  keep {} {commits} unpushed commits", local.name)),
        Keep::Unknown => Some(format!("  keep {} unreadable", local.name)),
        Keep::Active | Keep::OpenPr => None,
    }));
    lines.extend(report.failed.iter().map(|(name, fault)| {
        format!(
            "  failed {name}: {}",
            fault.why.lines().next().unwrap_or_default()
        )
    }));
    lines.push(String::new());

    lines.join("\n")
}

/// How many lines of `git worktree prune` and `git remote prune origin` say something was (or would be) dropped.
fn tidy(root: &Path, repo: &str, limit: Duration, dry_run: bool) -> String {
    let flag: &[&str] = if dry_run { &["--dry-run"] } else { &[] };
    let lines = |args: &[&str], mark: &str| {
        let all: Vec<&str> = args.iter().chain(flag).copied().collect();

        ob_git::bare_git(root, repo, &all, limit).map_or(0, |text| {
            text.lines().filter(|line| line.contains(mark)).count()
        })
    };
    let trees = lines(&["worktree", "prune", "-v"], "");
    let refs = lines(&["remote", "prune", "origin"], "prune");

    format!(", {trees} stale worktrees, {refs} stale remote refs")
}

fn describe_skip(repo: &str, why: &str) -> String {
    format!("{repo}: skipped, {why}\n")
}

/// `overbridge branches prune`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["repo"], &["dry-run", "auto"])?;

    if !parsed.positionals.is_empty() {
        return Err(Failure::say(USAGE));
    }
    let section = LifeSection::from_root(&ctx.env.root)
        .map_err(|fault| Failure::say(fault.to_string()))?
        .branches;
    let marker = ctx.env.meta().join("branches-prune.json");
    let mut dry_run = parsed.flag("dry-run");

    if parsed.flag("auto") {
        let last: Option<Value> = ob_fs::read_json(&marker).unwrap_or(None);
        let at = last.as_ref().and_then(|found| found["at"].as_u64());
        let every = u64::from(ob_units::Millis::from(section.interval));

        if !section.enabled || at.is_some_and(|then| ctx.now_ms.saturating_sub(then) < every) {
            return Ok(());
        }
        dry_run = dry_run || (section.dry_run_first && at.is_none());
        drop(ob_fs::write_json(
            &marker,
            &json!({ "at": ctx.now_ms, "dryRun": dry_run }),
        ));
    }
    let limits = root_limits(&ctx.env.root);
    let run = Processes {
        path: (ctx.var)("PATH"),
        limits,
    };
    let mut all = String::new();

    for spec in read_repos(&ctx.env.root)? {
        if parsed.value("repo").is_some_and(|only| only != spec.name)
            || !ob_git::bare_path(&ctx.env.root, &spec.name).exists()
        {
            continue;
        }
        let real = Real {
            root: &ctx.env.root,
            spec: &spec,
            claimed: claimed_by_others(ctx.env, &spec.name, None)
                .map_err(|fault| Failure::say(fault.why))?,
            run: &run,
            limits,
        };

        match prune(&real, None, dry_run) {
            Ok(report) => {
                let extra = tidy(&ctx.env.root, &spec.name, limits.git, dry_run);

                all.push_str(&describe(&spec.name, &report, dry_run, &extra));
            }
            Err(why) => {
                all.push_str(&describe_skip(&spec.name, &why.why));
            }
        }
    }
    drop(write!(ctx.out, "{all}"));

    if parsed.flag("auto") {
        drop(std::fs::write(
            ctx.env.meta().join("branches-prune.log"),
            &all,
        ));
    }

    Ok(())
}
