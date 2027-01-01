//! `overbridge gh api`: `gh api` with its reads served from the server's shared cache. Anything else runs `gh`
//! here, and a write drops what the cache holds.

use std::io::Read as _;
use std::time::Duration;

use ob_cli::Env;
use ob_forge::{Forge, GhReply, GhRequest, parse_reply};
use ob_ghcli::{GhBytes, GhCall, GhProcess, RateGate, system_clock};
use ob_proto::state_view::StateError;

use crate::gh::{claims, slug_of_dir};
use crate::skill::refuse;
use crate::{Exit, Io, Server};

/// A direct run may page through a large list or upload a file.
const LIMIT: Duration = Duration::from_secs(600);
/// Variables that point `gh` somewhere the server's own `gh` does not.
const OVERRIDES: [&str; 6] = [
    "GH_HOST",
    "GH_TOKEN",
    "GH_ENTERPRISE_TOKEN",
    "GITHUB_TOKEN",
    "GITHUB_ENTERPRISE_TOKEN",
    "GH_CONFIG_DIR",
];
/// Flags of `gh api` whose next word is a value, so `--fresh` there is data.
const VALUE_FLAGS: [&str; 16] = [
    "-f",
    "--raw-field",
    "-F",
    "--field",
    "-H",
    "--header",
    "-q",
    "--jq",
    "-t",
    "--template",
    "-X",
    "--method",
    "-p",
    "--preview",
    "--input",
    "--hostname",
];

/// Run `gh api` with these words and this stdin.
type RunGh<'a> = dyn Fn(&[String], Option<&str>) -> Result<GhBytes, String> + 'a;

/// What the command needs from the machine.
struct Machine<'a> {
    run: &'a RunGh<'a>,
    stdin: &'a dyn Fn() -> Result<String, String>,
    overridden: bool,
    forge: Forge,
    /// Why GitHub must not be called now.
    held: Option<String>,
}

/// `gh api ...`.
pub(crate) fn run(
    env: &Env,
    (server, forge): (&dyn Server, Forge),
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let machine = Machine {
        run: &|words, input| {
            let words: Vec<&str> = std::iter::once("api")
                .chain(words.iter().map(String::as_str))
                .collect();

            GhProcess::default()
                .run_bytes(&GhCall::new(&words, LIMIT).with_input(input))
                .map_err(|err| err.to_string())
        },
        stdin: &|| {
            let mut text = String::new();

            std::io::stdin()
                .read_to_string(&mut text)
                .map(|_| text)
                .map_err(|err| format!("cannot read stdin: {err}"))
        },
        overridden: OVERRIDES
            .iter()
            .any(|name| std::env::var_os(name).is_some()),
        forge,
        held: RateGate::for_process(system_clock())
            .hold(0)
            .filter(|hold| hold.hard)
            .map(|hold| hold.reason),
    };

    run_on(env, server, args, io, &machine)
}

/// The repo `gh` would take `{owner}` and `{repo}` from.
fn repo_here(env: &Env) -> Result<Option<String>, StateError> {
    if let Ok(named) = std::env::var("GH_REPO") {
        let mut parts = named.rsplit('/');

        return Ok(parts
            .next()
            .zip(parts.next())
            .map(|(name, owner)| format!("{owner}/{name}")));
    }
    if let Some(here) = slug_of_dir(&env.cwd) {
        return Ok(Some(here));
    }
    let Some(ws) = env.name.as_deref() else {
        return Ok(None);
    };

    Ok(match claims(env, ws)?.as_deref() {
        Some([(name, ..)]) => slug_of_dir(&env.root.join(ws).join(name)),
        _ => None,
    })
}

/// Takes our own flag `name` out of the words.
fn without_flag(words: Vec<String>, name: &str) -> (Vec<String>, bool) {
    let mut found = false;
    let mut value = false;
    let kept = words
        .into_iter()
        .filter(|word| {
            let ours = !value && word == name;

            value = !value && VALUE_FLAGS.contains(&word.as_str());
            found |= ours;
            !ours
        })
        .collect();

    (kept, found)
}

#[expect(
    clippy::literal_string_with_formatting_args,
    reason = "these are gh's own placeholders"
)]
fn filled(word: &str, repo: Option<&str>) -> String {
    match repo.and_then(|repo| repo.split_once('/')) {
        Some((owner, name)) => word.replace("{owner}", owner).replace("{repo}", name),
        None => word.to_owned(),
    }
}

