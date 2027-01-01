//! The refresh commands: they print nothing to stdout, write a cache under `<meta>`, report on stderr and set an exit code, so
//! `ob` runs them as clients (like `check`) instead of as text commands.

use ob_prlist::Bots;
use serde_json::Value;

use crate::prlist_refresh::Kind;
use crate::shared_read::Shared;
use crate::top_port::TopProviders;
use crate::worklist_port::WorkListProviders;
use ob_env::env::Env;
use ob_git::worktree::Git;

pub struct Server<'a> {
    pub bots: Bots,
    pub fetch: &'a dyn Fn() -> Option<Value>,
    pub ready: &'a dyn Fn() -> Result<(), String>,
    pub hand: &'a dyn Fn(&Value) -> Result<usize, String>,
    pub list: &'a dyn Fn(&str) -> Result<Option<Value>, String>,
    pub hand_list: &'a dyn Fn(&str, &Value) -> Result<usize, String>,
    pub top: &'a dyn Fn(&str) -> Result<Option<Value>, String>,
    pub hand_top: &'a dyn Fn(&str, &Value) -> Result<(), String>,
    pub shared: Shared<'a>,
    pub top_providers: TopProviders,
    pub work_providers: WorkListProviders,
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

/// What obd said to a refresh, asked first so it reads once for every pane.
pub(crate) enum Asked {
    Done,
    Failed(String),
    /// obd has no refresher for this route, so the caller reads it.
    NotServed,
}

pub(crate) fn ask(server: &Server<'_>, route: &str, force: bool) -> Asked {
    let path = if force {
        format!("{route}?force=1")
    } else {
        route.to_owned()
    };
    let error = |body: &str| {
        serde_json::from_str::<Value>(body)
            .ok()?
            .get("error")?
            .as_str()
            .map(str::to_owned)
    };

    match (server.shared.post)(&path, "") {
        Some((200, body)) => error(&body).map_or(Asked::Done, Asked::Failed),
        Some((502, body)) => {
            Asked::Failed(error(&body).unwrap_or_else(|| "read failed".to_owned()))
        }
        Some(_) => Asked::NotServed,
        // obd is up and may still be reading: reading here too would pay twice
        None => Asked::Failed("the server did not answer (timed out or stopped)".to_owned()),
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
    use crate::testkit_bots::BOTS;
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

    /// Runs `args` with obd up or down, answering `answer` to the refresh it is asked for; returns
    /// the exit, what was posted and what was logged.
    fn refreshed(
        args: &[&str],
        up: bool,
        answer: Option<(u16, &str)>,
    ) -> (Exit, Vec<String>, Vec<String>) {
        let posted = std::cell::RefCell::new(Vec::new());
        let server = Server {
            bots: BOTS,
            fetch: &|| Some(serde_json::json!({"rows": [{}, {}], "notes": ["app: slow"]})),
            ready: &|| up.then_some(()).ok_or_else(|| "no server".to_owned()),
            hand: &|_| Err("read here".to_owned()),
            list: &|_| Err("read here".to_owned()),
            hand_list: &|_, _| Err("read here".to_owned()),
            top: &|_| Ok(None),
            hand_top: &|_, _| Ok(()),
            top_providers: &[],
            work_providers: &[],
            shared: Shared {
                get: &|_| None,
                post: &|path, _| {
                    posted.borrow_mut().push(path.to_owned());
                    answer.map(|(status, body)| (status, body.to_owned()))
                },
            },
        };
        let env = Env {
            root: std::path::PathBuf::from("/nonexistent"),
            cwd: std::path::PathBuf::from("/nonexistent"),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let mut logged = Vec::new();
        let exit = run(&env, &ob_git::worktree::Cli, &args, &server, &mut |line| {
            logged.push(line.to_owned());
        });

        (exit, posted.into_inner(), logged)
    }

    #[rstest]
    #[case::worklist(&["worklist", "refresh"], Some((200, "{}")), 0, "/refresh/worklist", "worklist: 2 open item(s); app: slow")]
    #[case::forced(&["worklist", "refresh", "--force"], Some((200, "{}")), 0, "/refresh/worklist?force=1", "worklist: 2 open item(s); app: slow")]
    #[case::prs(&["prs", "refresh"], Some((200, "{}")), 0, "/refresh/prlist/prs", "prs: refreshed by the server")]
    #[case::stale(&["reviews", "refresh"], Some((200, r#"{"error":"paused"}"#)), 1, "/refresh/prlist/reviews", "reviews: paused")]
    #[case::failed(&["worklist", "refresh"], Some((502, r#"{"error":"boom"}"#)), 1, "/refresh/worklist", "worklist: boom")]
    #[case::silent(&["prs", "refresh"], None, 1, "/refresh/prlist/prs", "prs: the server did not answer (timed out or stopped)")]
    fn a_server_that_is_up_reads_for_the_command(
        #[case] args: &[&str],
        #[case] answer: Option<(u16, &str)>,
        #[case] code: i32,
        #[case] path: &str,
        #[case] line: &str,
    ) {
        assert_eq!(
            refreshed(args, true, answer),
            (
                Exit::Code(code),
                vec![path.to_owned()],
                vec![line.to_owned()]
            )
        );
    }

    #[rstest]
    #[case::worklist(&["worklist", "refresh"], false, "worklist: not saved: no server")]
    #[case::prs(&["prs", "refresh"], false, "prs: not saved: no server")]
    #[case::not_served(&["prs", "refresh"], true, "prs: not saved: read here")]
    fn a_server_that_is_down_or_serves_none_is_not_waited_on(
        #[case] args: &[&str],
        #[case] up: bool,
        #[case] line: &str,
    ) {
        let (exit, posted, logged) = refreshed(args, up, Some((404, "")));

        assert_eq!(
            (exit, posted.len(), logged),
            (Exit::Code(1), usize::from(up), vec![line.to_owned()])
        );
    }
}
