//! `overbridge gh`: bulk, cached GitHub reads via `ob_gh::gh_command` over the server's `POST /gh/read` (shared
//! cache), else a process-local store, the directory's repo and the claimed PR.
//!
//! Output is held until success, so a failure (usage, unreadable claim, GitHub unreachable) is only
//! `overbridge: <message>` on stderr, exit 1.

use std::sync::Mutex;

use ob_cli::{Env, Git};
use ob_gh::{
    ClaimedPr, GhDeps, GhFailure, GhReply, GhRequest, gh_command, parse_reply, pr_diff_locally,
    read_locally,
};
use serde_json::Value;

use ob_proto::state_view::{StateError, Workspaces};

use crate::git::run as git_out;
use crate::skill::refuse;
use crate::{Exit, Io, Server};

pub(crate) use ob_cmd::slug_of_dir;

/// One repo claim: name, branch and PR.
pub(crate) type Claim = (String, Option<String>, Option<u64>);

/// This workspace's repo claims in `state.json`; none when there is no such workspace.
pub(crate) fn claims(env: &Env, ws: &str) -> Result<Option<Vec<Claim>>, StateError> {
    let Some(state) = crate::state::load(&env.meta())? else {
        return Ok(None);
    };
    let Some(record) = Workspaces::of(&state)?.record(ws)? else {
        return Ok(None);
    };

    record
        .claims()?
        .into_iter()
        .map(|claim| {
            Ok((
                claim.repo().to_owned(),
                claim.branch()?.map(str::to_owned),
                claim.pr()?.filter(|count| *count > 0),
            ))
        })
        .collect::<Result<_, _>>()
        .map(Some)
}

struct Deps<'a> {
    env: &'a Env,
    git: &'a dyn Git,
    server: &'a dyn Server,
    out: Mutex<String>,
    err: Mutex<String>,
}

impl Deps<'_> {
    fn worktree(&self, ws: &str, repo: &str) -> std::path::PathBuf {
        self.env.root.join(ws).join(repo)
    }

    fn tell(&self, why: &StateError) {
        let why = why.to_string();
        if let Ok(mut err) = self.err.lock()
            && !err.contains(&why)
        {
            err.extend(["overbridge: ", &why, "\n"]);
        }
    }

    /// The claims of `ws`; a damaged state is told on stderr.
    fn claimed_by(&self, ws: &str) -> Option<Vec<Claim>> {
        claims(self.env, ws).unwrap_or_else(|why| {
            self.tell(&why);

            None
        })
    }
}

impl GhDeps for Deps<'_> {
    async fn ask(&self, req: &GhRequest) -> Result<GhReply, GhFailure> {
        let served = self
            .server
            .post("/gh/read", &req.to_body())
            .filter(|(status, _)| *status == 200)
            .and_then(|(_, body)| parse_reply(&body).ok());

        match served {
            Some(reply) => Ok(reply),
            None => read_locally(req).await,
        }
    }

    async fn diff(&self, repo: &str, number: u64, fresh: bool) -> Result<String, String> {
        let query = format!(
            "/view/pr-diff?repo={repo}&number={number}&raw=1{}",
            if fresh { "&fresh=1" } else { "" }
        );
        let served = self
            .server
            .get(&query)
            .filter(|(status, _)| *status == 200)
            .and_then(|(_, body)| served_diff(&body));

        match served {
            Some(read) => read,
            None => pr_diff_locally(repo, number, fresh).await,
        }
    }

    fn repo(&self) -> Option<String> {
        if let Some(here) = slug_of_dir(&self.env.cwd) {
            return Some(here);
        }
        let ws = self.env.name.as_deref()?;
        let claims = self.claimed_by(ws)?;

        match claims.as_slice() {
            [(name, ..)] => slug_of_dir(&self.worktree(ws, name)),
            _ => None,
        }
    }

    fn claimed(&self) -> Option<ClaimedPr> {
        let ws = self.env.name.as_deref()?;
        let with_pr: Vec<_> = self
            .claimed_by(ws)?
            .into_iter()
            .filter(|(.., pr)| pr.is_some())
            .collect();
        let [(name, branch, Some(pr))] = with_pr.as_slice() else {
            return None;
        };
        let dir = self.worktree(ws, name);
        let repo = slug_of_dir(&dir)?;
        // on a stack HEAD can sit on another layer until `overbridge pr` moves the claim: HEAD counts on the claimed branch only
        let head = branch
            .as_deref()
            .filter(|second| self.git.head(&dir) == *second)
            .and_then(|_| git_out(&dir, &["rev-parse", "HEAD"]))
            .filter(|handle| !handle.is_empty());

        Some(ClaimedPr {
            repo,
            pr: *pr,
            head,
        })
    }

    fn out(&self, text: &str) {
        self.out
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push_str(text);
    }

    fn err(&self, text: &str) {
        let mut err = self
            .err
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        err.push_str(text);
        err.push('\n');
    }
}

/// `{"diff"}` or `{"error"}`; anything else is no answer.
fn served_diff(body: &str) -> Option<Result<String, String>> {
    let reply: Value = serde_json::from_str(body).ok()?;
    let text = |key: &str| reply.get(key)?.as_str().map(str::to_owned);

    text("diff").map(Ok).or_else(|| text("error").map(Err))
}

