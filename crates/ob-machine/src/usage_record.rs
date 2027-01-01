//! The usage series.
//!
//! After each usage pass, one record per workspace and one for the machine in
//! `<meta>/usage-history`, plus Claude's usage limits when the statusline wrote new ones. Off Linux
//! the machine cannot be read, so nothing is recorded.

use ob_shellview::Vocabulary;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use ob_history::num::{js_number, round_js};
use ob_history::store::file_for;
use ob_proc::usage::{self, GroupKind};
use serde::{Deserialize, Serialize};

use crate::gpu;
use ob_proc::darwin;

/// `USAGE_PASS_MS`.
pub const USAGE_PASS_MS: f64 = 10_000.0;
/// A sample covers at most this many sample intervals; the time past it is a gap.
pub const GAP_INTERVALS: f64 = 2.5;
/// `USAGE_MAX_BYTES`: a series file is cut to its newest half past this.
pub const USAGE_MAX_BYTES: u64 = 16 * 1024 * 1024;
pub const MACHINE_KEY: &str = "@machine";
pub const LIMITS_KEY: &str = "@limits";

#[must_use]
pub fn history_dir(meta: &Path) -> PathBuf {
    meta.join("usage-history")
}

/// Cumulative CPU time since boot.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CpuTimes {
    pub busy: f64,
    pub total: f64,
}

/// PSI "some" averages over 10 s, percent.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Psi {
    pub cpu: f64,
    pub memory: f64,
    pub memory_full: f64,
    pub io: f64,
}

/// One read of the machine; a sample needs the one before it for the CPU share.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineRaw {
    pub at: f64,
    pub cpu: CpuTimes,
    /// CPU use read directly, where there are no cumulative times to take a difference of (macOS).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_percent: Option<f64>,
    pub mem_total_kb: f64,
    pub mem_avail_kb: f64,
    pub swap_total_kb: f64,
    pub swap_free_kb: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swap_pages: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub psi: Option<Psi>,
    /// GPU use, 0-100, where one can be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_percent: Option<f64>,
}

/// `cpu  user nice system idle iowait irq softirq steal ...` of /proc/stat.
#[must_use]
pub fn parse_proc_stat(text: &str) -> Option<CpuTimes> {
    let line = text.lines().find(|item| item.starts_with("cpu "))?;
    let file: Vec<f64> = line
        .split_whitespace()
        .skip(1)
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    if file.len() < 4 {
        return None;
    }
    let idle = file.get(3).copied().unwrap_or(0.0) + file.get(4).copied().unwrap_or(0.0);
    // guest time is already inside user and nice
    let total: f64 = file.iter().take(8).sum();
    Some(CpuTimes {
        busy: total - idle,
        total,
    })
}

/// One `Key:   value kB` line of /proc/meminfo.
#[must_use]
pub fn meminfo(text: &str, key: &str) -> Option<f64> {
    text.lines().find_map(|line| {
        let rest = line.strip_prefix(key)?.strip_prefix(':')?;
        rest.split_whitespace().next()?.parse().ok()
    })
}

/// `pswpin` plus `pswpout` of /proc/vmstat.
#[must_use]
pub fn parse_vmstat_swap(text: &str) -> Option<f64> {
    let get = |key: &str| {
        text.lines().find_map(|line| {
            let (name, value) = line.split_once(' ')?;
            (name == key).then(|| value.parse::<f64>().ok()).flatten()
        })
    };
    Some(get("pswpin")? + get("pswpout")?)
}

/// The avg10 of the `some` and `full` lines of one /proc/pressure file.
#[must_use]
pub fn parse_pressure(text: &str) -> Option<(f64, f64)> {
    let avg = |kind: &str| {
        text.lines().find_map(|line| {
            let rest = line.strip_prefix(kind)?.strip_prefix(" avg10=")?;
            rest.split_whitespace().next()?.parse::<f64>().ok()
        })
    };
    Some((avg("some")?, avg("full").unwrap_or(0.0)))
}

fn read(path: &str) -> Option<String> {
    fs::read_to_string(path).ok()
}

