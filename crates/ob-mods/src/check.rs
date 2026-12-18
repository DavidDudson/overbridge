//! What a mod must pass to load, and where a mod comes from (`checkMod`, `fetchMod` and the name helpers of `src/mods.ts`).

use std::os::unix::fs::symlink;
use std::path::{Component, Path, PathBuf};

use crate::folder::{list_mods, read_manifest};
use crate::{Env, Run};

/// A manifest every mod carries, as named in messages.
pub(crate) const MANIFEST: &str = ".claude-plugin/plugin.json";

impl Run {
    /// Stdout and stderr, trimmed and joined, for an error message.
    pub(crate) fn combined(&self) -> String {
        [self.stdout.trim(), self.stderr.trim()]
            .iter()
            .filter(|text| !text.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join("\n")
    }
}

const fn word_char(letter: char) -> bool {
    letter.is_ascii_alphanumeric() || matches!(letter, '_' | '.' | '-')
}

/// Whether `source` is a git URL rather than a local folder.
pub(crate) fn is_git_url(source: &str) -> bool {
    if ["http://", "https://", "ssh://", "git://", "file://"]
        .iter()
        .any(|scheme| source.starts_with(scheme))
    {
        return true;
    }
    let Some((user, rest)) = source.split_once('@') else {
        return false;
    };
    let host: String = rest
        .chars()
        .take_while(|letter| word_char(*letter))
        .collect();

    !user.is_empty()
        && user.chars().all(word_char)
        && !host.is_empty()
        && rest
            .get(host.len()..)
            .is_some_and(|after| after.starts_with(':'))
}

/// The folder name a source installs to when no `--name` is given: its last path segment, without `.git`.
pub(crate) fn default_name(source: &str) -> String {
    let trimmed = source.trim_end_matches('/');
    let after = trimmed.rsplit_once(':').map_or(trimmed, |(_, rest)| rest);
    let base = after
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();

    base.strip_suffix(".git").unwrap_or(base).to_owned()
}

/// `source` as an absolute path with `.` and `..` folded away, as `path.resolve` gives it.
pub(crate) fn resolve(cwd: &Path, source: &str) -> PathBuf {
    let mut out = PathBuf::new();

    for part in cwd.join(source).components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other @ (Component::Prefix(_) | Component::RootDir | Component::Normal(_)) => {
                out.push(other);
            }
        }
    }

    out
}

/// Why the mod in `dir` may not load (no plugin name, a rejected validation, a plugin name another mod has), or none.
pub(crate) fn check_mod(env: &Env<'_>, mods: &Path, dir: &Path, folder: &str) -> Option<String> {
    let (Some(plugin), _) = read_manifest(dir) else {
        return Some(format!(
            "it has no {MANIFEST} with a name, so it is not a Claude Code plugin"
        ));
    };
    let validation = env.runner.run(
        &["claude", "plugin", "validate", &dir.to_string_lossy()],
        None,
    );

    if !validation.ok {
        return Some(format!(
            "claude plugin validate rejects it:\n{}",
            validation.combined()
        ));
    }

    list_mods(mods)
        .iter()
        .find(|other| other.folder != folder && other.plugin.as_deref() == Some(plugin.as_str()))
        .map(|clash| {
            format!(
                "the mod in {} already has the plugin name '{plugin}'; remove one with 'overbridge mods rm {}'",
                clash.dir.display(),
                clash.folder
            )
        })
}

/// Clone or link `source` to `dest`, or say why it could not.
pub(crate) fn fetch_mod(env: &Env<'_>, source: &str, dest: &Path) -> Option<String> {
    if !is_git_url(source) {
        return symlink(resolve(env.cwd, source), dest)
            .err()
            .map(|err| err.to_string());
    }
    let clone = env
        .runner
        .run(&["git", "clone", source, &dest.to_string_lossy()], None);

    (!clone.ok).then(|| format!("git clone {source} failed:\n{}", clone.combined()))
}

#[cfg(test)]
mod tests {
    use super::{default_name, is_git_url};
    use rstest::rstest;

    #[rstest]
    #[case("https://example.test/me/x.git", true)]
    #[case("ssh://git@host/x", true)]
    #[case("file:///srv/x", true)]
    #[case("git@example.test:me/x.git", true)]
    #[case("me.x-y_z@host.name:path", true)]
    #[case("@host:x", false)]
    #[case("user@:x", false)]
    #[case("user@host/x", false)]
    #[case("/srv/mods/x", false)]
    #[case("./x", false)]
    #[case("ftp://host/x", false)]
    fn a_git_url_is_a_scheme_or_a_scp_address(#[case] source: &str, #[case] want: bool) {
        assert_eq!(is_git_url(source), want);
    }

    #[rstest]
    #[case("https://example.test/me/cloned.git", "cloned")]
    #[case("git@example.test:me/foo.git", "foo")]
    #[case("git@example.test:foo", "foo")]
    #[case("/srv/mods/linked/", "linked")]
    #[case("plain", "plain")]
    #[case("https://example.test/me/x.git///", "x")]
    fn the_default_name_is_the_last_segment_without_dot_git(
        #[case] source: &str,
        #[case] want: &str,
    ) {
        assert_eq!(default_name(source), want);
    }
}
