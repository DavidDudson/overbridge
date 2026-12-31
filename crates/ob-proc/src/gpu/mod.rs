//! The cards under `/sys/class/drm` and each process's use of the GPUs, read without root and without waking a
//! suspended card.

mod engines;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use crate::darwin::Run;

const NVIDIA: &str = "0x10de";
const AMD: &str = "0x1002";
/// How long engine time is counted for, as long as `nvidia-smi pmon` samples.
const WINDOW: Duration = Duration::from_secs(1);

/// What the per-process reading is taken from.
struct Source<'a> {
    drm: &'a Path,
    proc: &'a Path,
    macos: bool,
    run: Run<'a>,
    /// Waits, then gives the time since the first reading started.
    wait: &'a dyn Fn() -> Duration,
}

/// Each process's share of the GPUs, summed over them; none where nothing can say, so no process shows a GPU figure.
///
/// NVIDIA on Linux, amdgpu, and Apple's GPU on macOS report processes. Reading the last two takes a second.
pub fn processes(drm: &Path, run: Run<'_>) -> Option<BTreeMap<u32, f64>> {
    let started = Instant::now();

    read_processes(&Source {
        drm,
        proc: Path::new("/proc"),
        macos: cfg!(target_os = "macos"),
        run,
        wait: &move || {
            thread::park_timeout(WINDOW);
            started.elapsed()
        },
    })
}

fn read_processes(source: &Source<'_>) -> Option<BTreeMap<u32, f64>> {
    // first, so the window starts with the first reading
    let counted = counted(source);
    // a card that fails to answer would leave its processes at 0
    let green = nvidia_processes(source.drm, source.run).ok()?;

    match (green, counted) {
        (Some(green), Some(counted)) => {
            Some(counted.into_iter().fold(green, |mut shares, (pid, share)| {
                *shares.entry(pid).or_insert(0.0) += share;
                shares
            }))
        }
        (green, counted) => green.or(counted),
    }
}

/// The drivers that count each client's engine time; none where no client's can be read.
fn counted(source: &Source<'_>) -> Option<BTreeMap<u32, f64>> {
    if !source.macos && !cards(source.drm).any(|card| amd(&card)) {
        return None;
    }
    let read = || {
        if source.macos {
            let args = ["-r", "-w0", "-c", "AGXDeviceUserClient"];
            (source.run)("ioreg", &args).map_or_default(|text| engines::ioreg(&text))
        } else {
            engines::fdinfo(source.proc)
        }
    };
    let before = read();
    if before.is_empty() {
        return None;
    }
    let window = (source.wait)();

    Some(engines::shares(&before, &read(), window))
}

/// The open driver, which has no `nvidia-smi` to ask.
fn nouveau(device: &Path) -> bool {
    read(device, "uevent").is_some_and(|text| text.lines().any(|line| line == "DRIVER=nouveau"))
}

/// An awake NVIDIA card that `nvidia-smi` could not read.
struct Unread;

fn nvidia_processes(drm: &Path, run: Run<'_>) -> Result<Option<BTreeMap<u32, f64>>, Unread> {
    let (asleep, awake): (Vec<_>, Vec<_>) = cards(drm)
        .filter(|device| nvidia(device) && !nouveau(device))
        .partition(|device| suspended(device));
    if awake.is_empty() {
        // asleep, so nothing uses it: the same zero the machine reads, unless another GPU goes unread
        let idle = !asleep.is_empty() && asleep.len() == cards(drm).count();
        return Ok(idle.then(BTreeMap::new));
    }
    let id = naming(&awake, !asleep.is_empty());
    let mut args = vec!["pmon", "-c", "1", "-s", "u"];
    args.extend(id.as_deref());
    let text = run("nvidia-smi", &args).ok_or(Unread)?;

    Ok(Some(
        text.lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| {
                let mut columns = line.split_whitespace().skip(1);
                let pid: u32 = columns.next()?.parse().ok()?;
                // `-` is no use in the interval
                let percent = columns.nth(1)?.parse().unwrap_or(0.0);
                Some((pid, percent))
            })
            .fold(BTreeMap::new(), |mut shares, (pid, percent)| {
                *shares.entry(pid).or_insert(0.0) += percent;
                shares
            }),
    ))
}

/// The device folder of each card under `drm`.
pub fn cards(drm: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(drm)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| card(&entry.file_name().to_string_lossy()))
        .map(|entry| entry.path().join("device"))
}

/// A trimmed attribute of a card.
#[must_use]
pub fn read(device: &Path, file: &str) -> Option<String> {
    fs::read_to_string(device.join(file))
        .ok()
        .map(|text| text.trim().to_owned())
}

#[must_use]
pub fn nvidia(device: &Path) -> bool {
    read(device, "vendor").as_deref() == Some(NVIDIA)
}

#[must_use]
pub fn amd(device: &Path) -> bool {
    read(device, "vendor").as_deref() == Some(AMD)
}

/// `nvidia-smi` would wake a suspended GPU.
#[must_use]
pub fn suspended(device: &Path) -> bool {
    read(device, "power/runtime_status").as_deref() == Some("suspended")
}

