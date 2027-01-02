//! What the command crates share: how a command ends, its streams, the server it asks, and the gates its text passes.

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use ob_config::CommentMode;
use ob_env::Env;
use ob_ids::GithubRepo;
use ob_proc::ProcFs;
use ob_proc::tree::{ancestry, by_pid_of};
use ob_proto::state_view::{self, Claim, StateError, Workspaces};

pub mod git;
pub mod private;

/// How a command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// The exit status; the command printed what it prints.
    Code(i32),
    /// Nothing was printed or changed, and the command is not answered here.
    Fallback,
}

/// The process context a command runs in, apart from `Env`: the clock and the two output streams.
pub struct Io<'a> {
    pub now_ms: u64,
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
}

impl std::fmt::Debug for Io<'_> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("Io")
            .field("now_ms", &self.now_ms)
            .finish_non_exhaustive()
    }
}

/// The overbridge server, as far as a command asks it something. `ob` supplies the real one (`obd-client`, a layer above).
pub trait Server: Sync {
    /// `POST path` with a JSON body: the status and body of the answer, none when no server answers.
    fn post(&self, path: &str, body: &str) -> Option<(u16, String)>;

    /// `GET path`: the status and body of the answer, none when no server answers.
    fn get(&self, _path: &str) -> Option<(u16, String)> {
        None
    }

    /// The plugin skills the checkout at `dir` turns off, each with the provider that is off. Read from the
    /// binary's own providers, not the server.
    fn disabled_skills(&self, _dir: &Path) -> Vec<(&'static str, &'static str)> {
        Vec::new()
    }
}

/// No server: every ask goes unanswered.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoServer;

impl Server for NoServer {
    fn post(&self, _path: &str, _body: &str) -> Option<(u16, String)> {
        None
    }
}

/// What an agent of this workspace may do with a comment (`comments.mode`); a person may always post.
#[must_use]
pub fn comment_mode(env: &Env, under_agent: bool) -> CommentMode {
    if !under_agent {
        return CommentMode::All;
    }
    let text = std::fs::read_to_string(env.meta().join("state.json"));
    match claimed_repos(text, env.name.as_deref()) {
        Ok(repos) => {
            ob_config::comment_mode(&env.root, env.name.as_deref(), &repos, env.vocabulary)
        }
        Err(why) => {
            drop(writeln!(std::io::stderr(), "overbridge: {why}"));
            CommentMode::None
        }
    }
}

/// The repos workspace `ws` claims, by the result of reading `state.json`.
fn claimed_repos(
    text: std::io::Result<String>,
    ws: Option<&str>,
) -> Result<Vec<String>, StateError> {
    let Some(state) = state_view::read(text)? else {
        return Ok(Vec::new());
    };
    let all = Workspaces::of(&state)?;
    let Some(record) = ws.map(|ws| all.record(ws)).transpose()?.flatten() else {
        return Ok(Vec::new());
    };
    let claims = record.claims()?;

    Ok(claims
        .into_iter()
        .map(Claim::repo)
        .map(str::to_owned)
        .collect())
}

/// Why an agent may post no comment from this workspace, if it may not.
#[must_use]
pub fn comment_refusal(env: &Env, under_agent: bool) -> Option<&'static str> {
    comment_mode(env, under_agent).refusal()
}

/// How long one git call may run before it is killed and read as failed.
const LIMIT: Duration = Duration::from_secs(10);

/// `owner/name` of the repo checked out in `dir`, from its `origin`.
#[must_use]
pub fn slug_of_dir(dir: &Path) -> Option<String> {
    ob_git::git_text(dir, &["remote", "get-url", "origin"], LIMIT)?
        .parse::<GithubRepo>()
        .ok()
        .map(|repo| repo.to_string())
}

/// Say why on stderr and exit 1.
pub fn fail(io: &mut Io<'_>, why: &str) -> Exit {
    drop(writeln!(io.err, "overbridge: {why}"));
    Exit::Code(1)
}

/// Whether this process runs under an agent: `CLAUDECODE` is set or an ancestor is `claude`.
#[must_use]
pub fn is_agent() -> bool {
    if std::env::var("CLAUDECODE").is_ok_and(|value| !value.is_empty()) {
        return true;
    }
    let Some(procs) = ProcFs::system().and_then(|fs| fs.list_proc_info(&[], false)) else {
        return false;
    };
    let by_pid = by_pid_of(&procs);

    ancestry(&by_pid, std::process::id())
        .iter()
        .any(|proc| proc.comm == "claude")
}

/// `repo`'s default branch: the one `repos.toml` names, else what `head` reads of its bare clone.
pub fn default_branch(
    env: &Env,
    repo: &str,
    head: impl FnOnce(&Path) -> Option<String>,
) -> Option<String> {
    let text = std::fs::read_to_string(env.root.join("repos.toml")).ok()?;
    let data: toml::Table = toml::from_str(&text).ok()?;
    let spec = data.get("repos")?.as_table()?.get(repo)?.as_table()?;

    if let Some(toml::Value::String(branch)) = spec.get("default_branch") {
        return Some(branch.clone()).filter(|branch| !branch.is_empty());
    }
    let bare = env.root.join(".bare").join(format!("{repo}.git"));

    head(&bare).filter(|branch| !branch.is_empty())
}

#[cfg(test)]
mod tests {
    use std::io::{Error, ErrorKind};

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::claimed_repos;

    #[rstest]
    #[case::claims(r#"{"workspaces":{"w":{"repos":{"app":{},"lib":{}}}}}"#, Ok("app lib"))]
    #[case::no_workspace(r#"{"workspaces":{}}"#, Ok(""))]
    #[case::root("[]", Err("state.json: expected a mapping, got an array"))]
    #[case::no_workspaces("{}", Err("state.json: workspaces is missing, not a mapping"))]
    #[case::record(
        r#"{"workspaces":{"w":5}}"#,
        Err("state.json: workspaces.w is a number, not a mapping")
    )]
    #[case::repos(
        r#"{"workspaces":{"w":{"repos":"x"}}}"#,
        Err("state.json: workspaces.w.repos is a string, not a mapping")
    )]
    fn a_damaged_state_is_reported_and_never_read_as_no_claims(
        #[case] text: &str,
        #[case] want: Result<&str, &str>,
    ) {
        let got = claimed_repos(Ok(text.to_owned()), Some("w"));

        assert_eq!(
            got.map(|repos| repos.join(" "))
                .map_err(|why| why.to_string()),
            want.map(str::to_owned).map_err(str::to_owned)
        );
    }

    #[test]
    fn only_a_missing_file_reads_as_no_claims() {
        let read = |kind: ErrorKind| claimed_repos(Err(Error::from(kind)), Some("w")).is_ok();

        assert_eq!(
            [ErrorKind::NotFound, ErrorKind::PermissionDenied].map(read),
            [true, false]
        );
    }
}
