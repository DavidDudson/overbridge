//! What an agy workspace gets in place of Claude's settings (`src/agy.ts`). agy starts in the workspace folder, which holds no repo, so
//! these files never land in a worktree.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use ob_shellview::shell_quote;
use serde_json::{Map, Value as Json, json};

const AGY: &str = "agy";

/// agy's customization folder inside the workspace.
const AGY_DIR: &str = ".agents";

/// The instruction file agy reads from its start folder up.
const AGY_BRIEF: &str = "AGENTS.md";

/// Name of overbridge's entry in `hooks.json`; agy keys each set of hooks by name.
const HOOK_NAME: &str = "overbridge";

/// Plugin folders in the package, each with a `skills/` folder.
pub(crate) const PLUGIN_FOLDERS: [&str; 2] = ["plugin", "plugin-review"];

/// The file in `.agents/skills` that lists the skill folders overbridge put there, so a re-scaffold removes only those.
const SKILLS_MANIFEST: &str = ".overbridge.json";

/// Skills the overbridge skills build on.
pub const REQUIRED_SKILLS: [&str; 1] = ["gh-stack"];

const TRUST_KEY: &str = "trustedWorkspaces";

/// agy's argv from a workspace agent's arguments: a prompt after `--` becomes `-i <prompt>`, agy's interactive first message.
#[must_use]
pub fn agy_args(extra: &[String]) -> Vec<String> {
    let cut = extra.iter().position(|arg| arg == "--");
    let flags = cut.map_or(extra, |at| extra.get(..at).unwrap_or_default());
    let prompt = cut.map_or_else(String::new, |at| {
        extra
            .get(at.saturating_add(1)..)
            .unwrap_or_default()
            .join(" ")
    });
    let mut out = vec![AGY.to_owned()];
    out.extend(flags.iter().cloned());

    if !prompt.is_empty() {
        out.push("-i".to_owned());
        out.push(prompt);
    }

    out
}

fn handler(ws: &str, root: &Path, sub: &[&str], bin: &str) -> Json {
    let root = root.display().to_string();
    let name = format!("OVERBRIDGE_NAME={ws}");
    let root_var = format!("OVERBRIDGE_ROOT={root}");
    let mut words = vec!["env", name.as_str(), root_var.as_str(), bin];
    words.extend_from_slice(sub);

    json!({
        "type": "command",
        "command": words.iter().map(|word| shell_quote(word)).collect::<Vec<_>>().join(" "),
        "timeout": 30,
    })
}

/// Workspace `ws`'s `hooks.json`. `PreToolUse` runs only the guard, which records the call too, since agy takes one decision per entry.
#[must_use]
pub fn agy_hooks(ws: &str, root: &Path, bin: &str) -> Json {
    let record = handler(ws, root, &["hook", "--agy"], bin);

    json!({
        HOOK_NAME: {
            "PreToolUse": [{ "matcher": "*", "hooks": [handler(ws, root, &["guard", "--agy"], bin)] }],
            "PostToolUse": [{ "matcher": "*", "hooks": [record] }],
            "SessionStart": [record],
            "PreInvocation": [record],
            "Stop": [record],
        }
    })
}

/// One skill an agy workspace loads: its folder name and the folder it is copied from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgySkill {
    name: String,
    from: PathBuf,
}

fn skills_in(dir: &Path) -> Vec<AgySkill> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    names.sort();

    names
        .into_iter()
        .filter(|name| dir.join(name).join("SKILL.md").exists())
        .map(|name| AgySkill {
            from: dir.join(&name),
            name,
        })
        .collect()
}

