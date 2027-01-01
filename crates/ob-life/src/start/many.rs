//! `overbridge start <repo> <id>... --many [--jobs n] [--wait-seconds n] [--stagger-seconds n] [--prompt text]
//! [--agent claude]`.
//!
//! One `overbridge start` child per item (scheduling: [`crate::start_many`]), one outcome table, exit 1 unless
//! all started. Children are this program, so the state lock and git serialise them.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use ob_checkq::ticket::{read_overrides, read_tickets, split_queue};
use ob_git::{bare_path, default_branch};
use ob_spawn::capture;
use ob_units::Millis;
use ob_work::ItemNames;
use serde::Deserialize;
use serde_json::Value;

use crate::{SessionApi as _, SocketApi};

use super::stack::repeated;
use super::{GIT_LIMIT, committed_config, project_management};
use crate::Ctx;
use crate::add::get_repo;
use crate::config::{LifeSection, StartMany};
use crate::failure::Failure;
use crate::layout::own_command;
use crate::new::valid_name;
use crate::opening::log;
use crate::order::pid_alive;
use crate::start_many::{
    Launcher, Machine, Options, Pressure, Roster, StartResult, Status, WorkspaceFault, render,
    run_batch,
};
use crate::state::{read_state_value, workspaces_in};

/// What a caller gave besides the repo and the ids.
pub(super) struct ManyFlags<'flags> {
    pub(super) prompt: Option<&'flags str>,
    pub(super) agent: Option<&'flags str>,
    pub(super) jobs: Option<&'flags str>,
    pub(super) wait_seconds: Option<&'flags str>,
    pub(super) stagger_seconds: Option<&'flags str>,
}

/// `Number(text)` of JavaScript for the numbers a flag takes: blank is 0 and anything that is not a number is NaN.
fn number(text: &str) -> f64 {
    let trimmed = text.trim();

    if trimmed.is_empty() {
        0.0
    } else {
        trimmed.parse().unwrap_or(f64::NAN)
    }
}

/// Seconds as milliseconds, saturating.
fn millis_of(seconds: f64) -> u64 {
    Duration::try_from_secs_f64(seconds).map_or(u64::MAX, |span| {
        u64::try_from(span.as_millis()).unwrap_or(u64::MAX)
    })
}

fn section_millis(span: ob_units::Duration) -> u64 {
    u64::from(Millis::from(span))
}

/// The flags' own limits, each `None` when not given.
struct Given {
    jobs: Option<usize>,
    wait_ms: Option<u64>,
    stagger_ms: Option<u64>,
}

fn given(flags: &ManyFlags<'_>) -> Result<Given, Failure> {
    let jobs = flags
        .jobs
        .map(|text| {
            let count = number(text);

            if (count - count.round()).abs() < f64::EPSILON && count >= 1.0 {
                Ok(format!("{count:.0}").parse::<usize>().unwrap_or(usize::MAX))
            } else {
                Err(Failure::say("--jobs must be a whole number of at least 1"))
            }
        })
        .transpose()?;
    let seconds = |text: Option<&str>, flag: &str| {
        text.map(|word| {
            let count = number(word);

            if count.is_finite() && count >= 0.0 {
                Ok(millis_of(count))
            } else {
                Err(Failure::say(format!(
                    "{flag} must be a number of at least 0"
                )))
            }
        })
        .transpose()
    };

    Ok(Given {
        jobs,
        wait_ms: seconds(flags.wait_seconds, "--wait-seconds")?,
        stagger_ms: seconds(flags.stagger_seconds, "--stagger-seconds")?,
    })
}

/// Parallel starts when `--jobs` is not given: half the CPUs, at least 1 and at most `max_jobs`.
fn default_jobs(max_jobs: u32) -> usize {
    let cpus = thread::available_parallelism().map_or(2, usize::from);
    let cap = usize::try_from(max_jobs).unwrap_or(usize::MAX);

    (cpus / 2).clamp(1, cap.max(1))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Measured {
    level: u32,
    hot: u32,
    asleep: Vec<Value>,
}

fn pressure_of(view: Option<&str>) -> Pressure {
    let measured: Option<Measured> = view
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|view| serde_json::from_value(view.get("pressure")?.clone()).ok())
        .flatten();

    // no answer counts as a loaded machine, so starts run one at a time
    measured.map_or(
        Pressure {
            level: 1,
            hot: 0,
            asleep: 0,
        },
        |found| Pressure {
            level: found.level,
            hot: found.hot,
            asleep: found.asleep.len(),
        },
    )
}

