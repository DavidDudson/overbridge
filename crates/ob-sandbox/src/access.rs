//! What a tool call reaches for: the hosts, ports, paths, programs and tools in it. Only targets are kept, never arguments.

use serde_json::Value;

use crate::config::Kind;

/// Where the call runs: enough to tell the workspace's own folders from the rest of the machine.
#[derive(Debug, Clone, Copy)]
pub struct Ctx<'a> {
    /// The workspaces root.
    pub root: &'a str,
    /// The workspace the agent is bound to.
    pub ws: &'a str,
    /// The user's home folder.
    pub home: &'a str,
}

impl Ctx<'_> {
    /// The workspace's folder.
    #[must_use]
    pub fn ws_dir(&self) -> String {
        format!("{}/{}", self.root.trim_end_matches('/'), self.ws)
    }

    /// The workspace's scratch folder.
    #[must_use]
    pub fn scratch(&self) -> String {
        format!(
            "{}/.overbridge/tmp/{}",
            self.root.trim_end_matches('/'),
            self.ws
        )
    }
}

/// One thing a call reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Access {
    pub(crate) kind: Kind,
    /// A host (`host` or `host:port`), `host:port` on this machine, a normalised path, a program name or a tool name.
    pub(crate) target: String,
    /// The program that reached it, for a Bash call.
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

/// Programs whose first plain argument is a host.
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

/// Git subcommands that reach the remote.
const GIT_REMOTE: [&str; 6] = ["clone", "fetch", "pull", "push", "ls-remote", "submodule"];

const REMOTE_HOST: &str = "git-remote";
const GH_HOST: &str = "api.github.com";
const SEARCH_TARGET: &str = "web-search";

/// A URL's parts.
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

/// Every `scheme://authority` in `text`.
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

/// A bare `host`, `host:port` or `user@host:path` word as a host access.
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

/// `scp`-style `user@host:path`: a host only when a colon follows it.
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

/// `localhost:3000`-style words.
fn local_word(word: &str, program: Option<&str>) -> Option<Access> {
    let word = word.trim_matches(|ch| matches!(ch, '"' | '\''));
    let (host, tail) = word.split_once(':')?;
    let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();

    (is_local(host) && !digits.is_empty())
        .then(|| host_access(host, digits.parse().ok(), None, program))
}

/// `path` as an absolute path with `.` and `..` folded; `None` for a relative one.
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

/// Where a command runs: the call's context and its working folder.
struct Place<'a> {
    ctx: &'a Ctx<'a>,
    cwd: &'a str,
}

/// What one argument of `program` reaches. `positional` is true until the first host argument is taken.
fn arg_accesses(
    out: &mut Vec<Access>,
    arg: &str,
    program: &str,
    positional: &mut bool,
    place: &Place<'_>,
) {
    let name = Some(program);

    for url in urls(arg) {
        push_unique(out, url_access(&url, name));
    }

    if let Some(access) = scp_host(arg, name).or_else(|| local_word(arg, name)) {
        push_unique(out, access);
    } else if *positional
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

fn bash(command: &str, ctx: &Ctx<'_>, cwd: &str) -> Vec<Access> {
    let mut out = Vec::new();
    let place = Place { ctx, cwd };

    for call in ob_shellview::command_invocations(command) {
        let program = call.program.clone();

        if program.is_empty() {
            continue;
        }

        let name = Some(program.as_str());

        push_unique(&mut out, Access::new(Kind::Exec, program.as_str(), name));

        if program == "gh" {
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

        for arg in &call.args {
            arg_accesses(&mut out, arg, &program, &mut positional, &place);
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

/// Everything the tool call `input` (a hook payload) reaches, as targets. A call that only uses overbridge's own tools reaches nothing.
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
        "REPL" => {
            for url in text(input, "code").into_iter().flat_map(urls) {
                push_unique(&mut out, url_access(&url, None));
            }
        }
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
        root: "/w",
        ws: "ws1",
        home: "/home/u",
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
    #[case("curl -s https://example.com/a?b=1", &[("exec", "curl"), ("net", "example.com")])]
    #[case("curl http://localhost:3000/x", &[("exec", "curl"), ("localhost", "localhost:3000")])]
    #[case("curl https://user:pw@evil.test:8443/p", &[("exec", "curl"), ("net", "evil.test:8443")])]
    #[case("git clone git@github.com:o/r.git", &[("exec", "git"), ("net", "git-remote"), ("net", "github.com")])]
    #[case("nc 127.0.0.1 9000", &[("exec", "nc"), ("localhost", "127.0.0.1:?")])]
    #[case("ls /etc/passwd ~/.ssh/id_rsa", &[("exec", "ls"), ("fs", "/etc/passwd"), ("fs", "/home/u/.ssh/id_rsa")])]
    #[case("cat /w/ws1/../ws2/x", &[("exec", "cat"), ("fs", "/w/ws2/x")])]
    #[case("gh pr view 3", &[("exec", "gh"), ("net", "api.github.com")])]
    #[case("echo hi", &[("exec", "echo")])]
    #[case("ssh -p 2222 evil.test", &[("exec", "ssh"), ("net", "evil.test")])]
    #[case("cat ../../ws2/.env", &[("exec", "cat"), ("fs", "/w/ws2/.env")])]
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
