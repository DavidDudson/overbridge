//! The shell around `skill_eval`: builds the two plugin copies, runs the arms through `claude plugin eval` and
//! the judge through `claude -p`.

use std::fs::{self, DirBuilder, File};
use std::io::{self, Write};
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use serde::Deserialize;

use super::{
    Answer, Options, Outcome, Pick, Report, Spend, USAGE, answer, judge_prompt, outcome, pick,
    planted,
};

/// An arm runs every brief in turn, so its limit is generous; each case also has its own timeout.
const ARM_LIMIT: Duration = Duration::from_hours(1);
const JUDGE_LIMIT: Duration = Duration::from_mins(5);
const GIT_LIMIT: Duration = Duration::from_mins(1);
/// Briefs and the optional rubric, per `<plugin>/<skill>`.
const BRIEFS: &str = "skill-evals";
const RUBRIC: &str = "judge.md";

struct Brief {
    name: String,
    text: String,
}

#[derive(Deserialize)]
struct Aggregate {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    arms: Arms,
}

#[derive(Deserialize)]
struct Arms {
    with: Vec<ArmRun>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArmRun {
    trace_path: Option<PathBuf>,
}

fn failed(what: impl Into<String>) -> io::Error {
    io::Error::other(what.into())
}

/// `program` under coreutils `timeout`, which kills it at `limit`.
fn limited(program: &str, limit: Duration) -> Command {
    let mut command = Command::new("timeout");

    command
        // Without it the child leaves the terminal's process group and outlives Ctrl-C.
        .arg("--foreground")
        .arg("--kill-after=10")
        .arg(limit.as_secs().to_string())
        .arg(program);

    command
}

/// Runs `command` with stdout in `out`.
fn ran(command: &mut Command, out: &Path) -> io::Result<bool> {
    command
        .stdin(Stdio::null())
        .stdout(File::create(out)?)
        .status()
        .map(|status| status.success())
}

fn git(root: &Path, work: &Path, args: &[&str]) -> io::Result<String> {
    let out = work.join("git.out");
    let ok = ran(
        limited("git", GIT_LIMIT).arg("-C").arg(root).args(args),
        &out,
    )?;

    if ok {
        Ok(fs::read_to_string(out)?.trim().to_owned())
    } else {
        Err(failed(format!("git {} failed", args.join(" "))))
    }
}

fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;

    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());

        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }

    Ok(())
}

/// Sorted `(relative path, bytes)` of every file under `dir`.
fn snapshot(dir: &Path) -> io::Result<Vec<(PathBuf, Vec<u8>)>> {
    fn walk(dir: &Path, root: &Path, files: &mut Vec<(PathBuf, Vec<u8>)>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();

            if path.is_dir() {
                walk(&path, root, files)?;
            } else {
                let name = path.strip_prefix(root).unwrap_or(&path).to_path_buf();

                files.push((name, fs::read(&path)?));
            }
        }

        Ok(())
    }

    let mut files = Vec::new();

    walk(dir, dir, &mut files)?;
    files.sort();

    Ok(files)
}

fn briefs(dir: &Path) -> io::Result<Vec<Brief>> {
    let mut paths = fs::read_dir(dir)
        .map_err(|error| failed(format!("no briefs in {}: {error}", dir.display())))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;

    paths.sort();

    let found = paths
        .iter()
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "md")
                && path.file_name().is_some_and(|name| name != RUBRIC)
        })
        .map(|path| {
            Ok(Brief {
                name: path
                    .file_stem()
                    .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned()),
                text: fs::read_to_string(path)?,
            })
        })
        .collect::<io::Result<Vec<_>>>()?;

    if found.is_empty() {
        Err(failed(format!("no briefs in {}", dir.display())))
    } else {
        Ok(found)
    }
}

/// Replaces the plugin's own eval cases with one per brief that invokes the skill.
fn write_cases(plugin: &Path, invoke: &str, briefs: &[Brief]) -> io::Result<()> {
    let evals = plugin.join("evals");

    if evals.exists() {
        fs::remove_dir_all(&evals)?;
    }

    for brief in briefs {
        let case = evals.join(&brief.name);

        fs::create_dir_all(case.join("graders"))?;
        fs::write(
            case.join("prompt.md"),
            format!("---\nmax_turns: 10\n---\n/{invoke} {}", brief.text),
        )?;
        fs::write(case.join("graders/any.md"), "---\ntype: regex\n---\n.\n")?;
    }

    Ok(())
}