/// Read the machine now from /proc; `None` off Linux.
#[must_use]
pub fn read_machine(now: f64) -> Option<MachineRaw> {
    let cpu = parse_proc_stat(&read("/proc/stat")?)?;
    let info = read("/proc/meminfo")?;
    let pressure = |name: &str| parse_pressure(&read(&format!("/proc/pressure/{name}"))?);
    let (pc, pm, pi) = (pressure("cpu"), pressure("memory"), pressure("io"));
    Some(MachineRaw {
        at: now,
        cpu,
        cpu_percent: None,
        mem_total_kb: meminfo(&info, "MemTotal")?,
        mem_avail_kb: meminfo(&info, "MemAvailable")?,
        swap_total_kb: meminfo(&info, "SwapTotal").unwrap_or(0.0),
        swap_free_kb: meminfo(&info, "SwapFree").unwrap_or(0.0),
        swap_pages: read("/proc/vmstat").and_then(|time| parse_vmstat_swap(&time)),
        psi: pm.map(|item| Psi {
            cpu: pc.map_or(0.0, |entry| entry.0),
            memory: item.0,
            memory_full: item.1,
            io: pi.map_or(0.0, |index| index.0),
        }),
        gpu_percent: None,
    })
}

/// The machine on macOS, shaped like a `/proc` sample; CPU is a share, not ticks.
fn read_darwin(now: f64, cores: f64, run: darwin::Run<'_>) -> Option<MachineRaw> {
    let memory = darwin::memory(run)?;

    Some(MachineRaw {
        at: now,
        cpu: CpuTimes {
            busy: 0.0,
            total: 0.0,
        },
        cpu_percent: darwin::cpu_percent(cores, run),
        mem_total_kb: memory.total_kb,
        mem_avail_kb: memory.avail_kb,
        swap_total_kb: memory.swap_total_kb,
        swap_free_kb: memory.swap_free_kb,
        swap_pages: memory.swap_pages,
        psi: None,
        gpu_percent: None,
    })
}

/// The machine sample the usage series records: `/proc` on Linux, `sysctl` and `vm_stat` on macOS. The reclaim pass
/// reads `read_machine` alone, so its machine loop stays off where there is no `/proc`.
#[must_use]
pub fn sample_machine(now: f64) -> Option<MachineRaw> {
    let (raw, gpu_percent) = if cfg!(target_os = "macos") {
        let cores = std::thread::available_parallelism()
            .ok()
            .and_then(|count| u32::try_from(count.get()).ok())
            .map_or(1.0, f64::from);
        (
            read_darwin(now, cores, &darwin::run)?,
            gpu::darwin(&darwin::run),
        )
    } else {
        (
            read_machine(now)?,
            gpu::linux(Path::new("/sys/class/drm"), &darwin::run),
        )
    };
    Some(MachineRaw { gpu_percent, ..raw })
}

/// Each process's GPU share now, where the machine reports it.
#[must_use]
pub fn sample_processes() -> Option<BTreeMap<u32, f64>> {
    ob_proc::gpu::processes(Path::new("/sys/class/drm"), &darwin::run)
}

/// The one-minute load average.
#[must_use]
pub fn load1() -> Option<f64> {
    if cfg!(target_os = "macos") {
        return darwin::load1(&darwin::run);
    }
    read("/proc/loadavg")?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// A machine sample from this read and the one before it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineSample {
    pub at: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_percent: Option<f64>,
    pub mem_used_percent: f64,
    pub mem_avail_kb: f64,
    pub mem_total_kb: f64,
    pub swap_used_percent: f64,
    /// Pages swapped in plus out per second since the last sample; `None` on a first sample.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swap_rate: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub psi: Option<Psi>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_percent: Option<f64>,
}

