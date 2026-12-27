//! `overbridge artifacts ls|view|add|viewer`: list, view and register what a workspace wrote for the user.
//! A failure is `overbridge: <message>`, exit 1.

mod gui;
mod markdown;
mod scan;
mod text;

#[cfg(test)]
mod tests;
mod viewer;
#[cfg(test)]
mod viewer_tests;

pub use gui::{Wanted, artifact_folders, gui_artifacts};

use std::io::Read as _;
use std::path::PathBuf;

use ob_cli::Env;
use ob_termtext::strip_ansi;
use serde_json::Value;

use self::scan::{Artifact, Dirs, Kind, ORCHESTRATOR};
use self::text::len16;
use crate::{Exit, Io};

/// A failure of the command, worded as it is printed after `overbridge: `.
struct Failure(String);

impl Failure {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

const KINDS: &str = "plan, test-plan, handoff, review, pr-body, check, scratch";

fn usage() -> String {
    format!(
        "usage: overbridge artifacts ls [--ws name | --all] [--kind k] [--json]
       overbridge artifacts view <id> [--ws name] [--raw]
       overbridge artifacts add --kind pr-body|test-plan|plan|scratch [--title text] [--ws name] [file|-]
       overbridge artifacts viewer [--ws name | --all] [--id id]
kinds: {KINDS}"
    )
}

/// What the machine around the command supplies.
pub(crate) struct Host {
    /// `CLAUDE_CONFIG_DIR`, else `~/.claude`: where transcripts live.
    pub(crate) claude: Option<PathBuf>,
    /// The terminal's columns when stdout is one.
    pub(crate) columns: Option<usize>,
}

impl Host {
    pub(crate) fn from_process() -> Self {
        let claude = std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".claude")));
        let stdout = std::io::stdout();
        let columns = rustix::termios::isatty(&stdout)
            .then(|| rustix::termios::tcgetwinsize(&stdout).ok())
            .flatten()
            .map(|size| usize::from(size.ws_col))
            .filter(|columns| *columns > 0);

        Self { claude, columns }
    }
}

#[derive(Default)]
struct Flags {
    ws: Option<String>,
    all: bool,
    kind: Option<String>,
    json: bool,
    raw: bool,
    title: Option<String>,
    id: Option<String>,
}

fn unknown(flag: &str) -> String {
    format!(
        "Unknown option '{flag}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{flag}\""
    )
}

/// Node's `parseArgs` over the options of this command, strict.
fn parse(args: &[&str]) -> Result<(Flags, Vec<String>), Failure> {
    let mut flags = Flags::default();
    let mut positionals = Vec::new();
    let mut words = args.iter().copied();

    while let Some(word) = words.next() {
        if word == "--" {
            positionals.extend(words.by_ref().map(str::to_owned));
            break;
        }
        let Some(long) = word.strip_prefix("--") else {
            if word.len() > 1 && word.starts_with('-') {
                return Err(Failure::new(unknown(
                    &word.chars().take(2).collect::<String>(),
                )));
            }
            positionals.push(word.to_owned());
            continue;
        };
        let (name, inline) = long
            .split_once('=')
            .map_or((long, None), |(name, value)| (name, Some(value)));
        let mut value = |flags_name: &str| -> Result<String, Failure> {
            inline
                .map(str::to_owned)
                .or_else(|| words.next().map(str::to_owned))
                .ok_or_else(|| {
                    Failure::new(format!("Option '--{flags_name} <value>' argument missing"))
                })
        };

        match name {
            "ws" => flags.ws = Some(value("ws")?),
            "kind" => flags.kind = Some(value("kind")?),
            "title" => flags.title = Some(value("title")?),
            "id" => flags.id = Some(value("id")?),
            "all" | "json" | "raw" => {
                if inline.is_some() {
                    return Err(Failure::new(format!(
                        "Option '--{name}' does not take an argument"
                    )));
                }
                match name {
                    "all" => flags.all = true,
                    "json" => flags.json = true,
                    _ => flags.raw = true,
                }
            }
            _ => return Err(Failure::new(unknown(&format!("--{name}")))),
        }
    }

    Ok((flags, positionals))
}

fn name_ok(name: &str) -> bool {
    let mut letters = name.chars();

    letters
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && letters.all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '.' | '_' | '-'))
}

/// `ws` when it is a workspace name or the orchestrator, so a `--ws ../..` never reaches the file system.
fn checked(ws: Option<String>) -> Result<Option<String>, Failure> {
    match ws {
        Some(name) if name != ORCHESTRATOR && !name_ok(&name) => {
            Err(Failure::new(format!("not a workspace name: {name}")))
        }
        other => Ok(other),
    }
}