/// Names the awake cards to `nvidia-smi` when another is suspended, which keeps the query off it.
#[must_use]
pub fn naming(awake: &[impl AsRef<Path>], any_asleep: bool) -> Option<String> {
    let ids: Vec<_> = awake
        .iter()
        .filter(|_| any_asleep)
        .filter_map(|device| {
            read(device.as_ref(), "uevent")?
                .lines()
                .find_map(|line| line.strip_prefix("PCI_SLOT_NAME=").map(str::to_owned))
        })
        .collect();
    (!ids.is_empty()).then(|| format!("--id={}", ids.join(",")))
}

/// `card0`, not a connector such as `card0-DP-1`.
fn card(name: &str) -> bool {
    name.strip_prefix("card").is_some_and(|number| {
        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn drm(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let device = dir.path().join("card0").join("device");
        fs::create_dir_all(device.join("power")).unwrap();
        for (file, text) in files {
            fs::write(device.join(file), text).unwrap();
        }
        dir
    }

    fn missing(_: &str, _: &[&str]) -> Option<String> {
        None
    }

    const GREEN: (&str, &str) = ("vendor", "0x10de\n");
    const INTEL: (&str, &str) = ("vendor", "0x8086\n");

    #[test]
    fn pmon_shares_add_up_per_process_and_a_dash_is_idle() {
        let pmon = |_: &str, _: &[&str]| {
            Some(
                "# gpu  pid  type  sm  mem\n# Idx    #  C/G    %    %\n 0  7  G  5  4\n 1  7  G  6  1\n 0  9  C  -  -\n 0  -  -  -  -\n"
                    .to_owned(),
            )
        };
        let dir = drm(&[GREEN]);

        assert_eq!(
            processes(dir.path(), &pmon),
            Some(BTreeMap::from([(7, 11.0), (9, 0.0)]))
        );
        assert_eq!(processes(dir.path(), &missing), None);
        let asleep = drm(&[GREEN, ("power/runtime_status", "suspended\n")]);
        assert_eq!(processes(asleep.path(), &missing), Some(BTreeMap::new()));
        assert_eq!(processes(drm(&[INTEL]).path(), &pmon), None);
    }

    const RED: (&str, &str) = ("vendor", "0x1002\n");

    /// A `/proc` where process 7 holds one amdgpu client that has run for `ns`.
    fn client(proc: &Path, ns: u64) {
        let dir = proc.join("7");
        fs::create_dir_all(dir.join("fd")).unwrap();
        fs::create_dir_all(dir.join("fdinfo")).unwrap();
        if !dir.join("fd/3").is_symlink() {
            std::os::unix::fs::symlink("/dev/dri/renderD128", dir.join("fd/3")).unwrap();
        }
        let text = format!(
            "drm-driver:\tamdgpu\ndrm-client-id:\t1\ndrm-pdev:\t0000:03:00.0\ndrm-engine-gfx:\t{ns} ns\n"
        );
        fs::write(dir.join("fdinfo/3"), text).unwrap();
    }

    #[test]
    fn macos_reads_the_registry_and_shows_nothing_without_engine_time() {
        let none = drm(&[]);
        let registry = |_: &str, _: &[&str]| {
            Some(
                r#"+-o AGXDeviceUserClient  <class AGXDeviceUserClient, id 0x1>
  "IOUserClientCreator" = "pid 7, app"
  "AppUsage" = ({"accumulatedGPUTime"=5})"#
                    .to_owned(),
            )
        };
        let second = || Duration::from_secs(1);
        let mac = |run| {
            read_processes(&Source {
                drm: none.path(),
                proc: none.path(),
                macos: true,
                run,
                wait: &second,
            })
        };

        assert_eq!(mac(&registry), Some(BTreeMap::from([(7, 0.0)])));
        assert_eq!(mac(&missing), None);
    }

    #[test]
    fn amdgpu_shares_are_the_engine_time_gained_over_the_window() {
        let dir = drm(&[RED]);
        let proc = tempfile::tempdir().unwrap();
        let wait = || {
            client(proc.path(), 500_000_000);
            Duration::from_secs(2)
        };
        let source = Source {
            drm: dir.path(),
            proc: proc.path(),
            macos: false,
            run: &missing,
            wait: &wait,
        };

        assert_eq!(read_processes(&source), None);
        client(proc.path(), 0);
        assert_eq!(read_processes(&source), Some(BTreeMap::from([(7, 25.0)])));

        // a forked child holds the same client
        client(proc.path(), 0);
        let fork = proc.path().join("8");
        fs::create_dir_all(fork.join("fd")).unwrap();
        fs::create_dir_all(fork.join("fdinfo")).unwrap();
        std::os::unix::fs::symlink("/dev/dri/renderD128", fork.join("fd/3")).unwrap();
        fs::copy(proc.path().join("7/fdinfo/3"), fork.join("fdinfo/3")).unwrap();
        fs::write(fork.join("status"), "PPid:\t7\n").unwrap();
        assert_eq!(read_processes(&source), Some(BTreeMap::from([(7, 25.0)])));

        // an NVIDIA card beside it that does not answer
        let green = dir.path().join("card1").join("device");
        fs::create_dir_all(&green).unwrap();
        fs::write(green.join("vendor"), GREEN.1).unwrap();
        assert_eq!(read_processes(&source), None);
        fs::write(green.join("uevent"), "DRIVER=nouveau\n").unwrap();
        client(proc.path(), 0);
        assert_eq!(read_processes(&source), Some(BTreeMap::from([(7, 25.0)])));
    }
}