#[must_use]
pub fn sample_of(now: &MachineRaw, before: Option<&MachineRaw>) -> MachineSample {
    let total = before.map_or(0.0, |right| now.cpu.total - right.cpu.total);
    let cpu_percent = before
        .filter(|_| total > 0.0)
        .map(|right| (((now.cpu.busy - right.cpu.busy) / total) * 100.0).clamp(0.0, 100.0))
        .or(now.cpu_percent);
    let used = if now.mem_total_kb > 0.0 {
        (now.mem_total_kb - now.mem_avail_kb) / now.mem_total_kb * 100.0
    } else {
        0.0
    };
    let dt = before.map_or(0.0, |right| (now.at - right.at) / 1000.0);
    let swap_rate = before
        .filter(|_| dt > 0.0)
        .and_then(|right| Some((now.swap_pages? - right.swap_pages?) / dt))
        .map(|reply| reply.max(0.0));
    MachineSample {
        at: now.at,
        cpu_percent,
        swap_rate,
        mem_used_percent: used,
        mem_avail_kb: now.mem_avail_kb,
        mem_total_kb: now.mem_total_kb,
        swap_used_percent: if now.swap_total_kb > 0.0 {
            (now.swap_total_kb - now.swap_free_kb) / now.swap_total_kb * 100.0
        } else {
            0.0
        },
        psi: now.psi,
        gpu_percent: now.gpu_percent,
    }
}

/// `Math.round(n * 10^places) / 10^places`.
#[must_use]
pub fn round_to(count: f64, places: i32) -> f64 {
    let file = 10_f64.powi(places);
    round_js(count * file) / file
}

/// One workspace's (or orchestration tab's) processes at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSampleRecord {
    pub kind: &'static str,
    #[serde(serialize_with = "js_number")]
    pub at: f64,
    pub rss_kb: u64,
    #[serde(serialize_with = "js_number")]
    pub cpu: f64,
    pub procs: usize,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "opt_js")]
    pub gpu: Option<f64>,
}

/// The whole machine at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineSampleRecord {
    pub kind: &'static str,
    #[serde(serialize_with = "js_number")]
    pub at: f64,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "opt_js")]
    pub cpu: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "opt_js")]
    pub load1: Option<f64>,
    #[serde(serialize_with = "js_number")]
    pub mem_used_percent: f64,
    #[serde(serialize_with = "js_number")]
    pub mem_avail_kb: f64,
    #[serde(serialize_with = "js_number")]
    pub mem_total_kb: f64,
    #[serde(serialize_with = "js_number")]
    pub swap_used_percent: f64,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "opt_js")]
    pub psi_memory: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "opt_js")]
    pub psi_cpu: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "opt_js")]
    pub psi_io: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "opt_js")]
    pub gpu: Option<f64>,
}

/// serde's `serialize_with` hands an `Option<f64>` field by reference; generic over `Copy + Into<Option<f64>>`.
fn opt_js<Field: Copy + Into<Option<f64>>, State: serde::Serializer>(
    value: &Field,
    text: State,
) -> Result<State::Ok, State::Error> {
    match (*value).into() {
        Some(count) => js_number(&count, text),
        None => text.serialize_none(),
    }
}

/// One usage-limit window as the statusline reported it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitPoint {
    pub pct: f64,
    /// Epoch seconds.
    pub resets_at: f64,
}

/// `<meta>/limits.json`.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    #[serde(default)]
    pub at: f64,
    pub five_hour: Option<LimitPoint>,
    pub weekly: Option<LimitPoint>,
}

#[must_use]
pub fn read_limits(meta: &Path) -> Option<Limits> {
    serde_json::from_str(&fs::read_to_string(meta.join("limits.json")).ok()?).ok()
}

/// A limit-sample record.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitSampleRecord {
    pub kind: &'static str,
    #[serde(serialize_with = "js_number")]
    pub at: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub five_hour: Option<LimitPointOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weekly: Option<LimitPointOut>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitPointOut {
    #[serde(serialize_with = "js_number")]
    pub pct: f64,
    #[serde(serialize_with = "js_number")]
    pub resets_at: f64,
}

/// Whether a record is due: none yet, or a full interval has passed (less half a pass, so a pass that lands early still records).
#[must_use]
pub fn record_due(last_at: Option<f64>, now: f64, interval_ms: f64, pass_ms: f64) -> bool {
    last_at.is_none_or(|at| now < at || now - at >= interval_ms - pass_ms / 2.0)
}

