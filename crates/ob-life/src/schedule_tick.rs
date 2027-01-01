//! `overbridge schedule tick`: start what the root `schedules:` section says is due.
//!
//! obd runs it on a timer. A due time is marked before its start, so a killed tick never runs it twice.

use std::collections::BTreeMap;
use std::fs::File;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io::ErrorKind;
use std::process::Command;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use ob_automation::{Note, Outcome};
use ob_fs::{read_json, write_json};
use ob_schedules::{Cron, Due, Mark, Schedule, SchedulesSection};
use serde_json::Value;

use crate::add::read_repos;
use crate::config::LifeSection;
use crate::failure::Failure;
use crate::layout::own_command;
use crate::state::{read_state_value, record_in};
use crate::watch_deliver::can_open;
use crate::{Ctx, journal};

/// Under obd's 30 minute limit on a tick: its kill cannot reach the process group of a `start`.
const BUDGET: Duration = Duration::from_mins(29);
const USAGE: &str = "usage: overbridge schedule tick";
const MARKS: &str = "schedules.json";
const LOCK: &str = "schedules.lock";
const START: (&str, &str) = ("schedule", "start");

type Marks = BTreeMap<String, Mark>;

pub(crate) fn run(ctx: &Ctx<'_>, args: &[&str]) -> Result<i32, Failure> {
    if args != ["tick"] {
        return Err(Failure::say(USAGE));
    }
    let meta = ctx.env.meta();
    std::fs::create_dir_all(&meta).map_err(|fault| Failure::say(fault.to_string()))?;
    // the system drops this lock with the process, so a killed tick never blocks the next one
    let once = File::options()
        .create(true)
        .append(true)
        .open(meta.join(LOCK))
        .map_err(|fault| Failure::say(fault.to_string()))?;
    if once.try_lock().is_err() {
        return Ok(0);
    }
    let read = ob_config::read_root_text(&ctx.env.root.join("config.yml"));
    let parse = |text: &str| ob_cli::parse_yaml(text, "config.yml").ok();
    let Some(section) = SchedulesSection::of_root(read, parse) else {
        note(
            ctx,
            Note::idle(START, "the schedules of config.yml cannot be read"),
        );

        return Ok(0);
    };
    tick(ctx, &section)?;

    Ok(0)
}

fn note(ctx: &Ctx<'_>, what: Note<'_>) {
    journal(ctx).note(&what);
}

fn load(ctx: &Ctx<'_>) -> Result<Marks, Failure> {
    read_json(&ctx.env.meta().join(MARKS))
        .map(Option::unwrap_or_default)
        .map_err(|fault| Failure::say(fault.to_string()))
}

fn save(ctx: &Ctx<'_>, marks: &Marks) -> Result<(), Failure> {
    let file = ctx.env.meta().join(MARKS);

    if !marks.is_empty() {
        return write_json(&file, marks).map_err(|fault| Failure::say(fault.to_string()));
    }
    // obd ticks while this file exists
    match std::fs::remove_file(file) {
        Err(fault) if fault.kind() != ErrorKind::NotFound => Err(Failure::say(fault.to_string())),
        _ => Ok(()),
    }
}

fn is_open(ctx: &Ctx<'_>, ws: &str) -> Result<bool, Failure> {
    Ok(read_state_value(ctx)?.is_some_and(|state| holds_run(&state, ws)))
}

/// Whether workspace `ws` exists, or one was made for the task `ws` under a suffixed name.
fn holds_run(state: &Value, ws: &str) -> bool {
    let task = format!(":{ws}");
    let made_for = |record: &Value| {
        record["topic"]
            .as_str()
            .is_some_and(|topic| topic.starts_with("task:") && topic.ends_with(&task))
    };

    record_in(state, ws).is_some()
        || state["workspaces"]
            .as_object()
            .is_some_and(|all| all.values().any(made_for))
}

/// What a mark's due times were worked out for. The task is only kept as a digest.
fn spec_of(job: &Schedule, time_zone: &str) -> String {
    let work = format!("{}\n{}", job.repo, job.task);

    format!(
        "{}|{time_zone}|{}",
        job.cron,
        ob_fs::outcome::digest(work.as_bytes())
    )
}

