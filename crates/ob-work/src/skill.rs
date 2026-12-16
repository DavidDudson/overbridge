//! `overbridge prereqs` and `overbridge skill begin <skill> [--phase a,b] [--config key,...]`: what a skill's preamble reads, in one call.
//!
//! Every failing step (a missing skill, no workspace, a bad phase name, an unreadable file) is TypeScript's to word:
//! it is `Exit::Fallback`, so a native answer is always the `ok: true` document.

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

fn prereqs_ok(host: &Host) -> bool {
    let dirs = skill_dirs(host);

    REQUIRED_SKILLS.iter().all(|name| {
        dirs.iter()
            .any(|dir| dir.join(name).join("SKILL.md").exists())
    })
}

/// `prereqs`: one line when every required skill is installed.
pub fn prereqs(host: &Host, io: &mut Io<'_>) -> Exit {
    if !prereqs_ok(host) {
        return Exit::Fallback;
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
fn extension_dirs(env: &Env, git: &dyn Git, host: &Host) -> Option<Vec<PathBuf>> {
    let layers = ob_config::load_root_layers(&env.root.join("config.yml")).ok()?;
    let configured = layers.to_json();
    let mut dirs: Vec<PathBuf> = configured
        .get("skillExtensions")?
        .as_array()?
        .iter()
        .map(|dir| Some(expand_root_dir(dir.as_str()?, &host.home, &env.root)))
        .collect::<Option<_>>()?;

    if let Some(top) = git.toplevel(&env.cwd) {
        dirs.push(top.join(".overbridge").join("ext"));
    }

    Some(dirs)
}

/// One extension file under a comment naming it; None when it cannot be read or JavaScript would trim it differently.
fn extension_part(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;

    // JavaScript's trimEnd strips a byte order mark and not U+0085, Rust's does the opposite
    if text.contains('\u{feff}') || text.contains('\u{85}') {
        return None;
    }

    Some(format!(
        "<!-- overbridge ext: {} -->\n{}\n",
        file.to_str()?,
        text.trim_end()
    ))
}

/// The text of the extension files for `skill` at `phase`: each under a comment naming it, "" when there are none.
fn render_extensions(skill: &str, phase: &str, dirs: &[PathBuf]) -> Option<String> {
    if !name_ok(skill) || !name_ok(phase) {
        return None;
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
                parts.push(extension_part(&file)?);
            }
        }
    }

    Some(parts.join("\n"))
}

fn claims(env: &Env, ws: &str) -> Option<Vec<Value>> {
    let state: Value =
        serde_json::from_str(&std::fs::read_to_string(env.meta().join("state.json")).ok()?).ok()?;
    let repos = state
        .get("workspaces")?
        .get(ws)?
        .get("repos")?
        .as_object()?;

    Some(
        repos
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
            .collect(),
    )
}

/// What `skill begin` was asked: the skill, the phases and the extra config keys.
struct Ask<'a> {
    skill: &'a str,
    phases: Vec<String>,
    keys: Vec<String>,
}

fn parse<'a>(args: &[&'a str]) -> Option<Ask<'a>> {
    let [action, rest @ ..] = args else {
        return None;
    };
    let (mut phases, mut keys, mut positionals) = (Vec::new(), Vec::new(), Vec::new());
    let mut it = rest.iter().copied();

    while let Some(arg) = it.next() {
        match arg {
            "--phase" => phases.push(it.next()?),
            "--config" => keys.push(it.next()?),
            _ if arg.starts_with("--phase=") => phases.push(arg.strip_prefix("--phase=")?),
            _ if arg.starts_with("--config=") => keys.push(arg.strip_prefix("--config=")?),
            flag if flag.starts_with('-') => return None,
            word => positionals.push(word),
        }
    }
    let [skill] = positionals.as_slice() else {
        return None;
    };

    (*action == "begin").then(|| Ask {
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

/// `skill begin ...`: one JSON line.
pub fn begin(env: &Env, git: &dyn Git, host: &Host, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Some(ask) = parse(args) else {
        return Exit::Fallback;
    };
    let Some(ws) = env.name.as_deref() else {
        return Exit::Fallback;
    };

    if !prereqs_ok(host) {
        return Exit::Fallback;
    }
    let Some(claim) = claims(env, ws) else {
        return Exit::Fallback;
    };
    let ext = if ask.phases.is_empty() {
        Some(Map::new())
    } else {
        extension_dirs(env, git, host).and_then(|dirs| {
            ask.phases
                .iter()
                .map(|path| Some((path, render_extensions(ask.skill, path, &dirs)?)))
                .collect::<Option<Vec<_>>>()
                .map(|all| {
                    all.into_iter()
                        .filter(|(_, text)| !text.is_empty())
                        .map(|(path, text)| (path.clone(), json!(text)))
                        .collect()
                })
        })
    };
    let Some(ext) = ext else {
        return Exit::Fallback;
    };
    let config: Option<Map<String, Value>> = ask
        .keys
        .iter()
        .map(|key| {
            let value = ob_cli::config_get::lookup(env, git, key, None)?;

            Some((key.clone(), value.map_or(Value::Null, Value::String)))
        })
        .collect();
    let Some(config) = config else {
        return Exit::Fallback;
    };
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
    fn prereqs_say_ok_and_a_missing_skill_falls_back() {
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
        let mut io = Io {
            now_ms: 0,
            out: &mut Vec::new(),
            err: &mut Vec::new(),
        };

        assert_eq!(prereqs(&bare, &mut io), Exit::Fallback);
        assert_eq!(go_with(&world, &bare, &["begin", "x"]), Exit::Fallback);
    }

    fn go_with(world: &World, host: &Host, args: &[&str]) -> Exit {
        let mut io = Io {
            now_ms: 0,
            out: &mut Vec::new(),
            err: &mut Vec::new(),
        };

        begin(&world.env, &GitCli, host, args, &mut io)
    }

    #[test]
    fn what_typescript_words_falls_back() {
        let world = world("version: 1\n", "version: 1\n");

        for args in [
            &["begin"][..],
            &["end", "x"],
            &["begin", "x", "y"],
            &["begin", "x", "--wat"],
            &["begin", "x", "--phase", "Bad Phase"],
            &["begin", "Bad", "--phase", "plan"],
        ] {
            assert_eq!(go(&world, args).0, Exit::Fallback, "{args:?}");
        }
    }
}