/// The records of a snapshot: one per workspace or orchestration group that has processes.
#[must_use]
pub fn workspace_records(snapshot: &usage::Snapshot) -> Vec<(String, UsageSampleRecord)> {
    snapshot
        .groups
        .iter()
        .filter(|guard| matches!(guard.kind, GroupKind::Workspace | GroupKind::Orchestration))
        .map(|guard| {
            (
                guard.name.clone(),
                UsageSampleRecord {
                    kind: "usage-sample",
                    at: snapshot.at,
                    rss_kb: guard.rss_kb,
                    cpu: round_to(guard.cpu_percent, 1),
                    procs: guard.procs,
                    gpu: guard.gpu_percent.map(|item| round_to(item, 1)),
                },
            )
        })
        .collect()
}

#[must_use]
pub fn machine_record(sample: &MachineSample, load1: Option<f64>) -> MachineSampleRecord {
    MachineSampleRecord {
        kind: "machine-sample",
        at: sample.at,
        cpu: sample.cpu_percent.map(|item| round_to(item, 1)),
        load1: load1.map(|line| round_to(line, 2)),
        mem_used_percent: round_to(sample.mem_used_percent, 1),
        mem_avail_kb: round_js(sample.mem_avail_kb),
        mem_total_kb: round_js(sample.mem_total_kb),
        swap_used_percent: round_to(sample.swap_used_percent, 1),
        psi_memory: sample.psi.map(|entry| round_to(entry.memory, 1)),
        psi_cpu: sample.psi.map(|entry| round_to(entry.cpu, 1)),
        psi_io: sample.psi.map(|entry| round_to(entry.io, 1)),
        gpu: sample.gpu_percent.map(|item| round_to(item, 1)),
    }
}

/// The record for the limits the statusline last wrote: none when they are missing, older than `max_age_ms` or hold no
/// window still open. Stamped with the statusline's own time.
#[must_use]
pub fn limit_record(
    limits: Option<&Limits>,
    now: f64,
    max_age_ms: f64,
) -> Option<LimitSampleRecord> {
    let line =
        limits.filter(|line| line.at > 0.0 && line.at <= now && now - line.at <= max_age_ms)?;
    let open = |item: Option<LimitPoint>| {
        item.filter(|item| item.resets_at * 1000.0 > line.at)
            .map(|item| LimitPointOut {
                pct: round_to(item.pct, 1),
                resets_at: round_js(item.resets_at),
            })
    };
    let (five_hour, weekly) = (open(line.five_hour), open(line.weekly));
    (five_hour.is_some() || weekly.is_some()).then_some(LimitSampleRecord {
        kind: "limit-sample",
        at: line.at,
        five_hour,
        weekly,
    })
}

/// The CPU baseline for the next record: kept only while it is recent enough to average over.
#[must_use]
pub fn baseline_for(
    before: Option<&MachineRaw>,
    now: f64,
    interval_ms: f64,
) -> Option<&MachineRaw> {
    before.filter(|right| now > right.at && now - right.at <= interval_ms * GAP_INTERVALS)
}

/// What the last record left behind (`<meta>/usage-record.json`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordState {
    pub at: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<MachineRaw>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits_at: Option<f64>,
}

/// Append one JSON line to `<dir>/<key>.jsonl`, cutting the file to its newest half past `max_bytes`.
///
/// # Errors
///
/// Returns `Err` when the directory cannot be created, the record cannot be serialised, or the file cannot be written, read or trimmed.
pub fn append(
    dir: &Path,
    key: &str,
    record: &impl Serialize,
    max_bytes: u64,
) -> std::io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let path = file_for(dir, key);
    let mut line = serde_json::to_string(record)?;
    line.push('\n');
    fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(&path)?
        .write_all(line.as_bytes())?;
    if fs::metadata(&path)?.len() > max_bytes {
        ob_fs::cut_to_newest_half(&path)?;
    }
    Ok(())
}

/// Everything a record needs from outside, injectable for tests.
pub struct RecordDeps<'a> {
    pub meta: &'a Path,
    pub interval_ms: f64,
    pub read_machine: &'a dyn Fn(f64) -> Option<MachineRaw>,
    pub load1: &'a dyn Fn() -> Option<f64>,
    pub limits: &'a dyn Fn() -> Option<Limits>,
}

