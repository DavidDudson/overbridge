//! One queued run: the ticket, the wait for the turn, the command under it and its record.

use super::{
    Cell, Ctx, Ended, Exit, Finished, GAVE_UP, HELD_ENV, KILL_GRACE_ENV, Launch, Limits, Open,
    Ordering, Outcome, Path, PathBuf, Plan, RefCell, Run, Stamped, StopClock, SystemHost, Ticket,
    WaitConfig, Watcher, Who, check_env, file_name, has_view, is_review, kill_grace_ms, kill_group,
    loses_heavy_skip, output_is_piped, peak_for, queue, read_estimates, read_peaks, record,
    record_peak, record_run_time, record_sample, record_waits, recorded_for, redact_command,
    refused, shared_jobs, skips_queue, supervise, system_clock_ms, system_load_percent,
    usage_report_path, uses_compiler, wait_for_start,
};
use crate::args::js_relative;
use crate::problems;
use crate::progress_facts::{check_key, record_outcome};
use crate::reason;
use ob_checkq::cgroup::Usage;
use ob_checkq::run::Compiles;
use ob_checkq::sccache;
use ob_proto::history::{CheckCounts, NxStats};
use ob_shellview::check_kind;
use ob_table::Outcome as Verdict;
use ob_turn::snapshot::{Options, worktree_tree};
use std::cell::OnceCell;

use crate::changed::Profile;
use crate::counts::counts_of;
use crate::targets::targets_of;

fn lane_of(plan: &Plan) -> Option<String> {
    let split = plan
        .target
        .config
        .get("checkSplit")
        .and_then(serde_json::Value::as_bool);

    (split == Some(true) && plan.compiles).then(|| plan.target.dir.display().to_string())
}

/// The ticket of a check, queued now.
fn ticket_for(meta: &Path, plan: &Plan, queued_at_ms: i64, hold: Option<&Stamped>) -> Ticket {
    let peak_bytes = (plan.heavy && plan.gate.heavy_memory_floor_bytes > 0)
        .then(|| {
            peak_for(
                &read_peaks(meta),
                &plan.target.repo,
                &redact_command(&plan.command),
            )
        })
        .flatten();

    Ticket {
        pid: i64::from(std::process::id()),
        ws: plan.target.ws.clone(),
        repo: plan.target.repo.clone(),
        command: plan.command.clone(),
        queued_at_ms,
        priority: plan.class.as_ref().map(|ch| ch.name.clone()),
        rank: plan.class.as_ref().map(|ch| ch.rank),
        armada: Some(ob_fs::armada_priority::read(meta).of_workspace(&plan.target.ws)),
        behind: Some(ob_fs::closeness::of_workspace(meta, &plan.target.ws)),
        icon: plan.class.as_ref().map(|ch| ch.icon.clone()),
        heavy: plan.heavy.then_some(true),
        peak_bytes,
        run_pid: None,
        running_since_ms: None,
        hold: hold.map(|held| held.hold.clone()),
        lane: lane_of(plan),
        requeued_at_ms: None,
        kind: Some(
            check_kind(&plan.command, &plan.target.check_kinds(), plan.vocabulary)
                .name()
                .to_owned(),
        ),
    }
}

fn append_history(meta: &Path, run: &Run<'_>) {
    // best effort: the exit code never depends on the history
    drop(record::append(&meta.join("history"), run));
    crate::outcome_facts::ran(meta, run);
}

/// Queue, wait for the turn and run the command, recording the run. Returns the exit code, or the signal's when one stopped it.
pub(super) fn queued(ctx: &Ctx<'_>, log: &mut dyn FnMut(&str)) -> Result<Outcome, Exit> {
    let dir = ctx.meta.join("check-queue");
    let grace = kill_grace_ms((ctx.vars)(KILL_GRACE_ENV).as_deref());
    let watcher = Watcher::start(grace);
    let result = queued_with(ctx, &dir, grace, &watcher, log);
    let signo = watcher.signo();
    watcher.finish();

    match result {
        Ok(outcome) if signo == 0 => Ok(outcome),
        Ok(_) | Err(None) => Err(Exit::Code(128_i32.saturating_add(signo))),
        Err(Some(exit)) => Err(exit),
    }
}

