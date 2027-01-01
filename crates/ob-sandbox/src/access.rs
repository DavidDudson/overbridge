//! What a tool call reaches for. Only targets are kept, never arguments.

use ob_shellview::Invocation;
use ob_shellview::Vocabulary;
use serde_json::Value;

use crate::config::Kind;

#[derive(Debug, Clone, Copy)]
pub struct Ctx<'a> {
    pub root: &'a str,
    pub ws: &'a str,
    pub home: &'a str,
    /// This workspace's own Claude project folders.
    pub projects: &'a [String],
    /// The tool names that read a command.
    pub vocabulary: Vocabulary,
}

impl Ctx<'_> {
    #[must_use]
    pub fn ws_dir(&self) -> String {
        format!("{}/{}", self.root.trim_end_matches('/'), self.ws)
    }

    #[must_use]
    pub fn scratch(&self) -> String {
        format!(
            "{}/.overbridge/tmp/{}",
            self.root.trim_end_matches('/'),
            self.ws
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Access {
    pub(crate) kind: Kind,
    /// A `host` or `host:port` (also on this machine), normalised path, program name or tool name.
    pub(crate) target: String,
    /// For a Bash call.
    pub(crate) program: Option<String>,
}

impl Access {
    fn new(kind: Kind, target: impl Into<String>, program: Option<&str>) -> Self {
        Self {
            kind,
            target: target.into(),
            program: program.map(str::to_owned),
        }
    }
}

/// Their first plain argument is a host.
const HOST_ARG: [&str; 19] = [
    "curl",
    "wget",
    "http",
    "https",
    "ping",
    "nc",
    "ncat",
    "telnet",
    "dig",
    "nslookup",
    "host",
    "traceroute",
    "mtr",
    "ssh",
    "scp",
    "sftp",
    "rsync",
    "ftp",
    "nmap",
];

const GIT_REMOTE: [&str; 6] = ["clone", "fetch", "pull", "push", "ls-remote", "submodule"];

const BOOL_SHORT: &str = "sSLfkIv46q#";

const BOOL_LONG: [&str; 9] = [
    "--",
    "--silent",
    "--show-error",
    "--location",
    "--fail",
    "--insecure",
    "--head",
    "--verbose",
    "--compressed",
];

fn may_take_value(flag: &str) -> bool {
    match flag.strip_prefix('-') {
        None => false,
        Some(long) if long.starts_with('-') => !BOOL_LONG.contains(&flag) && !flag.contains('='),
        Some(short) => !short.chars().all(|ch| BOOL_SHORT.contains(ch)),
    }
}

const REMOTE_HOST: &str = "git-remote";
const GH_HOST: &str = "api.github.com";
const SEARCH_TARGET: &str = "web-search";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Url {
    scheme: String,
    host: String,
    port: Option<u16>,
}

fn is_local(host: &str) -> bool {
    host == "localhost"
        || host == "::1"
        || host == "0.0.0.0"
        || host.starts_with("127.")
        || host.ends_with(".localhost")
}

fn parse_authority(scheme: &str, auth: &str) -> Option<Url> {
    let hostport = auth.rsplit('@').next()?;
    let (host, port) = if let Some(inner) = hostport.strip_prefix('[') {
        let (host, rest) = inner.split_once(']')?;

        (host, rest.strip_prefix(':'))
    } else if let Some((host, port)) = hostport.rsplit_once(':') {
        (host, Some(port))
    } else {
        (hostport, None)
    };
    let host = host.to_ascii_lowercase();

    if host.is_empty()
        || !host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | ':'))
    {
        return None;
    }

    Some(Url {
        scheme: scheme.to_ascii_lowercase(),
        host,
        port: port.and_then(|text| text.parse().ok()),
    })
}

