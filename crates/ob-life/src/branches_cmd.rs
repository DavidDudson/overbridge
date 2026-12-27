//! `overbridge branches prune [--repo <name>] [--dry-run] [--auto]` and `overbridge branches prune --remote [--repo <name>] [--delete] [--keep <glob>]... [--grace-days <n>]`.
//!
//! `--auto` (the server's sweep) does nothing unless `life.branches` is enabled and its interval passed; with `dry-run-first`, the first
//! run only reports. Each repo run also runs `git worktree prune` and `git remote prune origin`.

use std::path::Path;
use std::time::Duration;

use crate::add::read_repos;
use crate::args::{Parsed, parse};
use crate::branches::{Keep, Report, prune};
use crate::branches_remote::{Hold, RemoteReport, prune_remote};
use crate::branches_remote_run::RealRemote;
use crate::branches_run::{Real, record_run, word};
use crate::cleanup::root_limits;
use crate::cleanup_rounds::Processes;
use crate::config::LifeSection;
use crate::failure::Failure;
use crate::rm::claimed_by_others;
use crate::{Ctx, journal};
use ob_automation::{Log, Note};
use serde_json::{Value, json};

const USAGE: &str = "usage: overbridge branches prune [--repo <name>] [--dry-run] [--auto]\n       overbridge branches prune --remote [--repo <name>] [--delete] [--keep <glob>]... [--grace-days <n>]";