/// `3m`, `2h`, `5d` since `at`.
pub(super) fn ago(at: f64, now: f64) -> String {
    let seconds = ((now - at) / 1000.0).floor().max(0.0);

    if seconds < 60.0 {
        format!("{seconds:.0}s")
    } else if seconds < 3600.0 {
        format!("{:.0}m", (seconds / 60.0).floor())
    } else if seconds < 86400.0 {
        format!("{:.0}h", (seconds / 3600.0).floor())
    } else {
        format!("{:.0}d", (seconds / 86400.0).floor())
    }
}

fn pad_end(text: &str, width: usize) -> String {
    format!("{text}{}", " ".repeat(width.saturating_sub(len16(text))))
}

fn ls_lines(list: &[Artifact], with_ws: bool, now: f64) -> Vec<String> {
    list.iter()
        .map(|artifact| {
            let id = if with_ws {
                format!("{}:{}", artifact.ws, artifact.id)
            } else {
                artifact.id.clone()
            };
            let age = ago(artifact.at, now);

            [
                id,
                format!("{}{age}", " ".repeat(4_usize.saturating_sub(len16(&age)))),
                pad_end(artifact.kind.name(), 9),
                pad_end(artifact.source, 10),
                artifact.title.clone(),
            ]
            .join("  ")
        })
        .collect()
}

fn json_text(text: &str) -> String {
    Value::String(text.to_owned()).to_string()
}

fn ls_json(list: &[Artifact]) -> String {
    let rows: Vec<String> = list
        .iter()
        .map(|artifact| {
            let mut fields = vec![
                format!("\"id\":{}", json_text(&artifact.id)),
                format!("\"ws\":{}", json_text(&artifact.ws)),
                format!("\"kind\":{}", json_text(artifact.kind.name())),
                format!("\"title\":{}", json_text(&artifact.title)),
                format!("\"at\":{}", scan::js_number(artifact.at)),
                format!("\"source\":{}", json_text(artifact.source)),
            ];
            if let Some(path) = &artifact.path {
                fields.push(format!("\"path\":{}", json_text(&path.to_string_lossy())));
            }

            format!("{{{}}}", fields.join(","))
        })
        .collect();

    format!("[{}]", rows.join(","))
}

/// A clock reading as a JavaScript number.
fn millis(now: u64) -> f64 {
    now.to_string().parse().unwrap_or(0.0)
}

struct Ctx<'a> {
    env: &'a Env,
    host: &'a Host,
    dirs: Dirs<'a>,
}

fn say(io: &mut Io<'_>, text: &str) -> Result<(), Failure> {
    writeln!(io.out, "{text}").map_err(|fault| Failure::new(fault.to_string()))
}

fn ls(ctx: &Ctx<'_>, flags: &Flags, io: &mut Io<'_>) -> Result<(), Failure> {
    let place = if flags.all {
        None
    } else {
        checked(flags.ws.clone().or_else(|| ctx.env.name.clone()))?
    };
    let mut list = scan::scan_artifacts(&ctx.dirs, place.as_deref());
    list.retain(|artifact| {
        flags
            .kind
            .as_deref()
            .is_none_or(|kind| artifact.kind.name() == kind)
    });

    if flags.json {
        say(io, &ls_json(&list))
    } else if list.is_empty() {
        writeln!(io.err, "no artifacts").map_err(|fault| Failure::new(fault.to_string()))
    } else {
        let now = millis(io.now_ms);
        say(io, &ls_lines(&list, place.is_none(), now).join("\n"))
    }
}

fn view(ctx: &Ctx<'_>, reference: &str, flags: &Flags, io: &mut Io<'_>) -> Result<(), Failure> {
    let from_ref = reference.split_once(':').map(|(first, _)| first.to_owned());
    let place = checked(
        flags
            .ws
            .clone()
            .or(from_ref)
            .or_else(|| ctx.env.name.clone()),
    )?;
    let all = scan::scan_artifacts(&ctx.dirs, None);
    let scoped: Vec<&Artifact> = all
        .iter()
        .filter(|artifact| Some(&artifact.ws) == place.as_ref())
        .collect();
    let everything: Vec<&Artifact> = all.iter().collect();
    let found = scan::find_artifact(reference, &scoped).or_else(|| {
        (place.is_none() || flags.ws.is_none())
            .then(|| scan::find_artifact(reference, &everything))
            .flatten()
    });
    let Some(found) = found else {
        return Err(Failure::new(format!(
            "no artifact {reference}; run overbridge artifacts ls"
        )));
    };
    let body = scan::artifact_text(found);

    if flags.raw {
        let end = if body.ends_with('\n') { "" } else { "\n" };
        write!(io.out, "{body}{end}").map_err(|fault| Failure::new(fault.to_string()))
    } else {
        let lines = markdown::render_markdown(&body, ctx.host.columns.unwrap_or(100).min(110));
        let shown = lines.join("\n");
        say(
            io,
            &if ctx.host.columns.is_some() {
                shown
            } else {
                strip_ansi(&shown)
            },
        )
    }
}