impl std::fmt::Debug for RecordDeps<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("RecordDeps")
            .field("interval_ms", &self.interval_ms)
            .finish_non_exhaustive()
    }
}

fn write_state(file: &Path, state: &RecordState) -> std::io::Result<()> {
    let text = format!("{}\n", serde_json::to_string(state)?);
    ob_fs::write_atomic_mode(file, text.as_bytes(), 0o600).map_err(Into::into)
}

/// Append this snapshot's samples when an interval has passed since the last. Returns whether it did.
///
/// # Errors
///
/// Returns `Err` when the state file or a record cannot be written.
pub fn record_usage(snapshot: &usage::Snapshot, deps: &RecordDeps<'_>) -> std::io::Result<bool> {
    let state_file = deps.meta.join("usage-record.json");
    let last: Option<RecordState> = fs::read_to_string(&state_file)
        .ok()
        .and_then(|time| serde_json::from_str(&time).ok());
    if !record_due(
        last.as_ref().map(|text| text.at),
        snapshot.at,
        deps.interval_ms,
        USAGE_PASS_MS,
    ) {
        return Ok(false);
    }
    let Some(raw) = (deps.read_machine)(snapshot.at) else {
        return Ok(false);
    };
    let limits = (deps.limits)();
    let limit = limit_record(
        limits.as_ref(),
        snapshot.at,
        deps.interval_ms * GAP_INTERVALS,
    );
    let fresh = limit
        .as_ref()
        .filter(|line| Some(line.at) != last.as_ref().and_then(|text| text.limits_at));
    let dir = history_dir(deps.meta);
    // state first: a failing append then loses a sample instead of repeating it every pass
    write_state(
        &state_file,
        &RecordState {
            at: snapshot.at,
            raw: Some(raw),
            limits_at: fresh
                .map(|line| line.at)
                .or_else(|| last.as_ref().and_then(|text| text.limits_at)),
        },
    )?;
    let baseline = baseline_for(
        last.as_ref().and_then(|text| text.raw.as_ref()),
        snapshot.at,
        deps.interval_ms,
    );
    let sample = sample_of(&raw, baseline);
    append(
        &dir,
        MACHINE_KEY,
        &machine_record(&sample, (deps.load1)()),
        USAGE_MAX_BYTES,
    )?;
    if let Some(line) = fresh {
        append(&dir, LIMITS_KEY, line, USAGE_MAX_BYTES)?;
    }
    for (ws, rec) in workspace_records(snapshot) {
        append(&dir, &ws, &rec, USAGE_MAX_BYTES)?;
    }
    Ok(true)
}

