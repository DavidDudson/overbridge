//! `overbridge ext <skill> <phase>` and `overbridge ext list`: the skill extension files.
//!
//! A file is `<dir>/<skill>/<phase>.md`; `<dir>/all/<phase>.md` applies to every skill. The dirs are the root config's
//! `skill-extensions` (absolute, `~/`, or relative to the root), then the repo's `.overbridge/ext`.

use std::path::{Path, PathBuf};

use ob_config::load_root_layers;

use crate::env::{Env, absolute};
use crate::git::Git;

const REPO_EXT_DIR: &str = ".overbridge/ext";

const USAGE: &str = "usage: overbridge ext <skill> <phase> | overbridge ext list";

/// Why `ext` printed nothing; its text is the message it fails with.
#[derive(Debug, thiserror::Error)]
pub enum ExtError {
    /// The root config cannot be read.
    #[error(transparent)]
    Config(#[from] ob_config::ConfigError),
    /// `skill-extensions` is not a list.
    #[error("skill-extensions is not a list")]
    NotList,
    /// `skill-extensions` holds a non-text value.
    #[error("skill-extensions holds a value that is not text")]
    NotText,
    /// A `~` directory with no `HOME`.
    #[error("HOME is not set")]
    NoHome,
    /// The arguments are not a known form.
    #[error("{USAGE}")]
    Usage,
    /// A skill name that is not lowercase words.
    #[error("invalid skill name '{0}'")]
    InvalidSkill(String),
    /// A phase name that is not lowercase words.
    #[error("invalid phase name '{0}'")]
    InvalidPhase(String),
    /// An extension file cannot be read.
    #[error("{path}: {source}")]
    Read {
        /// The file.
        path: String,
        /// Why.
        #[source]
        source: std::io::Error,
    },
}

/// What `ext` prints, or the message it fails with.
///
/// # Errors
///
/// The root config cannot be read, or the arguments or extension files are invalid.
pub fn run(
    env: &Env,
    git: &dyn Git,
    home: Option<&str>,
    args: &[&str],
) -> Result<String, ExtError> {
    let layers = load_root_layers(&env.root.join("config.yml"))?;
    let configured: Vec<String> = layers
        .to_json()
        .get("skillExtensions")
        .and_then(serde_json::Value::as_array)
        .ok_or(ExtError::NotList)?
        .iter()
        .map(|data| data.as_str().map(str::to_owned))
        .collect::<Option<_>>()
        .ok_or(ExtError::NotText)?;
    let mut dirs = Vec::new();

    for data in &configured {
        dirs.push(expand(
            &env.root,
            data,
            home.filter(|head| !head.is_empty())
                .ok_or(ExtError::NoHome)?,
        ));
    }
    if let Some(top) = git.toplevel(&env.cwd) {
        dirs.push(normalize(&top.join(REPO_EXT_DIR)));
    }

    match args {
        ["list", ..] => {
            Ok(all_extensions(&dirs)
                .iter()
                .fold(String::new(), |mut out, (skill, phase, file)| {
                    out.push_str(skill);
                    out.push(' ');
                    out.push_str(phase);
                    out.push('\t');
                    out.push_str(file.to_str().unwrap_or_default());
                    out.push('\n');
                    out
                }))
        }
        [skill, phase, ..] => {
            let files = extension_files(skill, phase, &dirs)?;

            render(&files)
        }
        _ => Err(ExtError::Usage),
    }
}

/// `~` and `~/x` against `home`, an absolute dir as it is, any other against the root.
fn expand(root: &Path, dir: &str, home: &str) -> PathBuf {
    if let Some(rest) = dir.strip_prefix("~/") {
        return normalize(&Path::new(home).join(rest));
    }

    if dir == "~" {
        normalize(Path::new(home))
    } else if Path::new(dir).is_absolute() {
        PathBuf::from(dir)
    } else {
        absolute(root, Path::new(dir))
    }
}

/// `path.join`'s normalisation: no `.`, `..` or doubled separators.
fn normalize(part: &Path) -> PathBuf {
    absolute(Path::new("/"), part)
}

fn valid_name(string: &str) -> bool {
    let mut bytes = string.bytes();

    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// The files for `skill` at `phase`, in the order to read them; an invalid name is an error.
fn extension_files(skill: &str, phase: &str, dirs: &[PathBuf]) -> Result<Vec<PathBuf>, ExtError> {
    if !valid_name(skill) {
        return Err(ExtError::InvalidSkill(skill.to_owned()));
    }
    if !valid_name(phase) {
        return Err(ExtError::InvalidPhase(phase.to_owned()));
    }
    let names: &[&str] = if skill == "all" {
        &["all"]
    } else {
        &["all", skill]
    };

    Ok(dirs
        .iter()
        .flat_map(|dir| {
            names
                .iter()
                .map(move |count| normalize(&dir.join(count).join(format!("{phase}.md"))))
        })
        .filter(|handle| handle.is_file())
        .collect())
}

/// Every extension file under `dirs` as (skill, phase, file), in read order.
fn all_extensions(dirs: &[PathBuf]) -> Vec<(String, String, PathBuf)> {
    let mut out = Vec::new();

    for dir in dirs {
        let Some(skills) = sorted_names(dir) else {
            continue;
        };

        for skill in skills.iter().filter(|string| valid_name(string)) {
            out.extend(skill_extensions(dir, skill));
        }
    }

    out
}

/// The extension files of one `skill` under `dir` as (skill, phase, file), in read order.
fn skill_extensions(dir: &Path, skill: &str) -> Vec<(String, String, PathBuf)> {
    let Some(files) = sorted_names(&dir.join(skill)) else {
        return Vec::new();
    };

    files
        .into_iter()
        .filter_map(|handle| {
            let phase = handle.strip_suffix(".md").filter(|name| valid_name(name))?;

            Some((
                skill.to_owned(),
                phase.to_owned(),
                normalize(&dir.join(skill).join(&handle)),
            ))
        })
        .collect()
}

/// The entry names of `dir`, sorted as JavaScript's default sort does for ASCII names (a name that is not UTF-8 is not a valid one, so it is dropped); None when it cannot be read.
fn sorted_names(dir: &Path) -> Option<Vec<String>> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|err| err.ok()?.file_name().into_string().ok())
        .collect();
    names.sort();

