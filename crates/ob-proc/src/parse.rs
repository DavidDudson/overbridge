//! Pure parsers for `/proc` files and `ps` lines. Each returns `None` for text it cannot read.

use std::collections::BTreeMap;

use crate::model::{EnvProc, GroupProc, GroupSample, Proc, ProcInfo};

const CLOCK_TICKS: f64 = 100.0;

fn all_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn token(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    if text.is_empty() {
        return None;
    }
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    Some(text.split_at(end))
}

/// The last path segment, as `path.basename` gives it.
#[must_use]
pub fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit('/').next().unwrap_or("")
}

/// The space-split fields after `comm)` in `/proc/<pid>/stat`: state, ppid, pgrp, ...
pub(crate) fn stat_fields(stat: &str) -> Option<(&str, Vec<&str>)> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    if close < open {
        return None;
    }
    let comm = stat.get(open.saturating_add(1)..close)?;
    let rest = stat.get(close.saturating_add(2)..).unwrap_or("");
    Some((comm, rest.split(' ').collect()))
}

/// `/proc/<pid>/stat`: comm may hold spaces and parens, so cut at the last `)`.
#[must_use]
pub fn proc_stat(pid: u32, stat: &str) -> Option<Proc> {
    let (comm, rest) = stat_fields(stat)?;
    let state = rest.first().filter(|text| !text.is_empty())?;
    let parent = rest.get(1)?.parse().ok()?;
    Some(Proc {
        pid,
        ppid: parent,
        comm: comm.to_owned(),
        state: (*state).to_owned(),
    })
}

/// `ps -o pid=,ppid=,stat=,comm=`; macOS comm is a path that may hold spaces, so it is the rest.
#[must_use]
pub fn ps_line(line: &str) -> Option<Proc> {
    let (id_text, rest) = token(line)?;
    let (parent_text, rest) = token(rest)?;
    let (state, rest) = token(rest)?;
    let comm = rest.trim();
    if !all_digits(id_text) || !all_digits(parent_text) || comm.is_empty() {
        return None;
    }
    Some(Proc {
        pid: id_text.parse().ok()?,
        ppid: parent_text.parse().ok()?,
        state: state.to_owned(),
        comm: basename(comm).to_owned(),
    })
}

fn seconds_field(text: &str) -> Option<f64> {
    let valid = match text.split_once('.') {
        Some((whole, frac)) => all_digits(whole) && all_digits(frac),
        None => all_digits(text),
    };
    if valid { text.parse().ok() } else { None }
}

/// CPU time as `ps -o time=` prints it: `[[dd-]hh:]mm:ss` on Linux, `mm:ss.cc` on macOS.
#[must_use]
pub fn cpu_time(text: &str) -> Option<f64> {
    let text = text.trim();
    let (days, rest) = match text.split_once('-') {
        Some((digits, rest)) if all_digits(digits) => (digits.parse::<f64>().ok()?, rest),
        Some(_) => return None,
        None => (0.0, text),
    };
    let parts: Vec<&str> = rest.split(':').collect();
    let (hours, minutes, seconds) = match parts.as_slice() {
        [minutes, seconds] => ("0", *minutes, *seconds),
        [hours, minutes, seconds] => (*hours, *minutes, *seconds),
        _ => return None,
    };
    if !(all_digits(minutes) && (hours == "0" || all_digits(hours))) {
        return None;
    }
    let (hours, minutes): (f64, f64) = (hours.parse().ok()?, minutes.parse().ok()?);
    Some(f64::mul_add(
        f64::mul_add(f64::mul_add(days, 24.0, hours), 60.0, minutes),
        60.0,
        seconds_field(seconds)?,
    ))
}

/// One line of `ps -A -o pgid=,stat=,time=`.
#[must_use]
pub fn group_line(line: &str) -> Option<GroupProc> {
    let mut words = line.split_whitespace();
    let (pgid, state, time) = (words.next()?, words.next()?, words.next()?);
    if words.next().is_some() || !all_digits(pgid) {
        return None;
    }
    Some(GroupProc {
        pgid: pgid.parse().ok()?,
        state: state.to_owned(),
        cpu_seconds: cpu_time(time)?,
    })
}

