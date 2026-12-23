use std::fmt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ob_gui_api::{Theme, ThemeError};

/// Why a theme file was not used.
#[derive(Debug)]
pub(crate) enum LoadError {
    Read(std::io::Error),
    NotAnObject,
    Json(serde_json::Error),
    Entry { name: String, source: ThemeError },
    NotText(String),
    UnknownBase(String),
}

impl fmt::Display for LoadError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(error) => write!(
                out,
                "cannot read it: {error} (the built-in themes are {})",
                names()
            ),
            Self::NotAnObject => write!(
                out,
                "it must be a JSON object of token names to #rrggbb colours"
            ),
            Self::Json(error) => write!(out, "it is not valid JSON: {error}"),
            Self::Entry { name, source } => write!(out, "{name}: {source}"),
            Self::NotText(name) => write!(out, "{name}: the colour must be a string like #2b2b2b"),
            Self::UnknownBase(base) => {
                write!(out, "base: {base} is not one of {}", names())
            }
        }
    }
}

/// The key of a theme file that names the built-in theme its colours are laid over.
const BASE: &str = "base";

fn names() -> String {
    Theme::builtins()
        .map(|(name, _)| name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// A built-in theme with the entries of the JSON object in `text` laid over it (`{"base": "daylight", "deck": "#101010"}`),
/// Darcula when no `base` is named. A file may name any subset of the tokens; one bad entry refuses the whole file, so a
/// typo never half-applies.
pub(crate) fn overlay(text: &str) -> Result<Theme, LoadError> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(LoadError::Json)?;
    let entries = value.as_object().ok_or(LoadError::NotAnObject)?;
    let mut theme = match entries.get(BASE) {
        None => Theme::darcula(),
        Some(base) => base
            .as_str()
            .and_then(Theme::builtin)
            .ok_or_else(|| LoadError::UnknownBase(base.to_string()))?,
    };
    for (name, colour) in entries.iter().filter(|(name, _)| *name != BASE) {
        let text = colour
            .as_str()
            .ok_or_else(|| LoadError::NotText(name.clone()))?;
        theme
            .set_named(name, text)
            .map_err(|source| LoadError::Entry {
                name: name.clone(),
                source,
            })?;
    }
    Ok(theme)
}

/// The built-in theme `setting` names, none when it is the path of a theme file.
pub(crate) fn builtin(setting: &Path) -> Option<Theme> {
    setting.to_str().and_then(Theme::builtin)
}

/// The theme to draw with: the built-in one `setting` names, else the theme file at that path, else Darcula for no setting.
pub(crate) fn load(setting: Option<&Path>) -> Result<Theme, LoadError> {
    let Some(setting) = setting else {
        return Ok(Theme::darcula());
    };
    match builtin(setting) {
        Some(theme) => Ok(theme),
        None => overlay(&std::fs::read_to_string(setting).map_err(LoadError::Read)?),
    }
}

/// Follows a theme file's modification time, so a save is applied once and a file that did not change costs one `stat`.
#[derive(Debug)]
pub(crate) struct Watch {
    path: PathBuf,
    seen: Option<SystemTime>,
}

impl Watch {
    /// Starts watching `path`; the file as it is now counts as already applied.
    pub(crate) fn new(path: PathBuf) -> Self {
        let seen = stamp(&path);

        Self { path, seen }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// The theme of the file when it was saved since the last call: `Err` for a bad file, which the caller reports and
    /// ignores so the theme in use stays whole. None when the file did not change.
    pub(crate) fn poll(&mut self) -> Option<Result<Theme, LoadError>> {
        self.poll_at(stamp(&self.path))
    }

    fn poll_at(&mut self, now: Option<SystemTime>) -> Option<Result<Theme, LoadError>> {
        if now == self.seen {
            return None;
        }
        self.seen = now;

        Some(load(Some(&self.path)))
    }
}

fn stamp(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{Rgb, Token};

    use super::*;

    #[test]
    fn a_partial_file_overrides_only_what_it_names() {
        let colours = overlay(r##"{"deck": "#101010", "ansi_1": "#ff0000"}"##)
            .map(|theme| {
                (
                    theme.color(Token::Deck),
                    theme.color(Token::Ansi(1)),
                    theme.color(Token::Ink),
                )
            })
            .map_err(|error| error.to_string());
        assert_eq!(
            colours,
            Ok((
                Rgb::from_hex(0x0010_1010),
                Rgb::from_hex(0x00ff_0000),
                Theme::darcula().color(Token::Ink)
            ))
        );
    }

    #[test]
    fn a_setting_is_a_built_in_name_a_file_or_nothing() {
        let deck = |setting: Option<&str>| {
            load(setting.map(Path::new))
                .map(|theme| theme.color(Token::Deck).hex())
                .ok()
        };

        assert_eq!(
            [
                None,
                Some("daylight"),
                Some("contrast"),
                Some("/nowhere/theme.json")
            ]
            .map(deck),
            [
                Some(0x002b_2b2b),
                Some(0x00f5_f2e9),
                Some(0x0000_0000),
                None
            ]
        );
    }

    #[test]
    fn a_file_is_laid_over_the_base_it_names() {
        let colours = overlay(r##"{"base": "daylight", "deck": "#101010"}"##)
            .map(|theme| {
                (
                    theme.color(Token::Deck).hex(),
                    theme.color(Token::Ink).hex(),
                )
            })
            .map_err(|error| error.to_string());

        assert_eq!(colours, Ok((0x0010_1010, 0x0012_171c)));
    }

    #[test]
    fn a_bad_file_is_refused_whole() {
        let cases = [
            ("[]", "JSON object"),
            ("{", "not valid JSON"),
            (r##"{"dekc": "#101010"}"##, "dekc"),
            (r##"{"deck": "#101010", "line": "blue"}"##, "line"),
            (r#"{"line": 3}"#, "must be a string"),
            (r#"{"base": "solarized"}"#, "daylight"),
            (r#"{"base": 3}"#, "base"),
        ];
        for (text, mention) in cases {
            let message = overlay(text)
                .err()
                .map_or_else(String::new, |error| error.to_string());
            assert!(message.contains(mention), "{text} gave '{message}'");
        }
    }

    #[test]
    fn a_save_is_applied_once_and_a_bad_save_is_an_error_not_a_theme() {
        let dir = PathBuf::from("/tmp").join(format!("obg-theme-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("theme.json");
        std::fs::write(&file, r##"{"deck": "#101010"}"##).expect("writes");
        let mut watch = Watch::new(file.clone());
        let at = |secs| Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs));
        let first = watch.seen;

        assert!(
            watch.poll_at(first).is_none(),
            "the file as started is not reapplied"
        );
        let applied = watch
            .poll_at(at(1))
            .expect("a new stamp reloads")
            .expect("a good file");
        assert_eq!(applied.color(Token::Deck), Rgb::from_hex(0x0010_1010));
        assert!(
            watch.poll_at(at(1)).is_none(),
            "the same stamp is not read again"
        );

        std::fs::write(&file, r#"{"deck": "nope"}"#).expect("writes");
        let _refused = watch
            .poll_at(at(2))
            .expect("a new stamp reloads")
            .unwrap_err();
        std::fs::remove_file(&file).expect("removes");
        let _gone = watch
            .poll_at(None)
            .expect("a deleted file reloads")
            .unwrap_err();
        assert_eq!(watch.path(), file.as_path());
    }
}