/// What one queued run holds from its ticket to its record.
struct Session<'a, 'c> {
    ctx: &'a Ctx<'c>,
    dir: &'a Path,
    grace: u64,
    watcher: &'a Watcher,
    me: Ticket,
    file: PathBuf,
    waits: RefCell<queue::Waited>,
    open: Cell<Option<Open>>,
    /// The worktree's tree when the command started.
    tree: OnceCell<String>,
    /// The load the command started under, in percent of the cores.
    load: OnceCell<u64>,
    /// The folder of the worktree the command runs in, empty at the root.
    rel_dir: String,
}

/// `Err(None)` is a stop by signal: the ticket is already gone and the run recorded as killed.
fn queued_with(
    ctx: &Ctx<'_>,
    dir: &Path,
    grace: u64,
    watcher: &Watcher,
    log: &mut dyn FnMut(&str),
) -> Result<Outcome, Option<Exit>> {
    std::fs::create_dir_all(dir).map_err(|err| Some(refused(log, &err.to_string())))?;
    let queued_at = ctx
        .hold
        .map_or_else(system_clock_ms, |held| held.queued_at_ms);
    let me = ticket_for(ctx.meta, ctx.plan, queued_at, ctx.hold);
    let file = dir.join(file_name(&me));
    queue::write_ticket(&file, &me).map_err(|err| Some(refused(log, &err.to_string())))?;
    let session = Session {
        ctx,
        dir,
        grace,
        watcher,
        me,
        file,
        waits: RefCell::default(),
        open: Cell::new(None),
        tree: OnceCell::new(),
        load: OnceCell::new(),
        rel_dir: js_relative(&ctx.plan.target.dir, &ctx.plan.inv.cwd),
    };

    if let Some(gave_up) = session.wait_turn(queued_at, log)? {
        return Ok(gave_up);
    }
    if let Some(held) = ctx.hold
        && (ctx.current)().as_deref() != Some(held.hold.stamp.as_str())
    {
        log(&format!(
            "overbridge check: files changed since this check was queued, so it is dropped without running: {}",
            ctx.plan.command
        ));
        queue::leave(dir, &session.me);

        return Ok(Outcome {
            code: GAVE_UP,
            tail: String::new(),
            output: String::new(),
        });
    }

    session.run(log)
}

impl Session<'_, '_> {
    /// A run stopped by a signal, in the queue (`started` none) or running: kill its group, record it, leave the queue.
    fn killed(&self, started: Option<i64>, exit: i32, run_pid: i64, finished: Option<&Finished>) {
        if run_pid > 0 {
            kill_group(run_pid, self.grace);
        }
        if let Some(scope) = finished.and_then(|run| run.scope.as_ref()) {
            scope.kill();
        }
        let usage = finished.and_then(|run| run.usage);
        let now = system_clock_ms();
        if let Some(started) = started {
            self.record_slow_run(started, now);
        }
        let mut waited = self.waits.borrow().clone();
        if let (None, Some(opt)) = (started, self.open.get()) {
            waited = waited.charged(opt, now);
        }
        let waits_ms = record_waits(&waited.waits_ms);
        let head_ms = record_waits(&waited.head_ms);
        append_history(
            self.ctx.meta,
            &Run {
                ticket: &self.me,
                recipes: &self.ctx.plan.target.check_kinds(),
                vocabulary: self.ctx.plan.vocabulary,
                planners: self.ctx.plan.planners,
                mode: self.ctx.run_mode(),
                started_ms: started.unwrap_or(now),
                ended_ms: started.map(|_| now),
                exit: i64::from(exit),
                waits_ms: &waits_ms,
                head_ms: &head_ms,
                ended: Ended::Killed,
                usage,
                tree: self.tree.get().map(String::as_str),
                load_percent: self.load.get().copied(),
                dir: &self.rel_dir,
            },
        );
        queue::leave(self.dir, &self.me);
    }

