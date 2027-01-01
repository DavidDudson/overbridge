//! `overbridge reap [--dry-run]`: stop the processes of gone workspaces and move aside the folders only they kept alive.

use ob_cli::Env;
use ob_machine::reap::Report;
use ob_machine::reap_run::{enabled, reaped_dir, run_reported};
use ob_proc::model::ProcInfo;

use crate::{Exit, Io, scan};

const USAGE: &str = "Usage: overbridge reap [--dry-run]";

/// What the TS command threw for a process list it could not read, as its CLI printed it.
const NO_PROCS: &str = "overbridge: overbridge reap: could not list processes (ps failed or timed out). Nothing was stopped";

const fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "es" }
}

/// What a pass found, one line each; `reaped` is where a husk's folder goes.
pub(crate) fn format_reap(report: &Report, dry_run: bool, reaped: &str) -> String {
    let kill = if dry_run { "would kill" } else { "killed" };
    let mv = if dry_run { "would move" } else { "moved" };
    let lines: Vec<String> = report
        .orphans
        .iter()
        .map(|orphan| {
            let pids: Vec<String> = orphan.pids.iter().map(u32::to_string).collect();

            format!(
                "{kill} {} process{} of gone workspace {} ({})",
                orphan.pids.len(),
                plural(orphan.pids.len()),
                orphan.ws,
                pids.join(", ")
            )
        })
        .chain(report.husks.iter().map(|ws| {
            format!("{mv} the folder of gone workspace {ws}, which held no workspace, to {reaped}")
        }))
        .chain(report.failed.iter().map(|failed| {
            format!(
                "could not move the folder of gone workspace {}: {}",
                failed.ws, failed.error
            )
        }))
        .collect();

    if lines.is_empty() {
        "nothing to reap".to_owned()
    } else {
        lines.join("\n")
    }
}

/// What reads the process list: a real scan, or a fixed list in a test.
pub(crate) type Lister<'list> = &'list mut dyn FnMut() -> Option<Vec<ProcInfo>>;

/// Run `args` (the words after `reap`) over `list`.
pub(crate) fn run_with(
    env: &Env,
    args: &[&str],
    io: &mut Io<'_>,
    rt: &tokio::runtime::Handle,
    list: Lister<'_>,
) -> Exit {
    let unknown: Vec<&str> = args
        .iter()
        .copied()
        .filter(|arg| *arg != "--dry-run")
        .collect();

    // this command kills processes, so a typo or --help must not run it
    if !unknown.is_empty() {
        let _written = writeln!(
            io.err,
            "overbridge reap: unknown argument {}. {USAGE}",
            unknown.join(" ")
        );

        return Exit::Code(2);
    }

    let dry_run = args.contains(&"--dry-run");

    match enabled(&env.root, env.vocabulary) {
        Ok(false) if !dry_run => {
            let _written = writeln!(io.out, "reap is off (reap: false in the root config.yml)");

            return Exit::Code(0);
        }
        Err(cause) if !dry_run => {
            let _written = writeln!(io.err, "overbridge: {cause}");

            return Exit::Code(1);
        }
        Ok(_) | Err(_) => {}
    }

    let Some(procs) = list() else {
        let _written = writeln!(io.err, "{NO_PROCS}");

        return Exit::Code(1);
    };
    let meta = env.meta();
    let report = run_reported(&env.root, &meta, rt, &procs, dry_run);
    let text = format_reap(&report, dry_run, &reaped_dir(&meta).to_string_lossy());

    match writeln!(io.out, "{text}") {
        Ok(()) => Exit::Code(0),
        Err(_) => Exit::Code(1),
    }
}