fn starts_assignment(text: &str, upper_only: bool) -> bool {
    let mut chars = text.chars();
    let ident = |ch: char| {
        ch == '_'
            || if upper_only {
                ch.is_ascii_uppercase()
            } else {
                ch.is_ascii_alphabetic()
            }
    };
    let rest_ident = |ch: char| {
        ch == '_'
            || if upper_only {
                ch.is_ascii_uppercase() || ch.is_ascii_digit()
            } else {
                ch.is_ascii_alphanumeric()
            }
    };
    if !chars.next().is_some_and(ident) {
        return false;
    }
    for ch in chars {
        if ch == '=' {
            return true;
        }
        if !rest_ident(ch) {
            return false;
        }
    }
    false
}

/// The last `name=value`; a value runs to the next `NAME=` word, so a path with spaces stays whole.
#[must_use]
pub fn env_value<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=");
    let start = text
        .match_indices(&needle)
        .filter(|(index, _)| {
            *index == 0
                || text
                    .get(..*index)
                    .and_then(|text| text.chars().next_back())
                    .is_some_and(char::is_whitespace)
        })
        .last()
        .map(|(index, _)| index.saturating_add(needle.len()))?;
    let tail = text.get(start..)?;
    let end = tail
        .char_indices()
        .find(|(index, ch)| {
            ch.is_whitespace()
                && tail
                    .get(index.saturating_add(ch.len_utf8())..)
                    .is_some_and(|rest| starts_assignment(rest, false))
        })
        .map_or(tail.len(), |(index, _)| index);
    tail.get(..end)
}

/// `text` cut before the environment macOS appends, which starts at the first upper-case `NAME=` word.
#[must_use]
pub fn without_env(text: &str) -> String {
    let at = text
        .char_indices()
        .find(|(index, ch)| {
            ch.is_whitespace()
                && text
                    .get(index.saturating_add(ch.len_utf8())..)
                    .is_some_and(|rest| starts_assignment(rest, true))
        })
        .map(|(index, _)| index);
    at.map_or(text, |index| text.get(..index).unwrap_or(text))
        .trim()
        .to_owned()
}

fn env_map(full: &str, names: &[&str]) -> BTreeMap<String, String> {
    names
        .iter()
        .filter_map(|name| {
            env_value(full, name).map(|value| ((*name).to_owned(), value.to_owned()))
        })
        .collect()
}

/// `ps -AE -o pid=,ppid=,pcpu=,rss=,time=,etime=,command=`
#[must_use]
pub fn info_ps_line(line: &str, names: &[&str]) -> Option<ProcInfo> {
    let (id_text, rest) = token(line)?;
    let (parent_text, rest) = token(rest)?;
    let (pcpu, rest) = token(rest)?;
    let (rss, rest) = token(rest)?;
    let (time, rest) = token(rest)?;
    let (etime, rest) = token(rest)?;
    let full = rest.trim_start();
    if full.is_empty()
        || !all_digits(id_text)
        || !all_digits(parent_text)
        || !all_digits(rss)
        || pcpu.is_empty()
        || !pcpu
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return None;
    }
    let elapsed = if etime.contains(':') {
        cpu_time(etime)
    } else {
        cpu_time(&format!("0:{etime}"))
    };
    let command = without_env(full);
    let comm = basename(command.split(' ').next().unwrap_or("")).to_owned();
    Some(ProcInfo {
        pid: id_text.parse().ok()?,
        ppid: parent_text.parse().ok()?,
        comm,
        command,
        cpu_percent: pcpu.parse().ok()?,
        cpu_seconds: cpu_time(time).unwrap_or(0.0),
        rss_kb: rss.parse().ok()?,
        elapsed_seconds: elapsed.unwrap_or(0.0),
        env: env_map(full, names),
        cwd: None,
        proc_state: None,
    })
}

/// `ps -AE -o pid=,ppid=,nice=,stat=,command=`; macOS appends the environment to the command.
#[must_use]
pub fn env_ps_line(line: &str, name: &str) -> Option<EnvProc> {
    let (id_text, rest) = token(line)?;
    let (parent_text, rest) = token(rest)?;
    let (nice, rest) = token(rest)?;
    let (state, rest) = token(rest)?;
    let (exe, rest) = token(rest)?;
    let nice_digits = nice.strip_prefix('-').unwrap_or(nice);
    if !all_digits(id_text) || !all_digits(parent_text) || !all_digits(nice_digits) {
        return None;
    }
    Some(EnvProc {
        pid: id_text.parse().ok()?,
        ppid: parent_text.parse().ok()?,
        comm: basename(exe).to_owned(),
        state: state.to_owned(),
        nice: nice.parse().ok()?,
        env: env_value(rest, name).map(str::to_owned),
    })
}