    Some(names)
}

/// Each file's text under a comment naming it, joined by a blank line; a file that is not UTF-8 is an error.
fn render(files: &[PathBuf]) -> Result<String, ExtError> {
    let mut parts = Vec::new();

    for handle in files {
        let text = std::fs::read_to_string(handle).map_err(|source| ExtError::Read {
            path: handle.display().to_string(),
            source,
        })?;
        parts.push(format!(
            "<!-- overbridge ext: {} -->\n{}\n",
            handle.display(),
            trim_end(&text)
        ));
    }

    Ok(parts.join("\n"))
}

/// `String.prototype.trimEnd`: JavaScript's whitespace, which has U+FEFF but not U+0085.
fn trim_end(string: &str) -> &str {
    string.trim_end_matches(|ch: char| ch == '\u{feff}' || (ch.is_whitespace() && ch != '\u{85}'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn names_are_lowercase_words_with_dashes() {
        for (name, ok) in [
            ("plan", true),
            ("read-item", true),
            ("1a", true),
            ("-a", false),
            ("A", false),
            ("a_b", false),
            ("", false),
            ("a.md", false),
        ] {
            assert_eq!(valid_name(name), ok, "{name}");
        }
    }

    #[test]
    fn dirs_expand_against_home_and_the_root() {
        let root = Path::new("/r");

        assert_eq!(expand(root, "~", "/h"), PathBuf::from("/h"));
        assert_eq!(expand(root, "~/x//y/", "/h"), PathBuf::from("/h/x/y"));
        assert_eq!(expand(root, "/abs/x", "/h"), PathBuf::from("/abs/x"));
        assert_eq!(expand(root, "ext/../e", "/h"), PathBuf::from("/r/e"));
    }

    #[test]
    fn trim_end_follows_javascript() {
        assert_eq!(trim_end("a \n\t\u{feff}\u{a0}"), "a");
        assert_eq!(trim_end("a\u{85}"), "a\u{85}");
    }
}