/// The skills of the package's plugins, then each required skill from the first folder holding it; the first skill of a name wins.
#[must_use]
pub fn agy_skills(package: &Path, required: &[&str], dirs: &[PathBuf]) -> Vec<AgySkill> {
    let own = PLUGIN_FOLDERS
        .iter()
        .flat_map(|plugin| skills_in(&package.join(plugin).join("skills")));
    let deps = required.iter().filter_map(|name| {
        let dir = dirs
            .iter()
            .find(|dir| dir.join(name).join("SKILL.md").exists())?;

        Some(AgySkill {
            name: (*name).to_owned(),
            from: dir.join(name),
        })
    });
    let mut out: Vec<AgySkill> = Vec::new();

    for skill in own.chain(deps) {
        if !out.iter().any(|seen| seen.name == skill.name) {
            out.push(skill);
        }
    }

    out
}

/// A manifest entry overbridge may remove: one folder name, never empty, `.`, `..` or a path, since the file can be edited by hand.
fn skill_name_ok(name: &str) -> bool {
    let mut chars = name.chars();

    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
}

/// `path` and everything under it made writable by its owner, since a copy keeps a read-only source's modes (a Nix store).
fn make_writable(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;

    if meta.file_type().is_symlink() {
        return Ok(());
    }
    let extra = if meta.is_dir() { 0o700 } else { 0o200 };
    let mut perms = meta.permissions();
    perms.set_mode(perms.mode() | extra);
    fs::set_permissions(path, perms)?;

    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            make_writable(&entry?.path())?;
        }
    }

    Ok(())
}

/// Remove `path` and everything under it, read-only or not.
fn remove_tree(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path).is_err() {
        return Ok(());
    }
    make_writable(path)?;

    if fs::symlink_metadata(path)?.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Copy `from` to `to` with every symlink followed.
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    if fs::metadata(from)?.is_dir() {
        fs::create_dir_all(to)?;

        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }

        Ok(())
    } else {
        fs::copy(from, to).map(|_| ())
    }
}

/// Write `file` through a sibling and a rename, so an agy starting at the same moment never reads half of it.
pub(crate) fn write_atomic(file: &Path, text: &str) -> io::Result<()> {
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, text)?;

    fs::rename(&tmp, file)
}

pub(crate) fn pretty(value: &Json) -> String {
    let mut text = serde_json::to_string_pretty(value).unwrap_or_default();
    text.push('\n');

    text
}

fn read_manifest(dest: &Path) -> Vec<String> {
    fs::read_to_string(dest.join(SKILLS_MANIFEST))
        .ok()
        .and_then(|text| serde_json::from_str::<Json>(&text).ok())
        .and_then(|parsed| {
            parsed.as_array().map(|list| {
                list.iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect()
            })
        })
        .unwrap_or_default()
}

/// Copy one skill folder into `dest` through a temporary sibling, so a failed copy leaves the old one in place.
fn copy_skill(dest: &Path, skill: &AgySkill) -> io::Result<()> {
    let tmp = dest.join(format!(".{}.{}.tmp", skill.name, std::process::id()));
    let run = || {
        remove_tree(&tmp)?;
        copy_tree(&skill.from, &tmp)?;
        make_writable(&tmp)?;
        remove_tree(&dest.join(&skill.name))?;
        fs::rename(&tmp, dest.join(&skill.name))
    };
    let done = run();
    remove_tree(&tmp)?;

    done
}

