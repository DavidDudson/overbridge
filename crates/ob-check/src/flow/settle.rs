//! What a check does with the records of its stamp: replaying a pass or a failure, recording a run's, and printing the result.

use ob_proto::history::ReuseOutcome;

use super::{
    Entry, Failure, GAVE_UP, Outcome, Parsed, Pass, Path, Plan, ReplayScope, agent, failed_on,
    failure_kind, failure_marker, has_view, outcome_lines, passed_on, read_failures, read_passes,
    record_failure, record_reuse, record_success, replay_line, replayable_failure, should_record,
    system_clock_ms,
};

/// What a check ran on: the tree or inputs stamp (none when it cannot be stamped), where it ran, and which of the two.
#[derive(Debug, Clone, Copy)]
pub(super) struct Content<'a> {
    pub(super) stamp: Option<&'a str>,
    pub(super) pass_dir: &'a str,
    pub(super) scope: ReplayScope,
}

/// Where a run's pass and failure records live: the meta folder, the plan, and the repo-relative folder it ran from.
#[derive(Clone, Copy)]
pub(super) struct Stored<'a> {
    pub(super) meta: &'a Path,
    pub(super) plan: &'a Plan,
    pub(super) pass_dir: &'a str,
}

/// The exit code of a check that already passed, or failed, on exactly this content, and which.
pub(super) fn replay(
    meta: &Path,
    plan: &Plan,
    content: &Content<'_>,
    failures_since_ms: i64,
    log: &mut dyn FnMut(&str),
) -> Option<(i32, ReuseOutcome)> {
    let (repo, command) = (&plan.target.repo, &plan.command);
    let Content {
        stamp,
        pass_dir,
        scope,
    } = *content;
    let stamp = stamp?;

    if passed_on(&read_passes(meta), repo, command, stamp, pass_dir) {
        log(&format!(
            "overbridge check: already passed on {}, not running it again (--force runs it anyway): {command}",
            scope.text()
        ));

        return Some((0, ReuseOutcome::Reused));
    }
    let now = system_clock_ms();
    let failures = read_failures(meta);
    let cached = failed_on(
        &failures,
        Entry {
            repo,
            command,
            dir: pass_dir,
        },
        &Pass {
            tree: stamp.to_owned(),
            at_ms: now,
        },
        &plan.checkq.cache,
        (&plan.target.check_kinds(), plan.vocabulary),
    )?;

    if cached.at_ms < failures_since_ms {
        return None;
    }
    log(&replay_line(
        cached.exit,
        now.saturating_sub(cached.at_ms),
        scope,
        command,
    ));

    if !cached.tail.is_empty() {
        log(&format!(
            "--- last output of that run ---\n{}\n---",
            cached.tail
        ));
    }
    log(&failure_marker(
        failure_kind(
            cached.exit,
            command,
            &plan.target.check_kinds(),
            plan.vocabulary,
        ),
        true,
    ));

    Some((
        i32::try_from(cached.exit).unwrap_or(1),
        ReuseOutcome::Replayed,
    ))
}

/// Record what a finished run says about its stamp: a pass, a failure to replay, or that an older failure no longer stands.
pub(super) fn record_outcome(stored: &Stored<'_>, stamp: &str, after: Option<&str>, out: &Outcome) {
    let Stored {
        meta,
        plan,
        pass_dir,
    } = *stored;
    let (repo, command) = (&plan.target.repo, &plan.command);
    let cache = &plan.checkq.cache;
    let entry = Entry {
        repo,
        command,
        dir: pass_dir,
    };
    let code = i64::from(out.code);
    let now = system_clock_ms();

    if should_record(code, Some(stamp), after) {
        let pass = Pass {
            tree: stamp.to_owned(),
            at_ms: now,
        };
        record_success(meta, entry, pass, cache);
        record_failure(meta, entry, None, cache);
    } else if after == Some(stamp) && replayable_failure(code, &out.tail, cache) {
        let failure = Failure {
            tree: stamp.to_owned(),
            at_ms: now,
            exit: code,
            tail: out.tail.clone(),
        };
        record_failure(meta, entry, Some(failure), cache);
    } else if after == Some(stamp) && code > 0 && code < i64::from(GAVE_UP) {
        // the command ran to an end that cannot be replayed: an older failure on this tree no longer stands
        record_failure(meta, entry, None, cache);
    }
}

/// What a finished run prints: the view of its output, then the marker of a failure.
pub(super) fn report(
    (parsed, plan): (&Parsed, &Plan),
    outcome: &Outcome,
    started: i64,
    log: &mut dyn FnMut(&str),
) {
    let code = outcome.code;
    let command = &plan.command;

    if has_view(parsed) {
        let elapsed_ms = system_clock_ms().saturating_sub(started);

        for line in outcome_lines(parsed, &outcome.output, code, elapsed_ms, command) {
            log(&line);
        }
    }
    if code != 0 {
        log(&failure_marker(
            failure_kind(
                i64::from(code),
                command,
                &plan.target.check_kinds(),
                plan.vocabulary,
            ),
            false,
        ));
    }
}

/// The exit code of a detached run of this check that this call joined or woke on, when there is one.
pub(super) fn joined(
    site: agent::Site<'_>,
    wake: &agent::Agent<'_>,
    content: &Content<'_>,
    log: &mut dyn FnMut(&str),
) -> Option<i32> {
    match agent::before_queueing(site, wake, log) {
        agent::Joined::Queue => None,
        agent::Joined::Done(code) => Some(code),
        agent::Joined::Replay { since_ms } => replay(site.meta, site.plan, content, since_ms, log)
            .map(|(code, outcome)| {
                record_reuse(
                    site.meta,
                    &site.plan.target,
                    &site.plan.command,
                    outcome,
                    site.plan.vocabulary,
                );
                code
            })
            .or_else(|| agent::joined_without_result(wake, site.plan, log)),
    }
}

/// The tail of the failure stored for this stamp, which a holder reports when its output kept none.
pub(super) fn stored_failure(stored: &Stored<'_>, stamp: &str) -> Option<String> {
    let entry = Entry {
        repo: &stored.plan.target.repo,
        command: &stored.plan.command,
        dir: stored.pass_dir,
    };
    let pass = Pass {
        tree: stamp.to_owned(),
        at_ms: system_clock_ms(),
    };

    failed_on(
        &read_failures(stored.meta),
        entry,
        &pass,
        &stored.plan.checkq.cache,
        (&stored.plan.target.check_kinds(), stored.plan.vocabulary),
    )
    .map(|found| found.tail.clone())
}