fn tick(ctx: &Ctx<'_>, section: &SchedulesSection) -> Result<(), Failure> {
    let mut marks = load(ctx)?;
    let before = marks.clone();
    marks.retain(|name, mark| {
        // a removed schedule keeps its mark while its run is open, so adding it back cannot double it
        section.jobs.contains_key(name)
            || mark
                .ws
                .as_deref()
                .is_some_and(|ws| is_open(ctx, ws).unwrap_or(true))
    });
    if marks != before {
        save(ctx, &marks)?;
    }
    let repos = read_repos(&ctx.env.root)?;
    let began = Instant::now();

    for (name, job) in &section.jobs {
        let problems =
            section.job_problems(name, |repo| repos.iter().any(|spec| spec.name == repo));
        for problem in &problems {
            note(ctx, Note::idle(("schedule", "check"), problem).target(name));
        }
        if problems.is_empty() {
            look(ctx, section, (name, job), &mut marks, began)?;
        }
    }

    Ok(())
}

fn look(
    ctx: &Ctx<'_>,
    section: &SchedulesSection,
    (name, job): (&String, &Schedule),
    marks: &mut Marks,
    began: Instant,
) -> Result<(), Failure> {
    let Some(zone) = section.zone() else {
        note(ctx, Note::idle(START, "unknown time zone").target(name));

        return Ok(());
    };
    let now = i64::try_from(ctx.now_ms)
        .ok()
        .and_then(|ms| Timestamp::from_millisecond(ms).ok());
    let (Ok(cron), Some(now)) = (job.cron.parse::<Cron>(), now) else {
        return Ok(());
    };
    let spec = spec_of(job, &section.time_zone);
    let prior = marks.get(name);
    let last = prior.and_then(|mark| mark.ws.clone());

    let at = match Due::of(prior, &spec, &cron, &zone, now) {
        Due::Waiting => return Ok(()),
        Due::New => {
            let mark = Mark {
                spec,
                handled_at_secs: now.as_second(),
                ws: last,
            };
            marks.insert(name.clone(), mark);

            return save(ctx, marks);
        }
        Due::At(at) => at,
    };
    let mut mark = Mark {
        spec,
        handled_at_secs: at.as_second(),
        ws: last,
    };

    if let Some(ws) = mark.ws.clone()
        && is_open(ctx, &ws)?
    {
        let skipped = Note::new(
            ("schedule", "skip"),
            Outcome::Skipped,
            "the last run is still open",
        );
        note(ctx, skipped.ws(&ws).repo(&job.repo).target(name));
        marks.insert(name.clone(), mark);

        return save(ctx, marks);
    }
    let limit = LifeSection::from_root(&ctx.env.root)
        .map_err(|fault| Failure::say(fault.to_string()))?
        .start_many
        .child_timeout;
    let limit = Duration::from_millis(u64::from(ob_units::Millis::from(limit))).min(BUDGET);

    // none of these consumes the due time: a later tick tries again
    if let Some(why) = held(ctx, job, fits(began.elapsed(), limit)) {
        note(
            ctx,
            Note::idle(("schedule", "hold"), why)
                .repo(&job.repo)
                .target(name),
        );

        return Ok(());
    }

    let slug = slug(name, at);
    mark.ws = Some(slug.clone());
    marks.insert(name.clone(), mark.clone());
    save(ctx, marks)?;

    match start(ctx, job, &slug, limit) {
        Ok(ws) => {
            let said = Note::done(START, "the schedule was due");
            note(ctx, said.ws(&ws).repo(&job.repo).target(name));
            mark.ws = Some(ws);
        }
        Err(why) => {
            note(ctx, Note::failed(START, &why).repo(&job.repo).target(name));
            // a start that failed partway can leave its workspace, which still counts as the run
            if !is_open(ctx, &slug)? {
                mark.ws = None;
            }
        }
    }
    marks.insert(name.clone(), mark);

    save(ctx, marks)
}

/// Whether a start that may take `limit` still ends inside the tick's budget.
const fn fits(elapsed: Duration, limit: Duration) -> bool {
    elapsed.as_secs() <= BUDGET.saturating_sub(limit).as_secs()
}

