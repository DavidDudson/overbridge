use std::fmt;
use std::path::Path;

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
}