/// The recording interval: `perf.usage-interval-seconds` of the root config (60 s by default), never under a pass.
#[must_use]
pub fn interval_ms(root: &Path, vocabulary: Vocabulary) -> f64 {
    let configured = ob_config::load_root_layers(&root.join("config.yml"), vocabulary)
        .ok()
        .and_then(|line| {
            line.to_json()
                .get("perf")?
                .get("usageIntervalSeconds")?
                .as_f64()
        })
        .unwrap_or(60.0);
    (configured * 1000.0).max(USAGE_PASS_MS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_history::record::Record;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn raw(at: f64, busy: f64, total: f64) -> MachineRaw {
        MachineRaw {
            cpu_percent: None,
            at,
            cpu: CpuTimes { busy, total },
            mem_total_kb: 1000.0,
            mem_avail_kb: 250.0,
            swap_total_kb: 100.0,
            swap_free_kb: 75.0,
            swap_pages: None,
            gpu_percent: None,
            psi: Some(Psi {
                cpu: 1.04,
                memory: 2.26,
                memory_full: 0.0,
                io: 0.0,
            }),
        }
    }

    #[test]
    fn proc_stat_counts_idle_and_iowait_as_idle_and_ignores_guest() {
        let text = "cpu  100 10 50 800 40 5 5 0 99 99\ncpu0 1 1 1 1 1 1 1 1\n";

        assert_eq!(
            parse_proc_stat(text),
            Some(CpuTimes {
                busy: 170.0,
                total: 1010.0
            })
        );
        assert_eq!(parse_proc_stat("cpu  1 2 3\n"), None);
        assert_eq!(parse_proc_stat("intr 1\n"), None);
    }

    #[test]
    fn kernel_text_parsers() {
        let info = "MemTotal:       16000 kB\nMemAvailable:    4000 kB\nSwapTotal: 0 kB\n";

        assert_eq!(meminfo(info, "MemTotal"), Some(16000.0));
        assert_eq!(meminfo(info, "MemAvail"), None);
        assert_eq!(parse_vmstat_swap("pswpin 5\npswpout 7\n"), Some(12.0));
        assert_eq!(parse_vmstat_swap("pswpin 5\n"), None);
        assert_eq!(
            parse_pressure(
                "some avg10=1.50 avg60=0 avg300=0 total=1\nfull avg10=0.25 avg60=0 avg300=0 total=1\n"
            ),
            Some((1.5, 0.25))
        );
        assert_eq!(
            parse_pressure("some avg10=3.00 avg60=0 avg300=0 total=1\n"),
            Some((3.0, 0.0))
        );
    }

    #[test]
    fn cpu_share_needs_a_baseline_and_is_clamped() {
        let before = raw(0.0, 100.0, 1000.0);
        let now = raw(10_000.0, 150.0, 1100.0);

        assert_eq!(sample_of(&now, None).cpu_percent, None);
        assert_eq!(sample_of(&now, Some(&before)).cpu_percent, Some(50.0));
        assert_eq!(sample_of(&before, Some(&before)).cpu_percent, None);
        let text = sample_of(&now, None);
        assert_eq!(
            (text.mem_used_percent, text.swap_used_percent),
            (75.0, 25.0)
        );
    }

    #[test]
    fn machine_record_matches_the_ts_json() {
        let sample = sample_of(&raw(5_000.0, 150.0, 1100.0), Some(&raw(0.0, 100.0, 1000.0)));

        let json = serde_json::to_string(&machine_record(&sample, Some(0.456))).unwrap();

        assert_eq!(
            json,
            r#"{"kind":"machine-sample","at":5000,"cpu":50,"load1":0.46,"memUsedPercent":75,"memAvailKb":250,"memTotalKb":1000,"swapUsedPercent":25,"psiMemory":2.3,"psiCpu":1,"psiIo":0}"#
        );
    }

    #[test]
    fn a_gpu_reading_is_recorded_and_none_is_left_out() {
        let read = MachineRaw {
            gpu_percent: Some(7.25),
            ..raw(5_000.0, 150.0, 1100.0)
        };

        let with = serde_json::to_value(machine_record(&sample_of(&read, None), None)).unwrap();
        let without =
            serde_json::to_value(machine_record(&sample_of(&raw(1.0, 1.0, 2.0), None), None))
                .unwrap();

        assert_eq!(with["gpu"], serde_json::json!(7.3));
        assert_eq!(without.get("gpu"), None);
    }

    #[rstest]
    #[case::none_yet(None, 100.0, true)]
    #[case::clock_went_back(Some(200.0), 100.0, true)]
    #[case::early_inside_half_a_pass(Some(0.0), 55_000.0, true)]
    #[case::too_soon(Some(0.0), 54_000.0, false)]
    fn record_is_due(#[case] last: Option<f64>, #[case] now: f64, #[case] want: bool) {
        assert_eq!(record_due(last, now, 60_000.0, USAGE_PASS_MS), want);
    }

    #[rstest]
    #[case::fresh_open(Limits { at: 1000.0, five_hour: Some(LimitPoint { pct: 42.46, resets_at: 5.4 }), weekly: None }, 2000.0, true)]
    #[case::stale(Limits { at: 1000.0, five_hour: Some(LimitPoint { pct: 1.0, resets_at: 5.0 }), weekly: None }, 1_000_000.0, false)]
    #[case::window_already_over(Limits { at: 9000.0, five_hour: Some(LimitPoint { pct: 1.0, resets_at: 8.0 }), weekly: None }, 9500.0, false)]
    #[case::newer_than_now(Limits { at: 3000.0, five_hour: Some(LimitPoint { pct: 1.0, resets_at: 5.0 }), weekly: None }, 2000.0, false)]
    fn limit_record_keeps_open_recent_windows(
        #[case] limits: Limits,
        #[case] now: f64,
        #[case] some: bool,
    ) {
        assert_eq!(limit_record(Some(&limits), now, 150_000.0).is_some(), some);
    }

    #[test]
    fn limit_record_rounds_like_ts() {
        let line = Limits {
            at: 1000.0,
            five_hour: Some(LimitPoint {
                pct: 42.46,
                resets_at: 5.4,
            }),
            weekly: None,
        };

        let json =
            serde_json::to_string(&limit_record(Some(&line), 2000.0, 150_000.0).unwrap()).unwrap();

        assert_eq!(
            json,
            r#"{"kind":"limit-sample","at":1000,"fiveHour":{"pct":42.5,"resetsAt":5}}"#
        );
    }

    fn snapshot(at: f64) -> usage::Snapshot {
        let group = |name: &str, kind| usage::Group {
            name: name.to_owned(),
            kind,
            cpu_percent: 12.34,
            gpu_percent: None,
            rss_kb: 2048,
            procs: 3,
            roots: vec![],
            subagents: vec![],
        };
        usage::Snapshot {
            at,
            groups: vec![
                group("ws1", GroupKind::Workspace),
                group("tab", GroupKind::Orchestration),
                group("srv", GroupKind::Server),
            ],
            cpu_seconds: BTreeMap::new(),
        }
    }

    #[test]
    fn a_due_pass_appends_machine_and_workspace_lines_once_per_interval() {
        let dir = tempfile::tempdir().unwrap();
        let machine = |at| Some(raw(at, 100.0, 1000.0));
        let deps = RecordDeps {
            meta: dir.path(),
            interval_ms: 60_000.0,
            read_machine: &machine,
            load1: &|| Some(1.0),
            limits: &|| None,
        };

        assert!(record_usage(&snapshot(100_000.0), &deps).unwrap());
        assert!(!record_usage(&snapshot(110_000.0), &deps).unwrap());
        assert!(record_usage(&snapshot(160_000.0), &deps).unwrap());

        let hist = history_dir(dir.path());
        let lines = |name: &str| fs::read_to_string(hist.join(name)).unwrap().lines().count();
        assert_eq!(
            (
                lines("@machine.jsonl"),
                lines("ws1.jsonl"),
                lines("tab.jsonl")
            ),
            (2, 2, 2)
        );
        assert!(!hist.join("srv.jsonl").exists());
        assert_eq!(
            fs::read_to_string(hist.join("ws1.jsonl"))
                .unwrap()
                .lines()
                .next()
                .unwrap(),
            r#"{"kind":"usage-sample","at":100000,"rssKb":2048,"cpu":12.3,"procs":3}"#
        );
    }

    #[test]
    fn a_limits_file_is_recorded_once_until_it_changes() {
        let dir = tempfile::tempdir().unwrap();
        let machine = |at| Some(raw(at, 1.0, 2.0));
        let limits = || {
            Some(Limits {
                at: 99_000.0,
                five_hour: Some(LimitPoint {
                    pct: 10.0,
                    resets_at: 1.0e9,
                }),
                weekly: None,
            })
        };
        let deps = RecordDeps {
            meta: dir.path(),
            interval_ms: 60_000.0,
            read_machine: &machine,
            load1: &|| None,
            limits: &limits,
        };

        record_usage(&snapshot(100_000.0), &deps).unwrap();
        record_usage(&snapshot(160_000.0), &deps).unwrap();

        let num = fs::read_to_string(history_dir(dir.path()).join("@limits.jsonl"))
            .unwrap()
            .lines()
            .count();
        assert_eq!(num, 1);
    }

    #[test]
    fn an_unreadable_machine_records_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let deps = RecordDeps {
            meta: dir.path(),
            interval_ms: 60_000.0,
            read_machine: &|_| None,
            load1: &|| None,
            limits: &|| None,
        };

        assert!(!record_usage(&snapshot(1.0), &deps).unwrap());
        assert!(!history_dir(dir.path()).exists());
    }

    #[test]
    fn a_file_past_its_cap_is_cut_to_its_newest_half() {
        let dir = tempfile::tempdir().unwrap();
        for num in 0..6 {
            append(dir.path(), "ws", &serde_json::json!({ "n": num }), 40).unwrap();
        }

        let text = fs::read_to_string(dir.path().join("ws.jsonl")).unwrap();

        assert_eq!(text.lines().last(), Some(r#"{"n":5}"#));
        assert!(text.lines().count() < 6);
    }

    #[test]
    fn the_interval_comes_from_the_root_config_and_never_undercuts_a_pass() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            interval_ms(dir.path(), ob_provider_all::PROVIDERS.vocabulary()).to_bits(),
            60_000.0_f64.to_bits()
        );

        fs::write(
            dir.path().join("config.yml"),
            "perf:\n  usage-interval-seconds: 5\n",
        )
        .unwrap();
        assert_eq!(
            interval_ms(dir.path(), ob_provider_all::PROVIDERS.vocabulary()).to_bits(),
            10_000.0_f64.to_bits()
        );

        fs::write(
            dir.path().join("config.yml"),
            "perf:\n  usage-interval-seconds: 120\n",
        )
        .unwrap();
        assert_eq!(
            interval_ms(dir.path(), ob_provider_all::PROVIDERS.vocabulary()).to_bits(),
            120_000.0_f64.to_bits()
        );
    }

    fn read_back(record: &impl Serialize) -> Record {
        let line = serde_json::to_string(record).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "the reader holds whole numbers as exact floats"
    )]
    fn a_workspace_sample_is_read_back() {
        let mut snapshot = snapshot(100_000.0);
        snapshot.groups[0].gpu_percent = Some(7.25);
        let (_, sample) = workspace_records(&snapshot).remove(0);
        let Record::UsageSample(row) = read_back(&sample) else {
            panic!("not read as a usage sample");
        };

        assert_eq!(
            [row.at, row.rss_kb, row.cpu, row.procs],
            [100_000.0, 2048.0, 12.3, 3.0]
        );
        assert_eq!(row.gpu, Some(7.3));
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "the reader holds whole numbers as exact floats"
    )]
    fn a_machine_sample_is_read_back() {
        let read = MachineRaw {
            gpu_percent: Some(7.25),
            ..raw(5_000.0, 150.0, 1100.0)
        };
        let sample = sample_of(&read, Some(&raw(0.0, 100.0, 1000.0)));
        let Record::MachineSample(row) = read_back(&machine_record(&sample, Some(0.456))) else {
            panic!("not read as a machine sample");
        };

        assert_eq!([row.at, row.mem_used_percent], [5000.0, 75.0]);
        assert_eq!([row.mem_avail_kb, row.mem_total_kb], [250.0, 1000.0]);
        assert_eq!(row.swap_used_percent, 25.0);
        assert_eq!(
            [row.cpu, row.load1, row.gpu],
            [Some(50.0), Some(0.46), Some(7.3)]
        );
        assert_eq!(
            [row.psi_memory, row.psi_cpu, row.psi_io],
            [Some(2.3), Some(1.0), Some(0.0)]
        );
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "the reader holds whole numbers as exact floats"
    )]
    fn a_limit_sample_is_read_back() {
        let window = |pct, resets_at| Some(LimitPoint { pct, resets_at });
        let limits = Limits {
            at: 1000.0,
            five_hour: window(42.46, 5.4),
            weekly: window(10.0, 8.0),
        };
        let sample = limit_record(Some(&limits), 2000.0, 150_000.0).unwrap();
        let Record::LimitSample(row) = read_back(&sample) else {
            panic!("not read as a limit sample");
        };
        let window = |point: Option<ob_history::record::LimitPoint>| {
            point.map(|point| [point.pct, point.resets_at])
        };

        assert_eq!(row.at, 1000.0);
        assert_eq!(window(row.five_hour), Some([42.5, 5.0]));
        assert_eq!(window(row.weekly), Some([10.0, 8.0]));
    }
}