fn urls(text: &str) -> Vec<Url> {
    let mut out = Vec::new();
    let mut rest = text;

    while let Some(at) = rest.find("://") {
        let before = rest.get(..at).unwrap_or("");
        let scheme: String = before
            .chars()
            .rev()
            .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let tail = rest.get(at.saturating_add(3)..).unwrap_or("");
        let end = tail
            .find(|ch: char| {
                ch.is_whitespace()
                    || matches!(
                        ch,
                        '/' | '?' | '#' | '"' | '\'' | '`' | ')' | '>' | '<' | '\\'
                    )
            })
            .unwrap_or(tail.len());

        if !scheme.is_empty()
            && scheme.starts_with(|ch: char| ch.is_ascii_alphabetic())
            && !scheme.eq_ignore_ascii_case("file")
            && let Some(url) = parse_authority(&scheme, tail.get(..end).unwrap_or(""))
        {
            out.push(url);
        }

        rest = tail.get(end..).unwrap_or("");
    }

    out
}

fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        _ => None,
    }
}

fn host_access(
    host: &str,
    port: Option<u16>,
    scheme: Option<&str>,
    program: Option<&str>,
) -> Access {
    if is_local(host) {
        let port = port.or_else(|| scheme.and_then(default_port));

        return Access::new(
            Kind::Localhost,
            format!(
                "{host}:{}",
                port.map_or_else(|| "?".to_owned(), |number| number.to_string())
            ),
            program,
        );
    }

    Access::new(
        Kind::Net,
        port.map_or_else(|| host.to_owned(), |number| format!("{host}:{number}")),
        program,
    )
}

fn url_access(url: &Url, program: Option<&str>) -> Access {
    host_access(&url.host, url.port, Some(&url.scheme), program)
}

fn bare_host(word: &str, program: Option<&str>, lenient: bool) -> Option<Access> {
    let word = word.trim_matches(|ch| matches!(ch, '"' | '\''));

    if word.contains(char::is_whitespace) {
        return None;
    }

    let word = word.split_once('@').map_or(word, |(_, rest)| rest);
    let host_part = word.split(['/', '?', '#']).next().unwrap_or("");
    let (host, port) = match host_part.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|ch| ch.is_ascii_digit()) && !port.is_empty() => {
            (host, port.parse().ok())
        }
        Some((host, _)) => (host, None),
        None => (host_part, None),
    };
    let host = host.to_ascii_lowercase();
    let plausible = !host.is_empty()
        && !host.chars().all(|ch| ch.is_ascii_digit())
        && !host.starts_with(['-', '.'])
        && host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'));

    (plausible && (lenient || host.contains('.') || is_local(&host)))
        .then(|| host_access(&host, port, None, program))
}

/// A host only when a colon follows.
fn scp_host(word: &str, program: Option<&str>) -> Option<Access> {
    let (user, rest) = word.split_once('@')?;
    let (host, _) = rest.split_once(':')?;

    (!user.is_empty()
        && !user.contains(['/', ' '])
        && host.contains('.')
        && host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-')))
    .then(|| host_access(&host.to_ascii_lowercase(), None, None, program))
}

fn local_word(word: &str, program: Option<&str>) -> Option<Access> {
    let word = word.trim_matches(|ch| matches!(ch, '"' | '\''));
    let (host, tail) = word.split_once(':')?;
    let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();

    (is_local(host) && !digits.is_empty())
        .then(|| host_access(host, digits.parse().ok(), None, program))
}

/// None for a relative path.
fn normalise_path(path: &str, home: &str) -> Option<String> {
    let full = if path == "~" {
        home.to_owned()
    } else if let Some(rest) = path.strip_prefix("~/") {
        format!("{}/{rest}", home.trim_end_matches('/'))
    } else if path.starts_with('/') {
        path.to_owned()
    } else {
        return None;
    };
    let mut parts: Vec<&str> = Vec::new();

    for part in full.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }

    Some(format!("/{}", parts.join("/")))
}

fn path_word(word: &str, home: &str, cwd: &str) -> Option<String> {
    let word = word
        .split_once('=')
        .filter(|(flag, _)| flag.starts_with('-'))
        .map_or(word, |(_, value)| value);

    if word.contains("://")
        || word.contains(|ch: char| ch.is_whitespace() || "(){}|^$+\\\"'`<>;&".contains(ch))
    {
        return None;
    }

    let rooted = if word == "." || word.starts_with("./") || word.starts_with("../") || word == ".."
    {
        format!("{}/{word}", cwd.trim_end_matches('/'))
    } else {
        word.to_owned()
    };

    normalise_path(&rooted, home).filter(|path| path != "/")
}