    /// A heavy run that did not pass and ran too long to skip the queue joins the command's run times, so it queues again.
    fn record_slow_run(&self, started: i64, ended: i64) {
        let plan = self.ctx.plan;
        let ran = u64::try_from(ended.saturating_sub(started)).unwrap_or_default();

        if plan.heavy && loses_heavy_skip(ran, &plan.gate) {
            record_run_time(
                self.ctx.meta,
                &plan.target.repo,
                &redact_command(&plan.command),
                ran,
                plan.checkq.history.kept(),
            );
        }
    }

    /// Wait for the turn. `Ok(None)` means go; `Ok(Some(_))` is the outcome of a wait that gave up.
    fn wait_turn(
        &self,
        queued_at: i64,
        log: &mut dyn FnMut(&str),
    ) -> Result<Option<Outcome>, Option<Exit>> {
        let (plan, meta) = (self.ctx.plan, self.ctx.meta);
        let shared = &self.watcher.shared;
        let cfg = &plan.gate;
        let past = recorded_for(
            &read_estimates(meta),
            &plan.target.repo,
            &redact_command(&plan.command),
        );
        let clock = StopClock { stop: shared };
        let q_env = queue::Env {
            clock: &clock,
            host: &SystemHost,
        };

        let skips = if plan.heavy {
            queue::heavy_skips_now(past, &self.me, self.dir, cfg, &q_env)
        } else {
            skips_queue(past.map(|err| (err.run_ms, err.runs)), cfg)
        };
        if skips && !queue::lane_taken(&self.me, self.dir, &q_env) {
            return Ok(None);
        }
        let wait_cfg = WaitConfig {
            dir: self.dir,
            settings: cfg,
            wait_seconds: self.ctx.wait_seconds,
            deadline_ms: queued_at.saturating_add(
                i64::try_from(self.ctx.wait_seconds.saturating_mul(1_000)).unwrap_or(i64::MAX),
            ),
            redact: redact_command,
        };
        let outcome = wait_for_start(
            &self.me,
            &wait_cfg,
            &q_env,
            &mut |line| {
                if shared.signo.load(Ordering::SeqCst) == 0 {
                    log(line);
                }
            },
            &mut |writer, opt| {
                if shared.signo.load(Ordering::SeqCst) == 0 {
                    *self.waits.borrow_mut() = writer.clone();
                    self.open.set(opt);
                }
            },
        );

        if self.watcher.signo() != 0 {
            self.killed(None, 128_i32.saturating_add(self.watcher.signo()), 0, None);

            return Err(None);
        }
        if outcome.started {
            return Ok(None);
        }
        let waits_ms = record_waits(&outcome.waited.waits_ms);
        let head_ms = record_waits(&outcome.waited.head_ms);
        append_history(
            meta,
            &Run {
                ticket: &self.me,
                recipes: &self.ctx.plan.target.check_kinds(),
                vocabulary: self.ctx.plan.vocabulary,
                planners: self.ctx.plan.planners,
                mode: self.ctx.run_mode(),
                started_ms: system_clock_ms(),
                ended_ms: None,
                exit: i64::from(GAVE_UP),
                waits_ms: &waits_ms,
                head_ms: &head_ms,
                ended: Ended::Exited {
                    nx: None,
                    limit_seconds: None,
                    failure: None,
                    counts: None,
                },
                usage: None,
                tree: None,
                load_percent: None,
                dir: &self.rel_dir,
            },
        );
        queue::leave(self.dir, &self.me);

        Ok(Some(Outcome {
            code: GAVE_UP,
            tail: String::new(),
            output: String::new(),
        }))
    }