/// `gh <issues|pr-state|linked|prs|search|diff> ...`.
pub(crate) fn run(
    env: &Env,
    git: &dyn Git,
    server: &dyn Server,
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return refuse(io, "cannot start the async runtime");
    };
    let words: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let deps = Deps {
        env,
        git,
        server,
        out: Mutex::default(),
        err: Mutex::default(),
    };
    let text = |msg: &Mutex<String>| {
        msg.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    };
    let code = match runtime.block_on(gh_command(&words, &deps)) {
        Ok(code) => code,
        Err(why) => {
            drop(io.err.write_all(text(&deps.err).as_bytes()));

            return refuse(io, &why.to_string());
        }
    };
    if io.out.write_all(text(&deps.out).as_bytes()).is_err()
        || io.err.write_all(text(&deps.err).as_bytes()).is_err()
    {
        return Exit::Code(1);
    }

    Exit::Code(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_cli::GitCli;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::path::PathBuf;

    struct Canned(Option<(u16, String)>);

    impl Server for Canned {
        fn post(&self, path: &str, body: &str) -> Option<(u16, String)> {
            assert_eq!(path, "/gh/read");
            assert!(body.contains("\"op\":\"items\""), "{body}");
            self.0.clone()
        }
    }

    fn go(server: &dyn Server, args: &[&str]) -> (Exit, String, String) {
        let env = Env {
            root: PathBuf::from("/nonexistent"),
            cwd: PathBuf::from("/nonexistent"),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            &env,
            &GitCli,
            server,
            args,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );

        (
            exit,
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&err).into_owned(),
        )
    }

    #[rstest]
    #[case::diff(r#"{"diff":"d\n"}"#, Some(Ok("d\n")))]
    #[case::error(r#"{"error":"no"}"#, Some(Err("no")))]
    #[case::view(r#"{"repos":[]}"#, None)]
    #[case::not_json("", None)]
    fn a_served_diff_is_read_from_the_reply(
        #[case] body: &str,
        #[case] want: Option<Result<&str, &str>>,
    ) {
        let want = want.map(|read| read.map(str::to_owned).map_err(str::to_owned));

        assert_eq!(served_diff(body), want);
    }

    #[test]
    fn a_served_read_prints_what_the_command_prints() {
        let reply = r#"{"items":{"12":{"item":{"number":12,"kind":"issue","repo":"acme/app","title":"Bug","state":"OPEN","url":"https://github.com/acme/app/issues/12","labels":["x"],"complete":true},"ageMs":0,"source":"live"}}}"#;

        let (exit, out, err) = go(
            &Canned(Some((200, reply.to_owned()))),
            &["issues", "12", "--repo", "acme/app", "--json"],
        );

        assert_eq!(
            (exit, out, err),
            (
                Exit::Code(0),
                "[{\"number\":12,\"kind\":\"issue\",\"title\":\"Bug\",\"state\":\"OPEN\",\"url\":\"https://github.com/acme/app/issues/12\",\"labels\":[\"x\"],\"source\":\"live\",\"ageSec\":0}]\n"
                    .to_owned(),
                String::new()
            )
        );
    }

    #[test]
    fn a_missing_item_has_its_row_and_no_failure() {
        let reply = r#"{"items":{"12":{"item":null,"ageMs":0,"source":"live"}}}"#;

        let (exit, out, _) = go(
            &Canned(Some((200, reply.to_owned()))),
            &["issues", "12", "--repo", "acme/app", "--json"],
        );

        assert_eq!(
            (exit, out.as_str()),
            (Exit::Code(0), "[{\"number\":12,\"error\":\"not found\"}]\n")
        );
    }

    const USAGE_HEAD: &str =
        "overbridge: usage: overbridge gh issues <n|owner/repo#n>... [--repo r]";

    // the wording is the TypeScript CLI's, recorded from `gh` runs
    #[rstest]
    #[case::no_subcommand(&[], USAGE_HEAD)]
    #[case::no_number(&["issues"], USAGE_HEAD)]
    #[case::bad_repo(&["issues", "1", "--repo", "nope"], "overbridge: --repo must be owner/name, got 'nope'; for example: overbridge gh issues 12 --repo acme/app\n")]
    #[case::no_claimed_pr(&["pr-state"], "overbridge: no PR number given and this workspace has no single claimed PR: overbridge gh pr-state <n>...\n")]
    fn a_refusal_is_worded_on_stderr_with_nothing_on_stdout(
        #[case] args: &[&str],
        #[case] said: &str,
    ) {
        let (exit, out, err) = go(&Canned(None), args);

        assert_eq!((exit, out), (Exit::Code(1), String::new()));
        assert!(err.starts_with(said), "{err}");
    }
    #[test]
    fn a_damaged_state_is_not_read_as_no_claims() {
        let root = tempfile::tempdir().unwrap();
        let env = Env {
            root: root.path().to_path_buf(),
            cwd: root.path().to_path_buf(),
            name: Some("ws1".to_owned()),
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        std::fs::create_dir_all(env.meta()).unwrap();
        std::fs::write(
            env.meta().join("state.json"),
            r#"{"workspaces":{"ws1":{"repos":[]}}}"#,
        )
        .unwrap();

        assert_eq!(
            claims(&env, "ws1").map_err(|why| why.to_string()),
            Err("state.json: workspaces.ws1.repos is an array, not a mapping".to_owned())
        );
    }
    #[test]
    fn pr_state_without_a_number_tells_of_a_damaged_state() {
        let root = tempfile::tempdir().unwrap();
        let env = Env {
            root: root.path().to_path_buf(),
            cwd: root.path().to_path_buf(),
            name: Some("ws1".to_owned()),
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        std::fs::create_dir_all(env.meta()).unwrap();
        std::fs::write(
            env.meta().join("state.json"),
            r#"{"workspaces":{"ws1":{"repos":[]}}}"#,
        )
        .unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());

        run(
            &env,
            &GitCli,
            &Canned(None),
            &["pr-state"],
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );

        let told = String::from_utf8_lossy(&err);
        assert_eq!(
            told.matches("state.json: workspaces.ws1.repos is an array")
                .count(),
            1,
            "{told}"
        );
    }
}