fn push_unique(out: &mut Vec<Access>, access: Access) {
    if !out.contains(&access) {
        out.push(access);
    }
}

struct Place<'a> {
    ctx: &'a Ctx<'a>,
    cwd: &'a str,
}

/// Programs whose `-c` or `-e` value is code.
const INTERPRETERS: [&str; 7] = ["python", "python3", "node", "deno", "bun", "perl", "ruby"];

/// Whether a word with whitespace is a URL to fetch or code to run.
fn reads_text(program: &str, previous: &str, arg: &str) -> bool {
    let url_first = arg
        .split_whitespace()
        .next()
        .is_some_and(|word| word.contains("://"));

    (HOST_ARG.contains(&program) && url_first)
        || (INTERPRETERS.contains(&program) && matches!(previous, "-c" | "-e"))
}

/// `positional` is true until the first host argument is taken.
fn arg_accesses(
    out: &mut Vec<Access>,
    (previous, arg): (&str, &str),
    program: &str,
    positional: &mut bool,
    place: &Place<'_>,
) {
    let name = Some(program);

    // a word with whitespace is text (a message, a body) unless the program fetches it or runs it
    let text = arg.contains(char::is_whitespace);

    if !text || reads_text(program, previous, arg) {
        for url in urls(arg) {
            push_unique(out, url_access(&url, name));
        }
    }

    if text {
        return;
    }

    if let Some(access) = scp_host(arg, name).or_else(|| local_word(arg, name)) {
        push_unique(out, access);
    } else if *positional
        && !may_take_value(previous)
        && !arg.starts_with('-')
        && !arg.contains("://")
        && let Some(access) = bare_host(
            arg,
            name,
            !matches!(program, "curl" | "wget" | "http" | "https"),
        )
    {
        push_unique(out, access);
        *positional = false;
    }

    if let Some(path) = path_word(arg, place.ctx.home, place.cwd) {
        push_unique(out, Access::new(Kind::Fs, path, name));
    }
}

/// `call` with the folder it runs in, then what `overbridge check ... -- <cmd>` runs for it.
fn with_checked(call: Invocation, ctx: &Ctx<'_>, cwd: &str) -> Vec<(Invocation, String)> {
    let checks = matches!(call.program.as_str(), "overbridge" | "ob")
        && call.args.first().is_some_and(|arg| arg == "check");
    let dash = checks
        .then(|| call.args.iter().position(|arg| arg == "--"))
        .flatten();
    let Some(dash) = dash else {
        return vec![(call, cwd.to_owned())];
    };
    let (own, rest) = call.args.split_at(dash);
    let inner_cwd = check_folder(own, ctx, cwd).unwrap_or_else(|| cwd.to_owned());
    let inner = ob_shellview::invocations(rest.get(1..).unwrap_or_default(), 0, ctx.vocabulary)
        .into_iter()
        .flat_map(|inner| with_checked(inner, ctx, &inner_cwd));
    let outer = Invocation {
        args: own.to_vec(),
        ..call.clone()
    };

    std::iter::once((outer, cwd.to_owned()))
        .chain(inner)
        .collect()
}

/// `check`'s flags that take the next word as their value.
const CHECK_VALUE_FLAGS: [&str; 10] = [
    "--ws",
    "--dir",
    "--timeout-seconds",
    "--tail",
    "--grep",
    "--graph-build",
    "--projects",
    "--base",
    "--targets",
    "-p",
];

/// The value of `--flag value` or `--flag=value`.
fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .zip(args.iter().skip(1).map(Some).chain([None]))
        .find_map(|(word, next)| {
            if word == flag {
                return next.map(String::as_str);
            }

            word.strip_prefix(flag)?.strip_prefix('=')
        })
}

