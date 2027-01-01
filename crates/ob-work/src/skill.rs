//! `overbridge prereqs` and `overbridge skill begin <skill> [--phase a,b] [--config key,...]`: a skill preamble's
//! reads in one call.
//!
//! A failing step prints `{"ok":false,"step":...}`, exit 0; a usage error is a stderr line, exit 1.
//! An engine's own (YAML or JSON parse) error text is Rust's.

use std::path::{Path, PathBuf};

use ob_cli::{Env, Git};
use serde_json::{Map, Value, json};

use crate::{Exit, Io};

/// Skills the overbridge skills build on.
const REQUIRED_SKILLS: [&str; 1] = ["gh-stack"];

/// The config key every skill reads.
const DEFAULT_CONFIG_KEYS: [&str; 1] = ["project-management.name"];

/// Where Claude looks for skills: the process's `HOME` and `CLAUDE_CONFIG_DIR`.
#[derive(Debug, Clone)]
pub struct Host {
    pub home: PathBuf,
    pub claude_config_dir: Option<PathBuf>,
}

impl Host {
    /// From the process environment; None without a `HOME`.
    pub fn from_process() -> Option<Self> {
        Some(Self {
            home: PathBuf::from(std::env::var_os("HOME")?),
            claude_config_dir: std::env::var_os("CLAUDE_CONFIG_DIR")
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from),
        })
    }

    fn config_dir(&self) -> PathBuf {
        self.claude_config_dir
            .clone()
            .unwrap_or_else(|| self.home.join(".claude"))
    }
}