/// Copy `skills` into `dest` (`.agents/skills`), replacing the ones overbridge copied before.
///
/// Any other folder is left alone, even one with a skill's name. agy loads a workspace's skills only from real folders inside it, not from paths outside it or symlinks.
///
/// # Errors
/// The first file operation that failed.
pub fn copy_agy_skills(dest: &Path, skills: &[AgySkill], warn: &dyn Fn(&str)) -> io::Result<()> {
    fs::create_dir_all(dest)?;
    let before: Vec<String> = read_manifest(dest)
        .into_iter()
        .filter(|name| skill_name_ok(name))
        .collect();
    let ours: Vec<&AgySkill> = skills
        .iter()
        .filter(|skill| before.contains(&skill.name) || !dest.join(&skill.name).exists())
        .collect();
    let names: Vec<&str> = ours.iter().map(|skill| skill.name.as_str()).collect();
    let manifest = dest.join(SKILLS_MANIFEST);

    for skill in skills
        .iter()
        .filter(|skill| !names.contains(&skill.name.as_str()))
    {
        warn(&format!(
            "warning: {} was not copied by overbridge, so it is left as it is and overbridge's {} skill is not copied",
            dest.join(&skill.name).display(),
            skill.name
        ));
    }
    let record = |list: &[String]| write_atomic(&manifest, &pretty(&json!(list)));
    let kept: Vec<String> = before
        .iter()
        .filter(|name| names.contains(&name.as_str()))
        .cloned()
        .collect();

    for name in before.iter().filter(|name| !names.contains(&name.as_str())) {
        remove_tree(&dest.join(name))?;
    }
    record(&kept)?;
    let mut done = kept;

    for skill in ours {
        copy_skill(dest, skill)?;

        if !done.contains(&skill.name) {
            done.push(skill.name.clone());
        }
        record(&done)?;
    }

    Ok(())
}

/// What an agy workspace's brief adds: agy starts above the repos, so repo commands need the repo's folder.
fn brief_note(ws_dir: &Path) -> String {
    let dir = ws_dir.display();

    format!(
        "\n## Working directory\n\nYou start in the workspace folder (`{dir}`), which holds no repo. Run every repo command, including\n`overbridge config`, `item`, `ext`, `check` and `pr`, from that repo's folder (`{dir}/<repo>`): pass it as the\ncommand's working directory, since overbridge finds the repo's `overbridge.yml` from there.\n"
    )
}

/// What an agy workspace's files are made from.
#[derive(Clone, Copy, Debug)]
pub struct AgyScaffold<'scaffold> {
    pub workspace: &'scaffold str,
    pub root: &'scaffold Path,
    /// The workspace folder.
    pub dir: &'scaffold Path,
    /// The workspace brief, which becomes its `AGENTS.md`.
    pub brief: &'scaffold str,
    /// The hook binary; none writes an empty `hooks.json`.
    pub bin: Option<&'scaffold str>,
    pub skills: &'scaffold [AgySkill],
}

/// (Re)write the agy files for a workspace. Idempotent.
///
/// # Errors
/// The first file operation that failed.
pub fn scaffold_agy(scaffold: &AgyScaffold<'_>, warn: &dyn Fn(&str)) -> io::Result<()> {
    let dir = scaffold.dir.join(AGY_DIR);
    fs::create_dir_all(&dir)?;
    let hooks = scaffold.bin.map_or_else(
        || json!({}),
        |bin| agy_hooks(scaffold.workspace, scaffold.root, bin),
    );
    write_atomic(&dir.join("hooks.json"), &pretty(&hooks))?;

    if scaffold.bin.is_none() {
        warn(
            "WARNING: no agy hooks written: ob-hook is not installed. This agent has no guard and no history.",
        );
    }
    copy_agy_skills(&dir.join("skills"), scaffold.skills, warn)?;

    match fs::remove_file(dir.join("skills.json")) {
        Err(fault) if fault.kind() != io::ErrorKind::NotFound => return Err(fault),
        Ok(()) | Err(_) => {}
    }

    write_atomic(
        &scaffold.dir.join(AGY_BRIEF),
        &format!("{}{}", scaffold.brief, brief_note(scaffold.dir)),
    )
}

/// `path` with every symlink resolved, for a path that may not exist yet: the deepest existing ancestor is resolved and the missing tail
/// re-appended. None for a dangling symlink on the way, since where a write through it lands is unknown.
pub(crate) fn real_path(path: &Path) -> Option<PathBuf> {
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = path.to_path_buf();

    loop {
        if let Ok(resolved) = fs::canonicalize(&cur) {
            return Some(tail.iter().rev().fold(resolved, |acc, part| acc.join(part)));
        }

        if fs::symlink_metadata(&cur).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return None;
        }
        tail.push(cur.file_name()?.to_owned());
        cur = cur.parent()?.to_path_buf();
    }
}