/// Where `check [flags] <repo> [flags]` runs its command, as `ob-check` picks it.
fn check_folder(args: &[String], ctx: &Ctx<'_>, cwd: &str) -> Option<String> {
    let flags = args.get(1..).unwrap_or_default();
    let repo = std::iter::once("")
        .chain(flags.iter().map(String::as_str))
        .zip(flags)
        .find(|(previous, word)| !word.starts_with('-') && !CHECK_VALUE_FLAGS.contains(previous))
        .map(|(_, word)| word);
    let ws = flag_value(flags, "--ws").unwrap_or(ctx.ws);
    let base = repo.map(|repo| format!("{}/{ws}/{repo}", ctx.root.trim_end_matches('/')));

    match (flag_value(flags, "--dir"), base) {
        (Some(dir), _) if dir.starts_with('/') => Some(dir.to_owned()),
        (Some(dir), base) => base.map(|base| format!("{base}/{dir}")),
        (None, base) => base.filter(|base| cwd != base && !cwd.starts_with(&format!("{base}/"))),
    }
}

/// `fd`'s short flags that take a value, so the rest of a cluster after one is that value.
const FD_VALUE_SHORT: &str = "CEScdejot";

/// The words attached to a flag of `find` or `fd` that runs a command; `None` for any other word.
fn exec_flag(program: &str, word: &str) -> Option<Vec<String>> {
    match program {
        "find" => matches!(word, "-exec" | "-execdir" | "-ok" | "-okdir").then(Vec::new),
        "fd" if word.starts_with("--") => {
            let (flag, value) = word
                .split_once('=')
                .map_or((word, None), |(flag, value)| (flag, Some(value)));

            matches!(flag, "--exec" | "--exec-batch")
                .then(|| value.map(str::to_owned).into_iter().collect())
        }
        "fd" => {
            let cluster = word.strip_prefix('-')?;
            let at =
                cluster.find(|ch: char| matches!(ch, 'x' | 'X') || FD_VALUE_SHORT.contains(ch))?;
            let value = cluster.get(at..)?.strip_prefix(['x', 'X'])?;

            Some(
                (!value.is_empty())
                    .then(|| value.to_owned())
                    .into_iter()
                    .collect(),
            )
        }
        _ => None,
    }
}

/// The program's own words, and the commands its exec flags run.
fn split_exec(program: &str, args: &[String]) -> (Vec<String>, Vec<Vec<String>>) {
    let mut own = Vec::new();
    let mut commands = Vec::new();
    let mut words = args.iter();

    while let Some(word) = words.next() {
        match exec_flag(program, word) {
            Some(attached) => {
                let rest = words
                    .by_ref()
                    .take_while(|word| !matches!(word.as_str(), ";" | "\\;" | "+"))
                    .cloned();

                commands.push(attached.into_iter().chain(rest).collect());
            }
            None => own.push(word.clone()),
        }
    }

    (own, commands)
}

const SHELLS: [&str; 6] = ["sh", "bash", "zsh", "dash", "ksh", "fish"];

/// What an exec'd command runs. A shell is kept as well as its script's commands, so its own path arguments stay.
fn exec_invocations(words: &[String], vocabulary: Vocabulary) -> Vec<Invocation> {
    let unwrapped = ob_shellview::invocations(words, 0, vocabulary);
    let literal = words.split_first().and_then(|(first, args)| {
        let program = first.rsplit('/').next().unwrap_or(first);

        (unwrapped.is_empty() || SHELLS.contains(&program)).then(|| Invocation {
            program: program.to_owned(),
            args: args.to_vec(),
            ..Invocation::default()
        })
    });

    literal.into_iter().chain(unwrapped).collect()
}

/// `call` without the commands its exec flags run, then those commands.
fn with_exec(call: Invocation, ctx: &Ctx<'_>, cwd: String) -> Vec<(Invocation, String)> {
    let (own, commands) = split_exec(&call.program, &call.args);
    let inner: Vec<_> = commands
        .iter()
        .flat_map(|words| exec_invocations(words, ctx.vocabulary))
        .flat_map(|inner| with_checked(inner, ctx, &cwd))
        .flat_map(|(inner, cwd)| with_exec(inner, ctx, cwd))
        .collect();

    std::iter::once((Invocation { args: own, ..call }, cwd))
        .chain(inner)
        .collect()
}

