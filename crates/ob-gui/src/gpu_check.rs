//! A loaded NVIDIA kernel module that differs from the userspace driver leaves the NVIDIA Vulkan driver with no device. GPUI then
//! renders on another GPU, and an NVIDIA compositor shows those frames black. Say so instead of opening that window.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

const LIBRARY_DIRS: [&str; 4] = [
    "run/opengl-driver/lib",
    "usr/lib",
    "usr/lib64",
    "usr/lib/x86_64-linux-gnu",
];
const LIBRARY: &str = "libGLX_nvidia.so.";
const NVIDIA_VENDOR: &str = "0x10de";

/// Why the window would be black, read under `root`. `None` with a Vulkan driver the user forced, since that one is used.
pub(crate) fn black_window(root: &Path, driver_forced: bool) -> Option<String> {
    if driver_forced || !displays_are_nvidia(&root.join("sys/class/drm")) {
        return None;
    }
    let kernel = read(&root.join("sys/module/nvidia/version"))?;
    // Any match will do: another directory or a leftover file may hold a version that nothing loads.
    let libraries: BTreeSet<String> = LIBRARY_DIRS
        .iter()
        .flat_map(|dir| library_versions(&root.join(dir)))
        .collect();
    (!libraries.is_empty() && !libraries.contains(&kernel)).then(|| {
        let library = libraries.into_iter().collect::<Vec<_>>().join(", ");
        format!(
            "the NVIDIA driver ({library}) does not match the loaded kernel module ({kernel}), so the window would be black. \
             Reboot, or set VK_DRIVER_FILES to a lavapipe ICD (lvp_icd.*.json) to render on the CPU."
        )
    })
}

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_owned())
}

fn names(dir: &Path) -> impl Iterator<Item = String> + use<> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
}

/// Full versions, not the `.0` soname link.
fn library_versions(dir: &Path) -> impl Iterator<Item = String> + use<> {
    names(dir).filter_map(|name| {
        name.strip_prefix(LIBRARY)
            .filter(|version| version.contains('.'))
            .map(str::to_owned)
    })
}

/// Every connected display hangs off an NVIDIA card. With one elsewhere the compositor may well run on that GPU.
fn displays_are_nvidia(drm: &Path) -> bool {
    let vendors: Vec<_> = names(drm)
        .filter(|name| read(&drm.join(name).join("status")).as_deref() == Some("connected"))
        .filter_map(|name| {
            let (card, _connector) = name.split_once('-')?;
            read(&drm.join(card).join("device/vendor"))
        })
        .collect();
    !vendors.is_empty() && vendors.iter().all(|vendor| vendor == NVIDIA_VENDOR)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTEL: &str = "0x8086";

    fn machine(kernel: &str, library: &str, connected: &[&str]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let put = |path: String, text: &str| {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        put("sys/module/nvidia/version".into(), kernel);
        put(format!("run/opengl-driver/lib/{LIBRARY}0"), "");
        put(format!("run/opengl-driver/lib/{LIBRARY}{library}"), "");
        for (card, vendor) in [("card1", INTEL), ("card2", NVIDIA_VENDOR)] {
            put(format!("sys/class/drm/{card}/device/vendor"), vendor);
            let status = if connected.contains(&card) {
                "connected\n"
            } else {
                "disconnected\n"
            };
            put(format!("sys/class/drm/{card}-DP-1/status"), status);
        }
        root
    }

    #[test]
    fn starts_when_any_installed_driver_matches_the_kernel_module() {
        let root = machine("615.78.08\n", "620.85.02", &["card2"]);
        let other = root.path().join("usr/lib64");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join(format!("{LIBRARY}615.78.08")), "").unwrap();
        assert_eq!(black_window(root.path(), false), None);
    }

    #[test]
    fn refuses_only_a_mismatch_that_blacks_out_the_window() {
        let cases: [(&str, &str, &[&str], bool, bool); 5] = [
            ("mismatch", "620.85.02", &["card2"], false, true),
            ("same version", "615.78.08", &["card2"], false, false),
            ("forced driver", "620.85.02", &["card2"], true, false),
            (
                "display on Intel too",
                "620.85.02",
                &["card1", "card2"],
                false,
                false,
            ),
            ("no display", "620.85.02", &[], false, false),
        ];
        for (case, library, connected, forced, refused) in cases {
            let root = machine("615.78.08\n", library, connected);
            let reason = black_window(root.path(), forced);
            assert_eq!(reason.is_some(), refused, "{case}: {reason:?}");
        }
    }
}
