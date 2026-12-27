//! The machine sample on macOS, which has no `/proc`: `sysctl`, `vm_stat` and `ps`, read through an injected runner.

use std::process::Command;
use std::time::Duration;

use crate::usage_record::{CpuTimes, MachineRaw};

const LIMIT: Duration = Duration::from_secs(5);

/// Runs `program` with `args` and gives its stdout; none when it fails.
pub(crate) type Run<'a> = &'a dyn Fn(&str, &[&str]) -> Option<String>;

/// The real runner: bounded, and in the C locale so decimals keep their point.
pub(crate) fn run(program: &str, args: &[&str]) -> Option<String> {
    let mut command = Command::new(program);
    command.args(args).env("LC_ALL", "C");

    ob_spawn::capture(&mut command, LIMIT)
        .ok()
        .filter(|got| got.success)
        .map(|got| got.stdout)
}

/// The page size in bytes and the page counts of `vm_stat`.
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

/// The machine now; none when memory cannot be read. CPU is `ps`'s share of every process over the cores.
pub(crate) fn read(now: f64, cores: f64, run: Run<'_>) -> Option<MachineRaw> {
    let kernel = run("sysctl", &["-n", "hw.memsize", "vm.swapusage"])?;
    let mut lines = kernel.lines();
    let total_bytes: f64 = lines.next()?.trim().parse().ok()?;
    let swap = lines.next().unwrap_or_default();
    let vm = run("vm_stat", &[])?;
    let page = page_size(&vm)?;
    let free = pages(&vm, "Pages free")?
        + pages(&vm, "Pages inactive")?
        + pages(&vm, "Pages speculative").unwrap_or(0.0);
    let cpu_percent = run("ps", &["-A", "-o", "%cpu="])
        .filter(|_| cores > 0.0)
        .map(|text| {
            let sum: f64 = text
                .lines()
                .filter_map(|line| line.trim().parse::<f64>().ok())
                .sum();
            (sum / cores).clamp(0.0, 100.0)
        });
    let swap_total_kb = swap_kb(swap, "total").unwrap_or(0.0);

    Some(MachineRaw {
        at: now,
        cpu: CpuTimes {
            busy: 0.0,
            total: 0.0,
        },
        cpu_percent,
        mem_total_kb: total_bytes / 1024.0,
        mem_avail_kb: free * page / 1024.0,
        swap_total_kb,
        swap_free_kb: swap_kb(swap, "free").unwrap_or(swap_total_kb),
        swap_pages: pages(&vm, "Swapins")
            .zip(pages(&vm, "Swapouts"))
            .map(|(read_in, written_out)| read_in + written_out),
        psi: None,
        gpu_percent: None,
    })
}

/// The one-minute load average of `vm.loadavg`, printed as `{ 1.20 1.10 1.00 }`.
pub(crate) fn load1(run: Run<'_>) -> Option<f64> {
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
    fn a_mac_sample_reads_memory_swap_cpu_and_load() {
        let got = read(5.0, 8.0, &mac).map(|raw| {
            (
                (raw.mem_total_kb, raw.mem_avail_kb),
                (raw.swap_total_kb, raw.swap_free_kb, raw.swap_pages),
                raw.cpu_percent,
            )
        });

        assert_eq!(
            (got, load1(&mac)),
            (
                Some((
                    (16_777_216.0, 64_000.0),
                    (2_097_152.0, 1_572_864.0, Some(42.0)),
                    Some(25.0)
                )),
                Some(2.5)
            )
        );
    }

    #[test]
    fn no_memory_reading_is_no_sample() {
        assert_eq!(read(5.0, 8.0, &|_, _| None), None);
    }
}