/// Every brief's answers from one arm, `runs` each, in brief order.
fn arm(
    options: &Options,
    plugin: &Path,
    work: &Path,
    briefs: &[Brief],
) -> io::Result<Vec<Vec<Option<Answer>>>> {
    let json = work.join("aggregate.json");
    let temp = work.join("tmp");

    fs::create_dir_all(&temp)?;

    // A non-zero exit is normal for a failed case, so the aggregate is what decides.
    ran(
        limited("claude", ARM_LIMIT)
            .args(["plugin", "eval"])
            .arg(plugin)
            .args(["--ablation", "none", "--no-publish", "--trust-plugin"])
            .args(["--keep-temp", "--threshold", "0"])
            .args(["--runs", &options.runs.to_string()])
            .args(["--model", &options.model])
            .args(["--max-cost-usd", &options.max_cost_usd])
            .arg("--json")
            .arg(&json)
            .arg("--output-dir")
            .arg(work.join("results"))
            .env("TMPDIR", &temp),
        &work.join("eval.log"),
    )?;

    let aggregate: Aggregate =
        serde_json::from_str(&fs::read_to_string(&json).map_err(|error| {
            failed(format!(
                "claude plugin eval wrote no result ({error}), see {}",
                work.join("eval.log").display()
            ))
        })?)?;

    Ok(briefs
        .iter()
        .map(|brief| {
            let runs = aggregate.cases.iter().find(|case| case.name == brief.name);

            (0..options.runs)
                .map(|index| {
                    let run = runs?.arms.with.get(usize::try_from(index).ok()?)?;

                    answer(&fs::read_to_string(run.trace_path.as_ref()?).ok()?)
                })
                .collect()
        })
        .collect())
}

/// Asks the judge in an empty directory with no tools, settings or memory.
struct Judge<'a> {
    model: &'a str,
    dir: PathBuf,
    rubric: Option<String>,
    spend: Spend,
}

impl Judge<'_> {
    fn ask(&mut self, brief: &str, first: &str, second: &str) -> io::Result<Option<Pick>> {
        let out = self.dir.join("verdict.json");
        let prompt = judge_prompt(brief, self.rubric.as_deref(), first, second);

        ran(
            limited("claude", JUDGE_LIMIT)
                .args(["-p", &prompt, "--model", self.model])
                .args(["--output-format", "json", "--tools", ""])
                .args(["--setting-sources", "", "--strict-mcp-config"])
                .args(["--no-session-persistence", "--system-prompt"])
                .arg("You are an impartial judge of written work.")
                .current_dir(&self.dir),
            &out,
        )?;

        let reply = answer(&fs::read_to_string(out)?);

        self.spend = self.spend.plus(
            reply
                .as_ref()
                .map_or_else(Spend::default, |reply| reply.spend),
        );

        Ok(reply.and_then(|reply| pick(&reply.text?)))
    }

    /// Both orders of one pair, as (first response first, second response first).
    fn both(&mut self, brief: &str, one: &str, two: &str) -> io::Result<Option<(Pick, Pick)>> {
        Ok(self.ask(brief, one, two)?.zip(self.ask(brief, two, one)?))
    }
}

fn total(arm: &[Vec<Option<Answer>>]) -> Spend {
    arm.iter()
        .flatten()
        .flatten()
        .fold(Spend::default(), |sum, answer| sum.plus(answer.spend))
}

/// The plugin copy for each arm, with one case per brief. Both are the working tree; only the skill under test
/// goes back to the base.
fn plugins(
    root: &Path,
    work: &Path,
    options: &Options,
    briefs: &[Brief],
) -> io::Result<[PathBuf; 2]> {
    let skill = Path::new(&options.plugin)
        .join("skills")
        .join(&options.skill);
    let base = match &options.base {
        Some(base) => base.clone(),
        None => git(root, work, &["merge-base", "origin/main", "HEAD"])?,
    };
    let manifest = root
        .join(&options.plugin)
        .join(".claude-plugin/plugin.json");
    let manifest: serde_json::Value = serde_json::from_str(&fs::read_to_string(manifest)?)?;
    let name = manifest
        .get("name")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| failed("plugin.json has no name"))?;
    let invoke = format!("{name}:{}", options.skill);
    let copies = ["base", "change"].map(|arm| work.join(arm).join("plugin"));

    for copy in &copies {
        copy_dir(&root.join(&options.plugin), copy)?;
    }

    let archive = work.join("base.tar");
    let extracted = work.join("extracted");

    git(
        root,
        work,
        &[
            "archive",
            "--output",
            &archive.to_string_lossy(),
            &base,
            "--",
            &skill.to_string_lossy(),
        ],
    )?;
    fs::create_dir_all(&extracted)?;

    if !ran(
        limited("tar", GIT_LIMIT)
            .arg("-xf")
            .arg(&archive)
            .arg("-C")
            .arg(&extracted),
        &work.join("tar.out"),
    )? {
        return Err(failed("tar could not unpack the base skill"));
    }

    let [base_plugin, _] = &copies;
    let base_skill = base_plugin.join("skills").join(&options.skill);

    fs::remove_dir_all(&base_skill)?;
    copy_dir(&extracted.join(&skill), &base_skill)?;

    if snapshot(&base_skill)? == snapshot(&root.join(&skill))? {
        return Err(failed(format!(
            "{} is the same as at {base}: nothing to compare",
            skill.display()
        )));
    }

    for copy in &copies {
        write_cases(copy, &invoke, briefs)?;
    }

    Ok(copies)
}

