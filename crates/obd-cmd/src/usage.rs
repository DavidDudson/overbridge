//! `overbridge usage [--json]`: sample every process now and print each group.

use std::collections::BTreeMap;
use std::time::Duration;

use ob_env::Env;
use ob_fs::{Pace, SystemPace};
use ob_machine::usage_pass::{Against, COMPARABLE_MS, sample};
use ob_machine::usage_record::sample_processes;
use ob_proc::model::ProcInfo;
use ob_proc::usage::{Group, Snapshot};
use ob_proto::state_view::StateError;

use crate::{Exit, Io, Stored, jsnum, scan};

/// Where the GPU column goes, after memory, when one is read.
const GPU_AT: usize = 5;

/// What the TS command threw, as its CLI printed it: `overbridge: <message>`.
const NO_PROCS: &str =
    "overbridge: overbridge usage: could not list processes (ps failed or timed out)";

/// How long `usage` waits between its own two samples when there is no recent one to compare with.
const BASELINE: Duration = Duration::from_secs(1);

const HEADER: [&str; 6] = ["group", "kind", "procs", "cpu", "mem", "subagents"];

/// `1.2G`, `340M`, `12K` for a size in kB.
fn format_kb(kb: u64) -> String {
    const MIB: u64 = 1024;
    const GIB: u64 = 1024 * 1024;

    if kb >= GIB {
        format!("{:.1}G", scaled(kb, GIB))
    } else if kb >= MIB {
        format!("{}M", scaled(kb, MIB).round())
    } else {
        format!("{kb}K")
    }
}

fn scaled(kb: u64, unit: u64) -> f64 {
    kb.to_string().parse::<f64>().unwrap_or(0.0) / unit.to_string().parse::<f64>().unwrap_or(1.0)
}

/// `12%` or `0.4%` for a CPU share, rounding halves up.
fn format_cpu(percent: f64) -> String {
    if percent >= 10.0 {
        return format!("{}%", percent.round());
    }
    // only a quarter is an exact tie at one decimal; every other value is rounded on its exact binary expansion
    let quarters = percent * 4.0;

    if quarters.fract().abs() < f64::EPSILON && (quarters % 2.0 - 1.0).abs() < f64::EPSILON {
        return format!("{:.1}%", (percent * 10.0).ceil() / 10.0);
    }

    format!("{percent:.1}%")
}

fn row(group: &Group) -> Vec<String> {
    vec![
        group.name.clone(),
        serde_json::to_value(group.kind)
            .ok()
            .and_then(|kind| kind.as_str().map(str::to_owned))
            .unwrap_or_default(),
        group.procs.to_string(),
        format_cpu(group.cpu_percent),
        format_kb(group.rss_kb),
        if group.subagents.is_empty() {
            String::new()
        } else {
            group.subagents.len().to_string()
        },
    ]
}

