//! The one call every write path makes before it sends text to GitHub.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ob_section::Section as _;
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::config::PrivateSection;
use crate::gh_args::{self, Source};
use crate::matcher::Terms;
use crate::terms::{Registered, from_machine, from_repos, from_trackers};
use crate::visibility::{Cache, Visibility};

const GIT_LIMIT: Duration = Duration::from_secs(5);

/// Whether the shell replaces part of `value`: it expands something, is not single-quoted in `line` and is no heredoc.
fn filled_by_shell(value: &str, line: &str) -> bool {
    let expands = value.contains('`')
        || value.split('$').skip(1).any(|rest| {
            rest.starts_with(|ch: char| ch.is_ascii_alphabetic() || matches!(ch, '_' | '{' | '('))
        });

    expands && !value.contains("<<") && !line.contains(&format!("'{value}'"))
}

/// What the gate reads, so a test hands it a fake GitHub.
pub struct Gate<'a> {
    /// The workspaces root.
    pub root: &'a Path,
    /// The effective root config.
    pub config: &'a Value,
    pub home: Option<&'a str>,
    pub user: Option<&'a str>,
    pub now: SystemTime,
    pub lookup: &'a dyn Fn(&str) -> Option<Visibility>,
}

impl core::fmt::Debug for Gate<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Gate")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

/// Runs `check` with a gate over this machine and the real GitHub, under the root config at `<root>/config.yml`.
///
/// # Errors
/// What `check` refuses, or a root config that cannot be read.
pub fn here<T>(
    root: &Path,
    config: Result<Value, String>,
    check: impl FnOnce(&Gate<'_>) -> Result<T, Refusal>,
) -> Result<T, Refusal> {
    let config = config.map_err(Refusal::Config)?;
    let (home, user) = (std::env::var("HOME").ok(), std::env::var("USER").ok());

    check(&Gate {
        root,
        config: &config,
        home: home.as_deref(),
        user: user.as_deref(),
        now: SystemTime::now(),
        lookup: &crate::visibility::ask_github,
    })
}

/// Why a write was refused. Its text is for the local session only: never record or send it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Found(Vec<Named>),
    /// Text bound for a public repo that cannot be read, so nothing is let through.
    Unreadable(String),
    /// A file bound for a public repo that cannot be scanned as text: (file, finding).
    Binary(String, String),
    /// The config cannot be judged, so nothing is let through.
    Config(String),
}

/// A finding in one field of a write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub field: String,
    pub matched: String,
    /// What `private.allow` takes to let it through.
    pub id: String,
}

impl core::fmt::Display for Refusal {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Unreadable(field) => write!(
                f,
                "{UNCHECKED}: the {field} of a write to a public repo cannot be read. Pass it as text or an existing file."
            ),
            Self::Binary(file, id) => write!(
                f,
                "{REFUSED}: {file} cannot be scanned as text (finding {id}). A person who has looked at it can let it through by adding `{id}` to `private.allow` in the root config.yml."
            ),
            Self::Config(why) => write!(
                f,
                "{UNCHECKED}: the `private:` config cannot be read: {why}"
            ),
            Self::Found(found) => {
                write!(f, "{REFUSED} in a write to a public repo.")?;
                for one in found {
                    write!(
                        f,
                        "\n  {}: `{}` (finding {})",
                        one.field, one.matched, one.id
                    )?;
                }
                f.write_str(
                    "\nRemove it. Only a person can let a finding through, by adding its id to `private.allow` in the root config.yml.",
                )
            }
        }
    }
}

impl core::error::Error for Refusal {}

/// How a refusal for private content opens, so a record can name the reason without its text.
pub const REFUSED: &str = "refused: private information";

/// How a refusal opens when the text or the config could not be judged.
pub const UNCHECKED: &str = "refused: private information could not be checked";

/// What a record of a refusal may keep: never the text that matched.
#[must_use]
pub fn recorded(reason: &str) -> &str {
    if reason.starts_with(UNCHECKED) {
        UNCHECKED
    } else if reason.starts_with(REFUSED) {
        REFUSED
    } else {
        reason
    }
}

/// Where the visibility cache lives.
#[must_use]
pub fn state_dir(root: &Path) -> PathBuf {
    root.join(".overbridge").join("private")
}

