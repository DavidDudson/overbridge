//! The machine's GPU use, from what a platform reports without root: amdgpu's `gpu_busy_percent`, `nvidia-smi`,
//! and `ioreg` on macOS. A GPU nothing here can read is no reading, never a failure.

use std::fs;
use std::path::Path;

use crate::machine_darwin::Run;

const NVIDIA: &str = "0x10de";

/// The busiest readable GPU's use on Linux, 0-100. `drm` is `/sys/class/drm`.
pub(crate) fn linux(drm: &Path, run: Run<'_>) -> Option<f64> {
    let devices: Vec<_> = fs::read_dir(drm)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| card(&entry.file_name().to_string_lossy()))
        .map(|entry| entry.path().join("device"))
        .collect();
    let read = |device: &Path, file: &str| {
        fs::read_to_string(device.join(file))
            .ok()
            .map(|text| text.trim().to_owned())
    };
    let sysfs = devices
        .iter()
        .filter_map(|device| read(device, "gpu_busy_percent")?.parse::<f64>().ok());
    let (asleep, awake): (Vec<_>, Vec<_>) = devices
        .iter()
        .filter(|device| read(device, "vendor").as_deref() == Some(NVIDIA))
        .partition(|device| read(device, "power/runtime_status").as_deref() == Some("suspended"));
    let nvidia = match (awake.is_empty(), asleep.is_empty()) {
        // `nvidia-smi` would wake a suspended GPU, which is idle anyway; beside another vendor's GPU that nothing
        // reads, its 0 would pass for the machine's use
        (true, false) => (asleep.len() == devices.len()).then_some(0.0),
        (true, true) => None,
        (false, _) => {
            // naming the awake cards keeps the query off a suspended one
            let ids: Vec<_> = awake
                .iter()
                .filter(|_| !asleep.is_empty())
                .filter_map(|device| {
                    read(device, "uevent")?
                        .lines()
                        .find_map(|line| line.strip_prefix("PCI_SLOT_NAME=").map(str::to_owned))
                })
                .collect();
            let id = format!("--id={}", ids.join(","));
            let mut args = vec![
                "--query-gpu=utilization.gpu",
                "--format=csv,noheader,nounits",
            ];
            args.extend((!ids.is_empty()).then_some(id.as_str()));

            run("nvidia-smi", &args)
                .and_then(|text| busiest(text.lines().filter_map(|line| line.trim().parse().ok())))
        }
    };

    busiest(sysfs.chain(nvidia))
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