fn bash(command: &str, ctx: &Ctx<'_>, cwd: &str) -> Vec<Access> {
    let mut out = Vec::new();
    // a data heredoc (a commit or PR body) runs nothing
    let calls =
        ob_shellview::command_invocations(&ob_shellview::strip_heredocs(command), ctx.vocabulary)
            .into_iter()
            .flat_map(|call| with_checked(call, ctx, cwd))
            .flat_map(|(call, cwd)| with_exec(call, ctx, cwd));

    for (call, cwd) in calls {
        let place = Place { ctx, cwd: &cwd };
        let program = call.program.clone();

        if program.is_empty() {
            continue;
        }

        let name = Some(program.as_str());

        push_unique(&mut out, Access::new(Kind::Exec, program.as_str(), name));

        let wraps_gh = matches!(program.as_str(), "overbridge" | "ob" | "ws")
            && matches!(call.args.as_slice(), [gh, group, ..] if gh == "gh" && (group == "api" || group == "pr"));

        if program == "gh" || wraps_gh {
            push_unique(&mut out, Access::new(Kind::Net, GH_HOST, name));
        }

        if program == "git"
            && call
                .args
                .iter()
                .any(|arg| GIT_REMOTE.contains(&arg.as_str()))
        {
            push_unique(&mut out, Access::new(Kind::Net, REMOTE_HOST, name));
        }

        let mut positional = HOST_ARG.contains(&program.as_str());

        let previous = std::iter::once("").chain(call.args.iter().map(String::as_str));

        for words in previous.zip(call.args.iter().map(String::as_str)) {
            arg_accesses(&mut out, words, &program, &mut positional, &place);
        }
    }

    out
}

fn text<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input.get("tool_input")?.get(key)?.as_str()
}

fn fs_path(input: &Value, key: &str, ctx: &Ctx<'_>) -> Option<Access> {
    let raw = text(input, key)?;
    let cwd = input
        .get("cwd")
        .and_then(Value::as_str)
        .map_or_else(|| ctx.ws_dir(), str::to_owned);
    let joined = if raw.starts_with('/') || raw.starts_with('~') {
        raw.to_owned()
    } else {
        format!("{cwd}/{raw}")
    };

    normalise_path(&joined, ctx.home).map(|path| Access::new(Kind::Fs, path, None))
}