/// The endpoint with its placeholders filled; fields are left to `gh`.
fn with_repo(forge: Forge, args: Vec<String>, repo: Option<&str>) -> Vec<String> {
    let Some(endpoint) = (forge.api_endpoint)(&args).map(str::to_owned) else {
        return args;
    };
    let full = filled(&endpoint, repo);

    args.into_iter()
        .map(|word| if word == endpoint { full.clone() } else { word })
        .collect()
}

/// What a write to `args` may have changed, as the path that drops it.
fn invalidate_path(args: &[String], repo: Option<&str>) -> Option<String> {
    let mut parts = args.iter().find_map(|word| {
        let mut parts = word.trim_start_matches('/').split('/');

        (parts.next() == Some("repos")).then_some(parts)
    });
    let slug = parts
        .as_mut()
        .and_then(|parts| Some(format!("{}/{}", parts.next()?, parts.next()?)));
    let number = parts
        .and_then(|mut parts| {
            matches!(parts.next(), Some("issues" | "pulls")).then(|| parts.next())?
        })
        .and_then(|number| number.parse::<u64>().ok());
    let slug = slug.or_else(|| repo.map(str::to_owned))?;
    let numbers = number.map_or_else(String::new, |number| format!("&numbers={number}"));

    Some(format!("/gh/invalidate?repo={slug}{numbers}"))
}

fn served(server: &dyn Server, args: &[String], fresh: bool) -> Option<GhReply> {
    let request = GhRequest::Api {
        args: args.to_vec(),
        fresh,
    };

    server
        .post("/gh/read", &request.to_body())
        .filter(|(status, _)| *status == 200)
        .and_then(|(_, body)| parse_reply(&body).ok())
        .filter(|reply| !reply.direct)
}

fn print(io: &mut Io<'_>, reply: GhReply) -> Option<Exit> {
    let api = reply.api?;

    if let Some(why) = reply.error {
        drop(writeln!(io.err, "overbridge: held answer, {why}"));
    } else if let Some(secs) = reply.age_ms.map(|age| age / 1000).filter(|secs| *secs > 0) {
        drop(writeln!(
            io.err,
            "overbridge: cached {secs}s ago; --fresh reads live"
        ));
    }
    let wrote = io
        .out
        .write_all(api.stdout.as_bytes())
        .and_then(|()| io.err.write_all(api.stderr.as_bytes()));

    Some(Exit::Code(if wrote.is_ok() { api.code } else { 1 }))
}

fn reads_stdin(args: &[String]) -> bool {
    args.iter()
        .any(|word| word == "--input=-" || word.ends_with("=@-"))
        || args
            .windows(2)
            .any(|pair| matches!(pair, [flag, value] if flag == "--input" && value == "-"))
}