/// Why a due run must wait, if it must.
fn held(ctx: &Ctx<'_>, job: &Schedule, in_time: bool) -> Option<&'static str> {
    let full =
        crate::capacity::load(ctx, &[&job.repo]).is_some_and(|(busy, limit)| busy >= limit.ideal);

    match (full, can_open(ctx), in_time) {
        (true, ..) => Some("held at max-workspaces"),
        (_, false, _) => Some("no server to start its agent on"),
        (.., false) => Some("no time left in this tick"),
        _ => None,
    }
}

/// The task name of the run of `name` due `at`: a new branch and workspace for every due time.
fn slug(name: &str, at: Timestamp) -> String {
    let mut safe: String = name
        .chars()
        .map(|letter| {
            if letter.is_ascii_alphanumeric() || "_-".contains(letter) {
                letter
            } else {
                '-'
            }
        })
        .collect();

    // two names must not share a branch, and so a workspace; a name that looks hashed gets its own hash too
    if safe != name || looks_hashed(name) {
        let mut hasher = DefaultHasher::new();
        name.hash(&mut hasher);
        safe = format!("{safe}-{:08x}", hasher.finish() & 0xffff_ffff);
    }

    format!("sched-{safe}-{}", at.strftime("%Y%m%dt%H%M"))
}

fn looks_hashed(name: &str) -> bool {
    name.rsplit_once('-').is_some_and(|(_, tail)| {
        tail.len() == 8 && tail.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

/// Run `overbridge start --task` as a child of its own; the workspace's name, else why it failed.
fn start(ctx: &Ctx<'_>, job: &Schedule, slug: &str, limit: Duration) -> Result<String, String> {
    let words = own_command(ctx);
    let Some((program, fixed)) = words.split_first() else {
        return Err("no program to start with".to_owned());
    };
    let mut command = Command::new(program);

    command
        .args(fixed)
        .args(["start", &job.repo, "--task", slug])
        // inline, so a task starting with "-" is not read as an option
        .arg(format!("--prompt={}", job.task))
        .current_dir(&ctx.env.root)
        .env_remove("OVERBRIDGE_NAME");
    if let Some(path) = (ctx.var)("PATH") {
        command.env("PATH", path);
    }
    // its git and hook processes must not outlive the tick's lock
    let done = ob_spawn::capture_group(&mut command, limit).map_err(|fault| fault.to_string())?;

    if !done.success {
        // a recovery command quotes the prompt, which the log must not keep
        let said = done.stderr.split(" --prompt").next().unwrap_or_default();
        let why = said.lines().rev().find(|line| !line.trim().is_empty());

        return Err(why.unwrap_or("start failed").trim().to_owned());
    }

    done.stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "start named no workspace".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_clean_to_the_same_text_get_their_own_workspace() {
        let at = Timestamp::UNIX_EPOCH;

        let [spaced, dashed, dotted] =
            ["deps audit", "deps-audit", "deps..audit"].map(|name| slug(name, at));

        assert_eq!(dashed, "sched-deps-audit-19700101t0000");
        assert!(
            spaced != dashed && !dotted.contains(".."),
            "{spaced} {dotted}"
        );
        let literal = spaced
            .trim_start_matches("sched-")
            .trim_end_matches("-19700101t0000");
        assert_ne!(slug(literal, at), spaced);
    }

    #[test]
    fn a_start_is_not_begun_when_it_could_outlast_the_tick() {
        let minutes = |count| Duration::from_mins(count);

        let fit = [(0, 29), (19, 10), (20, 10), (1, 29)]
            .map(|(elapsed, limit)| fits(minutes(elapsed), minutes(limit)));

        assert_eq!(fit, [true, true, false, false]);
    }

    #[test]
    fn a_suffixed_workspace_still_counts_as_the_run() {
        let state = serde_json::json!({"workspaces": {
            "sched-a-2": {"topic": "task:app:sched-a"},
            "other": {"topic": "item:app:sched-b"},
        }});

        let held = ["sched-a", "sched-a-2", "sched-b"].map(|ws| holds_run(&state, ws));

        assert_eq!(held, [true, true, false]);
    }

    #[test]
    fn an_edited_repo_or_task_changes_the_spec_without_keeping_the_text() {
        let job = |repo: &str, task: &str| Schedule {
            cron: "0 3 * * *".to_owned(),
            repo: repo.to_owned(),
            task: task.to_owned(),
        };

        let [base, moved, reworded] = [("app", "audit"), ("web", "audit"), ("app", "sweep")]
            .map(|(repo, task)| spec_of(&job(repo, task), "UTC"));

        assert!(
            base != moved && base != reworded && !base.contains("audit"),
            "{base}"
        );
    }
}