/// A merge must be this old before its remote branch may go, unless `--grace-days` says otherwise.
const GRACE_DAYS: u64 = 7;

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
    let parsed = parse(
        words,
        &["repo", "keep", "grace-days"],
        &["dry-run", "auto", "remote", "delete"],
    )?;

    if !parsed.positionals.is_empty() {
        return Err(Failure::say(USAGE));
    }

    if parsed.flag("remote") {
        return remote(ctx, &parsed);
    }

    if parsed.flag("delete")
        || parsed.value("keep").is_some()
        || parsed.value("grace-days").is_some()
    {
        return Err(Failure::say(
            "--delete, --keep and --grace-days need --remote",
        ));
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
                if parsed.flag("auto") {
                    record_run(&journal(ctx), &spec.name, &report, dry_run);
                }
                let extra = tidy(&ctx.env.root, &spec.name, limits.git, dry_run);

                all.push_str(&describe(&spec.name, &report, dry_run, &extra));
            }
            Err(why) => {
                if parsed.flag("auto") {
                    let note = Note::idle(("cull", "scan"), &why.why);
                    journal(ctx).note(&note.repo(&spec.name));
                }
                all.push_str(&describe_skip(&spec.name, &why.why));
            }
        }
    }
    if parsed.flag("auto") && !section.remote.repos.is_empty() {
        let job = RemoteJob {
            only: parsed.value("repo"),
            repos: Some(&section.remote.repos),
            keep: &section.remote.keep,
            grace_ms: u64::from(ob_units::Millis::from(section.remote.grace)),
            delete: !dry_run,
            record: true,
        };

        all.push_str(&remote_pass(ctx, &job));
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

/// The automatic cull of one repo's remote branches, as log entries.
fn record_remote(log: &Log, repo: &str, report: &RemoteReport, delete: bool) {
    let what = ("cull", "delete-remote-branch");

    for branch in report.deleted.iter().filter(|_| delete) {
        let why = format!("its PR merged; was {}", branch.tip);
        log.note(&Note::done(what, &why).repo(repo).target(&branch.name));
    }
    for (name, fault) in &report.failed {
        log.note(&Note::failed(what, &fault.why).repo(repo).target(name));
    }
    if report.failed.is_empty() && (report.deleted.is_empty() || !delete) {
        let why = if report.deleted.is_empty() {
            "no remote branch to delete"
        } else {
            "dry run: remote branches left in place"
        };
        log.note(&Note::idle(("cull", "scan"), why).repo(repo));
    }
}

/// One repo's remote report as lines: a summary, then each branch deleted with the command that restores it, and each kept for a person to look at.
fn describe_remote(repo: &str, report: &RemoteReport, delete: bool) -> String {
    let count = |want: Hold| report.kept.iter().filter(|(_, why)| *why == want).count();
    let mut lines = vec![format!(
        "{repo}: {} {}, {} with no PR, {} closed unmerged, {} with commits after the merge, {} held or protected, {} with an open PR, {} too young, {} failed",
        report.deleted.len(),
        if delete { "deleted" } else { "to delete" },
        count(Hold::NoPr),
        count(Hold::Closed),
        count(Hold::Moved),
        count(Hold::Held).saturating_add(count(Hold::Pattern)),
        count(Hold::OpenPr),
        count(Hold::Young).saturating_add(count(Hold::Unsure)),
        report.failed.len(),
    )];

    lines.extend(report.deleted.iter().map(|branch| {
        format!(
            "  {} {} {}  restore: git push origin {}:refs/heads/{}",
            if delete { "deleted" } else { "delete" },
            branch.name,
            branch.tip,
            branch.tip,
            branch.name
        )
    }));
    lines.extend(report.kept.iter().filter_map(|(branch, why)| {
        let word = match why {
            Hold::NoPr => "no-pr",
            Hold::Closed => "closed",
            Hold::Moved => "moved",
            Hold::Unsure => "changed-or-unknown",
            Hold::Held | Hold::Pattern | Hold::OpenPr | Hold::Young => return None,
        };

        Some(format!("  review {} {} {word}", branch.name, branch.tip))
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

/// What one remote pass is told: which repos, what to keep, how old a merge must be, and whether to delete.
struct RemoteJob<'job> {
    only: Option<&'job str>,
    /// Only these repos when given.
    repos: Option<&'job [String]>,
    keep: &'job [String],
    grace_ms: u64,
    delete: bool,
    /// The automatic cull: it goes in the automation log.
    record: bool,
}

/// Run the remote pass over the repos the job names; the report text, and each deletion logged (with the tip to restore it from).
fn remote_pass(ctx: &Ctx<'_>, job: &RemoteJob<'_>) -> String {
    let limits = root_limits(&ctx.env.root);
    let run = Processes {
        path: (ctx.var)("PATH"),
        limits,
    };
    let mut all = String::new();
    let mut log = String::new();

    let specs = match read_repos(&ctx.env.root) {
        Ok(specs) => specs,
        Err(fault) => return format!("remote: skipped, {fault}\n"),
    };

    for spec in specs {
        if job.only.is_some_and(|only| only != spec.name)
            || job.repos.is_some_and(|names| !names.contains(&spec.name))
            || !ob_git::bare_path(&ctx.env.root, &spec.name).exists()
        {
            continue;
        }
        let claimed = match claimed_by_others(ctx.env, &spec.name, None) {
            Ok(claimed) => claimed,
            Err(fault) => {
                all.push_str(&describe_skip(&spec.name, &fault.why));

                continue;
            }
        };
        let real = Real {
            root: &ctx.env.root,
            spec: &spec,
            claimed,
            run: &run,
            limits,
        };
        let remote = RealRemote { local: &real };

        match prune_remote(&remote, job.keep, job.grace_ms, ctx.now_ms, !job.delete) {
            Ok(report) => {
                if job.record {
                    record_remote(&journal(ctx), &spec.name, &report, job.delete);
                }
                all.push_str(&describe_remote(&spec.name, &report, job.delete));
                log.extend(report.deleted.iter().filter(|_| job.delete).map(|branch| {
                    format!(
                        "{} {} deleted {} {}\n",
                        ctx.now_ms, spec.name, branch.name, branch.tip
                    )
                }));
            }
            Err(why) => {
                if job.record {
                    let note = Note::idle(("cull", "scan"), &why.why);
                    journal(ctx).note(&note.repo(&spec.name));
                }
                all.push_str(&describe_skip(&spec.name, &why.why));
            }
        }
    }

    if !log.is_empty() {
        append_log(&ctx.env.meta().join("branches-remote-prune.log"), &log);
    }

    all
}

/// `branches prune --remote`: dry run unless `--delete`.
fn remote(ctx: &mut Ctx<'_>, parsed: &Parsed) -> Result<(), Failure> {
    if parsed.flag("auto") || parsed.flag("dry-run") && parsed.flag("delete") {
        return Err(Failure::say(
            "--remote takes --delete or nothing (a dry run), not --auto or --dry-run",
        ));
    }
    let days = match parsed.value("grace-days") {
        Some(text) => text
            .parse::<u64>()
            .map_err(|fault| Failure::say(format!("--grace-days: {fault}")))?,
        None => GRACE_DAYS,
    };
    let job = RemoteJob {
        only: parsed.value("repo"),
        repos: None,
        keep: parsed.all("keep"),
        grace_ms: days.saturating_mul(86_400_000),
        delete: parsed.flag("delete"),
        record: false,
    };
    let all = remote_pass(ctx, &job);

    drop(write!(ctx.out, "{all}"));

    Ok(())
}

/// Add lines to the deletion log (it is a record, so it is never overwritten).
fn append_log(path: &Path, text: &str) {
    use std::io::Write as _;

    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        drop(file.write_all(text.as_bytes()));
    }
}