/// The skills folders: the user's, then the `skills/` of each installed plugin.
fn skill_dirs(host: &Host) -> Vec<PathBuf> {
    let config = host.config_dir();
    let mut dirs = vec![config.join("skills")];
    let installed = std::fs::read_to_string(config.join("plugins/installed_plugins.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());

    if let Some(plugins) = installed
        .as_ref()
        .and_then(|item| item.get("plugins"))
        .and_then(Value::as_object)
    {
        dirs.extend(
            plugins
                .values()
                .filter_map(Value::as_array)
                .flatten()
                .filter_map(|entry| {
                    entry
                        .get("installPath")?
                        .as_str()
                        .filter(|path| !path.is_empty())
                })
                .map(|path| Path::new(path).join("skills")),
        );
    }

    dirs
}

/// One line per required skill that is not installed.
fn problems(host: &Host) -> Vec<String> {
    let dirs = skill_dirs(host);

    REQUIRED_SKILLS
        .iter()
        .filter(|name| {
            !dirs
                .iter()
                .any(|dir| dir.join(name).join("SKILL.md").exists())
        })
        .map(|name| {
            let first = dirs.first().map_or_default(|dir| dir.display().to_string());

            format!(
                "the '{name}' skill is not installed, and the overbridge skills depend on it. Install it (a skill folder with {name}/SKILL.md under {first})."
            )
        })
        .collect()
}

/// What `node:util` parseArgs says of an option the command does not take.
pub(crate) fn unknown_option(flag: &str) -> String {
    format!(
        "Unknown option '{flag}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{flag}\""
    )
}

/// A line on stderr, `overbridge: <message>`, and exit 1.
pub(crate) fn refuse(io: &mut Io<'_>, message: &str) -> Exit {
    drop(writeln!(io.err, "overbridge: {message}"));

    Exit::Code(1)
}

/// `prereqs`: one line when every required skill is installed.
pub fn prereqs(host: &Host, io: &mut Io<'_>) -> Exit {
    let missing = problems(host);

    if !missing.is_empty() {
        return refuse(io, &missing.join("\n"));
    }

    emit(
        io,
        &format!("ok: {} installed\n", REQUIRED_SKILLS.join(", ")),
    )
}

fn emit(io: &mut Io<'_>, text: &str) -> Exit {
    match io.out.write_all(text.as_bytes()) {
        Ok(()) => Exit::Code(0),
        Err(_) => Exit::Code(1),
    }
}

fn name_ok(name: &str) -> bool {
    let mut bytes = name.bytes();

    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// `--phase a,b` (or repeated) as a list of names.
fn split_list(values: &[&str]) -> Vec<String> {
    values
        .iter()
        .flat_map(|list| list.split(','))
        .map(str::trim)
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

fn unique(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();

    for item in items {
        if !seen.contains(&item) {
            seen.push(item);
        }
    }

    seen
}

/// `~`, `~/x`, an absolute path, or one relative to the root.
fn expand_root_dir(dir: &str, home: &Path, root: &Path) -> PathBuf {
    if dir == "~" {
        home.to_path_buf()
    } else if let Some(rest) = dir.strip_prefix("~/") {
        home.join(rest)
    } else if Path::new(dir).is_absolute() {
        PathBuf::from(dir)
    } else {
        root.join(dir)
    }
}

/// The extension directories, least specific first: the root config's `skill-extensions`, then the repo's `.overbridge/ext`.
fn extension_dirs(env: &Env, git: &dyn Git, host: &Host) -> Result<Vec<PathBuf>, SkillError> {
    let layers = ob_config::load_root_layers(&env.root.join("config.yml"), env.vocabulary)?;
    let configured = layers.to_json();
    let mut dirs: Vec<PathBuf> = configured
        .get("skillExtensions")
        .and_then(Value::as_array)
        .ok_or(SkillError::ExtensionsNotList)?
        .iter()
        .map(|dir| {
            dir.as_str()
                .map(|text| expand_root_dir(text, &host.home, &env.root))
                .ok_or(SkillError::ExtensionNotText)
        })
        .collect::<Result<_, _>>()?;

    if let Some(top) = git.toplevel(&env.cwd) {
        dirs.push(top.join(".overbridge").join("ext"));
    }

    Ok(dirs)
}

/// The text of the extension files for `skill` at `phase`: each under a comment naming it, "" when there are none.
fn render_extensions(skill: &str, phase: &str, dirs: &[PathBuf]) -> Result<String, SkillError> {
    if !name_ok(skill) {
        return Err(SkillError::InvalidSkill(skill.to_owned()));
    }
    if !name_ok(phase) {
        return Err(SkillError::InvalidPhase(phase.to_owned()));
    }
    let names: &[&str] = if skill == "all" {
        &["all"]
    } else {
        &["all", skill]
    };
    let mut parts: Vec<String> = Vec::new();

    for dir in dirs {
        for name in names {
            let file = dir.join(name).join(format!("{phase}.md"));

            if file.is_file() {
                let text =
                    std::fs::read_to_string(&file).map_err(|source| SkillError::ReadExtension {
                        path: file.display().to_string(),
                        source,
                    })?;

                parts.push(format!(
                    "<!-- overbridge ext: {} -->\n{}\n",
                    file.display(),
                    js_trim_end(&text)
                ));
            }
        }
    }

    Ok(parts.join("\n"))
}

/// `String.prototype.trimEnd`: JavaScript's whitespace, which has U+FEFF but not U+0085.
fn js_trim_end(text: &str) -> &str {
    text.trim_end_matches(|ch: char| ch == '\u{feff}' || (ch.is_whitespace() && ch != '\u{85}'))
}

/// This workspace's claims from `state.json`; an error is the text of the failed step.
fn claims(env: &Env, ws: &str) -> Result<Vec<Value>, SkillError> {
    let state: Value = match std::fs::read_to_string(env.meta().join("state.json")) {
        Ok(text) => serde_json::from_str(&text)?,
        Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(failure) => return Err(failure.into()),
    };
    let repos = state
        .get("workspaces")
        .and_then(|all| all.get(ws))
        .ok_or_else(|| SkillError::NoWorkspace(ws.to_owned()))?
        .get("repos")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    Ok(repos
        .iter()
        .map(|(repo, config)| {
            let mut fields = Map::new();
            fields.insert("repo".to_owned(), json!(repo));
            fields.insert(
                "branch".to_owned(),
                json!(
                    config
                        .get("branch")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                ),
            );

            if let Some(pr) = config
                .get("pr")
                .and_then(Value::as_u64)
                .filter(|num| *num > 0)
            {
                fields.insert("pr".to_owned(), json!(pr));
            }

            Value::Object(fields)
        })
        .collect())
}

const USAGE: &str = "usage: overbridge skill begin <skill> [--phase a,b] [--config key,...]";

/// Why `skill begin` refused or a step of it failed; its text is what the command prints.
#[derive(Debug, thiserror::Error)]
enum SkillError {
    #[error(transparent)]
    Config(#[from] ob_config::ConfigError),
    #[error("skill-extensions is not a list")]
    ExtensionsNotList,
    #[error("skill-extensions holds a value that is not text")]
    ExtensionNotText,
    #[error("invalid skill name '{0}'")]
    InvalidSkill(String),
    #[error("invalid phase name '{0}'")]
    InvalidPhase(String),
    #[error("{path}: {source}")]
    ReadExtension {
        path: String,
        source: std::io::Error,
    },
    #[error(transparent)]
    ReadState(#[from] std::io::Error),
    #[error(transparent)]
    ParseState(#[from] serde_json::Error),
    #[error("no workspace '{0}'")]
    NoWorkspace(String),
    #[error("{USAGE}")]
    Usage,
    #[error("Option '{0} <value>' argument missing")]
    MissingValue(String),
    #[error(
        "Unknown option '{0}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{0}\""
    )]
    UnknownOption(String),
}

/// What `skill begin` was asked: the skill, the phases and the extra config keys.
struct Ask<'a> {
    skill: &'a str,
    phases: Vec<String>,
    keys: Vec<String>,
}

/// The words after `skill`; an error is the message of a refused command line.
fn parse<'a>(args: &[&'a str]) -> Result<Ask<'a>, SkillError> {
    let [action, rest @ ..] = args else {
        return Err(SkillError::Usage);
    };
    let (mut phases, mut keys, mut positionals) = (Vec::new(), Vec::new(), Vec::new());
    let mut words = rest.iter().copied();

    while let Some(arg) = words.next() {
        match arg {
            "--phase" | "--config" => {
                let value = words
                    .next()
                    .ok_or_else(|| SkillError::MissingValue(arg.to_owned()))?;
                if arg == "--phase" {
                    phases.push(value);
                } else {
                    keys.push(value);
                }
            }
            _ if arg.starts_with("--phase=") => phases.push(arg.trim_start_matches("--phase=")),
            _ if arg.starts_with("--config=") => keys.push(arg.trim_start_matches("--config=")),
            flag if flag.starts_with('-') => {
                return Err(SkillError::UnknownOption(flag.to_owned()));
            }
            word => positionals.push(word),
        }
    }
    let [skill] = positionals.as_slice() else {
        return Err(SkillError::Usage);
    };

    if *action != "begin" {
        return Err(SkillError::Usage);
    }

    Ok(Ask {
        skill,
        phases: unique(split_list(&phases)),
        keys: unique(
            DEFAULT_CONFIG_KEYS
                .iter()
                .map(|key| (*key).to_owned())
                .chain(split_list(&keys)),
        ),
    })
}

/// The document of a step that failed, and the exit of a run that reports it.
fn failed(io: &mut Io<'_>, step: &str, error: &str, done: &[&str], next: &str) -> Exit {
    let mut doc = Map::new();

    doc.insert("ok".to_owned(), json!(false));
    doc.insert("step".to_owned(), json!(step));
    doc.insert("error".to_owned(), json!(error));
    doc.insert("done".to_owned(), json!(done));
    doc.insert("next".to_owned(), json!(next));

    emit(io, &format!("{}\n", Value::Object(doc)))
}

/// `skill begin ...`: one JSON line.
pub fn begin(env: &Env, git: &dyn Git, host: &Host, args: &[&str], io: &mut Io<'_>) -> Exit {
    let ask = match parse(args) {
        Ok(ask) => ask,
        Err(refusal) => return refuse(io, &refusal.to_string()),
    };
    let missing = problems(host);

    if !missing.is_empty() {
        return failed(
            io,
            "prereqs",
            &missing.join("; "),
            &[],
            "overbridge prereqs",
        );
    }
    let Some(ws) = env.name.as_deref() else {
        return failed(
            io,
            "whoami",
            "not inside a workspace",
            &["prereqs"],
            "overbridge whoami",
        );
    };
    let claim = match claims(env, ws) {
        Ok(claim) => claim,
        Err(failure) => {
            return failed(
                io,
                "claim",
                &failure.to_string(),
                &["prereqs", "whoami"],
                "overbridge status",
            );
        }
    };
    let before_ext = ["prereqs", "whoami", "claim"];
    let mut ext = Map::new();

    if let Some(first) = ask.phases.first() {
        let dirs = match extension_dirs(env, git, host) {
            Ok(dirs) => dirs,
            Err(failure) => {
                let next = format!("overbridge ext {} {first}", ask.skill);

                return failed(io, "ext", &failure.to_string(), &before_ext, &next);
            }
        };

        for phase in &ask.phases {
            match render_extensions(ask.skill, phase, &dirs) {
                Ok(text) if text.is_empty() => {}
                Ok(text) => {
                    ext.insert(phase.clone(), json!(text));
                }
                Err(failure) => {
                    let next = format!("overbridge ext {} {phase}", ask.skill);

                    return failed(io, "ext", &failure.to_string(), &before_ext, &next);
                }
            }
        }
    }
    let mut config = Map::new();

    for key in &ask.keys {
        if let Some(value) = ob_cli::config_get::lookup(env, git, key, None) {
            config.insert(key.clone(), value.map_or(Value::Null, Value::String));
        } else {
            let message = ob_config::load_root_layers(&env.root.join("config.yml"), env.vocabulary)
                .err()
                .map_or_else(
                    || format!("cannot read the config for '{key}'"),
                    |failure| failure.to_string(),
                );

            return failed(
                io,
                "config",
                &message,
                &["prereqs", "whoami", "claim", "ext"],
                &format!("overbridge config get {key}"),
            );
        }
    }
    let mut doc = Map::new();

    doc.insert("ok".to_owned(), json!(true));
    doc.insert("workspace".to_owned(), json!(ws));
    doc.insert("claim".to_owned(), Value::Array(claim));
    doc.insert("ext".to_owned(), Value::Object(ext));
    doc.insert("config".to_owned(), Value::Object(config));

    emit(io, &format!("{}\n", Value::Object(doc)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_cli::GitCli;
    use pretty_assertions::assert_eq;

    struct World {
        _dir: tempfile::TempDir,
        env: Env,
        host: Host,
    }

    /// A root with workspace `w` claiming repo `app`, `gh-stack` installed, one extension dir.
    fn world(config: &str, repo_yml: &str) -> World {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("root");
        let (home, ws) = (root.join("home"), root.join("w/app"));

        std::fs::create_dir_all(home.join(".claude/skills/gh-stack")).expect("skill");
        std::fs::write(home.join(".claude/skills/gh-stack/SKILL.md"), "x").expect("skill");
        std::fs::create_dir_all(root.join(".overbridge")).expect("meta");
        std::fs::create_dir_all(&ws).expect("ws");
        std::fs::write(
            root.join(".overbridge/state.json"),
            r#"{"version":1,"workspaces":{"w":{"repos":{"app":{"branch":"b1","pr":5},"lib":{}}}}}"#,
        )
        .expect("state");
        std::fs::write(root.join("config.yml"), config).expect("config");
        std::fs::write(ws.join("overbridge.yml"), repo_yml).expect("repo config");
        let env = Env {
            root,
            cwd: ws,
            name: Some("w".to_owned()),
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };

        World {
            _dir: dir,
            env,
            host: Host {
                home,
                claude_config_dir: None,
            },
        }
    }

    fn go(world: &World, args: &[&str]) -> (Exit, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = begin(
            &world.env,
            &GitCli,
            &world.host,
            args,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );

        (exit, String::from_utf8_lossy(&out).into_owned())
    }

    #[test]
    fn begin_prints_one_line_with_claims_ext_and_null_for_unset_config() {
        let world = world(
            "version: 1\nskill-extensions: [ext]\n",
            "version: 1\ncommands:\n  test: just test\n",
        );
        std::fs::create_dir_all(world.env.root.join("ext/loop-item")).expect("ext");
        std::fs::write(
            world.env.root.join("ext/loop-item/plan.md"),
            "cover X  \n\n",
        )
        .expect("ext");
        let ext_file = world.env.root.join("ext/loop-item/plan.md");

        let (exit, out) = go(
            &world,
            &[
                "begin",
                "loop-item",
                "--phase",
                "plan,read-item",
                "--phase=plan",
                "--config",
                "commands.test,loop.pr",
            ],
        );

        assert_eq!(exit, Exit::Code(0));
        assert_eq!(
            out,
            format!(
                "{{\"ok\":true,\"workspace\":\"w\",\"claim\":[{{\"repo\":\"app\",\"branch\":\"b1\",\"pr\":5}},{{\"repo\":\"lib\",\"branch\":\"\"}}],\"ext\":{{\"plan\":\"<!-- overbridge ext: {} -->\\ncover X\\n\"}},\"config\":{{\"project-management.name\":null,\"commands.test\":\"just test\",\"loop.pr\":\"true\"}}}}\n",
                ext_file.display()
            )
        );
    }

    #[test]
    fn prereqs_say_ok_and_a_missing_skill_is_refused() {
        let world = world("version: 1\n", "version: 1\n");
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        };

        assert_eq!(prereqs(&world.host, &mut io), Exit::Code(0));
        assert_eq!(String::from_utf8_lossy(&out), "ok: gh-stack installed\n");

        let bare = Host {
            home: world.env.root.join("none"),
            claude_config_dir: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        };

        assert_eq!(prereqs(&bare, &mut io), Exit::Code(1));
        assert_eq!(out, Vec::<u8>::new());
        assert_eq!(
            String::from_utf8_lossy(&err),
            format!(
                "overbridge: the 'gh-stack' skill is not installed, and the overbridge skills depend on it. Install it (a skill folder with gh-stack/SKILL.md under {}/.claude/skills).\n",
                world.env.root.join("none").display()
            )
        );
    }

    #[test]
    fn a_failing_step_is_a_document_and_a_bad_command_line_is_refused() {
        let world = world("version: 1\n", "version: 1\n");

        for (args, want) in [
            (
                &["begin", "x", "--phase", "Bad Phase"][..],
                r#"{"ok":false,"step":"ext","error":"invalid phase name 'Bad Phase'","done":["prereqs","whoami","claim"],"next":"overbridge ext x Bad Phase"}"#,
            ),
            (
                &["begin", "Bad", "--phase", "plan"],
                r#"{"ok":false,"step":"ext","error":"invalid skill name 'Bad'","done":["prereqs","whoami","claim"],"next":"overbridge ext Bad plan"}"#,
            ),
        ] {
            let (exit, out) = go(&world, args);

            assert_eq!(
                (exit, out),
                (Exit::Code(0), format!("{want}\n")),
                "{args:?}"
            );
        }

        for args in [
            &["begin"][..],
            &["end", "x"],
            &["begin", "x", "y"],
            &["begin", "x", "--wat"],
            &["begin", "x", "--phase"],
        ] {
            assert_eq!(go(&world, args).0, Exit::Code(1), "{args:?}");
        }
    }
}