    /// The command to run, with the environment a check gives it, and the limits on it.
    fn spec(&self) -> (Launch, Limits) {
        let (plan, meta) = (self.ctx.plan, self.ctx.meta);
        let who = Who {
            ws: &plan.target.ws,
            repo: &plan.target.repo,
            review: is_review(meta, &plan.target.ws),
            heavy: plan.heavy,
        };
        let mut env = check_env(
            (self.ctx.providers, plan.planners),
            &plan.caps,
            &who,
            meta,
            self.ctx.vars,
        );
        env.extend(plan.inv.env.iter().cloned());
        env.push((HELD_ENV.to_owned(), "1".to_owned()));
        // a profile the caller asked for is theirs: leave it alone
        for profile in self.profiles() {
            if (self.ctx.vars)(profile.env).is_none()
                && !env.iter().any(|(key, _)| key == profile.env)
            {
                env.push((
                    profile.env.to_owned(),
                    (profile.value)(&self.profile_file(profile)),
                ));
            }
        }
        let sccache = self.sccache_env(&env);
        let compiles = sccache
            .as_ref()
            .map_or(Compiles::InGroup, |_| Compiles::InServer);
        env.extend(sccache.into_iter().flatten());
        let view = has_view(self.ctx.parsed);
        // a caller that reads a pipe may also read a failure's places later
        let kept = view || self.ctx.reuse || output_is_piped(self.ctx.vars);
        let spec = Launch {
            cmd: plan.inv.cmd.clone(),
            cwd: Some(plan.inv.cwd.clone()),
            env,
            stdout_file: self.ctx.stdout_file.map(Path::to_path_buf),
            capture: kept,
            silent: view,
            keep_output: kept,
            usage_report: self.usage_report(),
            compiles,
            jobs: shared_jobs(
                // only a heavy compiling run takes a share
                if plan.heavy && uses_compiler(plan.planners, &plan.inv.cmd, plan.vocabulary) {
                    plan.caps.job_budget
                } else {
                    0
                },
                plan.planners,
                &plan.inv.cmd,
                meta,
                &|key| {
                    let inline = plan.inv.env.iter().find(|(name, _)| name == key);

                    inline
                        .map(|(_, value)| value.clone())
                        .or_else(|| (self.ctx.vars)(key))
                },
            ),
        };
        let limits = Limits {
            timeout_seconds: plan.timeout_seconds,
            stall_seconds: plan.stall_seconds,
            kill_grace_ms: self.grace,
            tail_lines: plan.checkq.output.lines(),
            tail_chars: plan.checkq.output.chars(),
            keep_bytes: plan.checkq.output.keep_bytes(),
        };

        (spec, limits)
    }

    /// The variables that put a compiling run on sccache, when `check-queue.sccache` is on and its server answers.
    fn sccache_env(&self, env: &[(String, String)]) -> Option<Vec<(String, String)>> {
        let plan = self.ctx.plan;
        let var = |key: &str| {
            let inline = env.iter().rev().find(|(name, _)| name == key);

            inline
                .map(|(_, value)| value.clone())
                .or_else(|| (self.ctx.vars)(key))
        };

        (plan.sccache && uses_compiler(plan.planners, &plan.inv.cmd, plan.vocabulary))
            .then(|| {
                let lock = self.ctx.meta.join("sccache.lock");

                sccache::prepare(Some(&plan.inv.cwd), env, &var, &lock)
            })
            .flatten()
    }

    fn usage_report(&self) -> Option<PathBuf> {
        let report = usage_report_path(self.dir, &self.me);
        std::fs::create_dir_all(report.parent()?).ok()?;

        std::path::absolute(report).ok()
    }

