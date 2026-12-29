//! The mode flags of `check`: `--changed`, `--assertions`, `--pre-commit` and `--graph-build`.

use ob_proto::history::CheckRunMode;
use ob_shellview::js;

use super::{Flags, Mode, ModeRun, Parse, Parsed, USAGE, compile_grep, positive};

/// The first given of `--pre-commit`, `--assertions`, `--changed` and `--graph-build`.
pub(super) fn of(flags: &Flags) -> Option<Mode> {
    if flags.on("pre-commit") {
        Some(Mode::PreCommit)
    } else if flags.on("assertions") {
        Some(Mode::Assertions)
    } else if flags.on("changed") {
        Some(Mode::Changed)
    } else {
        flags.graph_build.clone().map(Mode::GraphBuild)
    }
}

fn split_list(list: &str) -> Vec<String> {
    list.split(',')
        .map(|item| js::trim(item).to_owned())
        .filter(|item| !item.is_empty())
        .collect()
}

fn refuse(text: &str) -> Parse {
    Parse::Refuse(format!("{text}\n{USAGE}"))
}

fn conflict(flags: &Flags, has_command: bool) -> Option<&'static str> {
    let graph = flags.graph_build.is_some();

    if flags.on("fails-on-base") {
        return Some(
            "--fails-on-base takes a command and cannot combine with --changed, --assertions, --pre-commit or --graph-build",
        );
    }

    if flags.on("pre-commit")
        && (flags.on("assertions") || flags.on("changed") || has_command || graph)
    {
        return Some(
            "--pre-commit takes no command and cannot combine with --assertions, --changed or --graph-build",
        );
    }
    if flags.on("assertions") && (flags.on("changed") || has_command || graph) {
        return Some(
            "--assertions takes no command and cannot combine with --changed or --graph-build",
        );
    }
    if flags.on("changed") && (has_command || graph) {
        return Some("--changed takes no command and cannot combine with --graph-build");
    }

    None
}

/// `--fresh` and the view flags are for a plain check only.
fn view_refusal(flags: &Flags) -> Option<Parse> {
    if flags.on("fresh") {
        return Some(refuse(
            "--fresh applies only to a plain check -- <cmd>. --changed, --assertions, --pre-commit and --graph-build take --force where they cache",
        ));
    }
    let tail = match flags.tail.as_deref().map(positive) {
        None => false,
        Some(Ok(_)) => true,
        Some(Err(())) => {
            let got = flags.tail.as_deref().unwrap_or_default();

            return Some(refuse(&format!(
                "--tail expects a whole number of lines above 0 (got '{got}')"
            )));
        }
    };
    if let Some(source) = &flags.grep
        && let Err(refusal) = compile_grep(source)
    {
        return Some(Parse::Refuse(refusal.to_string()));
    }

    (flags.on("quiet") || tail || flags.grep.is_some()).then(|| {
        refuse("--quiet, --tail and --grep apply to a plain check -- <cmd>. --changed, --pre-commit and --graph-build print their own summary")
    })
}

pub(super) fn parse(flags: Flags, mode: Mode, has_command: bool) -> Parse {
    if let Some(done) = view_refusal(&flags) {
        return done;
    }
    if let Some(text) = conflict(&flags, has_command) {
        return refuse(text);
    }
    if flags.positionals.len() > 1 || (flags.graph_build.is_some() && has_command) {
        return Parse::Refuse(USAGE.to_owned());
    }
    let timeout_seconds = match flags.timeout.as_deref().map(positive) {
        None => None,
        Some(Ok(total)) => Some(total),
        Some(Err(())) => {
            let got = flags.timeout.as_deref().unwrap_or_default();

            return refuse(&format!(
                "--timeout-seconds expects a whole number of seconds above 0 (got '{got}')"
            ));
        }
    };

    let (force, only, affected) = (flags.on("force"), flags.on("only"), flags.on("affected"));

    Parse::Mode(Box::new(ModeRun {
        mode,
        base: flags.base,
        targets: flags.targets.as_deref().map(split_list),
        projects: flags.projects.as_deref().map(split_list),
        only,
        affected,
        at: Parsed {
            repo: flags.positionals.into_iter().next(),
            ws: flags.ws,
            dir: flags.dir,
            timeout_seconds,
            force,
            fresh: false,
            quiet: false,
            tail: None,
            grep: None,
            command: Vec::new(),
            mode: CheckRunMode::Single,
        },
    }))
}
