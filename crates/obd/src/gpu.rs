//! The machine's GPU use, from what a platform reports without root: amdgpu's `gpu_busy_percent`, `nvidia-smi`,
//! and `ioreg` on macOS. A GPU nothing here can read is no reading, never a failure.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::machine_darwin::Run;

const NVIDIA: &str = "0x10de";

/// The busiest readable GPU's use on Linux, 0-100. `drm` is `/sys/class/drm`.
pub(crate) fn linux(drm: &Path, run: Run<'_>) -> Option<f64> {
    let devices: Vec<_> = cards(drm).collect();
    let sysfs = devices
        .iter()
        .filter_map(|device| read(device, "gpu_busy_percent")?.parse::<f64>().ok());
    let (asleep, awake): (Vec<_>, Vec<_>) = devices
        .iter()
        .filter(|device| nvidia(device))
        .partition(|device| suspended(device));
    let green = match (awake.is_empty(), asleep.is_empty()) {
        // `nvidia-smi` would wake a suspended GPU, which is idle anyway; beside another vendor's GPU that nothing
        // reads, its 0 would pass for the machine's use
        (true, false) => (asleep.len() == devices.len()).then_some(0.0),
        (true, true) => None,
        (false, _) => {
            let id = naming(&awake, !asleep.is_empty());
            let mut args = vec![
                "--query-gpu=utilization.gpu",
                "--format=csv,noheader,nounits",
            ];
            args.extend(id.as_deref());

            run("nvidia-smi", &args)
                .and_then(|text| busiest(text.lines().filter_map(|line| line.trim().parse().ok())))
        }
    };

    busiest(sysfs.chain(green))
}

/// Each process's share of the NVIDIA GPUs on Linux, summed over them; none when they cannot say, so no process
/// shows a GPU figure. No other driver reports processes without scanning every one.
pub(crate) fn processes(drm: &Path, run: Run<'_>) -> Option<BTreeMap<u32, f64>> {
    let (asleep, awake): (Vec<_>, Vec<_>) = cards(drm)
        .filter(|device| nvidia(device))
        .partition(|device| suspended(device));
    if awake.is_empty() {
        // asleep, so nothing uses it: the same zero the machine reads, unless another GPU goes unread
        return (!asleep.is_empty() && asleep.len() == cards(drm).count()).then(BTreeMap::new);
    }
    let id = naming(&awake, !asleep.is_empty());
    let mut args = vec!["pmon", "-c", "1", "-s", "u"];
    args.extend(id.as_deref());
    let text = run("nvidia-smi", &args)?;

    Some(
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
    )
}

/// The busiest accelerator's use on macOS.
pub(crate) fn darwin(run: Run<'_>) -> Option<f64> {
    let text = run("ioreg", &["-r", "-d", "1", "-c", "IOAccelerator"])?;

    busiest(
        text.split("\"Device Utilization %\"=")
            .skip(1)
            .filter_map(|rest| {
                let digits = rest.find(|ch: char| !ch.is_ascii_digit());
                rest.get(..digits.unwrap_or(rest.len()))?.parse().ok()
            }),
    )
}

fn cards(drm: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(drm)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| card(&entry.file_name().to_string_lossy()))
        .map(|entry| entry.path().join("device"))
}

fn read(device: &Path, file: &str) -> Option<String> {
    fs::read_to_string(device.join(file))
        .ok()
        .map(|text| text.trim().to_owned())
}

fn nvidia(device: &Path) -> bool {
    read(device, "vendor").as_deref() == Some(NVIDIA)
}

/// `nvidia-smi` would wake a suspended GPU.
fn suspended(device: &Path) -> bool {
    read(device, "power/runtime_status").as_deref() == Some("suspended")
}