/// The repos a write from `dir` can land in: `origin`, and for a fork the `upstream` gh prefers. A folder whose
/// remotes cannot be named is one unknown target.
#[must_use]
pub fn remotes(dir: &Path) -> Vec<Option<String>> {
    let url = |remote: &str| {
        let mut git = std::process::Command::new("git");
        git.arg("-C")
            .arg(dir)
            .args(["remote", "get-url", "--push", remote]);
        let done = ob_spawn::capture(&mut git, GIT_LIMIT).ok()?;

        done.success.then(|| done.stdout.trim().to_owned())
    };
    let slugs: Vec<Option<String>> = ["origin", "upstream"]
        .into_iter()
        .filter_map(url)
        .map(|url| {
            url.parse::<ob_ids::GithubRepo>()
                .ok()
                .map(|repo| repo.to_string())
        })
        .collect();

    if slugs.is_empty() { vec![None] } else { slugs }
}

/// Name and remote of every repo in `repos.toml`.
fn registered(root: &Path) -> Vec<(String, String)> {
    let text = std::fs::read_to_string(root.join("repos.toml")).unwrap_or_default();
    let data: toml::Table = toml::from_str(&text).unwrap_or_default();

    data.get("repos")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flatten()
        .filter_map(|(name, spec)| Some((name.clone(), spec.get("url")?.as_str()?.to_owned())))
        .collect()
}

/// Stable for one target and term; says nothing about the term.
fn finding_id(target: &str, matched: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(target.to_ascii_lowercase());
    hash.update([0]);
    hash.update(matched.to_ascii_lowercase());

    ob_fs::hex(hash.finalize().get(..6).unwrap_or_default())
}