pub(crate) fn read_pressure(obd: Option<&SocketApi>) -> Pressure {
    let reply = obd
        .and_then(|api| api.call("GET", "/view/machine", None))
        .filter(|reply| reply.status == 200);

    pressure_of(reply.as_ref().map(|reply| reply.body.as_str()))
}

/// Checks waiting (not running) in the check queue whose owner is alive.
fn queue_waiting(meta: &Path) -> usize {
    let dir = meta.join("check-queue");
    let (live, _dead) = split_queue(read_tickets(&dir, &read_overrides(&dir)), |pid| {
        u64::try_from(pid).is_ok_and(pid_alive)
    });

    live.iter().filter(|ticket| !ticket.is_running()).count()
}

/// What running a child needs, owned so a thread can have it.
struct Program {
    argv: Vec<String>,
    cwd: PathBuf,
    path: Option<String>,
    limit: Duration,
}

impl Program {
    fn command(&self) -> Option<Command> {
        let (program, args) = self.argv.split_first()?;
        let mut command = Command::new(program);

        command.args(args).current_dir(&self.cwd);

        if let Some(path) = &self.path {
            command.env("PATH", path);
        }

        Some(command)
    }

    fn run(&self) -> StartResult {
        let failed = |why: String| StartResult {
            success: false,
            stdout: String::new(),
            stderr: why,
        };
        let Some(mut command) = self.command() else {
            return failed("no command to run".to_owned());
        };

        match capture(&mut command, self.limit) {
            Ok(done) => StartResult {
                success: done.success,
                stdout: done.stdout,
                stderr: done.stderr,
            },
            Err(fault) if fault.kind() == std::io::ErrorKind::TimedOut => failed(format!(
                "start did not finish in {}",
                ob_units::Duration::from(Millis::from(
                    u64::try_from(self.limit.as_millis()).unwrap_or(u64::MAX)
                ))
            )),
            Err(fault) => failed(fault.to_string()),
        }
    }
}

/// The real deps: each start is its own child process.
struct Children<'run, 'ctx> {
    ctx: &'run mut Ctx<'ctx>,
    repo: &'run str,
    /// The workspaces there were before the batch.
    before: BTreeSet<String>,
    own: Vec<String>,
    extra: Vec<String>,
    limits: StartMany,
    began: Instant,
    base_ms: u64,
    sender: Sender<(usize, StartResult)>,
    receiver: Receiver<(usize, StartResult)>,
}

impl Children<'_, '_> {
    fn program(&self, words: &[&str], limit: ob_units::Duration) -> Program {
        let mut argv = self.own.clone();

        argv.extend(words.iter().map(|word| (*word).to_owned()));

        Program {
            argv,
            cwd: self.ctx.env.cwd.clone(),
            path: (self.ctx.var)("PATH"),
            limit: Duration::from_millis(section_millis(limit)),
        }
    }
}

impl Launcher for Children<'_, '_> {
    fn launch(&mut self, at: usize, id: &str) {
        let mut words = vec!["start", self.repo, id];

        words.extend(self.extra.iter().map(String::as_str));
        let program = self.program(&words, self.limits.child_timeout);
        let sender = self.sender.clone();

        thread::spawn(move || drop(sender.send((at, program.run()))));
    }

    fn wait(&mut self, limit_ms: u64) -> Vec<(usize, StartResult)> {
        let mut done = Vec::new();

        if limit_ms > 0 {
            done.extend(
                self.receiver
                    .recv_timeout(Duration::from_millis(limit_ms))
                    .ok(),
            );
        }
        done.extend(self.receiver.try_iter());

        done
    }
}

impl Machine for Children<'_, '_> {
    fn pressure(&self) -> Pressure {
        read_pressure(self.ctx.obd)
    }

    fn now_ms(&self) -> u64 {
        let spent = u64::try_from(self.began.elapsed().as_millis()).unwrap_or(u64::MAX);

        self.base_ms.saturating_add(spent)
    }

    fn queue_waiting(&self) -> usize {
        queue_waiting(&self.ctx.env.meta())
    }
}