/// A change to agy's trusted folders that could not be made.
#[derive(Debug, thiserror::Error)]
pub enum TrustError {
    /// The folder is not strictly below the root, and overbridge only trusts folders it creates.
    #[error("refusing to change agy trust for {path}: it is not a workspace folder under {root}")]
    NotOwned { path: String, root: String },
    #[error("{file}: {source}")]
    Io {
        file: String,
        #[source]
        source: io::Error,
    },
}

fn update_trust(
    settings_file: &Path,
    root: &Path,
    dir: &Path,
    warn: &dyn Fn(&str),
    change: impl FnOnce(Vec<String>, &str) -> Vec<String>,
) -> Result<(), TrustError> {
    let top = real_path(root);
    let owned = real_path(dir).filter(|path| {
        top.as_ref()
            .is_some_and(|top| path != top && path.starts_with(top))
    });
    let Some(path) = owned else {
        return Err(TrustError::NotOwned {
            path: dir.display().to_string(),
            root: root.display().to_string(),
        });
    };
    let io_fault = |source| TrustError::Io {
        file: settings_file.display().to_string(),
        source,
    };
    let settings: Map<String, Json> = match fs::read_to_string(settings_file) {
        Err(fault) if fault.kind() == io::ErrorKind::NotFound => Map::new(),
        Err(fault) => return Err(io_fault(fault)),
        Ok(text) => {
            let Ok(Json::Object(map)) = serde_json::from_str::<Json>(&text) else {
                warn(&format!(
                    "warning: {} is not a JSON object; left it alone, so agy may ask to trust this workspace",
                    settings_file.display()
                ));

                return Ok(());
            };

            map
        }
    };
    let list: Vec<String> = settings
        .get(TRUST_KEY)
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str().map(str::to_owned))
        .collect();
    let next = change(list.clone(), &path.display().to_string());

    if next == list {
        return Ok(());
    }
    let mut out = settings;
    out.insert(TRUST_KEY.to_owned(), json!(next));

    if let Some(parent) = settings_file.parent() {
        fs::create_dir_all(parent).map_err(io_fault)?;
    }

    write_atomic(settings_file, &pretty(&Json::Object(out))).map_err(io_fault)
}

/// Add workspace folder `dir` to agy's trusted folders, so it loads the workspace's hooks without asking.
///
/// # Errors
/// [`TrustError`] when `dir` is not below `root` or the settings file cannot be written.
pub fn agy_trust(
    settings_file: &Path,
    root: &Path,
    dir: &Path,
    warn: &dyn Fn(&str),
) -> Result<(), TrustError> {
    update_trust(settings_file, root, dir, warn, |mut list, path| {
        if !list.iter().any(|known| known == path) {
            list.push(path.to_owned());
        }

        list
    })
}

