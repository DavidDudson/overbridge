//! The refresh commands: they print nothing to stdout, write a cache under `<meta>`, report on stderr and set an exit code, so
//! `ob` runs them as clients (like `check`) instead of as text commands.

use serde_json::Value;

use crate::env::Env;
use crate::git::Git;
use crate::prlist_refresh::Kind;
use crate::shared_read::Shared;

pub struct Server<'a> {
    pub fetch: &'a dyn Fn() -> Option<Value>,
    pub ready: &'a dyn Fn() -> Result<(), String>,
    pub hand: &'a dyn Fn(&Value) -> Result<usize, String>,
    pub list: &'a dyn Fn(&str) -> Result<Option<Value>, String>,
    pub hand_list: &'a dyn Fn(&str, &Value) -> Result<usize, String>,
    pub top: &'a dyn Fn(&str) -> Result<Option<Value>, String>,
    pub hand_top: &'a dyn Fn(&str, &Value) -> Result<(), String>,
    pub shared: Shared<'a>,
}

impl std::fmt::Debug for Server<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Server").finish_non_exhaustive()
    }
}

/// How a refresh command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// The process exit code; the log lines were written.
    Code(i32),
    /// Not answered here, and nothing was written or logged.
    Fallback,
}

/// The commands served here, as the leading words `ob` routes on.
pub const CLIENT_COMMANDS: &[&[&str]] = &[
    &["worklist", "refresh"],
    &["top", "refresh"],
    &["prs", "refresh"],
    &["reviews", "refresh"],
];

/// The job a client command records under, or none for a command that records no job.
///
/// `top` takes flags before its action, so its first positional word decides, skipping the value of `--ws`.
#[must_use]
pub fn job_of(args: &[String]) -> Option<&'static str> {
    let (sub, rest) = args.split_first()?;
    let mut positional = None;
    let mut words = rest.iter();

    while let Some(word) = words.next() {
        if sub == "top" && word == "--ws" {
            words.next();
        } else if sub != "top" || !word.starts_with('-') {
            positional = Some(word.as_str());
            break;
        }
    }

    match (sub.as_str(), positional) {
        ("worklist", Some("refresh")) => Some("worklist-refresh"),
        ("top", Some("refresh")) => Some("top-refresh"),
        _ => None,
    }
}

/// Run `args` (the words after the program name); `log` receives each stderr line.
pub fn run(
    env: &Env,
    git: &dyn Git,
    args: &[String],
    server: &Server<'_>,
    log: &mut dyn FnMut(&str),
) -> Exit {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();

    match words.as_slice() {
        ["worklist", "refresh", rest @ ..] => {
            crate::worklist_refresh::run(env, git, rest, server, log)
        }
        ["top", "refresh", rest @ ..] => crate::top_refresh::run(env, git, rest, server, log),
        ["prs", "refresh", rest @ ..] => {
            crate::prlist_refresh::run(env, Kind::Prs, rest, server, log)
        }
        ["reviews", "refresh", rest @ ..] => {
            crate::prlist_refresh::run(env, Kind::Reviews, rest, server, log)
        }
        _ => Exit::Fallback,
    }
}

/// An integer as a double, rounded once: two exact 32-bit halves of its magnitude.
pub(crate) fn float(value: i64) -> f64 {
    let magnitude = value.unsigned_abs();
    let high = u32::try_from(magnitude >> 32).unwrap_or(u32::MAX);
    let low = u32::try_from(magnitude & u64::from(u32::MAX)).unwrap_or(u32::MAX);
    let whole = f64::from(high).mul_add(4_294_967_296.0, f64::from(low));

    if value < 0 { -whole } else { whole }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case(&["worklist", "refresh"], Some("worklist-refresh"))]
    #[case(&["top", "refresh"], Some("top-refresh"))]
    #[case(&["top", "--ws", "demo", "refresh", "--force"], Some("top-refresh"))]
    #[case(&["top", "--force", "refresh"], Some("top-refresh"))]
    #[case(&["top", "sweep"], None)]
    #[case(&["top", "--ws", "refresh"], None)]
    #[case(&["worklist"], None)]
    #[case(&["check", "--", "true"], None)]
    #[case(&[], None)]
    fn a_client_records_under_its_job_name(#[case] args: &[&str], #[case] job: Option<&str>) {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();

        assert_eq!(job_of(&args), job);
    }
}
