//! What a raw terminal sends: keys, wheel notches and mouse reports (`decodeViewerInput` in `src/viewer-input.ts`).

use std::sync::LazyLock;

use regex::Regex;

/// One decoded input. Clicks and drags are read and dropped: the review pane has no use for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Input {
    /// A named key (`up`, `enter`, `ctrl-c`) or one typed character.
    Key(String),
    /// A wheel notch: negative scrolls up.
    Wheel(i32),
    /// A mouse report that is not a wheel notch.
    Other,
}

const WHEEL_LINES: i32 = 3;

/// The multi-character sequences and the single control bytes, in the order the TypeScript table lists them.
const NAMED: [(&str, &str); 17] = [
    ("\u{1b}[A", "up"),
    ("\u{1b}OA", "up"),
    ("\u{1b}[B", "down"),
    ("\u{1b}OB", "down"),
    ("\u{1b}[5~", "pgup"),
    ("\u{1b}[6~", "pgdn"),
    ("\u{1b}[H", "home"),
    ("\u{1b}[F", "end"),
    ("\u{1b}[1~", "home"),
    ("\u{1b}[4~", "end"),
    ("\r", "enter"),
    ("\n", "enter"),
    ("\u{3}", "ctrl-c"),
    ("\u{6}", "pgdn"),
    ("\u{2}", "pgup"),
    ("\u{4}", "halfdown"),
    ("\u{15}", "halfup"),
];

static MOUSE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new("^\u{1b}\\[<(\\d+);(\\d+);(\\d+)([Mm])").ok());
static CSI: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new("^\u{1b}\\[[0-9;?]*[ -/]*[@-~]").ok());

fn single(letter: char) -> Option<&'static str> {
    NAMED
        .iter()
        .find(|(seq, _)| seq.chars().count() == 1 && seq.starts_with(letter))
        .map(|(_, name)| *name)
}

/// Reads a chunk from a raw terminal with SGR mouse reporting on: keys, wheel notches and the mouse reports around them.
#[must_use]
pub(crate) fn decode(data: &str) -> Vec<Input> {
    let mut out = Vec::new();
    let mut rest = data;

    while !rest.is_empty() {
        if let Some(report) = MOUSE.as_ref().and_then(|found| found.captures(rest)) {
            let length = report.get(0).map_or(rest.len(), |whole| whole.end());
            let button = report
                .get(1)
                .and_then(|part| part.as_str().parse::<u32>().ok());

            out.push(match button {
                Some(64) => Input::Wheel(-WHEEL_LINES),
                Some(65) => Input::Wheel(WHEEL_LINES),
                _ => Input::Other,
            });
            rest = rest.get(length..).unwrap_or("");

            continue;
        }

        if let Some((seq, name)) = NAMED
            .iter()
            .find(|(seq, _)| seq.chars().count() > 1 && rest.starts_with(seq))
        {
            out.push(Input::Key((*name).to_owned()));
            rest = rest.get(seq.len()..).unwrap_or("");

            continue;
        }

        if rest.starts_with('\u{1b}') {
            if rest.len() == 1 {
                out.push(Input::Key("escape".to_owned()));
            }

            let skipped = CSI
                .as_ref()
                .and_then(|found| found.find(rest))
                .map_or(1, |hit| hit.end());

            rest = rest.get(skipped..).unwrap_or("");

            continue;
        }

        let Some(letter) = rest.chars().next() else {
            break;
        };

        out.push(Input::Key(
            single(letter).map_or_else(|| letter.to_string(), str::to_owned),
        ));
        rest = rest.get(letter.len_utf8()..).unwrap_or("");
    }

    out
}