/// Drop workspace folder `dir` from agy's trusted folders.
///
/// # Errors
/// [`TrustError`] when `dir` is not below `root` or the settings file cannot be written.
pub fn agy_untrust(
    settings_file: &Path,
    root: &Path,
    dir: &Path,
    warn: &dyn Fn(&str),
) -> Result<(), TrustError> {
    update_trust(settings_file, root, dir, warn, |list, path| {
        list.into_iter().filter(|known| known != path).collect()
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs;
    use std::path::Path;

    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::{
        AgyScaffold, TrustError, agy_args, agy_hooks, agy_skills, agy_trust, agy_untrust,
        copy_agy_skills, scaffold_agy,
    };

    fn skill(dir: &Path, name: &str, text: &str) {
        fs::create_dir_all(dir.join(name)).unwrap();
        fs::write(dir.join(name).join("SKILL.md"), text).unwrap();
    }

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[rstest]
    #[case(&[], &["agy"])]
    #[case(&["--model", "x", "--", "hello", "world"], &["agy", "--model", "x", "-i", "hello world"])]
    #[case(&["--", "a"], &["agy", "-i", "a"])]
    #[case(&["--x"], &["agy", "--x"])]
    fn a_prompt_after_the_dashes_becomes_the_interactive_message(
        #[case] extra: &[&str],
        #[case] want: &[&str],
    ) {
        assert_eq!(agy_args(&strings(extra)), strings(want));
    }

    #[test]
    fn the_hooks_name_the_workspace_and_root_in_each_command() {
        let record = json!({ "type": "command", "command": "env OVERBRIDGE_NAME=w1 OVERBRIDGE_ROOT=/r '/bin/ob hook' hook --agy", "timeout": 30 });

        assert_eq!(
            agy_hooks("w1", Path::new("/r"), "/bin/ob hook"),
            json!({ "overbridge": {
                "PreToolUse": [{ "matcher": "*", "hooks": [{ "type": "command", "command": "env OVERBRIDGE_NAME=w1 OVERBRIDGE_ROOT=/r '/bin/ob hook' guard --agy", "timeout": 30 }] }],
                "PostToolUse": [{ "matcher": "*", "hooks": [record] }],
                "SessionStart": [record],
                "PreInvocation": [record],
                "Stop": [record],
            } })
        );
    }

    #[test]
    fn the_package_skills_come_first_and_the_first_of_a_name_wins() {
        let package = tempfile::tempdir().unwrap();
        let user = tempfile::tempdir().unwrap();
        skill(&package.path().join("plugin/skills"), "ship-pr", "a");
        skill(&package.path().join("plugin-review/skills"), "ship-pr", "b");
        skill(
            &package.path().join("plugin-review/skills"),
            "mob-review",
            "c",
        );
        skill(user.path(), "gh-stack", "d");
        skill(user.path(), "ship-pr", "e");

        let got = agy_skills(
            package.path(),
            &["gh-stack", "ship-pr", "absent"],
            &[user.path().to_path_buf()],
        );

        assert_eq!(
            got.iter()
                .map(|skill| (skill.name.as_str(), skill.from.clone()))
                .collect::<Vec<_>>(),
            [
                ("ship-pr", package.path().join("plugin/skills/ship-pr")),
                (
                    "mob-review",
                    package.path().join("plugin-review/skills/mob-review")
                ),
                ("gh-stack", user.path().join("gh-stack")),
            ]
        );
    }

    #[test]
    fn a_rescaffold_replaces_its_own_skills_and_leaves_a_foreign_folder_alone() {
        let from = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        skill(from.path(), "one", "v1");
        skill(from.path(), "two", "v1");
        let skills = agy_skills(from.path(), &[], &[]);
        assert_eq!(skills, []);
        let make = |names: &[&str]| {
            names
                .iter()
                .map(|name| super::AgySkill {
                    name: (*name).to_owned(),
                    from: from.path().join(name),
                })
                .collect::<Vec<_>>()
        };
        let warned = RefCell::new(Vec::new());
        let warn = |text: &str| warned.borrow_mut().push(text.to_owned());

        copy_agy_skills(dest.path(), &make(&["one", "two"]), &warn).unwrap();
        fs::write(from.path().join("one/SKILL.md"), "v2").unwrap();
        fs::create_dir_all(dest.path().join("mine")).unwrap();
        copy_agy_skills(dest.path(), &make(&["one"]), &warn).unwrap();

        assert_eq!(
            fs::read_to_string(dest.path().join("one/SKILL.md")).unwrap(),
            "v2"
        );
        assert!(!dest.path().join("two").exists());
        assert!(dest.path().join("mine").exists());
        assert_eq!(
            fs::read_to_string(dest.path().join(".overbridge.json")).unwrap(),
            "[\n  \"one\"\n]\n"
        );
        assert_eq!(*warned.borrow(), Vec::<String>::new());

        fs::create_dir_all(dest.path().join("three")).unwrap();
        skill(from.path(), "three", "v1");
        copy_agy_skills(dest.path(), &make(&["three"]), &warn).unwrap();

        assert_eq!(
            warned.borrow()[0],
            format!(
                "warning: {} was not copied by overbridge, so it is left as it is and overbridge's three skill is not copied",
                dest.path().join("three").display()
            )
        );
    }

    #[test]
    fn a_scaffold_writes_hooks_brief_and_skills_into_the_workspace_folder() {
        let root = tempfile::tempdir().unwrap();
        let from = tempfile::tempdir().unwrap();
        skill(from.path(), "gh-stack", "s");
        let skills = agy_skills(from.path(), &[], &[]);
        let ws = root.path().join("w1");
        fs::create_dir_all(&ws).unwrap();

        scaffold_agy(
            &AgyScaffold {
                workspace: "w1",
                root: root.path(),
                dir: &ws,
                brief: "BRIEF\n",
                bin: None,
                skills: &skills,
            },
            &|_| {},
        )
        .unwrap();

        assert_eq!(
            fs::read_to_string(ws.join(".agents/hooks.json")).unwrap(),
            "{}\n"
        );
        assert_eq!(
            fs::read_to_string(ws.join("AGENTS.md")).unwrap(),
            format!(
                "BRIEF\n\n## Working directory\n\nYou start in the workspace folder (`{0}`), which holds no repo. Run every repo command, including\n`overbridge config`, `item`, `ext`, `check` and `pr`, from that repo's folder (`{0}/<repo>`): pass it as the\ncommand's working directory, since overbridge finds the repo's `overbridge.yml` from there.\n",
                ws.display()
            )
        );
    }

    #[test]
    fn trust_adds_once_removes_and_refuses_folders_outside_the_root() {
        let root = tempfile::tempdir().unwrap();
        let settings = root.path().join("home/settings.json");
        let ws = root.path().join("w1");
        fs::create_dir_all(&ws).unwrap();
        let top = fs::canonicalize(root.path()).unwrap();

        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        fs::write(&settings, r#"{"theme":"dark","trustedWorkspaces":["/x"]}"#).unwrap();
        agy_trust(&settings, root.path(), &ws, &|_| {}).unwrap();
        agy_trust(&settings, root.path(), &ws, &|_| {}).unwrap();

        assert_eq!(
            fs::read_to_string(&settings).unwrap(),
            format!(
                "{{\n  \"theme\": \"dark\",\n  \"trustedWorkspaces\": [\n    \"/x\",\n    \"{}\"\n  ]\n}}\n",
                top.join("w1").display()
            )
        );

        agy_untrust(&settings, root.path(), &ws, &|_| {}).unwrap();

        assert_eq!(
            fs::read_to_string(&settings).unwrap(),
            "{\n  \"theme\": \"dark\",\n  \"trustedWorkspaces\": [\n    \"/x\"\n  ]\n}\n"
        );
        assert!(matches!(
            agy_trust(&settings, root.path(), root.path(), &|_| {}),
            Err(TrustError::NotOwned { .. })
        ));
        assert!(matches!(
            agy_trust(&settings, root.path(), Path::new("/elsewhere"), &|_| {}),
            Err(TrustError::NotOwned { .. })
        ));
    }

    #[test]
    fn settings_that_are_not_an_object_are_left_alone_with_a_warning() {
        let root = tempfile::tempdir().unwrap();
        let settings = root.path().join("settings.json");
        let ws = root.path().join("w1");
        fs::create_dir_all(&ws).unwrap();
        fs::write(&settings, "[1]").unwrap();
        let warned = RefCell::new(Vec::new());

        agy_trust(&settings, root.path(), &ws, &|text| {
            warned.borrow_mut().push(text.to_owned());
        })
        .unwrap();

        assert_eq!(fs::read_to_string(&settings).unwrap(), "[1]");
        assert_eq!(
            *warned.borrow(),
            [format!(
                "warning: {} is not a JSON object; left it alone, so agy may ask to trust this workspace",
                settings.display()
            )]
        );
    }
}
