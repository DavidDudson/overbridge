//! The machine on macOS, which has no `/proc`: `sysctl`, `vm_stat` and `ps`, read through an injected runner.
//! Callers branch on `cfg!(target_os = "macos")`, so this compiles and is tested on every host.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(5);
/// A daemon's `PATH` may leave out `/usr/sbin`.
const SYSCTL: &str = "/usr/sbin/sysctl";
const IOREG: &str = "/usr/sbin/ioreg";

/// Runs `program` with `args` and gives its stdout; none when it fails.
pub type Run<'a> = &'a dyn Fn(&str, &[&str]) -> Option<String>;

/// The real runner: bounded, and in the C locale so decimals keep their point.
#[must_use]
pub fn run(program: &str, args: &[&str]) -> Option<String> {
    let found = [("sysctl", SYSCTL), ("ioreg", IOREG)]
        .into_iter()
        .find(|&(name, path)| name == program && Path::new(path).exists())
        .map_or(program, |(_, path)| path);
    let mut command = Command::new(found);
    command.args(args).env("LC_ALL", "C");

    ob_spawn::capture(&mut command, LIMIT)
        .ok()
        .filter(|got| got.success)
        .map(|got| got.stdout)
}

/// Memory and swap, in KiB; `swap_pages` counts pages swapped in plus out since boot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Memory {
    pub total_kb: f64,
    pub avail_kb: f64,
    pub swap_total_kb: f64,
    pub swap_free_kb: f64,
    pub swap_pages: Option<f64>,
}

/// The page count of one `vm_stat` line.
fn pages(text: &str, key: &str) -> Option<f64> {
    text.lines().find_map(|line| {
        line.strip_prefix(key)?
            .strip_prefix(':')?
            .trim()
            .trim_end_matches('.')
            .parse()
            .ok()
    })
}

fn page_size(text: &str) -> Option<f64> {
    text.split_once("page size of ")?
        .1
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// The KiB after `<key> = ` in a `vm.swapusage` line, such as `used = 12.50M`.
fn swap_kb(line: &str, key: &str) -> Option<f64> {
    let value = line
        .split_once(&format!("{key} = "))?
        .1
        .split_whitespace()
        .next()?;
    let (number, unit) = value.split_at(value.len().checked_sub(1)?);
    let scale = match unit {
        "K" => 1.0,
        "M" => 1024.0,
        "G" => 1024.0 * 1024.0,
        _ => return None,
    };

    Some(number.parse::<f64>().ok()? * scale)
}

/// Memory now; available counts free, inactive and speculative pages. None when it cannot be read.
#[must_use]
pub fn memory(run: Run<'_>) -> Option<Memory> {
    let kernel = run("sysctl", &["-n", "hw.memsize", "vm.swapusage"])?;
    let mut lines = kernel.lines();
    let total_bytes: f64 = lines.next()?.trim().parse().ok()?;
    let swap = lines.next().unwrap_or_default();
    let vm = run("vm_stat", &[])?;
    let page = page_size(&vm)?;
    let free = pages(&vm, "Pages free")?
        + pages(&vm, "Pages inactive")?
        + pages(&vm, "Pages speculative").unwrap_or(0.0);
    let swap_total_kb = swap_kb(swap, "total").unwrap_or(0.0);

    Some(Memory {
        total_kb: total_bytes / 1024.0,
        avail_kb: free * page / 1024.0,
        swap_total_kb,
        swap_free_kb: swap_kb(swap, "free").unwrap_or(swap_total_kb),
        swap_pages: pages(&vm, "Swapins")
            .zip(pages(&vm, "Swapouts"))
            .map(|(read_in, written_out)| read_in + written_out),
    })
}

/// `ps`'s share of every process over the cores, in percent.
#[must_use]
pub fn cpu_percent(cores: f64, run: Run<'_>) -> Option<f64> {
    run("ps", &["-A", "-o", "%cpu="])
        .filter(|_| cores > 0.0)
        .map(|text| {
            let sum: f64 = text
                .lines()
                .filter_map(|line| line.trim().parse::<f64>().ok())
                .sum();
            (sum / cores).clamp(0.0, 100.0)
        })
}

/// The one-minute load average of `vm.loadavg`, printed as `{ 1.20 1.10 1.00 }`.
#[must_use]
pub fn load1(run: Run<'_>) -> Option<f64> {
    run("sysctl", &["-n", "vm.loadavg"])?
        .trim()
        .trim_start_matches('{')
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn mac(program: &str, args: &[&str]) -> Option<String> {
        let text = match (program, args.last().copied()) {
            ("sysctl", Some("vm.swapusage")) => {
                "17179869184\ntotal = 2048.00M  used = 512.00M  free = 1536.00M  (encrypted)\n"
            }
            ("sysctl", Some("vm.loadavg")) => "{ 2.50 2.00 1.50 }\n",
            ("vm_stat", _) => {
                "Mach Virtual Memory Statistics: (page size of 16384 bytes)\n\
                 Pages free:                               1000.\n\
                 Pages active:                             9000.\n\
                 Pages inactive:                           2000.\n\
                 Pages speculative:                        1000.\n\
                 Swapins:                                    30.\n\
                 Swapouts:                                   12.\n"
            }
            ("ps", _) => " 50.0\n150.0\n  0.0\n",
            _ => return None,
        };
        Some(text.to_owned())
    }

    #[test]
    fn a_mac_reads_memory_swap_cpu_and_load() {
        assert_eq!(
            (memory(&mac), cpu_percent(8.0, &mac), load1(&mac)),
            (
                Some(Memory {
                    total_kb: 16_777_216.0,
                    avail_kb: 64_000.0,
                    swap_total_kb: 2_097_152.0,
                    swap_free_kb: 1_572_864.0,
                    swap_pages: Some(42.0),
                }),
                Some(25.0),
                Some(2.5)
            )
        );
    }

    #[test]
    fn a_failed_command_reads_nothing() {
        let none = |_: &str, _: &[&str]| None;

        assert_eq!(
            (memory(&none), cpu_percent(8.0, &none), load1(&none)),
            (None, None, None)
        );
    }
}
