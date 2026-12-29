use std::sync::LazyLock;

use ob_termtext::{Chunk, Paste};
use regex::Regex;

/// Clicks and drags are dropped: the review pane has no use for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Input {
    /// A named key (`up`, `enter`, `ctrl-c`) or one typed character.
    Key(String),
    /// Negative scrolls up.
    Wheel(i32),
    /// The text of one bracketed paste, never read as keys.
    Paste(String),
    Other,
}

/// What a read left unfinished.
pub(crate) type Pending = Paste;

fn keys(bytes: &[u8]) -> Vec<Input> {
    decode(&String::from_utf8_lossy(bytes))
}

/// Decodes one read, keeping each bracketed paste whole however the reads cut it.
#[must_use]
pub(crate) fn feed(pending: &Pending, bytes: &[u8]) -> (Vec<Input>, Pending) {
    let (chunks, next) = pending.feed(bytes);
    let inputs = chunks
        .into_iter()
        .flat_map(|chunk| match chunk {
            Chunk::Keys(typed) => keys(&typed),
            Chunk::Paste(pasted) => vec![Input::Paste(pasted)],
        })
        .collect();

    (inputs, next)
}

const WHEEL_LINES: i32 = 3;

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

/// Expects SGR mouse reporting.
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

/// Releases a held marker head as typed keys once no more input follows it. An open paste stays held.
#[must_use]
pub(crate) fn idle(pending: Pending) -> (Vec<Input>, Pending) {
    let (typed, next) = pending.idle();

    (keys(&typed), next)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_lone_escape_is_the_escape_key_once_nothing_continues_it() {
        let escape = Input::Key("escape".to_owned());
        let (first, pending) = feed(&Pending::default(), b"\x1b");
        let (idled, _) = idle(pending.clone());
        let (followed, _) = feed(&pending, b"q");

        assert_eq!(
            [first, idled, followed],
            [
                vec![],
                vec![escape.clone()],
                vec![escape, Input::Key("q".to_owned())]
            ]
        );
    }
}