impl Roster for Children<'_, '_> {
    fn name_of(&mut self, id: &str) -> Option<String> {
        // a child may have had to take a suffixed name: the one it made carries the item's topic
        let topic = super::item_topic(self.repo, id);
        let state = read_state_value(self.ctx).ok().flatten();

        if let Some(made) = state
            .as_ref()
            .and_then(|state| made_for(state, &self.before, &topic))
        {
            return Some(made);
        }

        let spec = get_repo(self.ctx, self.repo).ok()?;
        let default = default_branch(&self.ctx.env.root, &spec, GIT_LIMIT).ok()?;
        let config = committed_config(self.ctx, &spec, &default).ok()?;
        let block = project_management(&config, (self.repo, &default)).ok()?;
        let bare = bare_path(&self.ctx.env.root, self.repo);
        let path = (self.ctx.var)("PATH");
        let names = ItemNames::new(block, &bare, path.as_deref(), self.ctx.items).ok()?;
        let next_major = crate::next_major(self.ctx);

        // a titled name can be anyone's, and a child's own workspace always records the topic
        if names.titled_workspaces(next_major).ok()? {
            return None;
        }

        let name = names.workspace_name(id, self.repo, None, next_major).ok()?;
        let others = state.is_some_and(|state| held_by_another(&state, &name, &topic));

        (!others && valid_name(&name)).then_some(name)
    }

    fn workspaces(&self) -> Result<BTreeSet<String>, WorkspaceFault> {
        workspace_names(self.ctx)
            .map_err(|_unreadable| WorkspaceFault("state.json is unreadable".to_owned()))
    }

    /// Not forced: a half-made workspace has nothing to lose, and one with work in it is left and reported.
    fn remove(&mut self, name: &str) -> Result<(), WorkspaceFault> {
        let program = self.program(&["rm", name], self.limits.remove_timeout);
        let done = program.run();

        for line in done.stdout.lines().chain(done.stderr.lines()) {
            log(self.ctx, line);
        }

        if done.success {
            Ok(())
        } else {
            Err(WorkspaceFault(crate::start_many::failure_detail(&done)))
        }
    }
}

/// The workspace made for `topic` since the batch began.
fn made_for(state: &Value, before: &BTreeSet<String>, topic: &str) -> Option<String> {
    workspaces_in(state)?
        .records()
        .find(|(ws, record)| !before.contains(*ws) && record.text("topic") == Some(topic))
        .map(|(ws, _record)| ws.to_owned())
}

/// Whether the workspace `name` was made for a topic other than `topic`.
fn held_by_another(state: &Value, name: &str, topic: &str) -> bool {
    workspaces_in(state)
        .into_iter()
        .flat_map(ob_proto::state_view::Workspaces::records)
        .any(|(ws, record)| ws == name && record.text("topic").is_some_and(|held| held != topic))
}

/// The names of the workspaces in `state.json`.
fn workspace_names(ctx: &Ctx<'_>) -> Result<BTreeSet<String>, Failure> {
    Ok(read_state_value(ctx)?
        .as_ref()
        .and_then(workspaces_in)
        .map_or_else(BTreeSet::new, |held| {
            held.fields().keys().cloned().collect()
        }))
}