    fn profiles(&self) -> impl Iterator<Item = Profile> {
        self.ctx
            .plan
            .planners
            .iter()
            .filter_map(|planner| planner.profile)
    }

    fn profile_file(&self, profile: Profile) -> PathBuf {
        self.ctx.meta.join(profile.dir).join(file_name(&self.me))
    }

    /// What the build tool did in this run, when it wrote a profile; the file is removed.
    fn take_stats(&self, env: &[(String, String)], started: i64) -> Option<Box<NxStats>> {
        let var = |name: &str| {
            let inline = env.iter().rev().find(|(key, _)| key == name);

            inline
                .map(|(_, value)| value.clone())
                .or_else(|| (self.ctx.vars)(name))
        };

        self.profiles().find_map(|profile| {
            let file = self.profile_file(profile);
            let text = std::fs::read_to_string(&file).ok()?;
            drop(std::fs::remove_file(&file));

            (profile.stats)(&text, started, &var).map(Box::new)
        })
    }

    /// A failed run keeps the places it named, for its artifact.
    fn keep_problems(&self, (ended, code): (i64, i32), output: Option<&str>, tail: &str) {
        let plan = self.ctx.plan;
        if code != 0 {
            drop(problems::keep(
                self.ctx.meta,
                &plan.target.ws,
                &problems::Failed {
                    at: u64::try_from(ended).unwrap_or_default(),
                    repo: &plan.target.repo,
                    root: &plan.target.dir,
                    cwd: &plan.inv.cwd,
                    output: output.unwrap_or_default(),
                    tail,
                },
            ));
        }
    }

    fn note_load(&self) {
        if let Some(load) = system_load_percent() {
            self.load.get_or_init(|| load);
        }
    }

    /// Run the command under the ticket, then record the run.
    fn run(&self, log: &mut dyn FnMut(&str)) -> Result<Outcome, Option<Exit>> {
        let plan = self.ctx.plan;
        let shared = &self.watcher.shared;
        // read before the clock starts, so it is not counted as run time
        if let Some(tree) = worktree_tree(&plan.target.dir, &Options::default()) {
            drop(self.tree.set(tree));
        }
        if self.watcher.signo() != 0 {
            self.killed(None, 128_i32.saturating_add(self.watcher.signo()), 0, None);

            return Err(None);
        }
        self.note_load();
        let started = system_clock_ms();
        let (spec, limits) = self.spec();
        let held = Ticket {
            running_since_ms: Some(started),
            ..self.me.clone()
        };
        let ran = supervise(
            &spec,
            limits,
            |pid| {
                let pid = i64::from(pid);
                shared.run_pid.store(pid, Ordering::SeqCst);
                let running = Ticket {
                    run_pid: Some(pid),
                    ..held
                };
                drop(queue::write_ticket(&self.file, &running));

                if shared.signo.load(Ordering::SeqCst) != 0 {
                    kill_group(pid, self.grace);
                }
            },
            &system_clock_ms,
        );
        let ended = system_clock_ms();
        let nx = self.take_stats(&spec.env, started);
        let run_pid = shared.run_pid.swap(0, Ordering::SeqCst);

        if self.watcher.signo() != 0 {
            self.killed(
                Some(started),
                128_i32.saturating_add(self.watcher.signo()),
                run_pid,
                ran.as_ref().ok(),
            );

            return Err(None);
        }
        let Finished {
            code,
            stop_message,
            tail,
            output,
            usage,
            ..
        } = match ran {
            Ok(res) => res,
            Err(err) => {
                queue::leave(self.dir, &self.me);

                return Err(Some(refused(
                    log,
                    &format!("{}: {err}", plan.inv.cmd.first().map_or("", String::as_str)),
                )));
            }
        };
        if let Some(message) = stop_message {
            log(&format!("overbridge check: {message}: {}", plan.command));
        }
        // rustc ran in the server, so the scope's figures would understate the next run's peak
        let usage = usage.filter(|_| spec.compiles == Compiles::InGroup);
        let failure = matches!(
            Verdict::of(i64::from(code), false),
            Verdict::Failed | Verdict::MissingTool
        )
        .then(|| {
            let seen = output.as_deref().filter(|text| !text.is_empty());

            let text = reason::with_stdout(self.ctx.stdout_file, seen.unwrap_or(&tail));
            let failure = reason::classify(
                &plan.command,
                code,
                &text,
                &plan.target.check_kinds(),
                plan.vocabulary,
            );

            match seen {
                Some(_) => failure,
                None => failure.from_tail(&plan.command),
            }
        });
        let counts = output.as_deref().and_then(|output| self.counts(output));
        let ended_how = Ended::Exited {
            nx,
            limit_seconds: Some(self.ctx.plan.timeout_seconds),
            failure,
            counts,
        };
        // before the record, so whoever reads the record finds it
        self.keep_problems((ended, code), output.as_deref(), &tail);
        self.record((started, ended), code, usage, ended_how);

        Ok(Outcome {
            code,
            tail,
            output: output.unwrap_or_default(),
        })
    }

