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
}

impl fmt::Display for LoadError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(error) => write!(out, "cannot read it: {error}"),
            Self::NotAnObject => write!(
                out,
                "it must be a JSON object of token names to #rrggbb colours"
            ),
            Self::Json(error) => write!(out, "it is not valid JSON: {error}"),
            Self::Entry { name, source } => write!(out, "{name}: {source}"),
            Self::NotText(name) => write!(out, "{name}: the colour must be a string like #2b2b2b"),
        }
    }
}

/// Darcula with the entries of the JSON object in `text` laid over it (`{"background": "#101010"}`). A file may
/// name any subset of the tokens; one bad entry refuses the whole file, so a typo never half-applies.
pub(crate) fn overlay(text: &str) -> Result<Theme, LoadError> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(LoadError::Json)?;
    let entries = value.as_object().ok_or(LoadError::NotAnObject)?;
    let mut theme = Theme::darcula();
    for (name, colour) in entries {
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

/// The theme to draw with: the file at `path` over Darcula, or Darcula alone for no path.
pub(crate) fn load(path: Option<&Path>) -> Result<Theme, LoadError> {
    match path {
        None => Ok(Theme::darcula()),
        Some(file) => overlay(&std::fs::read_to_string(file).map_err(LoadError::Read)?),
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
        let colours = overlay(r##"{"background": "#101010", "ansi_1": "#ff0000"}"##)
            .map(|theme| {
                (
                    theme.color(Token::Background),
                    theme.color(Token::Ansi(1)),
                    theme.color(Token::Foreground),
                )
            })
            .map_err(|error| error.to_string());
        assert_eq!(
            colours,
            Ok((
                Rgb::from_hex(0x0010_1010),
                Rgb::from_hex(0x00ff_0000),
                Theme::darcula().color(Token::Foreground)
            ))
        );
    }

    #[test]
    fn a_bad_file_is_refused_whole() {
        let cases = [
            ("[]", "JSON object"),
            ("{", "not valid JSON"),
            (r##"{"backgroud": "#101010"}"##, "backgroud"),
            (r##"{"background": "#101010", "border": "blue"}"##, "border"),
            (r#"{"border": 3}"#, "must be a string"),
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
        std::fs::write(&file, r##"{"background": "#101010"}"##).expect("writes");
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
        assert_eq!(applied.color(Token::Background), Rgb::from_hex(0x0010_1010));
        assert!(
            watch.poll_at(at(1)).is_none(),
            "the same stamp is not read again"
        );

        std::fs::write(&file, r#"{"background": "nope"}"#).expect("writes");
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