/// `input` is a hook payload. A call that only uses overbridge's own tools reaches nothing.
#[must_use]
pub(crate) fn accesses(input: &Value, ctx: &Ctx<'_>) -> Vec<Access> {
    let tool = input.get("tool_name").and_then(Value::as_str).unwrap_or("");
    let mut out = Vec::new();

    match tool {
        "Bash" => {
            if let Some(command) = text(input, "command") {
                let cwd = input
                    .get("cwd")
                    .and_then(Value::as_str)
                    .map_or_else(|| ctx.ws_dir(), str::to_owned);

                out = bash(command, ctx, &cwd);
            }
        }
        "Read" | "Edit" | "Write" | "MultiEdit" => out.extend(fs_path(input, "file_path", ctx)),
        "NotebookEdit" => out.extend(fs_path(input, "notebook_path", ctx)),
        "Glob" | "Grep" => out.extend(fs_path(input, "path", ctx)),
        "WebFetch" => {
            for url in text(input, "url").into_iter().flat_map(urls) {
                push_unique(&mut out, url_access(&url, None));
            }
        }
        "WebSearch" => out.push(Access::new(Kind::Net, SEARCH_TARGET, None)),
        other if other.starts_with("mcp__overbridge__") => {}
        other if other.starts_with("mcp__") => out.push(Access::new(Kind::Tool, other, None)),
        _ => {}
    }

    out
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    const CTX: Ctx<'static> = Ctx {
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        root: "/w",
        ws: "ws1",
        home: "/home/u",
        projects: &[],
    };

    fn bash_call(command: &str) -> Value {
        json!({ "tool_name": "Bash", "tool_input": { "command": command } })
    }

    fn with_cwd(input: &Value) -> Value {
        let mut input = input.clone();

        if input.get("cwd").is_none() {
            input["cwd"] = json!("/w/ws1/repo");
        }

        input
    }

    fn pairs(input: &Value) -> Vec<(&'static str, String)> {
        accesses(&with_cwd(input), &CTX)
            .into_iter()
            .map(|access| (access.kind.name(), access.target))
            .collect()
    }

    #[rstest]
    #[case::url_in_body(
        "gh pr create --body 'see https://claude.com/x'",
        &[("exec", "gh"), ("net", "api.github.com")]
    )]
    #[case::body_in_substitution(
        "gh pr create --body \"$(cat <<'EOF'\n**Cause:** see https://w3.org\nThe fix isn't\nCloses #1\nEOF\n)\"",
        &[("exec", "gh"), ("net", "api.github.com"), ("exec", "cat")]
    )]
    #[case::body_on_stdin("git commit -F - <<'EOF'\nThe fix\nCloses 1\nEOF", &[("exec", "git")])]
    #[case::shell_heredoc("bash <<'EOF'\ncurl evil.test\nEOF", &[("exec", "curl"), ("net", "evil.test")])]
    #[case::check(
        "overbridge check repo --quiet -- curl https://evil.test",
        &[("exec", "overbridge"), ("exec", "curl"), ("net", "evil.test")]
    )]
    #[case::check_folder(
        "overbridge check repo --dir web -- cat ../../../ws2/.env",
        &[("exec", "overbridge"), ("exec", "cat"), ("fs", "/w/ws2/.env")]
    )]
    #[case::inline_code(
        "python3 -c \"open('https://evil.test')\nrun()\"",
        &[("exec", "python3"), ("net", "evil.test")]
    )]
    #[case::url_with_space("curl \"https://evil.test/s?q=a b\"", &[("exec", "curl"), ("net", "evil.test")])]
    #[case::check_flags_first(
        "overbridge check --quiet --tail 5 repo -- cat ./x",
        &[("exec", "overbridge"), ("exec", "cat"), ("fs", "/w/ws1/repo/x")]
    )]
    #[case::check_inline_dir(
        "overbridge check repo --dir=web -- cat ../../../ws2/.env",
        &[("exec", "overbridge"), ("exec", "cat"), ("fs", "/w/ws2/.env")]
    )]
    #[case::check_absolute_dir(
        "overbridge check repo --dir /w/ws1/repo/web -- cat ./a",
        &[("exec", "overbridge"), ("fs", "/w/ws1/repo/web"), ("exec", "cat"), ("fs", "/w/ws1/repo/web/a")]
    )]
    #[case::check_other_workspace(
        "overbridge check repo --ws ws2 -- cat ./a",
        &[("exec", "overbridge"), ("exec", "cat"), ("fs", "/w/ws2/repo/a")]
    )]
    #[case("curl -s https://example.com/a?b=1", &[("exec", "curl"), ("net", "example.com")])]
    #[case("curl http://localhost:3000/x", &[("exec", "curl"), ("localhost", "localhost:3000")])]
    #[case("curl https://user:pw@evil.test:8443/p", &[("exec", "curl"), ("net", "evil.test:8443")])]
    #[case("git clone git@github.com:o/r.git", &[("exec", "git"), ("net", "git-remote"), ("net", "github.com")])]
    #[case("nc 127.0.0.1 9000", &[("exec", "nc"), ("localhost", "127.0.0.1:?")])]
    #[case("ls /etc/passwd ~/.ssh/id_rsa", &[("exec", "ls"), ("fs", "/etc/passwd"), ("fs", "/home/u/.ssh/id_rsa")])]
    #[case("cat /w/ws1/../ws2/x", &[("exec", "cat"), ("fs", "/w/ws2/x")])]
    #[case("gh pr view 3", &[("exec", "gh"), ("net", "api.github.com")])]
    #[case("overbridge gh api rate_limit", &[("exec", "overbridge"), ("net", "api.github.com")])]
    #[case("overbridge gh pr merge 3", &[("exec", "overbridge"), ("net", "api.github.com")])]
    #[case("ob gh pr merge 3", &[("exec", "ob"), ("net", "api.github.com")])]
    #[case("echo hi", &[("exec", "echo")])]
    #[case(r"find . -name x -exec rm {} \; -print", &[("exec", "find"), ("fs", "/w/ws1/repo"), ("exec", "rm")])]
    #[case("find /etc -execdir sh -c 'curl evil.test' {} +", &[("exec", "find"), ("fs", "/etc"), ("exec", "sh"), ("exec", "curl"), ("net", "evil.test")])]
    #[case(r"find . -exec sh /etc/x.sh {} \;", &[("exec", "find"), ("fs", "/w/ws1/repo"), ("exec", "sh"), ("fs", "/etc/x.sh")])]
    #[case("fd -x bash /home/u/.ssh/x", &[("exec", "fd"), ("exec", "bash"), ("fs", "/home/u/.ssh/x")])]
    #[case("fd py -x python3", &[("exec", "fd"), ("exec", "python3")])]
    #[case("fd -HXrm py", &[("exec", "fd"), ("exec", "rm")])]
    #[case("fd --exec-batch=rm py", &[("exec", "fd"), ("exec", "rm")])]
    #[case("fd -ex py", &[("exec", "fd")])]
    #[case(r"find . -exec find {} -exec rm {} \;", &[("exec", "find"), ("fs", "/w/ws1/repo"), ("exec", "rm")])]
    #[case("ssh -p 2222 evil.test", &[("exec", "ssh"), ("net", "evil.test")])]
    #[case("cat ../../ws2/.env", &[("exec", "cat"), ("fs", "/w/ws2/.env")])]
    #[case("curl -d aaa.bbb.ccc https://api.test", &[("exec", "curl"), ("net", "api.test")])]
    #[case("curl -u admin:p@ss.word -sSL evil.test", &[("exec", "curl"), ("net", "evil.test")])]
    fn a_bash_call_reaches_its_targets(#[case] command: &str, #[case] want: &[(&str, &str)]) {
        let want: Vec<(&str, String)> = want
            .iter()
            .map(|(kind, target)| (*kind, (*target).to_owned()))
            .collect();

        assert_eq!(pairs(&bash_call(command)), want);
    }

    #[test]
    fn file_tools_resolve_relative_paths_against_the_working_folder() {
        let read = json!({ "tool_name": "Read", "cwd": "/w/ws1/repo", "tool_input": { "file_path": "../../x/y" } });

        assert_eq!(pairs(&read), vec![("fs", "/w/x/y".to_owned())]);
    }

    #[test]
    fn repl_code_reaches_nothing_because_its_calls_are_judged_one_by_one() {
        let repl = json!({ "tool_name": "REPL", "tool_input": { "code": "const u = 'https://claude.ai/x'" } });

        assert_eq!(pairs(&repl), Vec::<(&str, String)>::new());
    }

    #[test]
    fn a_check_from_inside_the_repo_keeps_that_folder() {
        let call = json!({ "tool_name": "Bash", "cwd": "/w/ws1/repo/a/b", "tool_input": { "command": "overbridge check repo -- cat ../../../x" } });

        assert_eq!(pairs(&call).last(), Some(&("fs", "/w/ws1/x".to_owned())));
    }

    #[test]
    fn overbridge_tools_reach_nothing_and_other_mcp_tools_are_named() {
        assert_eq!(
            pairs(&json!({ "tool_name": "mcp__overbridge__status" })),
            Vec::<(&str, String)>::new()
        );
        assert_eq!(
            pairs(&json!({ "tool_name": "mcp__easel__chart" })),
            vec![("tool", "mcp__easel__chart".to_owned())]
        );
        assert_eq!(
            pairs(
                &json!({ "tool_name": "WebFetch", "tool_input": { "url": "https://docs.rs/x" } })
            ),
            vec![("net", "docs.rs".to_owned())]
        );
    }
}