impl Gate<'_> {
    /// Whether `fields`, as (name, text), may be written to `target`: an `owner/name`, or `None` for a remote that
    /// cannot be named. Anything not known to be private is public.
    ///
    /// # Errors
    /// A field names something private, or the config cannot be read.
    pub fn check(&self, target: Option<&str>, fields: &[(&str, &str)]) -> Result<(), Refusal> {
        let dir = state_dir(self.root);
        let mut cache = Cache::open(&dir, self.now);
        if let Some(slug) = target
            && cache.of(slug, self.lookup) == Some(Visibility::Private)
        {
            return Ok(());
        }

        let terms = self.terms(target, &mut cache)?;
        let target = target.unwrap_or_default();
        let allowed = self.section()?.allow;
        let found: Vec<Named> = fields
            .iter()
            .flat_map(|&(field, text)| {
                terms.scan(text).into_iter().map(move |finding| Named {
                    field: field.to_owned(),
                    id: finding_id(target, &finding.matched),
                    matched: finding.matched,
                })
            })
            .filter(|named| !allowed.contains(&named.id))
            .collect();

        if found.is_empty() {
            Ok(())
        } else {
            Err(Refusal::Found(found))
        }
    }

    /// [`Gate::check`] for the words after `gh`, run in `dir` with `stdin`; a read always passes.
    ///
    /// # Errors
    /// As [`Gate::check`], and when the text of a write to a public repo cannot be read.
    pub fn check_gh(&self, args: &[&str], dir: &Path, stdin: Option<&str>) -> Result<(), Refusal> {
        let Some(write) = gh_args::write(args) else {
            return Ok(());
        };
        let targets = Self::targets(write.repo, write.from_folder, dir);
        let texts: Vec<(String, Option<String>)> = write
            .fields
            .into_iter()
            .map(|(field, source)| {
                let text = match source {
                    Source::Text(text) => Some(text),
                    Source::File(file) => std::fs::read_to_string(dir.join(file)).ok(),
                    Source::Stdin => stdin.map(str::to_owned),
                };
                (field, text)
            })
            .collect();
        if texts.iter().any(|(field, text)| {
            field == "input" && text.as_deref().is_some_and(gh_args::graphql_read)
        }) {
            return Ok(());
        }
        let fields: Vec<(&str, &str)> = texts
            .iter()
            .filter_map(|(field, text)| Some((field.as_str(), text.as_deref()?)))
            .collect();
        let unread = texts.iter().find(|(_, text)| text.is_none());

        for target in &targets {
            let target = target.as_deref();
            if let Some((field, _)) = unread
                && !self.is_private(target)
            {
                return Err(Refusal::Unreadable(field.clone()));
            }
            self.check(target, &fields)?;
            write.files.iter().try_for_each(|file| match file {
                Source::File(path) => self.check_file(target, &dir.join(path)),
                Source::Stdin => match stdin {
                    Some(text) => self.check(target, &[("stdin", text)]),
                    None if self.is_private(target) => Ok(()),
                    None => Err(Refusal::Unreadable("stdin".to_owned())),
                },
                Source::Text(text) => self.check(target, &[("file", text)]),
            })?;
        }

        Ok(())
    }

    /// [`Gate::check_gh`] for a command of the shell `line`: its heredocs are scanned, and a value the shell
    /// fills in is unreadable unless that value is itself a heredoc.
    ///
    /// # Errors
    /// As [`Gate::check_gh`].
    pub fn check_shell(
        &self,
        args: &[&str],
        dir: &Path,
        line: &str,
        heredocs: &[String],
    ) -> Result<(), Refusal> {
        let stdin = match heredocs {
            [only] => Some(only.as_str()),
            _ => None,
        };
        self.check_gh(args, dir, stdin)?;
        let Some(write) = gh_args::write(args) else {
            return Ok(());
        };
        let filled = write.fields.iter().find(
            |(_, source)| matches!(source, Source::Text(text) if filled_by_shell(text, line)),
        );
        let docs: Vec<(&str, &str)> = heredocs
            .iter()
            .map(|doc| ("heredoc", doc.as_str()))
            .collect();

        for target in Self::targets(write.repo.clone(), write.from_folder, dir) {
            let target = target.as_deref();
            if let Some((field, _)) = filled
                && !self.is_private(target)
            {
                return Err(Refusal::Unreadable(field.clone()));
            }
            self.check(target, &docs)?;
        }

        Ok(())
    }

    fn targets(named: Option<String>, from_folder: bool, dir: &Path) -> Vec<Option<String>> {
        match named {
            Some(slug) => vec![Some(slug)],
            None if from_folder => remotes(dir),
            None => vec![None],
        }
    }

    /// Whether `file` may be uploaded to `target`: text is scanned, anything else needs a person's leave.
    ///
    /// # Errors
    /// As [`Gate::check`], or the file cannot be read or approved.
    pub fn check_file(&self, target: Option<&str>, file: &Path) -> Result<(), Refusal> {
        if self.is_private(target) {
            return Ok(());
        }
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let bytes =
            std::fs::read(file).map_err(|_missing| Refusal::Unreadable(name.to_string()))?;

        if let Ok(text) = core::str::from_utf8(&bytes)
            && !bytes.contains(&0)
        {
            return self.check(target, &[(&name, text)]);
        }
        self.check_binary(target, &name, &ob_fs::hex(&Sha256::digest(&bytes)))
    }

    /// Whether a person let the binary file `name`, identified by `digest`, go to the public `target`.
    ///
    /// # Errors
    /// No person did, or the config cannot be read.
    pub fn check_binary(
        &self,
        target: Option<&str>,
        name: &str,
        digest: &str,
    ) -> Result<(), Refusal> {
        let id = finding_id(target.unwrap_or_default(), digest);

        if self.section()?.allow.contains(&id) {
            Ok(())
        } else {
            Err(Refusal::Binary(name.to_owned(), id))
        }
    }

    /// Whether `target` is known to be private.
    #[must_use]
    pub fn is_private(&self, target: Option<&str>) -> bool {
        let mut cache = Cache::open(&state_dir(self.root), self.now);

        target.is_some_and(|slug| cache.of(slug, self.lookup) == Some(Visibility::Private))
    }

    fn section(&self) -> Result<PrivateSection, Refusal> {
        PrivateSection::load(self.config).map_err(|error| Refusal::Config(error.to_string()))
    }

    fn terms(&self, target: Option<&str>, cache: &mut Cache) -> Result<Terms, Refusal> {
        let section = self.section()?;
        let repos: Vec<Registered> = registered(self.root)
            .into_iter()
            .map(|(name, url)| {
                let visibility = url
                    .parse::<ob_ids::GithubRepo>()
                    .ok()
                    .and_then(|repo| cache.of(&repo.to_string(), self.lookup));
                Registered {
                    name,
                    url,
                    visibility,
                }
            })
            .collect();
        let (hosts, keys) = from_trackers(self.config);
        let words: Vec<String> = from_repos(&repos, target)
            .into_iter()
            .chain(hosts)
            .chain(from_machine(
                &self.root.to_string_lossy(),
                self.home,
                self.user,
            ))
            .chain(section.terms)
            .collect();
        let patterns: Vec<String> = keys.into_iter().chain(section.patterns).collect();

        Terms::new(&words, &patterns, &section.allow)
            .map_err(|bad| Refusal::Config(format!("`{}` is not a regular expression", bad.0)))
    }
}
