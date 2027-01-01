//! `overbridge schedule tick`: start what the root `schedules:` section says is due.
//!
//! obd runs it on a timer. A due time is marked before its start, so a killed tick never runs it twice.

use std::collections::BTreeMap;
use std::fs::File;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io::ErrorKind;
use std::process::Command;
use std::time::Duration;

use jiff::Timestamp;
use ob_automation::{Note, Outcome};
use ob_fs::{read_json, write_json};
use ob_schedules::{Cron, Due, Mark, Schedule, SchedulesSection};

use crate::add::read_repos;
use crate::config::LifeSection;
use crate::failure::Failure;
use crate::layout::own_command;
use crate::state::{read_state_value, record_in};
use crate::watch_deliver::can_open;
use crate::{Ctx, journal};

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
    Ok(read_state_value(ctx)?.is_some_and(|state| record_in(&state, ws).is_some()))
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

    for (name, job) in &section.jobs {
        let problems =
            section.job_problems(name, |repo| repos.iter().any(|spec| spec.name == repo));
        for problem in &problems {
            note(ctx, Note::idle(("schedule", "check"), problem).target(name));
        }
        if problems.is_empty() {
            look(ctx, section, (name, job), &mut marks)?;
        }
    }

    Ok(())
}

fn look(
    ctx: &Ctx<'_>,
    section: &SchedulesSection,
    (name, job): (&String, &Schedule),
    marks: &mut Marks,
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
    let spec = format!("{}|{}", job.cron, section.time_zone);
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
    // neither consumes the due time: the next tick tries again
    let full =
        crate::capacity::load(ctx, &[&job.repo]).is_some_and(|(busy, limit)| busy >= limit.ideal);
    let held = if full {
        Some("held at max-workspaces")
    } else if can_open(ctx) {
        None
    } else {
        Some("no server to start its agent on")
    };
    if let Some(why) = held {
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

    match start(ctx, job, &slug) {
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

    // two names must not share a branch, and so a workspace
    if safe != name {
        let mut hasher = DefaultHasher::new();
        name.hash(&mut hasher);
        safe = format!("{safe}-{:08x}", hasher.finish() & 0xffff_ffff);
    }

    format!("sched-{safe}-{}", at.strftime("%Y%m%dt%H%M"))
}

/// Run `overbridge start --task` as a child of its own; the workspace's name, else why it failed.
fn start(ctx: &Ctx<'_>, job: &Schedule, slug: &str) -> Result<String, String> {
    let words = own_command(ctx);
    let Some((program, fixed)) = words.split_first() else {
        return Err("no program to start with".to_owned());
    };
    let limits = LifeSection::from_root(&ctx.env.root)
        .map_err(|fault| fault.to_string())?
        .start_many;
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
    let limit = Duration::from_millis(u64::from(ob_units::Millis::from(limits.child_timeout)));
    let done = ob_spawn::capture(&mut command, limit).map_err(|fault| fault.to_string())?;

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
    }
}
