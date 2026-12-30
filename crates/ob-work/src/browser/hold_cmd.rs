//! An agent's `DevTools` session for one workspace.
//!
//! `hold` owns the browser's debugging pipe, `mcp` starts `chrome-devtools-mcp`, and `attach`, the "browser"
//! `DevTools` MCP launches, only relays to the workspace's socket. None is a native tool: an agent cannot open
//! or close the panel.

use std::io::{Read as _, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;

use ob_browser::{ChildProcess, Hub, Shared, bind, guard_requests, serve, socket_path};

use super::{Fail, Machine, Target};
use crate::{Exit, Io};

/// The `DevTools` MCP binary, overridden by this variable.
const MCP_VAR: &str = "OVERBRIDGE_CHROME_DEVTOOLS_MCP";
const DEFAULT_MCP: &str = "chrome-devtools-mcp";
const READ_BYTES: usize = 64 * 1024;

fn say(io: &mut Io<'_>, text: &str) -> Exit {
    writeln!(io.err, "overbridge: {text}").unwrap_or_default();

    Exit::Code(1)
}

/// The value after `--socket`; anything after it is the browser's own command line or noise and is ignored.
fn socket_arg<'a>(args: &[&'a str]) -> Option<&'a str> {
    let at = args.iter().position(|word| *word == "--socket")?;

    args.get(at.saturating_add(1)).copied()
}

/// `browser hold --socket <path> -- <program> <args…>`: serves the browser's pipe on the socket until it exits. `browser open` starts it detached.
pub(crate) fn hold(args: &[&str], io: &mut Io<'_>) -> Exit {
    let (Some(socket), Some(at)) = (socket_arg(args), args.iter().position(|word| *word == "--"))
    else {
        return Exit::Fallback;
    };
    let Some((program, rest)) = args
        .get(at.saturating_add(1)..)
        .and_then(<[&str]>::split_first)
    else {
        return Exit::Fallback;
    };
    let socket = Path::new(socket);
    let listener = match bind(socket) {
        Ok(listener) => listener,
        Err(error) => return say(io, &format!("{}: {error}", socket.display())),
    };
    let mut browser = ChildProcess::new(
        (*program).to_owned(),
        rest.iter().map(|word| (*word).to_owned()).collect(),
        Vec::new(),
    )
    .in_parent_group();
    let Ok((pid, input, output)) = browser.launch_piped() else {
        std::fs::remove_file(socket).unwrap_or_default();

        return say(io, "the browser did not start with its debugging pipe");
    };

    let hub = Hub::new(pid).remembering(socket.with_extension("stop"));

    serve(&listener, output, input, &hub);
    std::fs::remove_file(socket).unwrap_or_default();

    Exit::Code(0)
}

/// `browser attach --socket <path>`: stdin is what `DevTools` MCP writes to the browser, stdout what it reads. The wrapper `mcp` writes points
/// fds 3 and 4 at them.
pub(crate) fn attach(args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some(socket) = socket_arg(args) else {
        return Exit::Fallback;
    };
    let stream = match ob_browser::connect(Path::new(socket)) {
        Ok(stream) => stream,
        Err(error) => return say(io, &format!("{socket}: {error}")),
    };
    let Ok(mut browser) = stream.try_clone() else {
        return say(io, "cannot share the socket");
    };
    let out = Shared::new(std::io::stdout());
    let mut replies = out.clone();

    thread::spawn(move || {
        let mut buffer = vec![0_u8; READ_BYTES];

        while let Ok(read) = browser.read(&mut buffer) {
            let Some(bytes) = buffer.get(..read).filter(|bytes| !bytes.is_empty()) else {
                return;
            };

            if replies
                .write_all(bytes)
                .and_then(|()| replies.flush())
                .is_err()
            {
                return;
            }
        }
    });

    guard_requests(std::io::stdin().lock(), stream, out);

    Exit::Code(0)
}

/// A path as one word of a `sh` script; `None` when it holds a quote or a newline.
fn word(path: &Path) -> Option<String> {
    let text = path.to_str()?;

    (!text.contains(['\'', '\n'])).then(|| format!("'{text}'"))
}

/// The "browser" `DevTools` MCP launches: a script that points fds 3 and 4 at stdin and stdout of `browser attach`.
pub(super) fn wrapper(machine: &dyn Machine, socket: &Path) -> Result<PathBuf, Fail> {
    let (Some(exe), Some(sock)) = (word(Path::new(&machine.exe())), word(socket)) else {
        return Err(Fail(
            "a path with a quote or a newline cannot be used".to_owned(),
        ));
    };
    ob_browser::private_folder(socket)
        .map_err(|error| Fail(format!("{}: {error}", socket.display())))?;
    let path = socket.with_extension("attach");
    let script = format!("#!/bin/sh\nexec {exe} browser attach --socket {sock} <&3 >&4\n");

    std::fs::write(&path, script).map_err(|error| Fail(format!("{}: {error}", path.display())))?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
        .map_err(|error| Fail(format!("{}: {error}", path.display())))?;

    Ok(path)
}

/// `browser mcp`: replaces this process with `chrome-devtools-mcp`, pointed at this workspace's panel and no other.
pub(crate) fn mcp(machine: &dyn Machine, target: &Target<'_>, io: &mut Io<'_>) -> Exit {
    if !target.drive {
        return say(
            io,
            "driving the browser panel is off. The root config.yml needs `guard.browser-mcp: true`",
        );
    }

    let socket = match socket_path(&machine.socket_dir(), target.repo, target.ws) {
        Ok(path) if path.exists() => path,
        Ok(path) => {
            return say(
                io,
                &format!(
                    "the browser panel is not open for {} ({} is missing). The user opens it first",
                    target.ws,
                    path.display()
                ),
            );
        }
        Err(error) => return say(io, &error.to_string()),
    };
    let browser = match wrapper(machine, &socket) {
        Ok(path) => path,
        Err(Fail(text)) => return say(io, &text),
    };
    let program = std::env::var(MCP_VAR).unwrap_or_else(|_| DEFAULT_MCP.to_owned());
    let error = Command::new(&program)
        .arg("--executablePath")
        .arg(&browser)
        .exec();

    say(io, &format!("{program}: {error}"))
}