/// Names the awake cards to `nvidia-smi` when another is suspended, which keeps the query off it.
fn naming(awake: &[impl AsRef<Path>], any_asleep: bool) -> Option<String> {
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

fn busiest(readings: impl Iterator<Item = f64>) -> Option<f64> {
    readings
        .map(|percent| percent.clamp(0.0, 100.0))
        .reduce(f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn drm(cards: &[(&str, &[(&str, &str)])]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (card, files) in cards {
            let device = dir.path().join(card).join("device");
            fs::create_dir_all(device.join("power")).unwrap();
            for (file, text) in *files {
                fs::write(device.join(file), text).unwrap();
            }
        }
        dir
    }

    fn smi(program: &str, _: &[&str]) -> Option<String> {
        (program == "nvidia-smi").then(|| "3\n27\n".to_owned())
    }

    fn missing(_: &str, _: &[&str]) -> Option<String> {
        None
    }

    const AMD: (&str, &str) = ("gpu_busy_percent", "41\n");
    const GREEN: (&str, &str) = ("vendor", "0x10de\n");
    const INTEL: (&str, &str) = ("vendor", "0x8086\n");

    #[rstest]
    #[case::amd(&[("card0", &[AMD][..])], Some(41.0))]
    #[case::nvidia_takes_its_busiest(&[("card0", &[GREEN][..])], Some(27.0))]
    #[case::the_busiest_of_two(&[("card0", &[AMD][..]), ("card1", &[GREEN][..])], Some(41.0))]
    #[case::intel_reports_nothing(&[("card0", &[INTEL][..])], None)]
    #[case::a_connector_is_no_card(&[("card0-DP-1", &[AMD][..])], None)]
    #[case::a_suspended_nvidia_is_idle(
        &[("card0", &[GREEN, ("power/runtime_status", "suspended\n")][..])],
        Some(0.0)
    )]
    #[case::a_suspended_nvidia_beside_an_unread_gpu_is_no_reading(
        &[
            ("card0", &[INTEL][..]),
            ("card1", &[GREEN, ("power/runtime_status", "suspended\n")][..]),
        ],
        None
    )]
    fn linux_readings(#[case] cards: &[(&str, &[(&str, &str)])], #[case] want: Option<f64>) {
        assert_eq!(linux(drm(cards).path(), &smi), want);
    }

    #[test]
    fn a_query_beside_a_suspended_nvidia_names_only_the_awake_one() {
        let dir = drm(&[
            (
                "card0",
                &[GREEN, ("uevent", "PCI_SLOT_NAME=0000:01:00.0\n")][..],
            ),
            (
                "card1",
                &[
                    GREEN,
                    ("uevent", "PCI_SLOT_NAME=0000:02:00.0\n"),
                    ("power/runtime_status", "suspended\n"),
                ][..],
            ),
        ]);
        let asked = |_: &str, args: &[&str]| {
            args.contains(&"--id=0000:01:00.0")
                .then(|| "5\n".to_owned())
        };

        assert_eq!(linux(dir.path(), &asked), Some(5.0));
    }

    #[test]
    fn pmon_shares_add_up_per_process_and_a_dash_is_idle() {
        let pmon = |_: &str, _: &[&str]| {
            Some(
                "# gpu  pid  type  sm  mem\n# Idx    #  C/G    %    %\n 0  7  G  5  4\n 1  7  G  6  1\n 0  9  C  -  -\n 0  -  -  -  -\n"
                    .to_owned(),
            )
        };
        let dir = drm(&[("card0", &[GREEN][..])]);

        assert_eq!(
            processes(dir.path(), &pmon),
            Some(BTreeMap::from([(7, 11.0), (9, 0.0)]))
        );
        assert_eq!(processes(dir.path(), &missing), None);
        let asleep = drm(&[(
            "card0",
            &[GREEN, ("power/runtime_status", "suspended\n")][..],
        )]);
        assert_eq!(processes(asleep.path(), &missing), Some(BTreeMap::new()));
        assert_eq!(
            processes(drm(&[("card0", &[INTEL][..])]).path(), &pmon),
            None
        );
    }

    #[test]
    fn a_missing_tool_or_folder_is_no_reading() {
        let dir = drm(&[("card0", &[GREEN][..])]);

        assert_eq!(linux(dir.path(), &missing), None);
        assert_eq!(linux(&dir.path().join("none"), &smi), None);
        assert_eq!(darwin(&missing), None);
    }

    #[test]
    fn darwin_reads_the_busiest_accelerator() {
        let ioreg = |_: &str, _: &[&str]| {
            Some(
                r#""PerformanceStatistics" = {"Device Utilization %"=12,"Tiler Utilization %"=90}
"PerformanceStatistics" = {"Device Utilization %"=34}"#
                    .to_owned(),
            )
        };

        assert_eq!(darwin(&ioreg), Some(34.0));
    }
}