/// Nice is field 19 of `proc(5)`, index 16 after `comm)`.
#[must_use]
pub fn env_proc_stat(pid: u32, stat: &str, env: Option<String>) -> Option<EnvProc> {
    let proc = proc_stat(pid, stat)?;
    let (_, fields) = stat_fields(stat)?;
    let nice = fields.get(16)?.parse().ok()?;
    Some(EnvProc {
        pid,
        ppid: proc.ppid,
        comm: proc.comm,
        state: proc.state,
        nice,
        env,
    })
}

/// The value of `name` in a NUL-separated `environ`, from the first entry starting `name=`.
#[must_use]
pub fn environ_value(environ: &[u8], name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    environ
        .split(|byte| *byte == 0)
        .map(String::from_utf8_lossy)
        .find_map(|entry| entry.strip_prefix(prefix.as_str()).map(str::to_owned))
}

#[derive(Debug, Clone, Copy)]
pub struct ProcFiles<'a> {
    pub stat: &'a str,
    pub cmdline: &'a [u8],
    pub environ: Option<&'a [u8]>,
    pub uptime_seconds: f64,
    /// Memory page size in KiB: 4 on x86-64; 4, 16 or 64 on aarch64.
    pub page_kb: u64,
}

/// The tick rate is 100 Hz (`USER_HZ`) on every Linux target.
#[must_use]
pub fn proc_info(pid: u32, files: &ProcFiles<'_>, names: &[&str]) -> Option<ProcInfo> {
    let proc = proc_stat(pid, files.stat)?;
    let (_, fields) = stat_fields(files.stat)?;
    let number = |index: usize| {
        fields
            .get(index)
            .and_then(|value| value.parse::<f64>().ok())
    };
    let cpu_seconds = (number(11)? + number(12)?) / CLOCK_TICKS;
    let rss_pages: u64 = fields.get(21)?.parse().ok()?;
    let start_ticks = number(19)?;
    let proc_state = fields
        .get(16)
        .and_then(|count| count.parse().ok())
        .map(|nice| (proc.state.clone(), nice));
    let command = files
        .cmdline
        .split(|byte| *byte == 0)
        .filter(|arg| !arg.is_empty())
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect::<Vec<_>>()
        .join(" ");
    let env = files.environ.map_or_default(|entry| {
        names
            .iter()
            .filter_map(|name| environ_value(entry, name).map(|value| ((*name).to_owned(), value)))
            .collect()
    });
    Some(ProcInfo {
        pid,
        ppid: proc.ppid,
        command: if command.is_empty() {
            proc.comm.clone()
        } else {
            command
        },
        comm: proc.comm,
        cpu_percent: 0.0,
        cpu_seconds,
        rss_kb: rss_pages.saturating_mul(files.page_kb),
        elapsed_seconds: (files.uptime_seconds - start_ticks / CLOCK_TICKS).max(0.0),
        env,
        cwd: None,
        proc_state,
    })
}

#[must_use]
pub fn group_sample_line(line: &str) -> Option<GroupSample> {
    let mut words = line.split_whitespace();
    let (id, group, state) = (words.next()?, words.next()?, words.next()?);
    let (rss, time) = (words.next()?, words.next()?);
    if words.next().is_some() || state.starts_with('Z') {
        return None;
    }
    Some(GroupSample {
        pid: id.parse().ok()?,
        pgid: group.parse().ok()?,
        rss_kb: rss.parse().ok()?,
        cpu_seconds: cpu_time(time)?,
    })
}

#[must_use]
pub fn group_sample_stat(pid: u32, stat: &str, page_kb: u64) -> Option<GroupSample> {
    let group = group_stat(stat)?;
    if group.state.starts_with('Z') {
        return None;
    }
    let (_, fields) = stat_fields(stat)?;
    let pages: u64 = fields.get(21)?.parse().ok()?;
    Some(GroupSample {
        pid,
        pgid: group.pgid,
        rss_kb: pages.saturating_mul(page_kb),
        cpu_seconds: group.cpu_seconds,
    })
}

/// From `stat`: pgrp is index 2, utime and stime indexes 11 and 12.
#[must_use]
pub fn group_stat(stat: &str) -> Option<GroupProc> {
    let (_, fields) = stat_fields(stat)?;
    let number = |index: usize| {
        fields
            .get(index)
            .and_then(|value| value.parse::<f64>().ok())
    };
    Some(GroupProc {
        pgid: fields.get(2)?.parse().ok()?,
        state: (*fields.first()?).to_owned(),
        cpu_seconds: (number(11)? + number(12)?) / CLOCK_TICKS,
    })
}
