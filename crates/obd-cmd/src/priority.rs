//! `overbridge priority [apply] [--json]`: the last priority pass's report, or a pass now.

use std::sync::Mutex;

use ob_env::Env;
use ob_machine::pass;
use ob_machine::priority::{self, WORKSPACE_ENV};
use ob_machine::priority_run;
use ob_proc::ProcCache;

use crate::{Exit, Io, Machine};

const NO_PASS: &str = "no pass has run yet (overbridge priority apply runs one)";
const UNKNOWN: &str = "priority: unknown (the server is not answering)";

/// The report as the table `overbridge priority` prints.
#[must_use]
pub(crate) fn format_report(report: &priority::Report) -> String {
    if report.workspaces.is_empty() {
        return NO_PASS.to_owned();
    }
    let header = ["workspace", "class", "nice", "background", "procs", "stuck"]
        .map(str::to_owned)
        .to_vec();
    let header_len = header.len();
    let mut table = vec![header];
    table.extend(report.workspaces.iter().map(|(ws, row)| {
        vec![
            ws.clone(),
            row.class_name.clone(),
            row.nice.to_string(),
            if row.background { "yes" } else { "no" }.to_owned(),
            row.procs.to_string(),
            if row.stuck > 0 {
                format!("{} (restart to raise)", row.stuck)
            } else {
                "0".to_owned()
            },
        ]
    }));
    let mut widths = vec![0_usize; header_len];
    for row in &table {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    table
        .iter()
        .map(|row| {
            row.iter()
                .zip(&widths)
                .map(|(cell, width)| format!("{cell:<width$}"))
                .collect::<Vec<_>>()
                .join("  ")
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Run `args` (the words after `priority`).
pub(crate) fn run(
    env: &Env,
    args: &[&str],
    io: &mut Io<'_>,
    (machine, tops): (Machine<'_>, Machine<'_>),
) -> Exit {
    let json = args.contains(&"--json");
    let action = args.first().copied();
    let report = match action {
        Some("apply") => match apply(env, tops) {
            Ok(report) => Some(report),
            Err(cause) => {
                return fail(
                    io,
                    &format!("overbridge priority apply: {cause} (nothing was changed)"),
                );
            }
        },
        None | Some("--json") => machine().map(|view| {
            serde_json::from_value(view.get("priority").cloned().unwrap_or_default())
                .unwrap_or_default()
        }),
        Some(other) => {
            return fail(
                io,
                &format!(
                    "overbridge priority: unknown action \"{other}\" (usage: overbridge priority [apply] [--json])"
                ),
            );
        }
    };
    let Some(report) = report else {
        return fail(io, UNKNOWN);
    };
    let text = if json {
        match serde_json::to_string_pretty(&report) {
            Ok(text) => text,
            Err(err) => {
                return fail(
                    io,
                    &format!("overbridge priority: cannot write the report: {err}"),
                );
            }
        }
    } else {
        format_report(&report)
    };
    match writeln!(io.out, "{text}") {
        Ok(()) => Exit::Code(0),
        Err(_) => Exit::Code(1),
    }
}

fn fail(io: &mut Io<'_>, message: &str) -> Exit {
    let _written = writeln!(io.err, "{message}");
    Exit::Code(1)
}

/// One pass in this process; the cause when it could not run (the process list could not be read, or no runtime).
fn apply(env: &Env, tops: Machine<'_>) -> Result<priority::Report, pass::Failure> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| pass::Failure::from(format!("cannot start a runtime: {err}")))?;
    let cache = Mutex::new(ProcCache::new(&[WORKSPACE_ENV], false));
    priority_run::run(
        &env.root,
        &env.meta(),
        runtime.handle(),
        &cache,
        priority_run::Seen {
            shared: None,
            tops: &crate::held_tops(tops),
            vocabulary: env.vocabulary,
        },
    )
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        reason = "a failing setup should panic with its message"
    )]

    use super::*;
    use pretty_assertions::assert_eq;

    fn go(
        root: &std::path::Path,
        args: &[&str],
        view: Option<&serde_json::Value>,
    ) -> (Exit, String, String) {
        let env = Env {
            root: root.to_path_buf(),
            cwd: root.to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &env,
            args,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
            (&|| view.cloned(), &|| None),
        );
        (
            exit,
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&err).into_owned(),
        )
    }

    #[test]
    fn no_report_says_no_pass_ran() {
        let dir = tempfile::tempdir().unwrap();

        assert_eq!(
            go(
                dir.path(),
                &[],
                Some(&serde_json::json!({ "priority": null }))
            ),
            (Exit::Code(0), format!("{NO_PASS}\n"), String::new())
        );
    }

    #[test]
    fn no_server_says_unknown() {
        let dir = tempfile::tempdir().unwrap();

        assert_eq!(
            go(dir.path(), &[], None),
            (Exit::Code(1), String::new(), format!("{UNKNOWN}\n"))
        );
    }

    #[test]
    fn an_unknown_action_is_refused() {
        let dir = tempfile::tempdir().unwrap();

        assert_eq!(
            go(dir.path(), &["bogus"], None),
            (
                Exit::Code(1),
                String::new(),
                "overbridge priority: unknown action \"bogus\" (usage: overbridge priority [apply] [--json])\n"
                    .to_owned()
            )
        );
    }
}