fn run_on(
    env: &Env,
    server: &dyn Server,
    args: &[&str],
    io: &mut Io<'_>,
    machine: &Machine<'_>,
) -> Exit {
    let words = args.iter().map(|arg| (*arg).to_owned()).collect();
    let (words, fresh) = without_flag(words, "--fresh");
    let (words, read_only) = without_flag(words, "--read-only");
    let repo = repo_here(env).unwrap_or_else(|why| {
        drop(writeln!(io.err, "overbridge: {why}"));

        None
    });
    let words = with_repo(machine.forge, words, repo.as_deref());
    let read = (machine.forge.api_read)(&words);

    if read_only && read.is_none() {
        return refuse(
            io,
            "gh api: this call may write or read a local file, which the native tool does not do. Run it as `overbridge gh api` in Bash",
        );
    }
    if read.as_ref().is_some_and(|read| read.cacheable)
        && !machine.overridden
        && let Some(exit) = served(server, &words, fresh).and_then(|reply| print(io, reply))
    {
        return exit;
    }
    if let Some(why) = &machine.held {
        return refuse(io, why);
    }
    let input = match reads_stdin(&words).then(|| (machine.stdin)()).transpose() {
        Ok(input) => input,
        Err(why) => return refuse(io, &why),
    };
    if read.is_none() {
        let line: Vec<&str> = core::iter::once("api")
            .chain(words.iter().map(String::as_str))
            .collect();
        if let Err(why) = crate::private::gh(&env.root, &line, &env.cwd, input.as_deref()) {
            return refuse(io, &why);
        }
    }
    let done = (machine.run)(&words, input.as_deref());

    // a failed write may still have changed something
    if read.is_none()
        && let Some(path) = invalidate_path(&words, repo.as_deref())
    {
        drop(server.post(&path, ""));
    }
    match done {
        Ok(done) => {
            let wrote = io
                .out
                .write_all(&done.stdout)
                .and_then(|()| io.err.write_all(&done.stderr));

            Exit::Code(if wrote.is_ok() {
                done.code.unwrap_or(1)
            } else {
                1
            })
        }
        Err(why) => refuse(io, &why),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    /// Answers every read with `cached` and records what was posted.
    #[derive(Default)]
    struct Canned {
        reply: Option<&'static str>,
        posted: Mutex<Vec<String>>,
        held: Option<&'static str>,
    }

    impl Server for Canned {
        fn post(&self, path: &str, _body: &str) -> Option<(u16, String)> {
            self.posted.lock().unwrap().push(path.to_owned());
            self.reply.map(|reply| (200, reply.to_owned()))
        }
    }

    fn go(server: &Canned, args: &[&str]) -> (Exit, String, Vec<Vec<String>>) {
        let dir = tempfile::tempdir().unwrap();
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let ran = Mutex::new(Vec::new());
        let machine = Machine {
            run: &|words, _| {
                ran.lock().unwrap().push(words.to_vec());
                Ok(GhBytes {
                    code: Some(0),
                    stdout: b"live".to_vec(),
                    stderr: Vec::new(),
                })
            },
            stdin: &|| Ok(String::new()),
            overridden: false,
            forge: ob_provider_github_run::FORGE,
            held: server.held.map(str::to_owned),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        };
        let exit = run_on(&env, server, args, &mut io, &machine);
        let ran = ran.lock().unwrap().clone();

        (exit, String::from_utf8(out).unwrap(), ran)
    }

    const HELD: &str = r#"{"api":{"code":0,"stdout":"held","stderr":""},"ageMs":0}"#;

    #[rstest]
    #[case::cached_read(Some(HELD), &["repos/o/r/pulls/5"], "held", &["/gh/read"])]
    #[case::no_server(None, &["repos/o/r/pulls/5"], "live", &["/gh/read"])]
    #[case::store_cannot_carry(Some(r#"{"direct":true}"#), &["repos/o/r"], "live", &["/gh/read"])]
    #[case::download(Some(HELD), &["repos/o/r/zipball"], "live", &[])]
    #[case::write(
        Some(HELD),
        &["repos/o/r/issues/5/comments", "-f", "body=--fresh"],
        "live",
        &["/gh/invalidate?repo=o/r&numbers=5"]
    )]
    fn only_a_shared_read_is_served(
        #[case] reply: Option<&'static str>,
        #[case] args: &[&str],
        #[case] out: &str,
        #[case] posted: &[&str],
    ) {
        let server = Canned {
            reply,
            ..Canned::default()
        };
        let (exit, said, _) = go(&server, args);

        assert_eq!((exit, said.as_str()), (Exit::Code(0), out));
        assert_eq!(*server.posted.lock().unwrap(), posted);
    }

    #[test]
    fn our_flags_never_reach_gh() {
        let (_, _, ran) = go(
            &Canned::default(),
            &["--fresh", "--read-only", "rate_limit"],
        );

        assert_eq!(ran, vec![vec!["rate_limit".to_owned()]]);
    }

    #[test]
    fn a_paused_gate_stops_a_direct_call() {
        let server = Canned {
            held: Some("paused"),
            ..Canned::default()
        };
        let (exit, _, ran) = go(&server, &["-XDELETE", "repos/o/r"]);

        assert_eq!((exit, ran.len()), (Exit::Code(1), 0));
    }

    #[test]
    fn a_read_only_call_refuses_a_write() {
        let (exit, _, ran) = go(
            &Canned::default(),
            &["--read-only", "-XDELETE", "repos/o/r"],
        );

        assert_eq!((exit, ran.len()), (Exit::Code(1), 0));
    }
}