/// Run `args` (the words after `reap`).
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        let _written = writeln!(io.err, "overbridge reap: cannot start a runtime");

        return Exit::Code(1);
    };

    run_with(env, args, io, runtime.handle(), &mut || {
        scan::list(&runtime)
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use ob_machine::reap::Failed;
    use ob_proc::tree::Orphans;
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    use super::*;

    const FORMATS: &str = include_str!("../tests/golden/reap-format.json");

    fn strings(value: &Value) -> Vec<String> {
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect()
    }

    fn report(value: &Value) -> Report {
        Report {
            orphans: value["orphans"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|orphan| Orphans {
                    ws: orphan["ws"].as_str().unwrap_or_default().to_owned(),
                    pids: orphan["pids"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|pid| pid.as_u64().and_then(|num| u32::try_from(num).ok()))
                        .collect(),
                })
                .collect(),
            husks: strings(&value["husks"]),
            failed: value["failed"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|failed| Failed {
                    ws: failed["ws"].as_str().unwrap_or_default().to_owned(),
                    error: failed["error"].as_str().unwrap_or_default().to_owned(),
                })
                .collect(),
        }
    }

    #[test]
    fn the_report_reads_as_typescript_printed_it() -> Result<(), serde_json::Error> {
        let golden: Value = serde_json::from_str(FORMATS)?;
        let reaped = golden["reaped"].as_str().unwrap_or_default();

        for case in golden["cases"].as_array().into_iter().flatten() {
            assert_eq!(
                format_reap(
                    &report(&case["report"]),
                    case["dryRun"].as_bool().unwrap_or_default(),
                    reaped
                ),
                case["text"].as_str().unwrap_or_default(),
                "{}",
                case["name"]
            );
        }

        Ok(())
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        env: Env,
    }

    fn fixture(config: &str) -> Result<Fixture, std::io::Error> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;

        fs::create_dir_all(root.join(".overbridge"))?;
        fs::write(
            root.join(".overbridge/state.json"),
            r#"{"version":1,"workspaces":{}}"#,
        )?;
        fs::write(root.join("config.yml"), config)?;
        // a gone workspace's folder with no worktree in it, which an earlier pass could not move
        fs::create_dir_all(root.join("gone/stray"))?;
        fs::write(root.join(".overbridge/reap-pending.json"), r#"["gone"]"#)?;

        Ok(Fixture {
            env: Env {
                cwd: root.clone(),
                root,
                name: None,
                vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
            },
            _dir: dir,
        })
    }

    fn go(
        env: &Env,
        args: &[&str],
        procs: Option<&[ProcInfo]>,
    ) -> Result<(Exit, String, String), std::io::Error> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run_with(
            env,
            args,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
            runtime.handle(),
            &mut || procs.map(<[ProcInfo]>::to_vec),
        );

        Ok((
            exit,
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&err).into_owned(),
        ))
    }

    fn moved(root: &Path) -> bool {
        fs::read_dir(root.join(".overbridge/reaped"))
            .is_ok_and(|mut entries| entries.next().is_some())
    }

    #[test]
    fn a_dry_run_moves_nothing_and_a_real_pass_moves_the_husk_and_logs_it()
    -> Result<(), std::io::Error> {
        let fix = fixture("version: 1\n")?;
        let reaped = format!("{}", reaped_dir(&fix.env.meta()).display());
        let want = |verb: &str| {
            format!(
                "{verb} the folder of gone workspace gone, which held no workspace, to {reaped}\n"
            )
        };

        assert_eq!(
            go(&fix.env, &["--dry-run"], Some(&[]))?,
            (Exit::Code(0), want("would move"), String::new())
        );
        assert!(fix.env.root.join("gone").exists() && !moved(&fix.env.root));

        assert_eq!(
            go(&fix.env, &[], Some(&[]))?,
            (Exit::Code(0), want("moved"), String::new())
        );
        assert!(!fix.env.root.join("gone").exists() && moved(&fix.env.root));

        let log = fs::read_to_string(fix.env.meta().join("reap.log"))?;

        assert!(
            log.trim_end().ends_with(&format!(
                "moved the folder of gone workspace gone to {reaped}"
            )),
            "{log}"
        );

        Ok(())
    }

    #[test]
    fn refusals_leave_everything_alone() -> Result<(), std::io::Error> {
        let fix = fixture("version: 1\nreap: false\n")?;
        let usage =
            "overbridge reap: unknown argument --help x. Usage: overbridge reap [--dry-run]\n";

        assert_eq!(
            go(&fix.env, &["--help", "x"], Some(&[]))?,
            (Exit::Code(2), String::new(), usage.to_owned())
        );
        assert_eq!(
            go(&fix.env, &[], Some(&[]))?,
            (
                Exit::Code(0),
                "reap is off (reap: false in the root config.yml)\n".to_owned(),
                String::new()
            )
        );
        assert_eq!(
            go(&fix.env, &["--dry-run"], None)?,
            (Exit::Code(1), String::new(), format!("{NO_PROCS}\n"))
        );
        assert!(fix.env.root.join("gone").exists());

        Ok(())
    }
}