    /// What the tool counted in the output this run kept.
    fn counts(&self, output: &str) -> Option<Box<CheckCounts>> {
        // a full buffer has dropped its start, so its sums would be low
        if output.len() >= self.ctx.plan.checkq.output.keep_bytes() {
            return None;
        }
        let plan = self.ctx.plan;
        let tool = targets_of(&self.me.command, plan.vocabulary, plan.planners)?.tool;

        counts_of(&tool, output, plan.planners).map(Box::new)
    }

    /// The history record of a finished run, its length in the estimates when it passed, and the ticket gone.
    fn record(
        &self,
        (started, ended): (i64, i64),
        code: i32,
        usage: Option<Usage>,
        ended_how: Ended,
    ) {
        let (plan, meta) = (self.ctx.plan, self.ctx.meta);
        let waits_ms = record_waits(&self.waits.borrow().waits_ms);
        let head_ms = record_waits(&self.waits.borrow().head_ms);
        append_history(
            meta,
            &Run {
                ticket: &self.me,
                recipes: &self.ctx.plan.target.check_kinds(),
                vocabulary: self.ctx.plan.vocabulary,
                planners: self.ctx.plan.planners,
                mode: self.ctx.run_mode(),
                started_ms: started,
                ended_ms: Some(ended),
                exit: i64::from(code),
                waits_ms: &waits_ms,
                head_ms: &head_ms,
                ended: ended_how,
                usage,
                tree: self.tree.get().map(String::as_str),
                load_percent: self.load.get().copied(),
                dir: &self.rel_dir,
            },
        );
        record_outcome(
            meta,
            &plan.target.ws,
            check_key(&plan.target.repo, &redact_command(&plan.command)),
            code == 0,
            u64::try_from(ended).unwrap_or_default(),
        );
        // a run that fails fast (a config error, a missing dependency) says nothing about how long a real run takes
        if code == 0 {
            record_run_time(
                meta,
                &plan.target.repo,
                &redact_command(&plan.command),
                u64::try_from(ended.saturating_sub(started)).unwrap_or_default(),
                plan.checkq.history.kept(),
            );
            if let Some(load) = self.load.get() {
                record_sample(
                    meta,
                    &plan.target.repo,
                    &redact_command(&plan.command),
                    (
                        u64::try_from(ended.saturating_sub(started)).unwrap_or_default(),
                        *load,
                    ),
                    plan.checkq.history.kept(),
                );
            }
            if let Some(used) = usage {
                record_peak(
                    meta,
                    &plan.target.repo,
                    &redact_command(&plan.command),
                    used.peak_bytes,
                    plan.checkq.history.kept(),
                );
            }
        } else {
            self.record_slow_run(started, ended);
        }
        queue::leave(self.dir, &self.me);
    }
}