/// `overbridge start <repo> --many <id>...`.
pub(super) fn start_many(
    ctx: &mut Ctx<'_>,
    repo: &str,
    ids: &[String],
    flags: &ManyFlags<'_>,
) -> Result<(), Failure> {
    let asked = given(flags)?;
    let section = LifeSection::from_root(&ctx.env.root)
        .map_err(|fault| Failure::say(fault.to_string()))?
        .start_many;

    // a child inherits this workspace, and `start` re-binds a workspace on a task branch instead of opening a new one
    if ctx.env.name.is_some() {
        return Err(Failure::say(
            "start --many opens new workspaces, so run it from the orchestrator, not inside a workspace",
        ));
    }

    if ids.is_empty() {
        return Err(Failure::say("--many needs at least one item id"));
    }

    if let Some(twice) = repeated(ids) {
        return Err(Failure::say(format!("{twice} is listed twice in --many")));
    }
    let before = workspace_names(ctx)?;
    let mut extra = Vec::new();

    if let Some(text) = flags.prompt {
        extra.extend(["--prompt".to_owned(), text.to_owned()]);
    }

    if let Some(agent) = flags.agent {
        extra.extend(["--agent".to_owned(), agent.to_owned()]);
    }

    let options = Options {
        max: asked.jobs.unwrap_or_else(|| default_jobs(section.max_jobs)),
        wait_ms: asked
            .wait_ms
            .unwrap_or_else(|| section_millis(section.wait)),
        poll_ms: section_millis(section.poll),
        stagger_ms: asked
            .stagger_ms
            .unwrap_or_else(|| section_millis(section.stagger)),
        max_queue_waiting: usize::try_from(section.max_queue_waiting).unwrap_or(usize::MAX),
    };
    let (sender, receiver) = channel();
    let base_ms = ctx.now_ms;
    let own = own_command(ctx);
    let rows = {
        let mut children = Children {
            ctx: &mut *ctx,
            repo,
            before: before.clone(),
            own,
            extra,
            limits: section,
            began: Instant::now(),
            base_ms,
            sender,
            receiver,
        };

        run_batch(ids, &before, &mut children, options)
    };

    drop(writeln!(ctx.out, "{}", render(&rows)));

    if rows.iter().all(|row| row.status == Status::Started) {
        Ok(())
    } else {
        Err(Failure::Reported)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::made_in_the_batch("item:app:5", Some("fix-login-2"))]
    #[case::no_workspace_for_it("item:app:6", None)]
    fn a_failed_child_owns_only_the_workspace_recording_its_topic(
        #[case] topic: &str,
        #[case] want: Option<&str>,
    ) {
        let state = serde_json::json!({"workspaces": {
            "fix-login": {"topic": "item:app:5", "repos": {}},
            "fix-login-2": {"topic": "item:app:5", "repos": {}},
            "by-hand": {"repos": {}},
        }});
        let before = BTreeSet::from(["fix-login".to_owned()]);

        assert_eq!(made_for(&state, &before, topic).as_deref(), want);
    }

    #[rstest]
    #[case::whole("3", Some(3))]
    #[case::exponent("1e1", Some(10))]
    #[case::spaces(" 2 ", Some(2))]
    #[case::zero("0", None)]
    #[case::negative("-1", None)]
    #[case::fraction("1.5", None)]
    #[case::word("many", None)]
    #[case::blank("", None)]
    #[case::infinite("inf", None)]
    fn jobs_are_whole_numbers_from_one(#[case] text: &str, #[case] want: Option<usize>) {
        let flags = ManyFlags {
            prompt: None,
            agent: None,
            jobs: Some(text),
            wait_seconds: None,
            stagger_seconds: None,
        };

        assert_eq!(given(&flags).ok().and_then(|asked| asked.jobs), want);
    }

    #[rstest]
    #[case::whole("120", Some(120_000))]
    #[case::fraction("0.5", Some(500))]
    #[case::zero("0", Some(0))]
    #[case::blank("", Some(0))]
    #[case::negative("-1", None)]
    #[case::word("soon", None)]
    #[case::infinite("inf", None)]
    fn seconds_are_finite_and_not_negative(#[case] text: &str, #[case] want: Option<u64>) {
        let flags = ManyFlags {
            prompt: None,
            agent: None,
            jobs: None,
            wait_seconds: Some(text),
            stagger_seconds: Some(text),
        };
        let asked = given(&flags).ok();

        assert_eq!(asked.as_ref().and_then(|found| found.wait_ms), want);
        assert_eq!(asked.and_then(|found| found.stagger_ms), want);
    }

    #[rstest]
    #[case::no_server(None, Pressure { level: 1, hot: 0, asleep: 0 })]
    #[case::malformed(Some("{"), Pressure { level: 1, hot: 0, asleep: 0 })]
    #[case::not_measured(Some(r#"{"pressure":null}"#), Pressure { level: 1, hot: 0, asleep: 0 })]
    #[case::calm(Some(r#"{"pressure":{"level":0}}"#), Pressure::default())]
    #[case::stopped(
        Some(r#"{"pressure":{"level":2,"hot":3,"asleep":[{"ws":"w1","pids":[5],"label":"x","since":1}],"at":1}}"#),
        Pressure { level: 2, hot: 3, asleep: 1 }
    )]
    fn pressure_is_calm_only_when_the_server_says_so(
        #[case] view: Option<&str>,
        #[case] want: Pressure,
    ) {
        assert_eq!(pressure_of(view), want);
    }
}
