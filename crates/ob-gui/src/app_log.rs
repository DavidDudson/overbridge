use std::fs::File;
use std::io::{self, Read as _, Seek as _, SeekFrom};
use std::path::Path;
use std::str::Chars;

use ob_termtext::is_unsafe_code;

use crate::pr_log::State;

pub(crate) const NOTHING_YET: &str = "no log yet";
const TAIL_BYTES: u64 = 64 * 1024;
const TAIL_LINES: usize = 200;
const ESCAPE: char = '\u{1b}';
const BELL: char = '\u{7}';

fn skip_control_string(letters: &mut Chars<'_>) {
    while let Some(letter) = letters.next() {
        if letter == BELL || (letter == ESCAPE && letters.next() == Some('\\')) {
            break;
        }
    }
}

fn redraws(letters: &mut Chars<'_>) -> bool {
    let mut params = String::new();
    for letter in letters.by_ref() {
        if ('@'..='~').contains(&letter) {
            return letter == 'G' || (letter == 'K' && params == "2");
        }
        params.push(letter);
    }

    false
}

fn without_escapes(line: &str) -> String {
    let mut letters = line.chars();
    let mut kept = String::with_capacity(line.len());
    while let Some(letter) = letters.next() {
        if letter != ESCAPE {
            kept.push(letter);
            continue;
        }
        match letters.next() {
            Some('[') if redraws(&mut letters) => kept.push('\r'),
            Some(']') => skip_control_string(&mut letters),
            Some(' '..='/') => {
                letters.find(|end| !(' '..='/').contains(end));
            }
            _ => {}
        }
    }

    kept
}

fn shown(line: &str) -> String {
    let plain = without_escapes(line);
    let last = plain
        .rsplit('\r')
        .find(|part| !part.is_empty())
        .unwrap_or_default();

    last.replace('\t', "    ")
        .chars()
        .filter(|letter| !is_unsafe_code(*letter))
        .collect()
}

fn tail(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let start = file.metadata()?.len().saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<&str> = text.trim_end().lines().collect();
    if start > 0 && lines.len() > 1 {
        lines.remove(0);
    }
    let first = lines.len().saturating_sub(TAIL_LINES);
    let kept: Vec<String> = lines.into_iter().skip(first).map(shown).collect();

    Ok(kept.join("\n"))
}

pub(crate) fn read(path: &Path) -> State {
    match tail(path) {
        Ok(text) if text.is_empty() => State::Read(NOTHING_YET.to_owned()),
        Ok(text) => State::Read(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            State::Read(NOTHING_YET.to_owned())
        }
        Err(error) => State::Failed(format!("{}: {error}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use pretty_assertions::assert_eq;

    use super::*;

    fn log(name: &str, text: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("ob-gui-app-{name}-{}", std::process::id()));
        std::fs::write(&path, text).expect("writes");

        path
    }

    #[test]
    fn colour_codes_progress_returns_and_control_bytes_are_dropped() {
        let path = log(
            "plain",
            "\u{1b}[32mready\u{1b}[0m in 2s\r\n10%\r90%\ndone\u{7}\tok\n\n",
        );

        assert_eq!(
            read(&path),
            State::Read("ready in 2s\n90%\ndone    ok".to_owned())
        );
        std::fs::remove_file(path).expect("removes");
    }

    #[test]
    fn links_charsets_redraws_and_bidi_marks_leave_only_the_text() {
        let cases = [
            (
                "\u{1b}]8;;http://x\u{7}link\u{1b}]8;;\u{1b}\\ \u{1b}(Bplain",
                "link plain",
            ),
            (
                "\u{1b}[2K\u{1b}[1Gbuild 10%\u{1b}[2K\u{1b}[1Gbuild 90%",
                "build 90%",
            ),
            ("server ready\r\u{1b}[0m", "server ready"),
            ("GET /\u{202e}txt", "GET /txt"),
        ];

        for (raw, want) in cases {
            assert_eq!(shown(raw), want, "{raw:?}");
        }
    }

    #[test]
    fn a_long_log_keeps_its_last_lines() {
        let text: String =
            (1..=300).fold(String::new(), |text, line| text + &format!("line {line}\n"));
        let path = log("long", &text);

        let State::Read(tail) = read(&path) else {
            panic!("the log reads");
        };

        assert_eq!(
            (tail.lines().next(), tail.lines().last()),
            (Some("line 101"), Some("line 300"))
        );
        std::fs::remove_file(path).expect("removes");
    }

    #[test]
    fn a_missing_or_empty_log_says_there_is_none_yet() {
        let empty = log("empty", "");

        for path in [empty.as_path(), Path::new("/nonexistent/app.log")] {
            assert_eq!(read(path), State::Read("no log yet".to_owned()));
        }
        std::fs::remove_file(empty).expect("removes");
    }
}
