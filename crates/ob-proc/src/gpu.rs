//! The NVIDIA cards under `/sys/class/drm` and each process's use of them, read without root and without waking
//! a suspended card.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::darwin::Run;

const NVIDIA: &str = "0x10de";

/// Each process's share of the NVIDIA GPUs on Linux, summed over them; none when they cannot say, so no process
/// shows a GPU figure. No other driver reports processes without scanning every one.
pub fn processes(drm: &Path, run: Run<'_>) -> Option<BTreeMap<u32, f64>> {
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
}