/// Every brief's base and change answers, judged. `None` marks a pair with a failed run or verdict.
fn pairs(
    judge: &mut Judge<'_>,
    briefs: &[Brief],
    base: &[Vec<Option<Answer>>],
    change: &[Vec<Option<Answer>>],
) -> io::Result<Vec<(String, Option<Outcome>)>> {
    briefs
        .iter()
        .zip(base)
        .zip(change)
        .flat_map(|((brief, base), change)| {
            (1..)
                .zip(base.iter().zip(change))
                .map(move |(run, answers)| (brief, run, answers))
        })
        .map(|(brief, run, (base, change))| {
            let text = |run: &Option<Answer>| run.as_ref().and_then(|answer| answer.text.clone());
            let verdicts = match (text(base), text(change)) {
                (Some(base), Some(change)) => judge.both(&brief.text, &base, &change)?,
                _ => None,
            };

            Ok((
                format!("{}#{run}", brief.name),
                verdicts.map(|(base_first, change_first)| outcome(base_first, change_first)),
            ))
        })
        .collect()
}

/// (identical passed, planted passed), on the first base answer.
fn controls(
    judge: &mut Judge<'_>,
    briefs: &[Brief],
    base: &[Vec<Option<Answer>>],
) -> io::Result<(bool, bool)> {
    let sample = briefs.iter().zip(base).find_map(|(brief, runs)| {
        let text = runs
            .iter()
            .flatten()
            .find_map(|answer| answer.text.as_deref())?;

        Some((brief, text))
    });
    let Some((brief, sample)) = sample else {
        return Ok((false, false));
    };
    let same = judge.both(&brief.text, sample, sample)?;
    let worse = judge.both(&brief.text, sample, &planted(sample))?;

    Ok((
        // No side may win in both orders.
        same.is_some_and(|(first, second)| outcome(first, second) == Outcome::Tie),
        // The intact response must win in both orders, which is a loss for the second.
        worse.is_some_and(|(first, second)| outcome(first, second) == Outcome::Loss),
    ))
}

fn compare(root: &Path, work: &Path, options: &Options) -> io::Result<Report> {
    let target = root.join(BRIEFS).join(&options.plugin).join(&options.skill);
    let briefs = briefs(&target)?;
    let [base_plugin, change_plugin] = plugins(root, work, options, &briefs)?;
    let base = arm(options, &base_plugin, &work.join("base"), &briefs)?;
    let change = arm(options, &change_plugin, &work.join("change"), &briefs)?;
    let dir = work.join("judge");

    fs::create_dir_all(&dir)?;

    let mut judge = Judge {
        model: &options.judge_model,
        dir,
        rubric: fs::read_to_string(target.join(RUBRIC)).ok(),
        spend: Spend::default(),
    };
    let pairs = pairs(&mut judge, &briefs, &base, &change)?;
    let (identical_passed, planted_passed) = controls(&mut judge, &briefs, &base)?;

    Ok(Report {
        pairs,
        identical_passed,
        planted_passed,
        base: total(&base),
        change: total(&change),
        judge: judge.spend,
    })
}

/// A new private directory, never one left by an earlier run or made by someone else.
fn scratch() -> io::Result<PathBuf> {
    let base = std::env::temp_dir();

    for attempt in 0..100 {
        let work = base.join(format!("skill-eval-{}-{attempt}", std::process::id()));

        match DirBuilder::new().mode(0o700).create(&work) {
            Ok(()) => return Ok(work),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }

    Err(failed("no free scratch directory"))
}

/// `claude plugin eval --keep-temp` seals parts of its scratch read-only, so open them before removing.
fn remove(work: &Path) -> io::Result<()> {
    ran(
        limited("chmod", GIT_LIMIT).args(["-R", "u+rwX"]).arg(work),
        &work.join("chmod.out"),
    )?;
    fs::remove_dir_all(work)
}

pub(crate) fn command(
    rest: &[String],
    root: &Path,
    out: &mut impl Write,
    err: &mut impl Write,
) -> io::Result<ExitCode> {
    let Some(options) = Options::parse(rest) else {
        writeln!(err, "{USAGE}")?;

        return Ok(ExitCode::from(2));
    };
    let work = scratch()?;

    match compare(root, &work, &options) {
        Ok(report) => {
            write!(out, "{report}")?;

            if !report.trusted() {
                writeln!(err, "skill-eval: scratch kept in {}", work.display())?;

                return Ok(ExitCode::FAILURE);
            }

            if let Err(error) = remove(&work) {
                writeln!(
                    err,
                    "skill-eval: could not remove {} ({error})",
                    work.display()
                )?;
            }

            Ok(ExitCode::SUCCESS)
        }
        Err(error) => {
            writeln!(
                err,
                "skill-eval: {error} (scratch kept in {})",
                work.display()
            )?;

            Ok(ExitCode::from(2))
        }
    }
}
