//! What a process read and holds in memory, and the line a child `ob` reports it with. `/proc` only: elsewhere every
//! figure is zero.

/// Set on a child `ob`, to the parent's pid, by a parent that wants to know what it read; the child prints
/// [`report_line`] on stderr as it ends. The pid keeps a process further down, which inherits it, quiet.
pub const IO_REPORT_ENV: &str = "OVERBRIDGE_IO_REPORT";

const REPORT_PREFIX: &str = "ob-io ";

/// Bytes read so far: `read` through any syscall (`rchar`), `disk` from storage (`read_bytes`).
/// A process's counters include its reaped children's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Io {
    pub read: u64,
    pub disk: u64,
}

impl Io {
    #[must_use]
    pub const fn since(self, earlier: Self) -> Self {
        Self {
            read: self.read.saturating_sub(earlier.read),
            disk: self.disk.saturating_sub(earlier.disk),
        }
    }

    /// This thread's counters; zero where the kernel has none to give.
    #[must_use]
    pub fn thread() -> Self {
        Self::at("/proc/thread-self/io")
    }

    #[must_use]
    pub fn process() -> Self {
        Self::at("/proc/self/io")
    }

    fn at(path: &str) -> Self {
        std::fs::read_to_string(path).map_or_else(|_| Self::default(), |text| Self::parse(&text))
    }

    fn parse(text: &str) -> Self {
        let field = |name: &str| {
            text.lines()
                .find_map(|line| {
                    line.strip_prefix(name)?
                        .strip_prefix(':')?
                        .trim()
                        .parse()
                        .ok()
                })
                .unwrap_or_default()
        };

        Self {
            read: field("rchar"),
            disk: field("read_bytes"),
        }
    }
}

/// Resident memory of this process; zero where the kernel has no figure to give.
#[must_use]
pub fn rss_bytes() -> u64 {
    std::fs::read_to_string("/proc/self/status").map_or(0, |text| parse_rss(&text))
}

fn parse_rss(status: &str) -> u64 {
    status
        .lines()
        .find_map(|line| {
            let kib = line.strip_prefix("VmRSS:")?.trim().strip_suffix("kB")?;

            kib.trim().parse::<u64>().ok()
        })
        .map_or(0, |kib| kib.saturating_mul(1024))
}

/// What this process has used so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelfUsage {
    /// CPU time since it started, user and system.
    pub cpu_ms: u64,
    pub rss_bytes: u64,
    /// Read from `/proc` only.
    pub threads: Option<u64>,
    pub open_files: Option<u64>,
}

/// This process's own usage; none where the system gives no figure.
#[must_use]
pub fn self_usage() -> Option<SelfUsage> {
    if cfg!(target_os = "macos") {
        let pid = std::process::id().to_string();
        let line = crate::darwin::run("ps", &["-o", "rss=,time=", "-p", &pid])?;

        return parse_ps_usage(&line);
    }
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let cpu = crate::parse::group_sample_stat(std::process::id(), &stat, 4)?.cpu_seconds;

    Some(SelfUsage {
        cpu_ms: millis_of(cpu),
        rss_bytes: parse_rss(&status),
        threads: status_number(&status, "Threads:"),
        open_files: std::fs::read_dir("/proc/self/fd")
            .ok()
            .and_then(|all| u64::try_from(all.count()).ok()),
    })
}

fn millis_of(seconds: f64) -> u64 {
    std::time::Duration::try_from_secs_f64(seconds).map_or(0, |time| {
        u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
    })
}

fn status_number(status: &str, key: &str) -> Option<u64> {
    status
        .lines()
        .find_map(|line| line.strip_prefix(key)?.trim().parse().ok())
}

fn parse_ps_usage(line: &str) -> Option<SelfUsage> {
    let mut words = line.split_whitespace();
    let kib: u64 = words.next()?.parse().ok()?;
    let cpu = crate::parse::cpu_time(words.next()?)?;

    Some(SelfUsage {
        cpu_ms: millis_of(cpu),
        rss_bytes: kib.saturating_mul(1024),
        threads: None,
        open_files: None,
    })
}

#[must_use]
pub fn report_line(io: Io) -> String {
    format!("{REPORT_PREFIX}read={} disk={}", io.read, io.disk)
}

/// Remove the report from a child's stderr, so it never reads as the child's last words, and give what it said.
pub fn take_report(stderr: &mut Vec<u8>) -> Option<Io> {
    let text = String::from_utf8_lossy(stderr);
    let found = text.lines().rev().find_map(|line| {
        let (read, disk) = line
            .strip_prefix(REPORT_PREFIX)?
            .strip_prefix("read=")?
            .split_once(" disk=")?;

        Some(Io {
            read: read.parse().ok()?,
            disk: disk.parse().ok()?,
        })
    })?;
    let rest: String = text
        .split_inclusive('\n')
        .filter(|line| !line.starts_with(REPORT_PREFIX))
        .collect();
    *stderr = rest.into_bytes();

    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[test]
    fn the_kernels_text_gives_the_bytes_and_the_resident_size() {
        let io = Io::parse("rchar: 300\nwchar: 1\nread_bytes: 20\nwrite_bytes: 4\n");
        let rss = parse_rss("Name:\tobd\nVmRSS:\t    2048 kB\n");

        assert_eq!(
            (io, rss),
            (
                Io {
                    read: 300,
                    disk: 20
                },
                2_097_152
            )
        );
    }

    #[rstest]
    #[case("boom\nob-io read=7 disk=2\n", Some(Io { read: 7, disk: 2 }), "boom\n")]
    #[case("boom\n", None, "boom\n")]
    fn a_childs_report_is_taken_out_of_its_stderr(
        #[case] said: &str,
        #[case] want: Option<Io>,
        #[case] left: &str,
    ) {
        let mut stderr = said.as_bytes().to_vec();

        assert_eq!(
            (take_report(&mut stderr), stderr),
            (want, left.as_bytes().to_vec())
        );
    }
}