/// One row per group: name, kind, processes, CPU and memory.
pub(crate) fn format_usage(snapshot: &Snapshot) -> String {
    let gpu = snapshot
        .groups
        .iter()
        .any(|group| group.gpu_percent.is_some());
    let mut header = HEADER.to_vec();
    let mut body: Vec<Vec<String>> = snapshot.groups.iter().map(row).collect();
    if gpu {
        header.insert(GPU_AT, "gpu");
        for (cells, group) in body.iter_mut().zip(&snapshot.groups) {
            cells.insert(
                GPU_AT,
                group.gpu_percent.map_or_else(String::new, format_cpu),
            );
        }
    }
    let widths: Vec<usize> = header
        .iter()
        .enumerate()
        .map(|(column, head)| {
            body.iter()
                .filter_map(|cells| cells.get(column))
                .map(|cell| cell.chars().count())
                .fold(head.len(), usize::max)
        })
        .collect();
    let line = |cells: &[String]| {
        cells
            .iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect::<Vec<_>>()
            .join("  ")
            .trim_end()
            .to_owned()
    };
    let head: Vec<String> = header.iter().map(|word| (*word).to_owned()).collect();

    std::iter::once(line(&head))
        .chain(body.iter().map(|cells| line(cells)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What reads the process list: a real scan, or a fixed list in a test.
pub(crate) type Lister<'list> = &'list mut dyn FnMut() -> Option<Vec<ProcInfo>>;

/// A sample with CPU shares: against the last stored one when recent, else against a sample of its own a second ago.
fn sample_with_baseline(
    env: &Env,
    now_ms: f64,
    feed: &mut Feed<'_>,
    pace: &dyn Pace,
) -> Result<Option<Snapshot>, StateError> {
    let meta = env.meta();
    let previous = (feed.stored)().filter(|item| now_ms - item.at < COMPARABLE_MS);

    if previous.is_some() {
        let Some(procs) = (feed.list)() else {
            return Ok(None);
        };

        return sample(
            &env.root,
            &meta,
            &procs,
            now_ms,
            Against {
                previous: previous.as_ref(),
                gpu: (feed.gpu)().as_ref(),
            },
        )
        .map(Some);
    }

    // Linux gives no CPU share from one sample, so take two
    let Some(procs) = (feed.list)() else {
        return Ok(None);
    };
    let first = sample(&env.root, &meta, &procs, now_ms, Against::default())?;

    pace.pause(BASELINE);

    let later = BASELINE.as_secs_f64().mul_add(1000.0, now_ms);

    let Some(procs) = (feed.list)() else {
        return Ok(None);
    };

    sample(
        &env.root,
        &meta,
        &procs,
        later,
        Against {
            previous: Some(&first),
            gpu: (feed.gpu)().as_ref(),
        },
    )
    .map(Some)
}

pub(crate) struct Feed<'run> {
    pub list: Lister<'run>,
    pub stored: Stored<'run>,
    /// Each process's GPU share, where the machine reports it.
    pub gpu: &'run dyn Fn() -> Option<BTreeMap<u32, f64>>,
}

/// Run `args` (the words after `usage`) over `list`.
pub(crate) fn run_with(
    env: &Env,
    args: &[&str],
    io: &mut Io<'_>,
    feed: &mut Feed<'_>,
    pace: &dyn Pace,
) -> Exit {
    // the clock is whole milliseconds, well inside what a float holds exactly
    let now_ms = io.now_ms.to_string().parse().unwrap_or(0.0);
    let snapshot = match sample_with_baseline(env, now_ms, feed, pace) {
        Ok(Some(snapshot)) => snapshot,
        Ok(None) => {
            let _written = writeln!(io.err, "{NO_PROCS}");

            return Exit::Code(1);
        }
        Err(fault) => {
            let _written = writeln!(io.err, "overbridge usage: {fault}");

            return Exit::Code(1);
        }
    };
    let text = if args.contains(&"--json") {
        jsnum::pretty(serde_json::to_value(&snapshot.groups).unwrap_or_default())
    } else {
        format_usage(&snapshot)
    };

    match writeln!(io.out, "{text}") {
        Ok(()) => Exit::Code(0),
        Err(_) => Exit::Code(1),
    }
}

/// Run `args` (the words after `usage`).
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>, stored: Stored<'_>) -> Exit {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        let _written = writeln!(io.err, "overbridge usage: cannot start a runtime");

        return Exit::Code(1);
    };

    run_with(
        env,
        args,
        io,
        &mut Feed {
            list: &mut || scan::list(&runtime),
            stored,
            gpu: &sample_processes,
        },
        &SystemPace,
    )
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::time::SystemTime;

    use pretty_assertions::assert_eq;

    use super::*;

    const SNAPSHOT: &str = include_str!("../tests/golden/usage-snapshot.json");
    const TABLE: &str = include_str!("../tests/golden/usage-table.txt");
    const JSON: &str = include_str!("../tests/golden/usage-json.txt");
    const EMPTY: &str = include_str!("../tests/golden/usage-empty.txt");

    /// A pace that only counts its pauses.
    struct Counting(Cell<u32>);

    impl Pace for Counting {
        fn now(&self) -> SystemTime {
            SystemTime::UNIX_EPOCH
        }

        fn pause(&self, _span: Duration) {
            self.0.set(self.0.get().saturating_add(1));
        }
    }

    fn snapshot() -> Result<Snapshot, serde_json::Error> {
        serde_json::from_str(SNAPSHOT)
    }

    #[test]
    fn the_table_is_what_typescript_printed() -> Result<(), serde_json::Error> {
        assert_eq!(format!("{}\n", format_usage(&snapshot()?)), TABLE);

        let empty = Snapshot {
            at: 1.0,
            groups: Vec::new(),
            cpu_seconds: BTreeMap::new(),
        };

        assert_eq!(format!("{}\n", format_usage(&empty)), EMPTY);

        Ok(())
    }

    #[test]
    fn the_json_is_what_typescript_printed() -> Result<(), serde_json::Error> {
        let text = jsnum::pretty(serde_json::to_value(snapshot()?.groups)?);

        assert_eq!(format!("{text}\n"), JSON);

        Ok(())
    }

    #[test]
    fn a_first_sample_waits_a_second_for_a_second_and_a_missing_process_list_fails() {
        let dir = tempfile::tempdir().map(tempfile::TempDir::keep);
        let root = dir.unwrap_or_default();
        let env = Env {
            cwd: root.clone(),
            root,
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let pace = Counting(Cell::new(0));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run_with(
            &env,
            &[],
            &mut Io {
                now_ms: 5_000,
                out: &mut out,
                err: &mut err,
            },
            &mut Feed {
                list: &mut || Some(Vec::new()),
                stored: &|| None,
                gpu: &|| None,
            },
            &pace,
        );

        assert_eq!(
            (exit, String::from_utf8(out).unwrap_or_default()),
            (Exit::Code(0), EMPTY.to_owned())
        );
        assert_eq!(pace.0.get(), 1);

        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run_with(
            &env,
            &[],
            &mut Io {
                now_ms: 5_000,
                out: &mut out,
                err: &mut err,
            },
            &mut Feed {
                list: &mut || None,
                stored: &|| None,
                gpu: &|| None,
            },
            &pace,
        );

        assert_eq!(exit, Exit::Code(1));
        assert_eq!(
            String::from_utf8(err).unwrap_or_default(),
            format!("{NO_PROCS}\n")
        );
    }

    #[test]
    fn a_damaged_state_fails_before_any_wait() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let env = Env {
            cwd: dir.path().to_path_buf(),
            root: dir.path().to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        std::fs::create_dir_all(env.meta())?;
        std::fs::write(env.meta().join("state.json"), "[]")?;
        let recent = Snapshot {
            at: 4_000.0,
            groups: Vec::new(),
            cpu_seconds: BTreeMap::new(),
        };

        for stored in [None, Some(recent)] {
            let pace = Counting(Cell::new(0));
            let (mut out, mut err) = (Vec::new(), Vec::new());

            let exit = run_with(
                &env,
                &[],
                &mut Io {
                    now_ms: 5_000,
                    out: &mut out,
                    err: &mut err,
                },
                &mut Feed {
                    list: &mut || Some(Vec::new()),
                    stored: &|| stored.clone(),
                    gpu: &|| None,
                },
                &pace,
            );

            assert_eq!(
                (
                    exit,
                    out,
                    String::from_utf8_lossy(&err).into_owned(),
                    pace.0.get()
                ),
                (
                    Exit::Code(1),
                    Vec::new(),
                    "overbridge usage: state.json: expected a mapping, got an array\n".to_owned(),
                    0
                ),
                "stored: {}",
                stored.is_some()
            );
        }

        Ok(())
    }

    #[test]
    fn a_recent_server_sample_saves_the_second_one() -> Result<(), serde_json::Error> {
        let dir = tempfile::tempdir().map(tempfile::TempDir::keep);
        let root = dir.unwrap_or_default();
        let env = Env {
            cwd: root.clone(),
            root,
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let stored = Snapshot {
            at: 4_000.0,
            ..snapshot()?
        };
        let pace = Counting(Cell::new(0));
        let (mut out, mut err) = (Vec::new(), Vec::new());

        run_with(
            &env,
            &[],
            &mut Io {
                now_ms: 5_000,
                out: &mut out,
                err: &mut err,
            },
            &mut Feed {
                list: &mut || Some(Vec::new()),
                stored: &|| Some(stored.clone()),
                gpu: &|| None,
            },
            &pace,
        );

        assert_eq!(pace.0.get(), 0);

        Ok(())
    }
}