fn add(ctx: &Ctx<'_>, source: Option<&str>, flags: &Flags, io: &mut Io<'_>) -> Result<(), Failure> {
    let kind = flags
        .kind
        .as_deref()
        .and_then(Kind::parse)
        .filter(|kind| Kind::REGISTERABLE.contains(kind));
    let Some(kind) = kind else {
        return Err(Failure::new(format!(
            "add needs --kind pr-body|test-plan|plan|scratch\n{}",
            usage()
        )));
    };
    let Some(ws) = flags.ws.clone().or_else(|| ctx.env.name.clone()) else {
        return Err(Failure::new(
            "not inside a workspace. Either cd into one or pass --ws <name>".to_owned(),
        ));
    };
    if !has_workspace(ctx, &ws) {
        return Err(Failure::new(format!("no workspace '{ws}'")));
    }
    let content = match source {
        None | Some("-") => {
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .map_err(|fault| Failure::new(fault.to_string()))?;
            text
        }
        Some(path) => {
            std::fs::read_to_string(path).map_err(|fault| Failure::new(fault.to_string()))?
        }
    };

    if text::trim(&content).is_empty() {
        return Err(Failure::new(
            "nothing to register: the content is empty".to_owned(),
        ));
    }
    let file = scan::register_artifact(
        &ctx.dirs,
        &ws,
        &scan::Registration {
            kind,
            title: flags.title.as_deref().unwrap_or(""),
            text: &content,
            now_ms: io.now_ms,
        },
    )
    .map_err(|fault| Failure::new(fault.to_string()))?;

    say(io, &file.to_string_lossy())
}

fn has_workspace(ctx: &Ctx<'_>, ws: &str) -> bool {
    std::fs::read_to_string(ctx.env.root.join(".overbridge").join("state.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .is_some_and(|state| {
            state
                .get("workspaces")
                .and_then(|all| all.get(ws))
                .is_some()
        })
}

fn dispatch(ctx: &Ctx<'_>, args: &[&str], io: &mut Io<'_>) -> Result<(), Failure> {
    let Some((sub, rest)) = args.split_first() else {
        return Err(Failure::new(usage()));
    };
    let (flags, positionals) = parse(rest)?;

    if let Some(kind) = &flags.kind
        && Kind::parse(kind).is_none()
    {
        return Err(Failure::new(format!("unknown kind {kind}\n{}", usage())));
    }

    match (*sub, positionals.as_slice()) {
        ("ls", []) => ls(ctx, &flags, io),
        ("view", [reference]) => view(ctx, reference, &flags, io),
        ("add", [] | [_]) => add(ctx, positionals.first().map(String::as_str), &flags, io),
        _ => Err(Failure::new(usage())),
    }
}

/// `viewer [--ws name | --all] [--id id]` on the controlling terminal.
fn open_viewer(ctx: &Ctx<'_>, args: &[&str]) -> Result<(), Failure> {
    let (flags, positionals) = parse(args)?;

    if !positionals.is_empty() {
        return Err(Failure::new(usage()));
    }

    let ws = if flags.all {
        None
    } else {
        flags.ws.clone().or_else(|| ctx.env.name.clone())
    };
    let mut screen =
        crate::tty::raw::Screen::enter().map_err(|fault| Failure::new(fault.to_string()))?;

    viewer::run_viewer(
        &mut screen,
        &ctx.dirs,
        ws.as_deref(),
        flags.id.as_deref(),
        &|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |span| {
                    millis(u64::try_from(span.as_millis()).unwrap_or(0))
                })
        },
    );

    Ok(())
}

/// Run `artifacts <args>`.
pub(crate) fn run(env: &Env, host: &Host, args: &[&str], io: &mut Io<'_>) -> Exit {
    let now_ms = millis(io.now_ms);
    let ctx = Ctx {
        env,
        host,
        dirs: Dirs {
            root: &env.root,
            claude: host.claude.clone(),
            now_ms,
        },
    };

    if args.first() == Some(&"viewer") {
        return match open_viewer(&ctx, args.get(1..).unwrap_or_default()) {
            Ok(()) => Exit::Code(0),
            Err(Failure(message)) => {
                drop(writeln!(io.err, "overbridge: {message}"));
                Exit::Code(1)
            }
        };
    }

    match dispatch(&ctx, args, io) {
        Ok(()) => Exit::Code(0),
        Err(Failure(message)) => {
            drop(writeln!(io.err, "overbridge: {message}"));
            Exit::Code(1)
        }
    }
}
